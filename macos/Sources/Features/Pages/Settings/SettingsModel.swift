import AppKit
import LocalStudioKit
import SwiftUI

enum SettingsPane: String, CaseIterable, Identifiable, Hashable {
    case general
    case appearance
    case keybindings
    case snapshots
    case providers
    case local
    case connections
    case project
    case sourceControl
    case storage
    case archive

    static let groups: [[SettingsPane]] = [
        [.general, .appearance, .keybindings, .snapshots],
        [.providers, .local, .connections],
        [.project, .sourceControl, .storage, .archive],
    ]

    var id: String { rawValue }

    var title: String {
        switch self {
        case .project: "Project"
        case .general: "General"
        case .appearance: "Appearance"
        case .keybindings: "Keybindings"
        case .snapshots: "SnapShots"
        case .providers: "Providers"
        case .sourceControl: "Source Control"
        case .storage: "Storage"
        case .local: "Local"
        case .connections: "Connections"
        case .archive: "Archive"
        }
    }

    var symbol: String {
        switch self {
        case .project: "folder.fill"
        case .general: "gearshape.fill"
        case .appearance: "circle.lefthalf.filled"
        case .keybindings: "keyboard.fill"
        case .snapshots: "camera.fill"
        case .providers: "key.horizontal.fill"
        case .sourceControl: "arrow.triangle.branch"
        case .storage: "internaldrive.fill"
        case .local: "server.rack"
        case .connections: "network"
        case .archive: "archivebox.fill"
        }
    }

    var tile: NSColor {
        switch self {
        case .appearance: .black
        case .providers, .connections: .systemBlue
        case .local: .systemPurple
        case .sourceControl: .systemOrange
        case .general, .keybindings, .snapshots, .project, .storage, .archive: .systemGray
        }
    }

    var summary: String {
        switch self {
        case .project: "Name, icon, checkout, defaults and scripts for each project."
        case .general: "Defaults for new threads, how threads are organized, confirmations and diagnostics."
        case .appearance: "Theme, interface and typography."
        case .keybindings: "Keyboard shortcuts for every command."
        case .snapshots: "Capture the window of another app and attach it to the composer."
        case .providers: "API keys, sign-in, custom endpoints and the models you can choose."
        case .sourceControl: "Background Git sync and how commits and pull requests are written."
        case .storage: "Worktree cleanup and the data Local Studio keeps."
        case .local: "The Local controller on this Mac and the machines in your fleet."
        case .connections: "The Eukhe agent daemon that runs every thread."
        case .archive: "Archived threads, grouped by project."
        }
    }
}

enum SettingsGroup: Hashable {
    case projectDefaults
    case organization
    case behavior
    case keyboard
    case confirmations
    case textGeneration
    case about
    case diagnostics
    case legacy
    case computerUse
    case theme
    case interface
    case typography
    case shortcuts
    case snapshotCapture
    case snapshotFeedback
    case providerKeys
    case customEndpoints
    case localEngines
    case providerList
    case providerSignIn
    case hiddenModels
    case skillDistill
    case git
    case writing
    case worktrees
    case data
    case controller
    case fleet
    case daemon
    case unsupported
    case archived

    var title: String {
        switch self {
        case .projectDefaults: "Project Defaults"
        case .organization: "Organization"
        case .behavior: "Behavior"
        case .keyboard: "Keyboard"
        case .confirmations: "Confirmations"
        case .textGeneration: "Text Generation"
        case .about: "About"
        case .diagnostics: "Diagnostics"
        case .legacy: "Legacy"
        case .computerUse: "Computer Use"
        case .theme: "Theme"
        case .interface: "Interface"
        case .typography: "Typography"
        case .shortcuts: "Shortcuts"
        case .snapshotCapture: "Capture"
        case .snapshotFeedback: "Feedback"
        case .providerKeys: "API Keys"
        case .customEndpoints: "Custom Endpoints"
        case .localEngines: "Local Fleet"
        case .providerList: "Models"
        case .providerSignIn: "Signing In"
        case .hiddenModels: "Hidden Models"
        case .skillDistill: "Skill Distill"
        case .git: "Git"
        case .writing: "Commit and Pull Request Writing"
        case .worktrees: "Worktree Cleanup"
        case .data: "Data"
        case .controller: "Controller"
        case .fleet: "Fleet"
        case .daemon: "Agent Daemon"
        case .unsupported: "Remote Environments"
        case .archived: "Archived Threads"
        }
    }

