import AppKit
import LocalStudioKit
import SwiftUI

struct ThreadView: View {
    let store: StudioStore

    var body: some View {
        ConversationColumn(store: store)
            .frame(maxWidth: .infinity, maxHeight: .infinity)
            .pane()
            .dropDestination(for: URL.self) { urls, _ in
                let files = urls.filter(\.isFileURL)
                guard !files.isEmpty else { return false }
                store.conversation.composer(project: project).attach(urls: files, project: project)
                return true
            }
            .task {
                store.conversation.loadMissingModels()
            }
            .sheet(item: Bindable(store.conversation).gallery) { gallery in
                ImageGalleryView(store: store, gallery: gallery)
            }
    }

    private var project: String? {
        store.conversation.thread == nil ? store.inbox.currentProject : store.conversation.info?.project
    }
}

extension ChatWidth {
    var maxWidth: CGFloat {
        switch self {
        case .normal: 820
        case .wide: 1_150
        case .full: .infinity
        }
    }
}

private struct DraftHeading: View {
    let store: StudioStore

    var body: some View {
        let project = store.inbox.project(store.inbox.currentProject)
        VStack(spacing: 14) {
            Text(project.map { "What should we build in \($0.name)?" } ?? "What should we build?")
                .font(.system(size: 26, weight: .semibold))
                .multilineTextAlignment(.center)
            ProjectMenu(store: store)
        }
        .padding(.bottom, 26)
    }
}

private struct ComposerDock: View {
    let store: StudioStore
    let width: CGFloat

    var body: some View {
        let conversation = store.conversation
        let drafting = !conversation.showsThread
        VStack(spacing: 0) {
            if drafting {
                Spacer(minLength: 24)
                DraftHeading(store: store)
            } else if let pending = conversation.pending {
                PendingCards(conversation: conversation, pending: pending)
            }
            ComposerView(store: store)
                .focusRegionFrame(.composer, in: store.shell)
            ThreadContextStrip(store: store)
                .padding(.top, drafting ? 6 : 4)
            if drafting {
                Spacer(minLength: 24)
                Spacer(minLength: 0)
            }
        }
        .frame(maxWidth: drafting ? 720 : width - 32)
        .padding(.horizontal, drafting ? 32 : 20)
        .padding(.bottom, drafting ? 0 : 8)
        .onChange(of: drafting) { conversation.requestFocus() }
    }
}

private struct PendingCards: View {
    let conversation: ConversationStore
    let pending: PendingStart

    var body: some View {
        VStack(spacing: 0) {
            if let failure = pending.failure {
                StartFailureCard(message: failure) {
                    conversation.editPending(pending.draft)
                } retry: {
                    conversation.retryPending(pending.draft)
                }
                .padding(.bottom, 8)
            } else if let setup = conversation.worktreeSetup[pending.draft] {
                WorktreeSetupCard(stages: setup.stages, done: setup.done, error: setup.error) {
                    conversation.cancelWorktreeSetup(pending.draft)
                } workLocally: {
                    conversation.skipWorktreeSetup(pending.draft)
                }
                .padding(.bottom, 8)
            }
        }
    }
}

struct ProjectMenu: View {
    let store: StudioStore

    var body: some View {
        let inbox = store.inbox
        let title = inbox.projectName(inbox.currentProject)
        PickerChipButton(
            title: title,
            symbol: "folder",
            help: "Project",
            label: "Project: \(title)",
            width: 300,
            rows: Self.rows(projects: inbox.projects, current: inbox.currentProject) {
                inbox.selectProject($0)
            } add: {
                Task { addProject() }
            }
        )
    }

    static func rows(
        projects: [Project],
        current: String?,
        select: @escaping @MainActor (String?) -> Void,
        add: @escaping @MainActor () -> Void
    ) -> [PickerRow] {
        projects.map { project in
            PickerRow(
                id: project.id,
                title: project.name,
                symbol: "folder",
                subtitle: (project.path as NSString).abbreviatingWithTildeInPath,
                checked: project.id == current,
                section: "Projects"
            ) { select(project.id) }
        } + [
            PickerRow(id: "no-project", title: "No project", symbol: "minus", checked: current == nil, section: "Projects") { select(nil) },
            PickerRow(id: "add-project", title: "Add Project…", symbol: "plus", action: add),
        ]
    }

