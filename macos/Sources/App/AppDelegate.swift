import AppKit
import LocalStudioKit

@MainActor
protocol Automation: AnyObject {
    func start()
}

extension Smoke: Automation {}
extension ConversationSmoke: Automation {}
extension ShellSmoke: Automation {}
extension PanelSmoke: Automation {}
extension SwarmSmoke: Automation {}
extension StressHarness: Automation {}
extension ProvidersSmoke: Automation {}
extension KernelSmoke: Automation {}
extension KeysHarness: Automation {}

extension StudioStore {
    func quitAutomation(_ name: String, passed: Bool, _ detail: String) {
        guard passed else {
            print("FAIL \(name): \(detail)")
            stop()
            exit(1)
        }
        print("PASS \(name): \(detail)")
        NSApp.terminate(nil)
    }
}

@MainActor
final class AppDelegate: NSObject, NSApplicationDelegate {
    let store: StudioStore
    let commandRefresh: CommandRefresh
    private var monitors: [Any] = []
    private var commandHold: DispatchWorkItem?
    private var automation: [any Automation] = []
    private var logoLoad: LogoLoad?
    private var quitPressedAt: Date?

    override init() {
        UserDefaults.standard.register(defaults: ["NSTreatUnknownArgumentsAsOpen": "NO"])
        store = StudioStore(launch: Self.bundledDaemon(), controllerMain: Self.bundledController(), optimizerSkill: Self.bundledOptimizerSkill())
        commandRefresh = CommandRefresh(store: store)
        super.init()
    }

    func applicationDidFinishLaunching(_ notification: Notification) {
        let arguments = CommandLine.arguments
        let renders: [(flag: String, name: String, run: @MainActor (URL, String?) -> Int32)] = [
            ("+snapshot", "snapshots", Snapshots.run(into:matching:)),
            ("+motion", "motion", MotionCheck.run(into:matching:)),
        ]
        for render in renders {
            guard let flag = arguments.firstIndex(of: render.flag) else { continue }
            let path = Self.argument(arguments, after: flag) ?? NSTemporaryDirectory() + "local-studio-" + render.name
            let directory = URL(fileURLWithPath: path, isDirectory: true)
            do {
                try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
            } catch {
                print("FAIL \(render.name): \(error.localizedDescription)")
                exit(1)
            }
            exit(render.run(directory, Self.argument(arguments, after: flag, 2)))
        }
        SyntaxHighlighter.shared.warm()
        let logoFlag = arguments.contains("+logo-load")
        if ["+stress", "+keys"].contains(where: arguments.contains) || logoFlag {
            StressSeed.prepareProcess()
        }
        if arguments.contains("+smoke-providers"), let refusal = ProvidersSmoke.refusal(agent: ProcessInfo.processInfo.environment["EUKHE_CODING_AGENT_DIR"]) {
            print("FAIL macOS providers smoke: \(refusal)")
            exit(1)
        }
        configureNotifier()
        installKeyMonitors()
        do {
            try store.start()
        } catch {
            NSAlert(error: error).runModal()
            NSApp.terminate(nil)
            return
        }
        if ["+smoke", "+smoke-conversation", "+smoke-panels", "+smoke-swarm", "+smoke-providers", "+smoke-kernel"].contains(where: arguments.contains) {
            store.shell.dismissOnboarding()
        }
        let automations: [(flag: String, make: (Int) -> any Automation)] = [
            ("+smoke", { _ in Smoke(store: self.store) }),
            ("+smoke-conversation", { _ in ConversationSmoke(store: self.store) }),
            ("+smoke-shell", { _ in ShellSmoke(store: self.store) }),
            ("+smoke-panels", { flag in
                let path = Self.argument(arguments, after: flag) ?? NSTemporaryDirectory() + "ls-smoke-panels-diff.png"
                return PanelSmoke(store: self.store, output: URL(fileURLWithPath: path))
            }),
            ("+smoke-swarm", { flag in
                let path = Self.argument(arguments, after: flag) ?? NSTemporaryDirectory() + "local-studio-swarm"
                return SwarmSmoke(store: self.store, output: URL(fileURLWithPath: path, isDirectory: true))
            }),
            ("+stress", { flag in
                let seconds = Self.argument(arguments, after: flag).flatMap { TimeInterval($0) }
                let seed = Self.argument(arguments, after: flag, 2).flatMap { UInt64($0) }
                return StressHarness(store: self.store, duration: seconds ?? 60, seed: seed ?? 1)
            }),
            ("+smoke-providers", { _ in ProvidersSmoke(store: self.store) }),
            ("+smoke-kernel", { flag in
                let expectation = Self.argument(arguments, after: flag) ?? "install"
                return KernelSmoke(store: self.store, expectInstall: expectation != "installed")
            }),
            ("+keys", { _ in KeysHarness(store: self.store) }),
        ]
        for (flag, make) in automations {
            guard let index = arguments.firstIndex(of: flag) else { continue }
            let started = make(index)
            started.start()
            automation.append(started)
        }
        if logoFlag {
            let harness = LogoLoad(store: store)
            harness.start()
            logoLoad = harness
        }
        DispatchQueue.main.async { [weak self] in
            self?.presentMainWindowIfMissing()
        }
        Task { await Warmup.run() }
    }

    private func presentMainWindowIfMissing() {
        guard store.mainWindow == nil else { return }
        _ = NSApp.delegate?.applicationOpenUntitledFile?(NSApp)
    }

    func applicationShouldTerminateAfterLastWindowClosed(_ sender: NSApplication) -> Bool {
        false
    }

    func applicationShouldHandleReopen(_ sender: NSApplication, hasVisibleWindows: Bool) -> Bool {
        guard let window = store.mainWindow, !window.isVisible, !window.isMiniaturized else { return true }
        window.makeKeyAndOrderFront(nil)
        return false
    }

