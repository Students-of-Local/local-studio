import AppKit
import LocalStudioKit
import SwiftUI

@MainActor
final class KeyState {
    var pendingG = false
    var recentCycle: (threads: [String], index: Int)?
    var frames: [FocusRegion: CGRect] = [:]
}

struct KeyboardFocusRing: ViewModifier {
    let active: Bool
    let radius: CGFloat
    let outset: CGFloat

    func body(content: Content) -> some View {
        content.overlay {
            if active {
                RoundedRectangle(cornerRadius: radius + outset, style: .continuous)
                    .strokeBorder(Color(nsColor: .keyboardFocusIndicatorColor), lineWidth: 3)
                    .padding(-outset)
                    .allowsHitTesting(false)
            }
        }
    }
}

private final class ReportedFrame {
    var frame: CGRect?
}

private struct FocusRegionFrame: ViewModifier {
    let region: FocusRegion
    let shell: ShellState
    @State private var reported = ReportedFrame()

    func body(content: Content) -> some View {
        content
            .onGeometryChange(for: CGRect.self) { $0.frame(in: .global) } action: { frame in
                reported.frame = frame
                shell.keys.frames[region] = frame
            }
            .onAppear {
                if let frame = reported.frame {
                    shell.keys.frames[region] = frame
                }
            }
            .onDisappear {
                if shell.keys.frames[region] == reported.frame {
                    shell.keys.frames[region] = nil
                }
            }
    }
}

extension View {
    func keyboardFocusRing(_ active: Bool, radius: CGFloat = Theme.Metrics.rowRadius, outset: CGFloat = 3) -> some View {
        modifier(KeyboardFocusRing(active: active, radius: radius, outset: outset))
    }

    func focusRegionFrame(_ region: FocusRegion, in shell: ShellState) -> some View {
        modifier(FocusRegionFrame(region: region, shell: shell))
    }
}

extension StudioStore {
    var mainWindow: NSWindow? {
        NSApp.windows.first { $0.identifier?.rawValue.hasPrefix("main") == true } ?? NSApp.mainWindow
    }

    func keepMainWindow() {
        let button = mainWindow?.standardWindowButton(.closeButton)
        button?.target = mainWindow
        button?.action = #selector(NSWindow.putAway(_:))
    }

    func closeWindow(_ window: NSWindow?) {
        if window === mainWindow {
            window?.putAway(nil)
        } else {
            window?.performClose(nil)
        }
    }

    var availableRegions: [FocusRegion] {
        var regions: [FocusRegion] = []
        if shell.sidebarVisible { regions.append(.sidebar) }
        guard shell.route == .thread else { return regions }
        if conversation.thread != nil { regions.append(.timeline) }
        regions.append(.composer)
        if panels.rightPanelOpen { regions.append(.rightPanel) }
        if panels.terminalOpen { regions.append(.terminal) }
        return regions
    }

    func cycleFocus(_ offset: Int) {
        let regions = availableRegions
        guard !regions.isEmpty else { return }
        let current = regions.firstIndex(of: currentRegion) ?? (offset > 0 ? -1 : regions.count)
        focus(regions[Self.wrapped(current + offset, count: regions.count)])
    }

    var currentRegion: FocusRegion {
        let responder = mainWindow?.firstResponder
        if responder is ComposerNSTextView { return .composer }
        if responder is TerminalSurfaceView { return .terminal }
        return shell.region
    }

    func focus(_ region: FocusRegion) {
        shell.keys.pendingG = false
        switch region {
        case .sidebar:
            if !shell.sidebarVisible { shell.sidebarVisible = true }
            resignText()
            let order = inbox.visibleOrder
            shell.sidebarCursor = order.first { $0 == shell.sidebarCursor } ?? order.first { $0 == conversation.thread } ?? order.first
        case .timeline:
            guard shell.route == .thread, conversation.thread != nil else { return focus(.composer) }
            resignText()
            if timelineCursorRow == nil {
                shell.timelineCursor = conversation.rows.last?.id
            }
        case .composer:
            if shell.route != .thread { shell.route = .thread }
            if let view = mainWindow?.contentView?.firstDescendant(ComposerNSTextView.self) {
                mainWindow?.makeFirstResponder(view)
            } else {
                conversation.requestFocus()
            }
        case .rightPanel:
            if !panels.rightPanelOpen { panels.toggleRightPanel() }
            resignText()
        case .terminal:
            if !panels.terminalOpen { panels.toggleTerminal() }
            if let view = mainWindow?.contentView?.firstDescendant(TerminalSurfaceView.self) {
                mainWindow?.makeFirstResponder(view)
            }
        }
        if shell.region != region { shell.region = region }
    }

    func noteClick(at point: NSPoint, in window: NSWindow) {
        guard window === mainWindow, let height = window.contentView?.bounds.height else { return }
        let location = CGPoint(x: point.x, y: height - point.y)
        let order: [FocusRegion] = [.composer, .terminal, .rightPanel, .sidebar, .timeline]
        guard let region = order.first(where: { shell.keys.frames[$0]?.contains(location) == true }) else { return }
        if region == .timeline, conversation.thread == nil { return }
        if shell.region != region { shell.region = region }
    }

    private func resignText() {
        guard let window = mainWindow else { return }
        if window.firstResponder is NSText || window.firstResponder is TerminalSurfaceView {
            window.makeFirstResponder(nil)
        }
    }

    func closeThread() {
        newThread(in: focusedProject ?? inbox.currentProject)
        focus(.composer)
    }

    func newThreadTab() {
        newThreadCommand(currentProject: true)
        focus(.composer)
    }

    func cycleRecent(_ step: Int) {
        let keys = shell.keys
        var cycle = keys.recentCycle ?? (threads: shell.recent.filter { inbox.thread($0) != nil }, index: 0)
        guard cycle.threads.count > 1 else { return }
        cycle.index = Self.wrapped(cycle.index + step, count: cycle.threads.count)
        keys.recentCycle = cycle
        open(cycle.threads[cycle.index])
    }

    func endRecentCycle() {
        guard shell.keys.recentCycle != nil else { return }
        shell.keys.recentCycle = nil
        shell.touchRecent(conversation.thread)
    }

    func stepPanelTab(_ offset: Int) {
        let surfaces = panels.surfaces
        let current = surfaces.firstIndex { $0.id == panels.activeSurface } ?? 0
        panels.show(surfaces[Self.wrapped(current + offset, count: surfaces.count)].id)
    }

    private static func wrapped(_ index: Int, count: Int) -> Int {
        (index % count + count) % count
    }
}

extension NSWindow {
    @objc func putAway(_ sender: Any?) {
        QuickChat.shared.endPresentation(in: self)
        if styleMask.contains(.fullScreen) {
            performClose(sender)
        } else {
            orderOut(sender)
        }
    }
}

extension NSView {
    func firstDescendant<T: NSView>(_ type: T.Type) -> T? {
        for child in subviews {
            if let match = child as? T, !match.isHiddenOrHasHiddenAncestor { return match }
            if let match = child.firstDescendant(type) { return match }
        }
        return nil
    }
}