    private func addProject() {
        guard let url = Desktop.chooseFolder(prompt: "Add Project") else { return }
        store.inbox.addProject(path: url.path)
    }
}

private final class BuiltTimelines {
    private var ids: [String] = []

    func keep(_ timelines: [Timeline], shown: String?, next: String) -> [Timeline] {
        let kept = timelines.filter { $0.id == shown || $0.id == next || ids.contains($0.id) }
        ids = kept.map(\.id)
        return kept
    }
}

private struct ConversationColumn: View {
    let store: StudioStore
    @State private var built = BuiltTimelines()

    var body: some View {
        let settings = store.pages.settings
        let width = settings?.chatWidth.maxWidth ?? ChatWidth.normal.maxWidth
        let timelines = store.conversation.timelines
        let shown = store.conversation.selectedID.flatMap { selected in timelines.first { $0.thread == selected }?.id }
        ZStack {
            ForEach(built.keep(timelines, shown: shown, next: store.conversation.nextDraft)) { timeline in
                TimelineSlot(store: store, width: width, thread: timeline.thread, current: timeline.id == shown)
                    .equatable()
                    .zIndex(timeline.id == shown ? 1 : 0)
            }
        }
        .task(id: shown) {
            guard shown == nil else { return }
            await Idle.nextRefresh()
            store.conversation.prepareTimeline()
        }
        .environment(\.timeFormat, settings?.timeFormat ?? .locale)
        .mask {
            VStack(spacing: 0) {
                Color.black
                LinearGradient(colors: [.black, .clear], startPoint: .top, endPoint: .bottom)
                    .frame(height: 20)
            }
        }
        .safeAreaInset(edge: .bottom, spacing: 0) {
            ComposerDock(store: store, width: width)
        }
    }
}

private struct LoadingPlaceholder: View {
    let conversation: ConversationStore
    let live: Bool

    var body: some View {
        if live, conversation.showsLoading {
            VStack(spacing: 10) {
                LogoMark(style: .coin)
                    .frame(width: 28, height: 28)
                    .accessibilityHidden(true)
                Text("Loading thread…")
                    .font(.system(size: 12.5))
                    .foregroundStyle(Theme.secondaryText)
            }
            .frame(maxWidth: .infinity)
            .padding(.top, 40)
        }
    }
}

private struct SlotSpace: Equatable {
    let size: CGSize
    let composer: CGFloat

    init(_ geometry: GeometryProxy) {
        size = geometry.size
        composer = geometry.safeAreaInsets.bottom
    }
}

private final class ShownSpace {
    var last: SlotSpace?
}

private struct TimelineSlot: View, Equatable {
    let store: StudioStore
    let width: CGFloat
    let thread: String
    let current: Bool
    @State private var shown = ShownSpace()

    private static let parkedOffset: CGFloat = 100_000

    nonisolated static func == (lhs: Self, rhs: Self) -> Bool {
        lhs.store === rhs.store && lhs.width == rhs.width && lhs.thread == rhs.thread && lhs.current == rhs.current
    }

    var body: some View {
        let parked = current ? nil : shown.last
        TimelineScroll(store: store, width: width, thread: thread, current: current)
            .pane()
            .frame(width: parked?.size.width, height: parked?.size.height)
            .safeAreaPadding(.bottom, parked?.composer ?? 0)
            .onGeometryChange(for: SlotSpace.self) { SlotSpace($0) } action: { [shown, current] space in
                if current {
                    shown.last = space
                }
            }
            .offset(x: current ? 0 : Self.parkedOffset)
            .frame(minWidth: 0, maxWidth: .infinity, minHeight: 0, maxHeight: .infinity, alignment: .topLeading)
    }
}

private final class ScrollTracker {
    var distance: CGFloat = 0
    var end: CGFloat = 0
    var top: UInt64?
    var phase: ScrollPhase = .idle

    var userDriven: Bool {
        switch phase {
        case .tracking, .interacting, .decelerating: true
        case .idle, .animating: false
        @unknown default: false
        }
    }
}

private struct TimelineScroll: View {
    let store: StudioStore
    let width: CGFloat
    private let thread: String
    private let current: Bool
    @State private var restoredTop: UInt64?
    @State private var position: ScrollPosition
    @State private var tracker = ScrollTracker()
    @State private var awayFromEnd = false
    @State private var currentAnchor: UInt64?
    @State private var roomForMinimap = false
    @State private var fitted: CGFloat?