    func applicationShouldTerminate(_ sender: NSApplication) -> NSApplication.TerminateReply {
        guard automation.isEmpty else { return .terminateNow }
        if Self.quitShortcutPressed() {
            switch store.pages.settings?.quitConfirmation {
            case .hold where !Self.quitShortcutHeld(for: 0.6):
                store.post(.info, "Hold ⌘Q to quit Local Studio.")
                return .terminateCancel
            case .doubleClick where !quitPressedTwice():
                store.post(.info, "Press ⌘Q again to quit Local Studio.")
                return .terminateCancel
            case .direct, .hold, .doubleClick, nil:
                break
            }
        }
        let working = store.inbox.threads.filter { $0.status == .working }.count
        guard working > 0 else { return .terminateNow }
        let alert = NSAlert()
        alert.messageText = working == 1 ? "A thread is still working" : "\(working) threads are still working"
        alert.informativeText = "Quit Local Studio anyway?"
        alert.addButton(withTitle: "Quit")
        alert.addButton(withTitle: "Cancel")
        return alert.runModal() == .alertFirstButtonReturn ? .terminateNow : .terminateCancel
    }

    private func quitPressedTwice() -> Bool {
        guard NSApp.currentEvent?.isARepeat == false else { return false }
        let previous = quitPressedAt
        quitPressedAt = .now
        return previous.map { Date.now.timeIntervalSince($0) < 2 } ?? false
    }

    private static func quitShortcutPressed() -> Bool {
        guard let event = NSApp.currentEvent, event.type == .keyDown else { return false }
        return event.modifierFlags.contains(.command) && event.charactersIgnoringModifiers?.lowercased() == "q"
    }

    private static func quitShortcutHeld(for seconds: TimeInterval) -> Bool {
        let deadline = Date.now.addingTimeInterval(seconds)
        while Date.now < deadline {
            let command = CGEventSource.keyState(.combinedSessionState, key: 0x37) || CGEventSource.keyState(.combinedSessionState, key: 0x36)
            guard command, CGEventSource.keyState(.combinedSessionState, key: 0x0C) else { return false }
            RunLoop.current.run(until: Date.now.addingTimeInterval(0.03))
        }
        return true
    }

    func applicationWillTerminate(_ notification: Notification) {
        QuickChat.shared.stop()
        monitors.forEach(NSEvent.removeMonitor)
        store.stop()
    }

    private func configureNotifier() {
        let store = store
        let notifier = store.inbox.notifier
        notifier.context = {
            store.pages.settings.map { settings in
                NotifyContext(
                    mode: settings.notifications,
                    inApp: settings.inAppNotifications,
                    focusedThread: store.shell.route == .thread ? store.focusedThread : nil
                )
            }
        }
        notifier.openThread = { thread in store.open(thread) }
        notifier.toast = { level, text in store.post(level, text) }
    }

    private func installKeyMonitors() {
        let flags = NSEvent.addLocalMonitorForEvents(matching: .flagsChanged) { [weak self] event in
            self?.flagsChanged(event.modifierFlags)
            return event
        }
        let keys = NSEvent.addLocalMonitorForEvents(matching: .keyDown) { [weak self] event in
            self?.keyDown(event) == true ? nil : event
        }
        KeyDriver.keyMonitor = { [weak self] event in self?.keyDown(event) == true }
        KeyDriver.flagsMonitor = { [weak self] event in self?.flagsChanged(event.modifierFlags) }
        let clicks = NSEvent.addLocalMonitorForEvents(matching: .leftMouseDown) { [weak self] event in
            if let window = event.window {
                self?.store.noteClick(at: event.locationInWindow, in: window)
            }
            return event
        }
        monitors = [flags, keys, clicks].compactMap(\.self)
    }

    private func keyDown(_ event: NSEvent) -> Bool {
        cancelCommandHold()
        guard let window = event.window, window === store.mainWindow, window.attachedSheet == nil else { return false }
        if store.shell.palette == nil, let input = NavInput(event), store.routeKey(input, responder: window.firstResponder) {
            return true
        }
        return store.routeChord(event, responder: window.firstResponder)
    }

    private func flagsChanged(_ flags: NSEvent.ModifierFlags) {
        let relevant = flags.intersection(.deviceIndependentFlagsMask).subtracting([.capsLock, .numericPad, .function])
        if !relevant.contains(.control) {
            store.endRecentCycle()
        }
        guard relevant == .command else {
            cancelCommandHold()
            return
        }
        guard commandHold == nil else { return }
        let work = DispatchWorkItem { [weak self] in
            self?.store.shell.commandHeld = true
        }
        commandHold = work
        DispatchQueue.main.asyncAfter(deadline: .now() + 0.45, execute: work)
    }

    private func cancelCommandHold() {
        commandHold?.cancel()
        commandHold = nil
        if store.shell.commandHeld {
            store.shell.commandHeld = false
        }
    }

    private static func argument(_ arguments: [String], after flag: Int, _ offset: Int = 1) -> String? {
        arguments.indices.contains(flag + offset) ? arguments[flag + offset] : nil
    }

    private static func bundledController() -> String? {
        Bundle.main.path(forResource: "main", ofType: "ts", inDirectory: "controller/src")
    }

    private static func bundledOptimizerSkill() -> String? {
        Bundle.main.url(forResource: "SKILL", withExtension: "md", subdirectory: "skills/inference-optimisation")?
            .deletingLastPathComponent().path
    }

    private static func bundledDaemon() -> DaemonLaunch? {
        guard let url = Bundle.main.url(forAuxiliaryExecutable: "eukhe") else { return nil }
        return DaemonLaunch(program: url.path)
    }
}
