import AppKit
import SwiftUI

@MainActor
enum ScrollWatch {
    static let variant = ProcessInfo.processInfo.environment["LOOK_SCROLL"] ?? "base"
    static let fit = variant == "fit"
    static let pin = variant == "pin"
    static let edgeless = variant == "edgeless"
    static let indicators: ScrollIndicatorVisibility = variant == "visible" ? .visible : .automatic
    private static var last = ""

    static func start(_ store: StudioStore) {
        let began = Date.now
        Task {
            while !Task.isCancelled {
                look(store, began)
                try? await Task.sleep(for: .milliseconds(30))
            }
        }
    }

    private static func look(_ store: StudioStore, _ began: Date) {
        guard let window = store.mainWindow, let content = window.contentView else { return }
        var lines: [String] = []
        var stack: [NSView] = [content]
        while let view = stack.popLast() {
            stack.append(contentsOf: view.subviews)
            guard let scroll = view as? NSScrollView, let document = scroll.documentView else { continue }
            let place = scroll.convert(scroll.bounds, to: nil)
            guard place.height > 250, place.minX > 200, place.minX < 400, place.width > 200 else { continue }
            let clip = scroll.contentView.bounds
            let bar = scroll.verticalScroller.map { "\($0.isHidden ? "hidden" : "shown") \(Int($0.frame.width))" } ?? "none"
            let gap = document.frame.height + scroll.contentInsets.bottom - clip.maxY
            lines.append("end \(gap < 3) at \(Int(place.minX)) width \(place.width) clip x \(clip.minX) width \(clip.width) document x \(document.frame.minX) "
                + "width \(document.frame.width) bar \(bar) style \(scroll.scrollerStyle.rawValue)")
        }
        let now = lines.joined(separator: " || ")
        guard now != last else { return }
        last = now
        print("SCROLL \(variant) \(String(format: "%.2f", Date.now.timeIntervalSince(began))) busy \(store.conversation.busy) \(now)")
    }
}

struct ScrollProbeGeometry: Equatable {
    let container: CGFloat
    let content: CGFloat
    let visible: CGFloat
    let offset: CGFloat

    init(_ geometry: ScrollGeometry) {
        container = geometry.containerSize.width
        content = geometry.contentSize.width
        visible = geometry.visibleRect.width
        offset = geometry.contentOffset.x
    }
}
