import Foundation
import Observation

enum PalettePage: Equatable {
    case root
    case newThread
    case goToFile
    case searchProject
    case appearance
}

enum ShellConfirmation: Equatable {
    case delete([String])
    case stopAndDelete([String])
    case archive([String])
    case unpin([String])
    case restartDaemon(UInt32)
    case undoPrompt(String)

    var threads: [String] {
        switch self {
        case .delete(let ids), .stopAndDelete(let ids), .archive(let ids), .unpin(let ids): ids
        case .restartDaemon, .undoPrompt: []
        }
    }
}

enum GitSheet: Hashable, Identifiable {
    case commit(project: String)
    case pullRequest(project: String)
    case publish(project: String)

    var id: Self { self }
}

enum OnboardingPhase {
    case pending
    case shown
    case dismissed
}

enum FocusRegion: CaseIterable {
    case sidebar
    case timeline
    case composer
    case rightPanel
    case terminal
}

@MainActor
@Observable
final class ShellState {
    var route = MainRoute.thread
    var sidebarVisible = true
    var sidebarWidth: CGFloat = 272
    var chromeTrailing = Theme.Metrics.trafficLightsWidth + Theme.Metrics.chromeButton
    var palette: PalettePage?
    var commandHeld = false
    var confirmation: ShellConfirmation?
    var headerRenaming = false
    var snoozeTargets: [String] = []
    var gitSheet: GitSheet?
    var onboarding = OnboardingPhase.pending
    var cloneShown = false
    var settingsRequest: SettingsPane?
    var settingsProject: String?
    var region = FocusRegion.composer
    var sidebarCursor: String?
    var timelineCursor: UInt64?
    var searchFocusRequest = 0
    @ObservationIgnored let keys = KeyState()
    @ObservationIgnored let probe = RenderProbe()
    @ObservationIgnored private(set) var recent: [String] = []

    func dismissOnboarding() {
        if onboarding == .pending { onboarding = .dismissed }
    }

    func touchRecent(_ thread: String?) {
        guard let thread, keys.recentCycle == nil else { return }
        recent.removeAll { $0 == thread }
        recent.insert(thread, at: 0)
        if recent.count > 30 { recent.removeLast() }
    }

    private(set) var back: [String?] = []
    private(set) var forward: [String?] = []

    func record(from previous: String?, to next: String?) {
        guard previous != next else { return }
        back.append(previous)
        if back.count > 50 { back.removeFirst() }
        forward = []
    }

    func popBack(current: String?) -> String?? {
        Self.pop(&back, leaving: current, onto: &forward)
    }

    func popForward(current: String?) -> String?? {
        Self.pop(&forward, leaving: current, onto: &back)
    }

    private static func pop(_ source: inout [String?], leaving current: String?, onto other: inout [String?]) -> String?? {
        guard let target = source.popLast() else { return nil }
        other.append(current)
        return .some(target)
    }

    var canGoBack: Bool { !back.isEmpty }
    var canGoForward: Bool { !forward.isEmpty }
}