    var pane: SettingsPane {
        switch self {
        case .projectDefaults, .organization, .behavior, .keyboard, .confirmations, .textGeneration, .about, .diagnostics, .legacy, .computerUse: .general
        case .theme, .interface, .typography: .appearance
        case .shortcuts: .keybindings
        case .snapshotCapture, .snapshotFeedback: .snapshots
        case .providerKeys, .customEndpoints, .localEngines, .providerList, .providerSignIn, .hiddenModels, .skillDistill: .providers
        case .git, .writing: .sourceControl
        case .worktrees, .data: .storage
        case .controller, .fleet: .local
        case .daemon, .unsupported: .connections
        case .archived: .archive
        }
    }

    var settings: [SettingKey] {
        SettingKey.allCases.filter { $0.group == self }
    }
}

enum SettingKey: CaseIterable {
    case defaultModel, thinkingLevel, newThreads, startFromOrigin, addProjectBase
    case workingSection, autoSettleMerged, autoSettleInactive, inactiveDays
    case notifications, inAppNotifications, timeFormat, responseStreaming, hideWhitespace, diffFileState, diffLayout
    case proactivePanels, skillsInSlash, richText, autocomplete, collapseComposer, sendShortcut, followUp, continueThreads
    case vimKeys
    case confirmUnpin, confirmArchive, confirmDelete, quitShortcut
    case textGenerationModel
    case version
    case dataFolder, pythonKernel
    case contextMeter
    case computerUse
    case colorScheme, themes
    case contrast, glassOpacity, diffColors, chatWidth, openLinks
    case interfaceFont, promptFont, codeFont, terminalFont, terminalScrollback, terminalCursorBlink, fontSmoothing, wordWrap
    case apiKeys, customEndpoints, localEngines, providers, favorites, signIn, hiddenModels, distills
    case autoPull, fetchInterval, mergeMethod
    case writingStyle, customInstructions, followTemplates, writerModel
    case cleanupAfter, cleanupOnMerge, cleanupOnDelete, cleanupUnchanged
    case dataLocation
    case controllerURL, fleetKey, startController
    case machines, registry, localUsage
    case daemonStatus, remoteEnvironments
    case archivedThreads
    case snapshotEnabled, snapshotShortcut, snapshotIncludeText, snapshotPermission
    case snapshotSound, snapshotFlash, snapshotAnimations

    private struct Entry {
        let group: SettingsGroup
        let title: String
        let keywords: String

        init(_ group: SettingsGroup, _ title: String, _ keywords: String) {
            self.group = group
            self.title = title
            self.keywords = keywords
        }
    }