    private static let followSlack: CGFloat = 40

    init(store: StudioStore, width: CGFloat, thread: String, current: Bool) {
        self.store = store
        self.width = width
        self.thread = thread
        self.current = current
        let restored = store.conversation.restoredScroll
        let top = restored.followsEnd ? nil : restored.top
        _restoredTop = State(initialValue: top)
        _position = State(initialValue: top.map { ScrollPosition(id: $0, anchor: .top) } ?? (ScrollWatch.edgeless ? ScrollPosition() : ScrollPosition(edge: .bottom)))
    }

    var body: some View {
        let conversation = store.conversation
        ScrollView {
            TimelineStack(store: store, thread: thread, current: current, width: width)
                .equatable()
                .frame(width: ScrollWatch.fit ? fitted : nil)
        }
        .scrollIndicators(ScrollWatch.indicators)
        .onScrollGeometryChange(for: ScrollProbeGeometry.self) { ScrollProbeGeometry($0) } action: { _, now in
            print("GEOMETRY current \(current) \(now)")
            if ScrollWatch.fit { fitted = now.visible }
            if ScrollWatch.pin, now.offset != 0 { position.scrollTo(x: 0) }
        }
        .scrollPosition($position)
        .defaultScrollAnchor(restoredTop == nil ? .bottom : nil, for: .initialOffset)
        .defaultScrollAnchor((current ? conversation.followsEnd : conversation.cachedFollowsEnd(thread)) ? .bottom : nil, for: .sizeChanges)
        .scrollEdgeEffectStyle(.soft, for: .all)
        .onScrollPhaseChange { _, phase in
            let wasUserDriven = tracker.userDriven
            tracker.phase = phase
            if wasUserDriven, !tracker.userDriven {
                follow(tracker.distance < Self.followSlack)
            }
        }
        .onScrollGeometryChange(for: CGFloat.self) { geometry in
            let distance = max(geometry.contentSize.height + geometry.contentInsets.bottom - geometry.visibleRect.maxY, 0)
            tracker.distance = distance
            tracker.end = geometry.contentOffset.y + distance
            return distance
        } action: { _, _ in
            guard focused else { return }
            let distance = tracker.distance
            store.shell.probe.scroll = ScrollProbe(thread: thread, distance: distance, top: ownScrollProbe?.top)
            if tracker.userDriven {
                follow(distance < Self.followSlack)
            } else {
                keepAtEnd()
            }
            let away = distance > 240
            if away != awayFromEnd {
                awayFromEnd = away
            }
        }
        .onChange(of: Gated(live: current, value: current ? conversation.endRequest : nil)) { old, new in
            guard old.live, new.live else { return }
            toEnd()
        }
        .onChange(of: Gated(live: current, value: current ? store.shell.timelineCursor : nil)) { old, new in
            guard old.live, let cursor = new.value, store.shell.region == .timeline else { return }
            let last = cursor == conversation.rows.last?.id
            follow(last)
            if last {
                toEnd()
            } else {
                position.scrollTo(id: cursor)
            }
        }
        .onScrollTargetVisibilityChange(idType: UInt64.self, threshold: 0.3) { ids in
            updateCurrentAnchor(visible: ids)
        }
        .onChange(of: current ? timelineProbe : nil, initial: true) { _, probe in
            guard let probe else { return }
            store.shell.probe.timeline = probe
        }
        .onChange(of: current) { _, current in
            guard current else { return }
            store.shell.probe.scroll = ScrollProbe(thread: thread, distance: tracker.distance, top: tracker.top)
            keepAtEnd()
        }
        .onDisappear {
            if store.shell.probe.timeline?.thread == thread {
                store.shell.probe.timeline = nil
                store.shell.probe.scroll = nil
            }
        }
        .onScrollGeometryChange(for: Bool.self) { geometry in
            geometry.containerSize.width >= width + 80
        } action: { _, room in
            roomForMinimap = room
        }
        .overlay(alignment: .bottom) {
            if current, awayFromEnd, !conversation.followsEnd {
                ScrollToEndPill { conversation.scrollToEnd() }
                    .padding(.bottom, 12)
            }
        }
        .overlay(alignment: .trailing) {
            if roomForMinimap {
                TimelineMinimap(anchors: current ? conversation.anchors : conversation.cachedAnchors(thread), current: currentAnchor) { anchor in
                    follow(false)
                    currentAnchor = anchor
                    position.scrollTo(id: anchor, anchor: .top)
                }
                .equatable()
                .padding(.trailing, 8)
            }
        }
        .accessibilityHidden(!current)
    }

