import AppKit
import LocalStudioKit
import SwiftUI

@MainActor
@Observable
final class PullRequestActionState {
    enum Busy: Equatable {
        case checkout
        case merge(MergeMethod)
    }

    enum Notice {
        case done(String)
        case failed(String)
    }

    private(set) var busy: Busy?
    private(set) var worktree: String?
    private(set) var notice: Notice?
    @ObservationIgnored private(set) var request: String?

    func checkOut(_ store: StudioStore, project: String, number: UInt64) {
        run(store, .checkout) { [weak self] path in
            self?.worktree = path
            self?.notice = .done("Checked out #\(number) in \((path as NSString).abbreviatingWithTildeInPath)")
        } call: { studio, request in
            studio.checkoutPullRequest(request: request, project: project, number: number)
        }
    }

    func merge(_ store: StudioStore, project: String, number: UInt64, method: MergeMethod, finished: @escaping () -> Void) {
        run(store, .merge(method)) { [weak self] text in
            self?.notice = .done(text.isEmpty ? "Merged #\(number)." : text)
            finished()
        } call: { studio, request in
            studio.mergePullRequest(request: request, project: project, number: number, method: method)
        }
    }

    private func run(_ store: StudioStore, _ busy: Busy, done: @escaping (String) -> Void, call: (Studio, String) -> Void) {
        guard self.busy == nil else { return }
        self.busy = busy
        notice = nil
        let request = store.requests.issue { [weak self] outcome in
            guard let self else { return }
            self.busy = nil
            switch outcome {
            case .done(let text):
                done(text)
            case .failed(let error):
                notice = .failed(error)
            }
        }
        self.request = request
        store.core.run { call($0, request) }
    }

    func dismiss() {
        notice = nil
        worktree = nil
    }
}

struct PullRequestActionBar: View {
    let store: StudioStore
    let project: String
    let pull: PullRequest
    let state: PullRequestActionState
    let finished: () -> Void
    @State private var confirming: MergeMethod?

    var body: some View {
        let open = pull.state.uppercased() == "OPEN"
        VStack(alignment: .leading, spacing: 8) {
            HStack(spacing: 8) {
                Button(state.busy == .checkout ? "Checking Out…" : "Check Out") {
                    state.checkOut(store, project: project, number: pull.number)
                }
                .disabled(state.busy != nil)
                .help("Check out #\(pull.number) into its own worktree")
                if open {
                    Menu {
                        ForEach(Self.methods, id: \.self) { method in
                            Button(Self.title(method)) { confirming = method }
                        }
                    } label: {
                        Text(mergeLabel)
                    } primaryAction: {
                        confirming = defaultMethod
                    }
                    .menuStyle(.button)
                    .fixedSize()
                    .disabled(state.busy != nil)
                    .help("Merge with \(Self.title(defaultMethod).lowercased()); choose another method from the menu")
                }
            }
            .controlSize(.small)
            if let notice = state.notice {
                let style = Self.style(notice)
                HStack(alignment: .firstTextBaseline, spacing: 6) {
                    Image(systemName: style.symbol)
                        .icon(.inline)
                        .foregroundStyle(style.tint)
                        .accessibilityHidden(true)
                    Text(style.text)
                        .font(.system(size: 11.5))
                        .foregroundStyle(Theme.secondaryText)
                        .lineLimit(3)
                        .textSelection(.enabled)
                    Spacer(minLength: 4)
                    if let worktree = state.worktree, case .done = notice {
                        Button("New Thread Here") { startThread(in: worktree) }
                        Button("Show in Finder") {
                            NSWorkspace.shared.activateFileViewerSelecting([URL(fileURLWithPath: worktree)])
                        }
                    }
                    PanelIconButton("Dismiss", symbol: "xmark") { state.dismiss() }
                }
                .controlSize(.small)
                .accessibilityElement(children: .contain)
            }
        }
        .confirmationDialog(
            "Merge #\(pull.number) into \(pull.base)?",
            isPresented: Binding(get: { confirming != nil }, set: { if !$0 { confirming = nil } }),
            presenting: confirming
        ) { method in
            Button(Self.title(method)) {
                state.merge(store, project: project, number: pull.number, method: method, finished: finished)
            }
            Button("Cancel", role: .cancel) {}
        } message: { method in
            Text("\(pull.title)\n\(Self.title(method)) \(pull.head) into \(pull.base) on the forge.")
        }
    }

    private var defaultMethod: MergeMethod {
        store.pages.settings?.mergeMethod ?? .repositoryDefault
    }

    private var mergeLabel: String {
        if case .merge = state.busy { return "Merging…" }
        return defaultMethod == .repositoryDefault ? "Merge" : Self.title(defaultMethod)
    }

    private static func style(_ notice: PullRequestActionState.Notice) -> (text: String, symbol: String, tint: Color) {
        switch notice {
        case .done(let text): (text, "checkmark", Theme.diffAdded)
        case .failed(let text): (text, "exclamationmark.triangle.fill", Theme.diffRemoved)
        }
    }

    private func startThread(in worktree: String) {
        store.newThread(in: project)
        let options = store.conversation.newThread
        options.existingWorktree = worktree
        options.existingBranch = pull.head
    }

    static let methods: [MergeMethod] = [.repositoryDefault, .merge, .squash, .rebase]

    static func title(_ method: MergeMethod) -> String {
        switch method {
        case .repositoryDefault: "Merge (Repository Default)"
        case .merge: "Create Merge Commit"
        case .squash: "Squash and Merge"
        case .rebase: "Rebase and Merge"
        }
    }
}
