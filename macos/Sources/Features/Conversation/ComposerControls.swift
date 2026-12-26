import AppKit
import LocalStudioKit
import SwiftUI

extension EnvironmentValues {
    @Entry var narrowComposer = false
}

struct ComposerControls: View {
    private static let labelsWidth: CGFloat = 460

    let store: StudioStore
    let draft: ComposerDraft
    let project: String?
    let canSend: Bool
    var compact = false
    let send: () -> Void
    @State private var roomForLabels = true

    var body: some View {
        let conversation = store.conversation
        let settings = store.composerSettings
        let title = modelTitle
        let levels = conversation.thinkingLevels(settings: settings)
        let level = levels.isEmpty ? nil : conversation.thinkingLevel(settings: settings)
        HStack(spacing: 2) {
            HStack(spacing: 2) {
                AttachButton(store: store)
                    .equatable()
                ModelPickerButton(store: store, title: title, presented: conversation.modelPickerPresented)
                    .equatable()
                ThinkingMenu(store: store, levels: levels, current: level)
                    .equatable()
                ServiceTierMenu(store: store, tiers: conversation.serviceTiers(settings: settings), current: conversation.serviceTier(settings: settings))
                    .equatable()
                StashMenu(store: store, project: project, prompts: conversation.stash.list(conversation.stashKey(project: project)), canStash: !draft.isEmpty)
                    .equatable()
            }
            .concealed(compact)
            .layoutPriority(1)
            Spacer(minLength: 8)
            if settings?.contextWindowMeter ?? true {
                ContextMeter(store: store)
                    .concealed(compact)
            }
            actions(labels: roomForLabels && !compact)
        }
        .environment(\.narrowComposer, !roomForLabels)
        .frame(height: 30)
        .onGeometryChange(for: Bool.self) { [width = Self.labelsWidth] in $0.size.width >= width } action: { roomForLabels = $0 }
        .onChange(of: ComposerProbe(model: title, thinking: level.map(ThinkingMenu.title)), initial: true) { _, probe in
            store.shell.probe.composer = probe
        }
    }

    @ViewBuilder private func actions(labels: Bool) -> some View {
        let conversation = store.conversation
        let text = sendText(busy: conversation.busy, steers: store.pages.settings?.followUpBehavior == .steer)
        HStack(spacing: 0) {
            if conversation.busy {
                RoundActionButton(title: "Stop generation", label: labels ? "Stop" : nil, symbol: "stop.fill", fill: .red, enabled: true) {
                    conversation.abort()
                }
                .equatable()
                .keyboardShortcut(".", modifiers: .command)
            }
            RoundActionButton(
                title: text.title,
                label: labels ? text.label : nil,
                symbol: "arrow.up",
                fill: Theme.primary,
                enabled: canSend,
                action: send
            )
            .equatable()
        }
        .fixedSize()
    }

    private var modelTitle: String {
        let conversation = store.conversation
        let fanOut = conversation.newThread.fanOutModels(available: conversation.models)
        if conversation.thread == nil, fanOut.count >= 2 {
            return "\(fanOut.count) models"
        }
        return conversation.currentModel(settings: store.composerSettings)?.name ?? "Model"
    }

    private func sendText(busy: Bool, steers: Bool) -> (title: String, label: String) {
        guard busy else { return ("Send message", "Send") }
        return steers ? ("Steer the running turn (⌥↩ queues)", "Steer") : ("Queue message (⌥↩ steers)", "Queue")
    }

}

private struct AttachButton: View, Equatable {
    let store: StudioStore

    nonisolated static func == (lhs: Self, rhs: Self) -> Bool {
        lhs.store === rhs.store
    }

    var body: some View {
        ComposerIconButton(title: "Attach files", symbol: "paperclip", action: attach)
    }

    private func attach() {
        let project = store.composerProject
        let panel = NSOpenPanel()
        panel.canChooseFiles = true
        panel.canChooseDirectories = true
        panel.allowsMultipleSelection = true
        panel.prompt = "Attach"
        if let project {
            panel.directoryURL = URL(fileURLWithPath: project, isDirectory: true)
        }
        guard panel.runModal() == .OK else { return }
        store.conversation.composer(project: project).attach(urls: panel.urls, project: project)
    }
}

