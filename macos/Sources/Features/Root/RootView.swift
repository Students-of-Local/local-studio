import AppKit
import LocalStudioKit
import SwiftUI

struct RootView: View {
    let store: StudioStore
    @State private var dragOrigin: CGFloat?

    private static let widthRange: ClosedRange<CGFloat> = 220...400
    private static let bothWidth = Theme.Metrics.threadMinWidth + PanelState.widthRange.lowerBound

    var body: some View {
        let shell = store.shell
        HStack(spacing: 0) {
            SidebarView(store: store)
                .pane(minWidth: shell.sidebarWidth, maxWidth: shell.sidebarWidth)
                .frame(width: shell.sidebarVisible ? shell.sidebarWidth : 0, alignment: .trailing)
                .clipped()
                .accessibilityHidden(!shell.sidebarVisible)
                .background(Theme.sidebar)
                .focusRegionFrame(.sidebar, in: shell)
            if shell.sidebarVisible {
                Rectangle()
                    .fill(Theme.hairline)
                    .frame(width: 1)
                    .overlay {
                        Color.clear
                            .frame(width: 9)
                            .contentShape(Rectangle())
                            .onHover { inside in
                                if inside { NSCursor.columnResize.push() } else { NSCursor.pop() }
                            }
                            .gesture(resize)
                    }
            }
            MainColumn(store: store)
                .pane()
                .onGeometryChange(for: Bool.self) { [width = Self.bothWidth] in $0.size.width >= width } action: { store.panels.rightPanelFits = $0 }
                .onGeometryChange(for: CGFloat.self) { $0.size.height } action: { store.panels.columnHeight = $0 }
        }
        .overlay(alignment: .topTrailing) {
            if shell.route == .thread {
                PanelToggles(store: store)
            }
        }
        .overlay(alignment: .top) {
            PaletteLayer(store: store)
        }
        .background(Theme.canvas)
        .ignoresSafeArea(.container, edges: .top)
        .toolbar {
            ToolbarItem(placement: .navigation) {
                WindowChrome(store: store)
            }
            .sharedBackgroundVisibility(.hidden)
        }
        .toolbarBackgroundVisibility(.hidden, for: .windowToolbar)
        .alert(shell.confirmation.map { Self.prompt($0).title } ?? "", isPresented: confirmationShown, presenting: shell.confirmation) { confirmation in
            let prompt = Self.prompt(confirmation)
            Button(prompt.action, role: prompt.role) { store.confirm(confirmation) }
            Button("Cancel", role: .cancel) { shell.confirmation = nil }
        } message: { confirmation in
            Text(Self.prompt(confirmation).message)
        }
        .sheet(isPresented: snoozeShown) {
            CustomSnoozeSheet(store: store, threads: shell.snoozeTargets)
        }
        .sheet(isPresented: onboardingShown) {
            OnboardingView(store: store)
                .interactiveDismissDisabled()
        }
        .sheet(isPresented: Bindable(shell).cloneShown) {
            CloneRepositorySheet(store: store)
        }
        .themeRoot()
        .onAppear {
            PageCommands.install(store)
            store.keepMainWindow()
        }
        .transaction { $0.disablesAnimations = true }
    }

    private var resize: some Gesture {
        DragGesture(minimumDistance: 1, coordinateSpace: .global)
            .onChanged { value in
                let origin = dragOrigin ?? store.shell.sidebarWidth
                dragOrigin = origin
                store.shell.sidebarWidth = min(max(origin + value.translation.width, Self.widthRange.lowerBound), Self.widthRange.upperBound)
            }
            .onEnded { _ in dragOrigin = nil }
    }

    private var confirmationShown: Binding<Bool> {
        Binding { store.shell.confirmation != nil } set: { if !$0 { store.shell.confirmation = nil } }
    }

    private var snoozeShown: Binding<Bool> {
        Binding { !store.shell.snoozeTargets.isEmpty } set: { if !$0 { store.shell.snoozeTargets = [] } }
    }

    private var onboardingShown: Binding<Bool> {
        Binding { store.needsOnboarding } set: { if !$0 { store.shell.dismissOnboarding() } }
    }

    private struct ConfirmationPrompt {
        let title: String
        let message: String
        let action: String
        let role: ButtonRole?
    }

    private static func noun(_ threads: [String]) -> String {
        threads.count == 1 ? "this thread" : "\(threads.count) threads"
    }