    private var timelineProbe: TimelineProbe {
        let conversation = store.conversation
        let firstUser = conversation.rows.lazy.compactMap { row -> String? in
            guard case .entry(let entry, _) = row else { return nil }
            return entry.item.kind.userText
        }.first
        var lastUser: String?
        var replied = false
        for row in conversation.rows.reversed() {
            guard case .entry(let entry, _) = row else { continue }
            if case .user(let text, _, _, _) = entry.item.kind {
                lastUser = text
                break
            }
            if case .assistant(let blocks, false, nil, _) = entry.item.kind, !blocks.isEmpty {
                replied = true
            }
        }
        return TimelineProbe(
            thread: conversation.thread, pending: conversation.focusedPending, rows: conversation.rows.count, firstUser: firstUser,
            lastUser: lastUser, replied: replied, placeholder: conversation.showsLoading
        )
    }

    private func updateCurrentAnchor(visible ids: [UInt64]) {
        guard focused else { return }
        let order = Dictionary(store.conversation.rows.enumerated().map { ($1.id, $0) }, uniquingKeysWith: { first, _ in first })
        guard let visibleTop = ids.compactMap({ id in order[id].map { (id: id, rank: $0) } }).min(by: { $0.rank < $1.rank }) else { return }
        let top = visibleTop.id
        tracker.top = top
        store.conversation.scrollTop = top
        store.shell.probe.scroll = ScrollProbe(thread: thread, distance: ownScrollProbe?.distance ?? -1, top: top)
        let anchors = store.conversation.anchors
        guard !anchors.isEmpty else { return }
        let next = anchors.last { $0.order <= visibleTop.rank }?.id ?? anchors.first?.id
        if next != currentAnchor {
            currentAnchor = next
        }
    }

    private var ownScrollProbe: ScrollProbe? {
        store.shell.probe.scroll.flatMap { $0.thread == thread ? $0 : nil }
    }

    private var focused: Bool {
        current && store.conversation.selectedID == thread
    }

    private func follow(_ value: Bool) {
        if focused, store.conversation.followsEnd != value {
            store.conversation.followsEnd = value
        }
    }

    private func toEnd() {
        if ScrollWatch.edgeless { position.scrollTo(y: tracker.end) } else { position.scrollTo(edge: .bottom) }
    }

    private func keepAtEnd() {
        if store.conversation.followsEnd, tracker.distance > 0 {
            toEnd()
        }
    }
}

private struct Gated<Value: Equatable>: Equatable {
    let live: Bool
    let value: Value?
}

private struct TimelineStack: View, Equatable {
    let store: StudioStore
    let thread: String
    let current: Bool
    let width: CGFloat

    nonisolated static func == (lhs: Self, rhs: Self) -> Bool {
        lhs.store === rhs.store && lhs.thread == rhs.thread && lhs.current == rhs.current && lhs.width == rhs.width
    }

    var body: some View {
        let conversation = store.conversation
        VStack(alignment: .leading, spacing: 22) {
            LazyVStack(alignment: .leading, spacing: 22) {
                LoadingPlaceholder(conversation: conversation, live: current)
                ForEach(current ? conversation.rows : conversation.cachedRows(thread)) { row in
                    TimelineRowView(row: row, store: store)
                        .equatable()
                        .keyboardFocusRing(current && store.shell.region == .timeline && store.shell.timelineCursor == row.id, radius: 6, outset: 9)
                }
            }
            .scrollTargetLayout()
            ForEach(current ? conversation.sendingMessages : []) { message in
                OutgoingBubble(message: message, store: store)
            }
            TimelineFooter(store: store, live: current)
        }
        .padding(.horizontal, 20)
        .padding(.top, 24)
        .padding(.bottom, 20)
        .frame(maxWidth: width)
        .frame(maxWidth: .infinity)
    }
}

private struct TimelineMinimap: View, Equatable {
    let anchors: [TimelineAnchor]
    let current: UInt64?
    let jump: (UInt64) -> Void

    private static let maxTicks = 36