private extension View {
    func concealed(_ hidden: Bool) -> some View {
        opacity(hidden ? 0 : 1)
            .allowsHitTesting(!hidden)
            .accessibilityHidden(hidden)
    }
}

struct ComposerIconButton: View {
    let title: String
    let symbol: String
    let action: () -> Void
    @State private var hovering = false

    var body: some View {
        Button(action: action) {
            Image(systemName: symbol)
                .icon(.control, .primary)
                .frame(width: 28, height: 28)
                .hoverSurface(hovering, radius: 8)
                .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .help(title)
        .accessibilityLabel(title)
        .onHover { hovering = $0 }
    }
}

struct ComposerChip: View {
    let title: String
    var symbol: String?
    var hovering = false
    @Environment(\.narrowComposer) private var narrow

    var body: some View {
        HStack(spacing: 5) {
            if let symbol {
                Image(systemName: symbol)
                    .icon(.inline)
                    .accessibilityHidden(true)
            }
            if !narrow || symbol == nil {
                Text(title)
                    .lineLimit(1)
            }
            if !narrow {
                Image(systemName: "chevron.down")
                    .icon(.inline)
                    .accessibilityHidden(true)
            }
        }
        .font(.system(size: 12.5))
        .foregroundStyle(hovering ? Color.primary : Theme.text)
        .padding(.horizontal, 8)
        .frame(height: 28)
        .hoverSurface(hovering, radius: 8)
        .contentShape(Rectangle())
    }
}

private struct RoundActionButton: View, Equatable {
    let title: String
    let label: String?
    let symbol: String
    let fill: Color
    let enabled: Bool
    let action: () -> Void

    nonisolated static func == (lhs: Self, rhs: Self) -> Bool {
        lhs.title == rhs.title && lhs.label == rhs.label && lhs.symbol == rhs.symbol && lhs.fill == rhs.fill && lhs.enabled == rhs.enabled
    }

    var body: some View {
        Button(action: action) {
            HStack(spacing: 5) {
                Image(systemName: symbol)
                    .icon(.inline)
                if let label {
                    Text(label)
                        .font(.system(size: 12.5, weight: .semibold))
                        .lineLimit(1)
                }
            }
            .foregroundStyle(enabled ? Color.white : Theme.secondaryText)
            .padding(.horizontal, label == nil ? 0 : 11)
            .frame(minWidth: 28, minHeight: 28)
            .background(enabled ? fill : Theme.input, in: Capsule())
            .contentShape(Capsule())
        }
        .buttonStyle(.plain)
        .disabled(!enabled)
        .help(title)
        .accessibilityLabel(title)
        .padding(.leading, 4)
    }
}

private struct ModelPickerButton: View, Equatable {
    let store: StudioStore
    let title: String
    let presented: Bool
    @State private var hovering = false

    nonisolated static func == (lhs: Self, rhs: Self) -> Bool {
        lhs.store === rhs.store && lhs.title == rhs.title && lhs.presented == rhs.presented
    }

    var body: some View {
        let conversation = store.conversation
        Button {
            conversation.modelPickerPresented.toggle()
        } label: {
            ComposerChip(title: title, hovering: hovering || presented)
        }
        .buttonStyle(.plain)
        .onHover { hovering = $0 }
        .help("Model")
        .accessibilityLabel("Model: \(title)")
        .popover(isPresented: Binding { presented } set: { conversation.modelPickerPresented = $0 }, arrowEdge: .bottom) {
            ModelPickerPanel(store: store) { conversation.modelPickerPresented = false }
        }
    }
}

private struct ModelSection: Identifiable {
    let id: String
    let title: String
    let models: [ModelOption]

    var rows: [(id: String, model: ModelOption)] {
        models.map { (id: "\(id)/\($0.key)", model: $0) }
    }
}

struct ModelPickerPanel: View {
    let store: StudioStore
    let dismiss: () -> Void
    @State private var query = ""
    @State private var showsHidden: Bool
    @State private var focusedProvider: String?
    @State private var complete = false

    private static let visibleRows = 11
    private static let firstRows = 5