    private var entry: Entry {
        switch self {
        case .defaultModel: Entry(.projectDefaults, "Default model", "provider llm")
        case .thinkingLevel: Entry(.projectDefaults, "Thinking level", "effort reasoning")
        case .newThreads: Entry(.projectDefaults, "New threads", "worktree local checkout")
        case .startFromOrigin: Entry(.projectDefaults, "Start new worktrees from origin", "branch remote")
        case .addProjectBase: Entry(.projectDefaults, "Add project starts in", "folder directory")
        case .workingSection: Entry(.organization, "Working section", "shelf running sidebar")
        case .autoSettleMerged: Entry(.organization, "Auto-settle merged threads", "settle shelf")
        case .autoSettleInactive: Entry(.organization, "Auto-settle inactive threads", "settle shelf")
        case .inactiveDays: Entry(.organization, "Days of inactivity", "settle shelf")
        case .notifications: Entry(.behavior, "Thread notifications", "sound alert desktop")
        case .inAppNotifications: Entry(.behavior, "In-app notifications", "toast banner")
        case .timeFormat: Entry(.behavior, "Time format", "clock 12 24 hour")
        case .responseStreaming: Entry(.behavior, "Response streaming", "token paragraph turn")
        case .hideWhitespace: Entry(.behavior, "Hide whitespace changes", "diff split stacked collapsed expanded")
        case .diffFileState: Entry(.behavior, "Default diff file state", "diff split stacked collapsed expanded")
        case .diffLayout: Entry(.behavior, "Diff layout", "diff split stacked collapsed expanded")
        case .proactivePanels: Entry(.behavior, "Proactive panels", "right panel")
        case .skillsInSlash: Entry(.behavior, "Show skills in slash menu", "commands")
        case .richText: Entry(.behavior, "Rich text composer", "markdown editor")
        case .autocomplete: Entry(.behavior, "Autocomplete", "ghost text suggestion complete word tab")
        case .collapseComposer: Entry(.behavior, "Collapse composer on scroll", "scroll")
        case .sendShortcut: Entry(.behavior, "Send shortcut", "enter return keyboard")
        case .followUp: Entry(.behavior, "Follow-up behavior", "queue steer")
        case .continueThreads: Entry(.behavior, "Continue threads after restarts", "resume restart")
        case .vimKeys: Entry(.keyboard, "Vim keys", "vim modal normal insert hjkl keyboard navigation composer lists")
        case .confirmUnpin: Entry(.confirmations, "Confirm before unpinning", "dialog prompt")
        case .confirmArchive: Entry(.confirmations, "Confirm before archiving", "dialog prompt")
        case .confirmDelete: Entry(.confirmations, "Confirm before deleting", "dialog prompt")
        case .quitShortcut: Entry(.confirmations, "Quit shortcut", "cmd q hold")
        case .textGenerationModel: Entry(.textGeneration, "Text generation model", "titles commit messages")
        case .version: Entry(.about, "Version", "about update")
        case .dataFolder: Entry(.diagnostics, "Data folder", "logs finder reveal storage")
        case .pythonKernel: Entry(.diagnostics, "Python kernel", "python ipython runtime install fetch eukhe")
        case .contextMeter: Entry(.legacy, "Context window indicator", "legacy tokens")
        case .computerUse: Entry(.computerUse, "Computer use for new threads", "screen desktop apps control observe act")
        case .colorScheme: Entry(.theme, "Appearance", "dark light system mode")
        case .themes: Entry(.theme, "Themes", "theme palette colors import vs code editor")
        case .contrast: Entry(.interface, "Contrast", "accessibility")
        case .glassOpacity: Entry(.interface, "Glass opacity", "translucent transparency floating")
        case .diffColors: Entry(.interface, "Diff colors", "colorblind red green blue orange")
        case .chatWidth: Entry(.interface, "Chat width", "wide full column")
        case .openLinks: Entry(.interface, "Open links in", "browser")
        case .interfaceFont: Entry(.typography, "Interface font", "typeface size monospace")
        case .promptFont: Entry(.typography, "Prompt font", "typeface size monospace")
        case .codeFont: Entry(.typography, "Code font", "typeface size monospace")
        case .terminalFont: Entry(.typography, "Terminal font", "typeface size monospace")
        case .terminalScrollback: Entry(.typography, "Terminal scrollback", "history lines buffer")
        case .terminalCursorBlink: Entry(.typography, "Blink the terminal cursor", "caret animation")
        case .fontSmoothing: Entry(.typography, "Font smoothing", "antialias")
        case .wordWrap: Entry(.typography, "Word wrap", "wrap lines")
        case .apiKeys: Entry(.providerKeys, "Provider API keys", "auth api key secret token openai anthropic google gemini openrouter groq mistral xai deepseek together fireworks")
        case .customEndpoints: Entry(.customEndpoints, "Custom endpoints", "openai compatible responses anthropic base url endpoint server ollama lm studio llama.cpp vllm add provider")
        case .localEngines: Entry(.localEngines, "Local fleet engines", "engine controller fleet gpu use")
        case .providers: Entry(.providerList, "Provider models", "auth configured catalog")
        case .favorites: Entry(.providerList, "Favorite models", "models star")
        case .signIn: Entry(.providerSignIn, "Sign in to a provider", "login auth eukhe")
        case .hiddenModels: Entry(.hiddenModels, "Hidden models", "hide unhide picker models")
        case .distills: Entry(.skillDistill, "Distilled skills", "distill skill teacher student capable judge evidence")
        case .autoPull: Entry(.git, "Automatically pull", "fast-forward")
        case .fetchInterval: Entry(.git, "Git fetch interval", "background refresh")
        case .mergeMethod: Entry(.git, "Default merge method", "squash rebase")
        case .writingStyle: Entry(.writing, "Writing style", "conventional commits")
        case .customInstructions: Entry(.writing, "Custom instructions", "commit message")
        case .followTemplates: Entry(.writing, "Follow pull request templates", "pr template")
        case .writerModel: Entry(.writing, "Source control writer model", "commit model")
        case .cleanupAfter: Entry(.worktrees, "Remove worktrees after", "worktree retention delete")
        case .cleanupOnMerge: Entry(.worktrees, "Remove when the pull request merges", "worktree retention delete")
        case .cleanupOnDelete: Entry(.worktrees, "Remove when the thread is deleted", "worktree retention delete")
        case .cleanupUnchanged: Entry(.worktrees, "Remove worktrees without changes", "worktree retention delete")
        case .dataLocation: Entry(.data, "Data folder", "logs finder reveal storage")
        case .controllerURL: Entry(.controller, "Controller URL", "fleet server")
        case .fleetKey: Entry(.controller, "Fleet key", "token bearer secret")
        case .startController: Entry(.controller, "Start controller automatically", "bun launch")
        case .machines: Entry(.fleet, "Machines", "gpu fleet tailnet endpoints")
        case .registry: Entry(.fleet, "Registry", "models recipes download")
        case .localUsage: Entry(.fleet, "Local usage", "tokens requests")
        case .daemonStatus: Entry(.daemon, "Eukhe daemon", "socket connection")
        case .remoteEnvironments: Entry(.unsupported, "Remote environments", "ssh pairing connections")
        case .archivedThreads: Entry(.archived, "Archived threads", "unarchive restore")
        case .snapshotEnabled: Entry(.snapshotCapture, "Enable SnapShots", "screenshot capture window screen recording")
        case .snapshotShortcut: Entry(.snapshotCapture, "Capture shortcut", "screenshot capture window screen recording")
        case .snapshotIncludeText: Entry(.snapshotCapture, "Include app text", "accessibility text context")
        case .snapshotPermission: Entry(.snapshotCapture, "Screen Recording access", "screenshot capture window screen recording")
        case .snapshotSound: Entry(.snapshotFeedback, "Play a sound", "screenshot feedback")
        case .snapshotFlash: Entry(.snapshotFeedback, "Flash the captured window", "screenshot feedback")
        case .snapshotAnimations: Entry(.snapshotFeedback, "Animations", "screenshot feedback")
        }
    }

