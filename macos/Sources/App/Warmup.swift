import AppKit
import SwiftUI

enum Idle {
    private static let quiet: TimeInterval = 1

    static func nextRefresh() async {
        try? await Task.sleep(for: .milliseconds(16))
    }

    static func wait() async {
        repeat {
            try? await Task.sleep(for: .seconds(quiet))
        } while !Task.isCancelled && sinceInput() < quiet
    }

    private static func sinceInput() -> TimeInterval {
        guard let any = CGEventType(rawValue: ~0) else { return quiet }
        return CGEventSource.secondsSinceLastEventType(.combinedSessionState, eventType: any)
    }
}

@MainActor
enum Warmup {
    static func run() async {
        await Idle.wait()
        let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 100, height: 100), styleMask: .borderless, backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        window.alphaValue = 0
        window.ignoresMouseEvents = true
        guard let anchor = window.contentView else { return }
        window.orderBack(nil)
        let popover = NSPopover()
        popover.behavior = .applicationDefined
        popover.animates = false
        let levels = ThinkingMenu.rows(levels: ["off", "low", "high"], current: "low") { _ in }
        popover.contentViewController = NSHostingController(rootView: PickerPanel(rows: levels, width: 220) {})
        popover.show(relativeTo: anchor.bounds, of: anchor, preferredEdge: .minY)
        popover.contentViewController?.view.window?.alphaValue = 0
        popover.close()
        window.close()
    }
}