    init(store: StudioStore, revealHidden: Bool = false, dismiss: @escaping () -> Void) {
        self.store = store
        self.dismiss = dismiss
        _showsHidden = State(initialValue: revealHidden)
    }

    var body: some View {
        let conversation = store.conversation
        let configured = conversation.models.filter(\.configured)
        let hiddenCount = configured.filter(conversation.isHidden).count
        let sections = sections(configured)
        let current = conversation.currentModel(settings: store.composerSettings)
        let jumps = jumpOrder(sections)
        let providers = sections.map(\.id).filter { $0 != "favorites" && $0 != "hidden" }
        let full = sections.reduce(0) { $0 + $1.models.count } > Self.visibleRows
        let shown = complete || !full ? sections : sections.prefix(1).map { ModelSection(id: $0.id, title: $0.title, models: Array($0.models.prefix(Self.firstRows))) }
        VStack(spacing: 0) {
            if configured.count > 8 {
                HStack(spacing: 6) {
                    Image(systemName: "magnifyingglass")
                        .icon(.inline, .secondary)
                        .accessibilityHidden(true)
                    TextField("Search models", text: $query)
                        .textFieldStyle(.plain)
                        .font(.system(size: 13))
                }
                .padding(.horizontal, 12)
                .frame(height: 36)
                Hairline()
            }
            if sections.isEmpty {
                Text(emptyText(configured: configured, hiddenCount: hiddenCount))
                    .font(.system(size: 12.5))
                    .foregroundStyle(Theme.secondaryText)
                    .multilineTextAlignment(.center)
                    .padding(20)
                    .frame(maxWidth: .infinity)
            } else {
                ScrollViewReader { proxy in
                    ScrollView {
                        LazyVStack(alignment: .leading, spacing: 0) {
                            ForEach(shown) { section in
                                Text(section.title)
                                    .font(.system(size: 11.5, weight: .medium))
                                    .foregroundStyle(section.id == focusedProvider ? Color.primary : Theme.secondaryText)
                                    .padding(.horizontal, 10)
                                    .padding(.top, section.id == sections.first?.id ? 4 : 10)
                                    .padding(.bottom, 3)
                                    .accessibilityAddTraits(.isHeader)
                                    .id(section.id)
                                ForEach(section.rows, id: \.id) { row in
                                    let model = row.model
                                    let favorite = conversation.isFavorite(model)
                                    let firstAppearance = section.id == "favorites" || !favorite
                                    ModelRow(
                                        model: model,
                                        selected: multi ? options.isFanOut(model) : current?.modelKey == model.modelKey,
                                        favorite: favorite,
                                        hidden: conversation.isHidden(model),
                                        jump: firstAppearance ? jumps.prefix(9).firstIndex { $0.key == model.key }.map { $0 + 1 } : nil
                                    ) {
                                        choose(model, current: current)
                                    } toggleFavorite: {
                                        conversation.setFavorite(model, !conversation.isFavorite(model))
                                    } toggleHidden: {
                                        conversation.setHidden(model, !conversation.isHidden(model))
                                    }
                                }
                            }
                        }
                        .padding(6)
                    }
                    .frame(minHeight: full ? 380 : 0, maxHeight: 380)
                    .fixedSize(horizontal: false, vertical: !full)
                    .onChange(of: focusedProvider) { _, provider in
                        guard let provider else { return }
                        proxy.scrollTo(provider, anchor: .top)
                    }
                }
            }
            if hiddenCount > 0 || showsHidden {
                Hairline()
                Toggle(isOn: $showsHidden) {
                    Text("Show \(hiddenCount.counted("hidden model"))")
                        .font(.system(size: 12))
                        .foregroundStyle(Theme.secondaryText)
                }
                .toggleStyle(.switch)
                .controlSize(.mini)
                .padding(.horizontal, 12)
                .frame(height: 34)
            }
            if conversation.thread == nil, configured.count > 1 {
                Hairline()
                Toggle(isOn: Binding(get: { options.multiModel }, set: { setMulti($0, current: current) })) {
                    Text(multi ? "Run on \(options.fanOut.count) models (⌘-click to add)" : "Run on several models")
                        .font(.system(size: 12))
                        .foregroundStyle(Theme.secondaryText)
                }
                .toggleStyle(.switch)
                .controlSize(.mini)
                .padding(.horizontal, 12)
                .frame(height: 34)
                .help("Start one thread per selected model, each in its own worktree")
            }
            Hairline()
            AddProviderRow {
                dismiss()
                store.openSettings(.providers)
            }
        }
        .frame(width: 320)
        .modifier(ModelPickerJumpCommands(store: store, models: jumps) { model in
            choose(model, current: current)
        })
        .studioCommand("modelPicker.previousProvider", in: store, enabled: providers.count > 1) {
            step(-1, providers: providers, current: current)
        }
        .studioCommand("modelPicker.nextProvider", in: store, enabled: providers.count > 1) {
            step(1, providers: providers, current: current)
        }
        .task {
            conversation.loadMissingModels()
            await Idle.nextRefresh()
            complete = true
        }
    }