    var group: SettingsGroup { entry.group }

    var title: String { entry.title }

    func matches(_ query: String) -> Bool {
        query.isEmpty || title.localizedCaseInsensitiveContains(query) || entry.keywords.localizedCaseInsensitiveContains(query)
            || group.title.localizedCaseInsensitiveContains(query)
    }
}

struct SettingsQueryKey: EnvironmentKey {
    static let defaultValue = ""
}

struct SettingsPaneKey: EnvironmentKey {
    static let defaultValue: SettingsPane? = nil
}

extension EnvironmentValues {
    var settingsQuery: String {
        get { self[SettingsQueryKey.self] }
        set { self[SettingsQueryKey.self] = newValue }
    }

    var settingsPane: SettingsPane? {
        get { self[SettingsPaneKey.self] }
        set { self[SettingsPaneKey.self] = newValue }
    }
}

struct SettingsSection<Content: View>: View {
    let group: SettingsGroup
    var footer: String?
    @ViewBuilder let content: Content
    @Environment(\.settingsQuery) private var query

    init(_ group: SettingsGroup, footer: String? = nil, @ViewBuilder content: () -> Content) {
        self.group = group
        self.footer = footer
        self.content = content()
    }

    var body: some View {
        if query.isEmpty || group.settings.contains(where: { $0.matches(query) }) {
            Section {
                content
            } header: {
                Text(group.title)
            } footer: {
                if let footer {
                    Text(footer)
                        .font(.callout)
                        .foregroundStyle(Theme.secondaryText)
                }
            }
        }
    }
}

struct SettingRow<Content: View>: View {
    let key: SettingKey
    @ViewBuilder let content: Content
    @Environment(\.settingsQuery) private var query

    init(_ key: SettingKey, @ViewBuilder content: () -> Content) {
        self.key = key
        self.content = content()
    }

    var body: some View {
        if key.matches(query) {
            content
        }
    }
}

@MainActor
struct SettingsBinder {
    let settings: LocalStudioKit.Settings
    let pages: PagesStore

    func callAsFunction<Value>(_ keyPath: WritableKeyPath<LocalStudioKit.Settings, Value>) -> Binding<Value> {
        let current = settings[keyPath: keyPath]
        let pages = pages
        return Binding(
            get: { current },
            set: { value in pages.update { $0[keyPath: keyPath] = value } }
        )
    }
}

struct CommitTextField: View {
    let title: String
    let value: String
    var prompt: String = ""
    var secure = false
    var axis: Axis = .horizontal
    let commit: (String) -> Void
    @State private var draft = ""
    @FocusState private var focused: Bool

    var body: some View {
        Group {
            if secure {
                SecureField(title, text: $draft, prompt: Text(prompt))
            } else {
                TextField(title, text: $draft, prompt: Text(prompt), axis: axis)
                    .lineLimit(axis == .vertical ? 3...8 : 1...1)
            }
        }
        .focused($focused)
        .onSubmit { save() }
        .onAppear { draft = value }
        .onChange(of: value) { _, next in
            if !focused { draft = next }
        }
        .onChange(of: focused) { _, isFocused in
            if !isFocused { save() }
        }
    }

    private func save() {
        guard draft != value else { return }
        commit(draft)
    }
}

struct SettingsNote: View {
    let symbol: String
    let text: String

    var body: some View {
        Label {
            Text(LocalizedStringKey(text))
                .font(.callout)
                .foregroundStyle(Theme.secondaryText)
                .fixedSize(horizontal: false, vertical: true)
        } icon: {
            Image(systemName: symbol)
                .icon(.inline, .secondary)
                .accessibilityHidden(true)
        }
    }
}