    nonisolated static func == (lhs: Self, rhs: Self) -> Bool {
        lhs.anchors == rhs.anchors && lhs.current == rhs.current
    }

    var body: some View {
        if anchors.count >= 2 {
            let index = anchors.firstIndex { $0.id == current } ?? anchors.count
            let previous = index - 1
            let next = index + 1
            VStack(spacing: 4) {
                MinimapStep(title: "Previous message", symbol: "chevron.up", enabled: previous >= 0) {
                    jump(anchors[max(previous, 0)].id)
                }
                VStack(spacing: 0) {
                    ForEach(ticks, id: \.id) { anchor in
                        MinimapTick(anchor: anchor, current: anchor.id == current) { jump(anchor.id) }
                    }
                }
                MinimapStep(title: "Next message", symbol: "chevron.down", enabled: next < anchors.count) {
                    jump(anchors[min(next, anchors.count - 1)].id)
                }
            }
            .padding(.vertical, 4)
            .accessibilityElement(children: .contain)
            .accessibilityLabel("Timeline")
        }
    }

    private var ticks: [TimelineAnchor] {
        guard anchors.count > Self.maxTicks else { return anchors }
        let step = Double(anchors.count - 1) / Double(Self.maxTicks - 1)
        var picked = (0..<Self.maxTicks).map { anchors[Int((Double($0) * step).rounded())] }
        if let anchor = anchors.first(where: { $0.id == current }), !picked.contains(anchor) {
            let nearest = picked.indices.min { abs(picked[$0].order - anchor.order) < abs(picked[$1].order - anchor.order) } ?? 0
            picked[nearest] = anchor
        }
        return picked
    }
}

private struct MinimapTick: View {
    let anchor: TimelineAnchor
    let current: Bool
    let action: () -> Void
    @State private var hovering = false

    var body: some View {
        Capsule()
            .fill(current || hovering ? Color.primary.opacity(0.75) : Theme.chromeIcon.opacity(0.35))
            .frame(width: current ? 14 : 9, height: 2)
            .frame(width: 20, height: 7, alignment: .trailing)
            .onHover { hovering = $0 }
            .help(anchor.preview)
            .rowButton(anchor.preview, selected: current, action: action)
    }
}

private struct MinimapStep: View {
    let title: String
    let symbol: String
    let enabled: Bool
    let action: () -> Void

    var body: some View {
        MessageActionButton(title, symbol: symbol, size: .inline, action: action)
            .disabled(!enabled)
            .opacity(enabled ? 1 : 0.35)
    }
}

private struct TimelineFooter: View {
    let store: StudioStore
    let live: Bool

    var body: some View {
        let conversation = store.conversation
        VStack(alignment: .leading, spacing: 14) {
            if live {
                if let info = runningInfo {
                    WorkingRow(info: info, probe: store.shell.probe)
                }
                ForEach(conversation.queued, id: \.id) { message in
                    QueuedBubble(message: message, store: store)
                }
                ForEach(conversation.sendingQueued) { message in
                    QueuedBubble(message: QueuedMessage(id: message.id, text: message.text, steering: message.shape.delivery == .steer, sending: true), store: store)
                }
            }
        }
        .onChange(of: live ? workingProbe : nil, initial: true) { _, probe in
            guard let probe else { return }
            store.shell.probe.working = probe
        }
    }

    private var runningInfo: ThreadInfo? {
        store.conversation.info.flatMap { $0.busy ? $0 : nil }
    }

    private var workingProbe: WorkingProbe {
        let running = runningInfo
        return WorkingProbe(thread: store.conversation.thread, shown: running != nil, started: running?.runStartedAt)
    }
}

private struct ScrollToEndPill: View {
    let action: () -> Void
    @State private var hovering = false

    var body: some View {
        Button(action: action) {
            HStack(spacing: 6) {
                Image(systemName: "arrow.down")
                    .icon(.inline)
                    .accessibilityHidden(true)
                Text("Scroll to end")
            }
            .font(.system(size: 12.5))
            .foregroundStyle(hovering ? Color.primary : Theme.secondaryText)
            .padding(.horizontal, 12)
            .frame(height: 30)
            .background(Theme.card, in: Capsule())
            .overlay(Capsule().strokeBorder(Theme.input))
            .contentShape(Capsule())
        }
        .buttonStyle(.plain)
        .onHover { hovering = $0 }
    }
}