    private static func prompt(_ confirmation: ShellConfirmation) -> ConfirmationPrompt {
        switch confirmation {
        case .delete(let ids):
            return ConfirmationPrompt(
                title: "Delete \(noun(ids))?",
                message: "The conversation history is removed permanently. This can't be undone.",
                action: "Delete",
                role: .destructive
            )
        case .stopAndDelete(let ids):
            return ConfirmationPrompt(
                title: "Stop and delete \(noun(ids))?",
                message: "A running thread is stopped first, then its conversation history is removed permanently. This can't be undone.",
                action: "Stop and Delete",
                role: .destructive
            )
        case .archive(let ids):
            return ConfirmationPrompt(
                title: "Archive \(noun(ids))?",
                message: "Archived threads leave the inbox. You can restore them from Archive.",
                action: "Archive",
                role: nil
            )
        case .unpin(let ids):
            return ConfirmationPrompt(
                title: "Unpin \(noun(ids))?",
                message: "The thread moves back to the Active list.",
                action: "Unpin",
                role: nil
            )
        case .restartDaemon(let busy):
            return ConfirmationPrompt(
                title: "Restart the Eukhe daemon?",
                message: "\(busy) Eukhe sessions are running. Restarting stops their runs; their threads stay saved and reopen on the new daemon.",
                action: "Restart",
                role: .destructive
            )
        case .undoPrompt:
            return ConfirmationPrompt(
                title: "Undo the last prompt?",
                message: "Every file in the project goes back to how it was when the newest prompt not yet undone started. That takes back the agent’s changes and also anything you or another thread changed in the project since then; Diff shows exactly what. Steps listed in a run report stay done.",
                action: "Undo",
                role: .destructive
            )
        }
    }
}

private struct MainColumn: View {
    let store: StudioStore
    @State private var panelBuilt = false

    var body: some View {
        let shell = store.shell
        let collapsed = shell.chromeTrailing + WindowChrome.separation
        let leading = shell.sidebarVisible ? 16 : collapsed
        if shell.route == .thread {
            let panels = store.panels
            HStack(spacing: 0) {
                if !panels.rightPanelCovers {
                    VStack(alignment: .leading, spacing: 0) {
                        ThreadHeaderBar(store: store, leadingInset: leading, trailingInset: panels.rightPanelOpen ? 10 : Theme.Metrics.trailingChromeInset)
                            .zIndex(1)
                        ThreadView(store: store)
                            .focusRegionFrame(.timeline, in: shell)
                        if panels.terminalOpen {
                            TerminalDrawerView(store: store)
                                .focusRegionFrame(.terminal, in: shell)
                        }
                    }
                    .overlay { PreviewMiniPlayerView(store: store) }
                    .overlay(alignment: .top) { NoticeStack(store: store) }
                    .pane(minWidth: Theme.Metrics.threadMinWidth)
                }
                if panels.rightPanelOpen || panelBuilt {
                    RightPanelView(store: store)
                        .focusRegionFrame(.rightPanel, in: shell)
                        .frame(width: panels.rightPanelOpen ? nil : 0, alignment: .leading)
                        .clipped()
                        .allowsHitTesting(panels.rightPanelOpen)
                        .accessibilityHidden(!panels.rightPanelOpen)
                        .layoutPriority(1)
                }
            }
            .task {
                await Idle.wait()
                panelBuilt = true
            }
            .overlay(alignment: .top) {
                if panels.rightPanelCovers {
                    NoticeStack(store: store)
                }
            }
        } else {
            PageSeam(store: store, route: shell.route, leadingInset: leading - 16)
                .overlay(alignment: .top) { NoticeStack(store: store) }
        }
    }
}

private struct PaletteLayer: View {
    let store: StudioStore

    var body: some View {
        if let page = store.shell.palette {
            ZStack(alignment: .top) {
                Color.black.opacity(0.001)
                    .onTapGesture { store.shell.palette = nil }
                CommandPalette(store: store, page: page)
                    .id(page)
                    .padding(.top, 72)
            }
        }
    }
}

struct WindowChrome: View {
    static let separation: CGFloat = 3 * Theme.Metrics.chromeGlyphInset

    let store: StudioStore

    var body: some View {
        HStack(spacing: 0) {
            ChromeIconButton(store.hint(store.shell.sidebarVisible ? "Hide Sidebar" : "Show Sidebar", "sidebar.toggle"), symbol: "sidebar.leading", fitted: true) {
                store.toggleSidebar()
            }
            .background(ChromeTrailingProbe { trailing in
                if store.shell.chromeTrailing != trailing {
                    store.shell.chromeTrailing = trailing
                }
            })
            if store.shell.sidebarVisible {
                ChromeIconButton(store.hint("New Thread", "chat.new"), symbol: "square.and.pencil", fitted: true) {
                    store.newThreadCommand(currentProject: NSEvent.modifierFlags.contains(.shift))
                }
                .disabled(store.inbox.projects.isEmpty && store.connection != .ready)
                ChromeIconButton(store.hint("Command Palette", "commandPalette.toggle"), symbol: "command", fitted: true) {
                    store.shell.palette = store.shell.palette == nil ? .root : nil
                }
            }
        }
    }
}

private struct ChromeTrailingProbe: NSViewRepresentable {
    let report: (CGFloat) -> Void

    func makeNSView(context: Context) -> ProbeView {
        let view = ProbeView()
        view.report = report
        return view
    }