    private var options: NewThreadOptions {
        store.conversation.newThread
    }

    private var multi: Bool {
        store.conversation.thread == nil && options.multiModel
    }

    private func setMulti(_ on: Bool, current: ModelOption?) {
        options.multiModel = on
        if on, options.fanOut.isEmpty, let current {
            options.toggleFanOut(current)
        }
    }

    private func step(_ delta: Int, providers: [String], current: ModelOption?) {
        let index = (focusedProvider ?? current?.provider).flatMap(providers.firstIndex(of:)) ?? (delta > 0 ? -1 : providers.count)
        focusedProvider = providers[(index + delta + providers.count) % providers.count]
    }

    private func choose(_ model: ModelOption, current: ModelOption?) {
        let commandClick = NSApp.currentEvent?.modifierFlags.contains(.command) == true
        if store.conversation.thread == nil, commandClick || options.multiModel {
            if !options.multiModel {
                setMulti(true, current: current)
            }
            if !(commandClick && options.fanOut.count == 1 && options.isFanOut(model)) {
                options.toggleFanOut(model)
            }
            return
        }
        store.conversation.selectModel(model)
        dismiss()
    }

    private func jumpOrder(_ sections: [ModelSection]) -> [ModelOption] {
        var seen = Set<String>()
        return sections.filter { $0.id != "hidden" }.flatMap(\.models).filter { seen.insert($0.key).inserted }
    }

    private func emptyText(configured: [ModelOption], hiddenCount: Int) -> String {
        if !store.conversation.modelsLoaded {
            return "Loading models…"
        }
        if configured.isEmpty {
            return "No configured providers. Add a key or an endpoint to choose a model."
        }
        if hiddenCount == configured.count, !showsHidden {
            return "Every model is hidden."
        }
        return "No models match “\(query)”."
    }

    private func sections(_ configured: [ModelOption]) -> [ModelSection] {
        let conversation = store.conversation
        let needle = query.trimmingCharacters(in: .whitespaces).lowercased()
        let matching = needle.isEmpty ? configured : configured.filter {
            $0.name.lowercased().contains(needle) || $0.id.lowercased().contains(needle) || $0.provider.lowercased().contains(needle)
        }
        let visible = matching.filter { !conversation.isHidden($0) }
        var sections: [ModelSection] = []
        let favorites = visible.filter(conversation.isFavorite)
        if !favorites.isEmpty {
            sections.append(ModelSection(id: "favorites", title: "Favorites", models: favorites))
        }
        let groups = visible.groupedInOrder(by: \.provider).sorted { providerName($0.key) < providerName($1.key) }
        sections += groups.map { ModelSection(id: $0.key, title: providerName($0.key), models: $0.items) }
        let hidden = matching.filter(conversation.isHidden)
        if showsHidden, !hidden.isEmpty {
            sections.append(ModelSection(id: "hidden", title: "Hidden", models: hidden))
        }
        return sections
    }

    private func providerName(_ provider: String) -> String {
        store.pages.providers.first { $0.id == provider }?.name ?? provider.capitalized
    }
}

private struct AddProviderRow: View {
    let action: () -> Void
    @State private var hovering = false

