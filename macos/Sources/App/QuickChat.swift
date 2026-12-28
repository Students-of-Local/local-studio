import AppKit
import Carbon.HIToolbox
import Combine

enum StudioHotKey: OSType {
    case snapShot = 0x4C53_5348
    case quickChat = 0x4C53_5143

    var identifier: EventHotKeyID { EventHotKeyID(signature: rawValue, id: 1) }

    func matches(_ event: EventRef?) -> Bool {
        var key = EventHotKeyID()
        let status = GetEventParameter(event, EventParamName(kEventParamDirectObject), EventParamType(typeEventHotKeyID),
                                       nil, MemoryLayout<EventHotKeyID>.size, nil, &key)
        return status == noErr && key.signature == identifier.signature && key.id == identifier.id
    }
}

@MainActor
final class QuickChat: NSObject, ObservableObject {
    static let shared = QuickChat()

    private struct Presentation {
        let window: NSWindow
        let frame: NSRect
        let level: NSWindow.Level
        let behavior: NSWindow.CollectionBehavior
        let autosave: NSWindow.FrameAutosaveName
        let visible: Bool
        var previousApp: NSRunningApplication?
        weak var responder: NSResponder?
    }

    @Published private var saved: Presentation?
    @Published private var shortcut: EventHotKeyRef?
    private var handler: EventHandlerRef?
    private weak var studio: StudioStore?

    var active: Bool { saved != nil }
    var enabled: Bool { shortcut != nil }

    func toggleShortcut(_ store: StudioStore) {
        if enabled { return disableShortcut() }
        var spec = EventTypeSpec(eventClass: OSType(kEventClassKeyboard), eventKind: UInt32(kEventHotKeyReleased))
        let target = GetApplicationEventTarget()
        let status = InstallEventHandler(target, { _, event, _ in
            guard StudioHotKey.quickChat.matches(event) else { return OSStatus(eventNotHandledErr) }
            MainActor.assumeIsolated {
                if let store = QuickChat.shared.studio { QuickChat.shared.toggle(store) }
            }
            return noErr
        }, 1, &spec, nil, &handler)
        let flags = UInt32(controlKey | optionKey | cmdKey)
        guard status == noErr,
              RegisterEventHotKey(UInt32(kVK_Space), flags, StudioHotKey.quickChat.identifier, target,
                                  OptionBits(kEventHotKeyExclusive), &shortcut) == noErr else {
            disableShortcut()
            let alert = NSAlert()
            alert.messageText = "Quick Chat shortcut unavailable"
            alert.informativeText = "Another shortcut may use ⌃⌥⌘Space. Use Window > Quick Chat or free the shortcut and try again."
            alert.runModal()
            return
        }
        studio = store
    }

    private func disableShortcut() {
        if let shortcut { UnregisterEventHotKey(shortcut) }
        if let handler { RemoveEventHandler(handler) }
        shortcut = nil
        handler = nil
        studio = nil
    }

    func toggle(_ store: StudioStore) {
        let shell = store.shell
        guard let window = saved?.window ?? store.mainWindow,
              NSApp.modalWindow == nil, !NSApp.windows.contains(where: { $0.isVisible && $0.isSheet }),
              window.attachedSheet == nil, !window.styleMask.contains(.fullScreen), !window.inLiveResize,
              !window.isMiniaturized, shell.palette == nil, shell.confirmation == nil, !shell.headerRenaming,
              shell.gitSheet == nil, shell.snoozeTargets.isEmpty, !shell.cloneShown, !store.needsOnboarding,
              (window.firstResponder as? NSTextView)?.hasMarkedText() != true else { return }
        if active { return restore() }
        guard !NSApp.isHidden, shell.route == .thread, let composer = window.contentView?.firstDescendant(ComposerNSTextView.self),
              composer.isEditable, composer.acceptsFirstResponder,
              let screen = NSScreen.screens.first(where: { $0.frame.contains(NSEvent.mouseLocation) }) ?? window.screen else { return }
        let bounds = screen.visibleFrame
        let minimum = window.frameRect(forContentRect: NSRect(origin: .zero, size: LocalStudioApp.minimumSize)).size
        let width = max(minimum.width, window.minSize.width)
        let height = max(minimum.height, window.minSize.height, min(640, bounds.height))
        guard width <= bounds.width, height <= bounds.height else { return }
        saved = Presentation(window: window, frame: window.frame, level: window.level, behavior: window.collectionBehavior,
                             autosave: window.frameAutosaveName, visible: window.isVisible,
                             previousApp: NSApp.isActive ? nil : NSWorkspace.shared.frontmostApplication,
                             responder: window.firstResponder)
        NotificationCenter.default.addObserver(self, selector: #selector(focusChanged(_:)), name: NSApplication.didResignActiveNotification, object: NSApp)
        NotificationCenter.default.addObserver(self, selector: #selector(focusChanged(_:)), name: NSWindow.didResignKeyNotification, object: window)
        for name in [NSWindow.willCloseNotification, NSWindow.willMiniaturizeNotification, NSWindow.willEnterFullScreenNotification] {
            NotificationCenter.default.addObserver(self, selector: #selector(leaving(_:)), name: name, object: window)
        }
        window.setFrameAutosaveName("")
        window.collectionBehavior = window.collectionBehavior.subtracting([.moveToActiveSpace, .fullScreenPrimary, .fullScreenNone])
            .union([.canJoinAllSpaces, .fullScreenAuxiliary])
        window.level = .floating
        window.setFrame(NSRect(x: bounds.maxX - width, y: bounds.maxY - height, width: width, height: height), display: true)
        NSApp.activate()
        window.makeKeyAndOrderFront(nil)
        guard window.makeFirstResponder(composer), window.firstResponder === composer else { return restore() }
    }

    @objc private func focusChanged(_ notification: Notification) {
        saved?.previousApp = nil
    }

    @objc private func leaving(_ notification: Notification) {
        if let window = notification.object as? NSWindow { endPresentation(in: window) }
    }

    func endPresentation(in window: NSWindow) {
        if saved?.window === window { restore(restoreVisibility: false) }
    }

    private func restore(restoreVisibility: Bool = true) {
        guard let saved else { return }
        let window = saved.window
        self.saved = nil
        NotificationCenter.default.removeObserver(self, name: nil, object: window)
        NotificationCenter.default.removeObserver(self, name: NSApplication.didResignActiveNotification, object: NSApp)
        window.level = saved.level
        window.collectionBehavior = saved.behavior
        window.setFrame(saved.frame, display: true)
        window.setFrameAutosaveName(saved.autosave)
        if let view = saved.responder as? NSView, view.window === window, !view.isHiddenOrHasHiddenAncestor,
           window.firstResponder is ComposerNSTextView {
            window.makeFirstResponder(view)
        }
        guard restoreVisibility else { return }
        if let previous = saved.previousApp, previous != .current, !previous.isTerminated, !previous.isHidden,
           NSApp.isActive, window.isKeyWindow, NSWorkspace.shared.frontmostApplication == .current {
            NSApp.yieldActivation(to: previous)
            _ = previous.activate(from: .current, options: [])
        }
        if !saved.visible { window.orderOut(nil) }
    }

    func stop() {
        disableShortcut()
        restore(restoreVisibility: false)
    }
}
