import AppKit
import LocalStudioKit
import SwiftUI

struct SnapshotEntry {
    let name: String
    let size: CGSize
    var focus: String?
    let updates: [Update]
    let view: @MainActor (StudioStore) -> AnyView
}

enum SnapshotCatalog {
    @MainActor static var all: [SnapshotEntry] {
        shell + conversation + panels + pages
    }
}

@MainActor
enum Snapshots {
    static func run(into directory: URL, matching filter: String?) -> Int32 {
        var written = 0
        for entry in SnapshotCatalog.all where filter.map({ entry.name.contains($0) }) ?? true {
            for (suffix, name) in [("dark", NSAppearance.Name.darkAqua), ("light", NSAppearance.Name.aqua)] {
                guard let appearance = NSAppearance(named: name) else { continue }
                let url = directory.appendingPathComponent("\(entry.name)-\(suffix).png")
                var failure: String?
                appearance.performAsCurrentDrawingAppearance {
                    failure = render(entry, appearance: appearance, to: url)
                }
                if let failure {
                    print("FAIL snapshot \(entry.name)-\(suffix): \(failure)")
                    return 1
                }
                written += 1
                print("snapshot \(url.path)")
            }
        }
        if filter.map({ "logo".contains($0) || $0.contains("logo") }) ?? true {
            for url in LogoStrip.write(into: directory) {
                written += 1
                print("snapshot \(url.path)")
            }
        }
        print("PASS snapshots: \(written) images")
        return 0
    }

    private static func render(_ entry: SnapshotEntry, appearance: NSAppearance, to url: URL) -> String? {
        let store = StudioStore(launch: nil)
        store.select(entry.focus)
        store.receive(entry.updates)
        let frame = NSRect(origin: .zero, size: entry.size)
        let window = NSWindow(contentRect: frame, styleMask: .borderless, backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        window.appearance = appearance
        let host = NSHostingView(rootView: entry.view(store)
            .frame(width: entry.size.width, height: entry.size.height)
            .background(Theme.canvas))
        host.frame = frame
        host.additionalSafeAreaInsets.top = NSWindow.frameRect(forContentRect: frame, styleMask: .titled).height - frame.height
        window.contentView = host
        for _ in 0..<4 {
            host.layoutSubtreeIfNeeded()
            RunLoop.current.run(until: Date(timeIntervalSinceNow: 0.05))
        }
        let deadline = Date(timeIntervalSinceNow: 15)
        while SyntaxHighlighter.shared.busy, Date() < deadline {
            RunLoop.current.run(until: Date(timeIntervalSinceNow: 0.02))
        }
        for _ in 0..<2 {
            host.layoutSubtreeIfNeeded()
            RunLoop.current.run(until: Date(timeIntervalSinceNow: 0.05))
        }
        let failure = save(host, to: url, subject: "the view")
        window.close()
        return failure
    }

    static func save(_ host: NSView, to url: URL, subject: String) -> String? {
        guard let bitmap = host.bitmapImageRepForCachingDisplay(in: host.bounds) else { return "no bitmap for \(subject)" }
        host.cacheDisplay(in: host.bounds, to: bitmap)
        guard let data = bitmap.representation(using: .png, properties: [:]) else { return "PNG encoding failed" }
        do {
            try data.write(to: url)
        } catch {
            return error.localizedDescription
        }
        return nil
    }
}