    func updateNSView(_ view: ProbeView, context: Context) {
        view.report = report
    }

    final class ProbeView: NSView {
        var report: ((CGFloat) -> Void)?

        override func viewDidMoveToWindow() {
            super.viewDidMoveToWindow()
            publish()
        }

        override func layout() {
            super.layout()
            publish()
        }

        override func setFrameOrigin(_ newOrigin: NSPoint) {
            super.setFrameOrigin(newOrigin)
            publish()
        }

        private func publish() {
            guard window != nil else { return }
            let trailing = convert(bounds, to: nil).maxX.rounded()
            Task { @MainActor [report] in report?(trailing) }
        }
    }
}

struct NoticeStack: View {
    let store: StudioStore

    var body: some View {
        VStack(spacing: 8) {
            ToastLayer(store: store)
            ComputerUseBar(store: store)
            DaemonNotice(store: store)
            KernelNotice(store: store)
        }
        .padding(.top, Theme.Metrics.titlebarHeight + 6)
    }
}

extension View {
    func noticeCard(maxWidth: CGFloat) -> some View {
        padding(.horizontal, 14)
            .padding(.vertical, 10)
            .frame(maxWidth: maxWidth)
            .fixedSize(horizontal: false, vertical: true)
            .background(Theme.overlay, in: RoundedRectangle(cornerRadius: 12, style: .continuous))
            .overlay(RoundedRectangle(cornerRadius: 12, style: .continuous).strokeBorder(Theme.hairline))
            .shadow(color: Theme.shadow, radius: 14, y: 6)
    }
}

struct ToastLayer: View {
    let store: StudioStore
    @State private var shown: StudioNotice?
    @State private var leaving = false

    var body: some View {
        ZStack {
            if let shown {
                ToastView(notice: shown) { store.dismissNotice() }
                    .offset(y: leaving ? -48 : 0)
                    .opacity(leaving ? 0 : 1)
                    .transition(.move(edge: .top).combined(with: .opacity))
            }
        }
        .onChange(of: store.notice, initial: true) { _, notice in present(notice) }
    }

    private func present(_ notice: StudioNotice?) {
        guard notice == nil else {
            withAnimation(Motion.structural) {
                shown = notice
                leaving = false
            }
            return
        }
        guard let exiting = shown?.id else { return }
        guard let animation = Motion.structural else {
            shown = nil
            return
        }
        withAnimation(animation) {
            leaving = true
        } completion: {
            guard leaving, shown?.id == exiting else { return }
            shown = nil
            leaving = false
        }
    }
}

struct ToastView: View {
    let notice: StudioNotice
    let dismiss: () -> Void

    var body: some View {
        HStack(alignment: .firstTextBaseline, spacing: 10) {
            Image(systemName: notice.level.symbol)
                .icon(.control)
                .foregroundStyle(tint)
                .accessibilityHidden(true)
            Text(notice.text)
                .font(.system(size: 13))
                .textSelection(.enabled)
                .lineLimit(4)
            Spacer(minLength: 8)
            CloseIconButton(title: "Dismiss", action: dismiss)
        }
        .noticeCard(maxWidth: 520)
        .task(id: notice.id) {
            guard notice.level != .error else { return }
            try? await Task.sleep(for: .seconds(5))
            if !Task.isCancelled { dismiss() }
        }
    }

    private var tint: Color {
        switch notice.level {
        case .info: Theme.primary
        case .warning: Theme.warning
        case .error: Theme.danger
        }
    }
}

struct CustomSnoozeSheet: View {
    let store: StudioStore
    let threads: [String]
    @Environment(\.dismiss) private var dismiss
    @State private var until = Date.now.addingTimeInterval(2 * 3_600)

    var body: some View {
        Form {
            Section {
                DatePicker("Wake at", selection: $until, in: Date.now..., displayedComponents: [.date, .hourAndMinute])
            } header: {
                Text(threads.count == 1 ? "Snooze thread" : "Snooze \(threads.count) threads")
            } footer: {
                Text("Wakes \(TimeFormatting.dateTime(until, store.pages.settings?.timeFormat)). The thread returns to the inbox then, or earlier if it needs you.")
                    .foregroundStyle(Theme.secondaryText)
            }
        }
        .formStyle(.grouped)
        .safeAreaInset(edge: .bottom) {
            HStack {
                Spacer()
                Button("Cancel", role: .cancel) { close() }
                    .keyboardShortcut(.cancelAction)
                Button("Snooze") {
                    store.inbox.snooze(threads, until: Int64(until.timeIntervalSince1970 * 1_000))
                    close()
                }
                .keyboardShortcut(.defaultAction)
                .disabled(until <= .now)
            }
            .padding(16)
        }
        .frame(width: 400, height: 240)
    }

    private func close() {
        store.shell.snoozeTargets = []
        dismiss()
    }
}