    var body: some View {
        Button(action: action) {
            HStack(spacing: 8) {
                Image(systemName: "plus")
                    .icon(.inline, .primary)
                    .frame(width: 18)
                    .accessibilityHidden(true)
                Text("Add Provider…")
                    .font(.system(size: 13))
                Spacer()
            }
            .padding(.horizontal, 10)
            .frame(height: 30)
            .hoverSurface(hovering, radius: 6)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .onHover { hovering = $0 }
        .padding(4)
        .help("Add an API key or a custom endpoint in Settings → Providers")
        .accessibilityLabel("Add Provider")
    }
}

extension ModelOption {
    var key: String {
        provider + "/" + id
    }
}

private struct ModelRow: View {
    let model: ModelOption
    let selected: Bool
    let favorite: Bool
    let hidden: Bool
    let jump: Int?
    let select: () -> Void
    let toggleFavorite: () -> Void
    let toggleHidden: () -> Void
    @State private var hovering = false

    var body: some View {
        HStack(spacing: 8) {
            HStack(spacing: 8) {
                Text(model.name)
                    .font(.system(size: 13))
                    .lineLimit(1)
                if model.contextWindow > 0 {
                    Text(TokenCount(model.contextWindow).text)
                        .font(.system(size: 11.5))
                        .monospacedDigit()
                        .foregroundStyle(Theme.secondaryText)
                }
                Spacer(minLength: 0)
                if let jump {
                    Text("⌘\(jump)")
                        .font(.system(size: 11))
                        .monospacedDigit()
                        .foregroundStyle(Theme.secondaryText.opacity(0.8))
                }
                if selected {
                    Image(systemName: "checkmark")
                        .icon(.inline)
                        .foregroundStyle(Theme.primary)
                        .frame(width: 16)
                }
            }
            .padding(.trailing, selected ? 0 : 24)
            .frame(maxHeight: .infinity)
            .opacity(hidden ? 0.55 : 1)
            .rowButton(model.name, selected: selected, action: select)
            if hidden {
                Button(action: toggleHidden) {
                    Image(systemName: "eye")
                        .icon(.inline, .primary)
                        .frame(width: 24, height: 24)
                        .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .help("Unhide model")
                .accessibilityLabel("Unhide \(model.name)")
            } else if favorite || hovering {
                Button(action: toggleFavorite) {
                    Image(systemName: favorite ? "star.fill" : "star")
                        .icon(.inline, .primary)
                        .frame(width: 24, height: 24)
                        .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .help(favorite ? "Remove from favorites" : "Add to favorites")
                .accessibilityLabel(favorite ? "Remove \(model.name) from favorites" : "Add \(model.name) to favorites")
            } else {
                Color.clear
                    .frame(width: 24, height: 24)
            }
        }
        .padding(.horizontal, 8)
        .frame(height: 30)
        .rowSurface(selected: selected, hovering: hovering)
        .onHover { hovering = $0 }
        .contextMenu {
            Button(hidden ? "Unhide Model" : "Hide Model", action: toggleHidden)
            if !hidden {
                Button(favorite ? "Remove from Favorites" : "Add to Favorites", action: toggleFavorite)
            }
        }
    }
}

struct ThinkingMenu: View, Equatable {
    let store: StudioStore
    let levels: [String]
    let current: String?

    nonisolated static func == (lhs: Self, rhs: Self) -> Bool {
        lhs.store === rhs.store && lhs.levels == rhs.levels && lhs.current == rhs.current
    }

    var body: some View {
        if let current {
            let title = Self.title(current)
            let conversation = store.conversation
            PickerChipButton(
                title: title,
                help: "Thinking level",
                label: "Thinking level: \(title)",
                width: 220,
                rows: Self.rows(levels: levels, current: current) { conversation.setThinkingLevel($0) }
            )
        }
    }

    static func rows(levels: [String], current: String, select: @escaping @MainActor (String) -> Void) -> [PickerRow] {
        levels.map { level in
            PickerRow(id: level, title: title(level), checked: level == current, section: "Thinking") { select(level) }
        }
    }

    static func title(_ level: String) -> String {
        switch level {
        case "off": "Thinking off"
        case "xhigh": "Extra high"
        default: level.capitalized
        }
    }
}

struct ServiceTierMenu: View, Equatable {
    let store: StudioStore
    let tiers: [String]
    let current: String?
    @Environment(\.narrowComposer) private var narrow

    nonisolated static func == (lhs: Self, rhs: Self) -> Bool {
        lhs.store === rhs.store && lhs.tiers == rhs.tiers && lhs.current == rhs.current
    }

    var body: some View {
        if !tiers.isEmpty {
            let conversation = store.conversation
            let title = current.map(Self.title) ?? "Standard"
            PickerChipButton(
                title: title,
                symbol: current == nil ? (narrow ? "bolt.slash" : nil) : "bolt",
                help: "Speed (service tier)",
                label: "Speed: \(title)",
                width: 220,
                rows: Self.rows(tiers: tiers, current: current) { conversation.setServiceTier($0) }
            )
        }
    }

    static func rows(tiers: [String], current: String?, select: @escaping @MainActor (String?) -> Void) -> [PickerRow] {
        [PickerRow(id: "standard", title: "Standard", checked: current == nil, section: "Speed") { select(nil) }]
            + tiers.map { tier in
                PickerRow(id: "tier-" + tier, title: title(tier), symbol: "bolt", checked: tier == current, section: "Speed") { select(tier) }
            }
    }

    static func title(_ tier: String) -> String {
        switch tier {
        case "priority", "fast": "Fast"
        default: tier.capitalized
        }
    }
}

private struct ContextMeter: View {
    let store: StudioStore
    @State private var presented = false
    @State private var hovering = false
    @Environment(\.narrowComposer) private var narrow

    var body: some View {
        if let info = store.conversation.info, let context = info.context, context.window > 0 {
            let fraction = min(Double(context.tokens) / Double(context.window), 1)
            let percent = Int((fraction * 100).rounded())
            let full = fraction > 0.9
            Button {
                presented.toggle()
            } label: {
                HStack(spacing: 5) {
                    ZStack {
                        Circle().stroke(Theme.text.opacity(0.25), lineWidth: 2.5)
                        Circle()
                            .trim(from: 0, to: fraction)
                            .stroke(full ? Color.red : Theme.text, style: StrokeStyle(lineWidth: 2.5))
                            .rotationEffect(.degrees(-90))
                    }
                    .frame(width: 14, height: 14)
                    if !narrow {
                        Text("\(percent)%")
                            .font(.system(size: 11.5))
                            .monospacedDigit()
                            .foregroundStyle(hovering || presented ? Color.primary : Theme.secondaryText)
                    }
                }
                .padding(.horizontal, 7)
                .frame(height: 28)
                .hoverSurface(hovering, radius: 8)
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .onHover { hovering = $0 }
            .help("Context window: \(percent)% used")
            .accessibilityLabel("Context window: \(percent)% used")
            .popover(isPresented: $presented, arrowEdge: .bottom) {
                VStack(alignment: .leading, spacing: 10) {
                    Text("Context window")
                        .font(.system(size: 13, weight: .semibold))
                    Text("\(percent)% · \(TokenCount(context.tokens).text) / \(TokenCount(context.window).text) tokens")
                        .font(.system(size: 12.5))
                        .monospacedDigit()
                        .foregroundStyle(Theme.secondaryText)
                    ProgressView(value: fraction)
                        .tint(full ? .red : Theme.primary)
                    Button("Compact Context") {
                        store.conversation.compact()
                        presented = false
                    }
                    .disabled(info.busy || info.compacting)
                }
                .padding(16)
                .frame(width: 260)
            }
        }
    }
}

struct ThreadContextStrip: View {
    let store: StudioStore

    var body: some View {
        let conversation = store.conversation
        if let thread = conversation.thread {
            let row = store.inbox.thread(thread)
            strip {
                if let branch = conversation.info?.branch ?? row?.branch {
                    IconLabel(branch, symbol: "arrow.triangle.branch")
                        .padding(.horizontal, 8)
                        .accessibilityElement(children: .ignore)
                        .accessibilityLabel("Branch: \(branch)")
                    if (conversation.info?.worktree ?? row?.worktree) != nil {
                        Text("Worktree")
                            .padding(.horizontal, 4)
                    }
                }
            }
        } else if let project = store.inbox.project(store.inbox.currentProject), project.isGit {
            let options = conversation.newThread
            strip {
                if options.fanOutModels(available: conversation.models).count >= 2 {
                    IconLabel("One new worktree per model", symbol: "arrow.triangle.branch")
                        .padding(.horizontal, 8)
                        .accessibilityElement(children: .ignore)
                        .accessibilityLabel("Workspace: one new worktree per model")
                } else if let branch = options.existingBranch, let existing = options.existingWorktree {
                    IconLabel("Worktree · \(branch)", symbol: "lock")
                        .padding(.horizontal, 8)
                        .help(existing)
                        .accessibilityElement(children: .ignore)
                        .accessibilityLabel("Existing worktree: \(branch)")
                    Button("Change") { options.chooseWorkspace(worktree: false) }
                        .buttonStyle(.link)
                        .font(.system(size: 12))
                } else {
                    let worktree = options.usesWorktree(store.composerSettings)
                    WorkspaceMenu(options: options, worktree: worktree)
                    if worktree {
                        BaseBranchButton(store: store, project: project.id)
                        BranchNameField(options: options)
                    }
                }
            }
        }
    }

    private func strip<Content: View>(@ViewBuilder _ content: () -> Content) -> some View {
        HStack(spacing: 2) {
            content()
            Spacer(minLength: 0)
        }
        .font(.system(size: 12))
        .foregroundStyle(Theme.secondaryText)
        .frame(height: 28)
        .padding(.horizontal, 6)
    }
}

struct WorkspaceMenu: View {
    let options: NewThreadOptions
    let worktree: Bool

    var body: some View {
        let title = (worktree ? NewThreadWorkspace.worktree : .local).title
        PickerChipButton(
            title: title,
            symbol: worktree ? "arrow.triangle.branch" : "folder",
            help: "Workspace",
            label: "Workspace: \(title)",
            width: 220,
            rows: Self.rows(worktree: worktree) { options.chooseWorkspace(worktree: $0) }
        )
    }

    static func rows(worktree: Bool, choose: @escaping @MainActor (Bool) -> Void) -> [PickerRow] {
        [
            PickerRow(id: "local", title: NewThreadWorkspace.local.title, symbol: "folder", checked: !worktree, section: "Workspace") { choose(false) },
            PickerRow(id: "worktree", title: NewThreadWorkspace.worktree.title, symbol: "arrow.triangle.branch", checked: worktree, section: "Workspace") { choose(true) },
        ]
    }
}

private struct BranchNameField: View {
    @Bindable var options: NewThreadOptions

    var body: some View {
        TextField("Branch name", text: $options.branch, prompt: Text("Branch name (automatic)").foregroundStyle(Theme.secondaryText))
            .textFieldStyle(.plain)
            .font(.system(size: 12.5))
            .frame(width: 200)
            .padding(.horizontal, 8)
    }
}

struct BaseBranchButton: View {
    let store: StudioStore
    let project: String
    @State private var query = ""

    var body: some View {
        let options = store.conversation.newThread
        let base = options.base ?? "default"
        let loaded = store.conversation.branchRequest.flatMap { store.workspace.branches[$0] }
        let rows = Self.rows(loaded ?? [], selected: base) { options.base = $0 }
        let empty = loaded == nil ? "Loading branches…" : "No matching branches."
        let presented = Binding { options.branchPickerOpen } set: { options.branchPickerOpen = $0 }
        PickerChipButton(title: "from " + base, help: "Base branch", label: "Base branch: \(base)", presented: presented) { dismiss in
            PickerPanel(rows: rows, query: $query, prompt: "Search branches", emptyText: empty, width: 300, maxHeight: 300, dismiss: dismiss)
                .task(id: query) {
                    try? await Task.sleep(for: .milliseconds(query.isEmpty ? 0 : 150))
                    guard !Task.isCancelled else { return }
                    store.conversation.loadBranches(project: project, query: query)
                }
        }
    }

    static func rows(_ branches: [Branch], selected: String, choose: @escaping @MainActor (String) -> Void) -> [PickerRow] {
        branches.map { branch in
            PickerRow(
                id: branch.name,
                title: branch.name,
                symbol: branch.remote ? "globe" : "arrow.triangle.branch",
                detail: branch.current ? "current" : nil,
                checked: branch.name == selected
            ) { choose(branch.name) }
        }
    }
}
