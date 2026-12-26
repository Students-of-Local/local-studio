import AppKit
import Foundation
import ImageIO
import LocalStudioKit
import Observation
import UniformTypeIdentifiers

@MainActor
@Observable
final class ConversationStore {
    private(set) var thread: String? {
        didSet {
            if thread != oldValue {
                threadChanged?(thread)
            }
        }
    }
    @ObservationIgnored var threadChanged: ((String?) -> Void)?
    private(set) var info: ThreadInfo?
    private(set) var entries: [TimelineEntry] = []
    private(set) var rows: [TimelineRow] = []
    private(set) var anchors: [TimelineAnchor] = []
    private(set) var queued: [QueuedMessage] = []
    private(set) var models: [ModelOption] = []
    private(set) var favorites: [ModelKey] = []
    private(set) var hiddenModels: [ModelKey] = []
    private(set) var modelsLoaded = false
    private(set) var daemonModel: ModelKey?
    private(set) var daemonThinkingLevel: String?
    private(set) var commands: [SlashCommand] = []
    private(set) var commandsLoaded = false
    private(set) var mentionRequest: String?
    private(set) var branchRequest: String?
    private(set) var endRequest = 0
    private(set) var focusRequest = 0
    private(set) var expandedFolds: Set<UInt64> = []
    var modelPickerPresented = false
    var followsEnd = true
    let newThread = NewThreadOptions()
    let stash = ComposerStash()
    private(set) var pullsRequest: String?
    @ObservationIgnored private(set) var pullsProject: String?
    private(set) var pullsError: String?
    @ObservationIgnored var draftProject: String?

    @ObservationIgnored private let core: CoreHandle
    @ObservationIgnored private let requests: RequestCenter
    @ObservationIgnored private var drafts: [String: ComposerDraft] = [:]
    private(set) var suggestion: Suggestion?
    @ObservationIgnored private(set) var commandsRequest: String?
    @ObservationIgnored private var commandsProject: String??
    @ObservationIgnored private var sentPrompts: [String] = []
    private(set) var outgoing: [String: [OutgoingMessage]] = [:]
    @ObservationIgnored private var arrived: [String: [String]] = [:]
    @ObservationIgnored var onSendFailure: ((String) -> Void)?

    init(core: CoreHandle, requests: RequestCenter) {
        self.core = core
        self.requests = requests
    }

    var items: [Item] {
        entries.map(\.item)
    }

    var busy: Bool {
        info?.busy == true
    }

    var sendingMessages: [OutgoingMessage] {
        thread.flatMap { outgoing[$0] }?.filter { !$0.queued } ?? []
    }

    var sendingQueued: [OutgoingMessage] {
        thread.flatMap { outgoing[$0] }?.filter(\.queued) ?? []
    }

    private(set) var worktreeSetup: [String: (stages: [SetupStage], done: Bool, error: String?)] = [:]
    private(set) var pendings: [PendingStart] = []
    private(set) var focusedPending: String?
    @ObservationIgnored var pendingsChanged: (() -> Void)?
    @ObservationIgnored private(set) var aliases: [String: String] = [:]

    var pending: PendingStart? {
        focusedPending.flatMap(pendingStart)
    }

    var pendingDraft: String? {
        focusedPending
    }

    var selectedID: String? {
        thread ?? focusedPending
    }

    var showsThread: Bool {
        selectedID != nil
    }

    func pendingStart(_ draft: String) -> PendingStart? {
        pendings.first { $0.draft == draft }
    }

    private func pendingIndex(_ draft: String) -> Int? {
        pendings.firstIndex { $0.draft == draft }
    }

    func resolve(_ id: String) -> String {
        guard pendingStart(id) == nil else { return id }
        return aliases.first { $0.value == id }?.key ?? id
    }

    func setWorktreeSetup(thread: String, stages: [SetupStage], done: Bool, error: String?) {
        worktreeSetup[thread] = (stages, done, error)
    }

    func cancelWorktreeSetup() {
        guard let pending else { return }
        core.run { $0.cancelWorktreeSetup(thread: pending.draft) }
        editPending(pending.draft)
    }

    func skipWorktreeSetup() {
        guard let pending else { return }
        core.run { $0.skipWorktreeSetup(thread: pending.draft) }
    }

    func showPending(_ draft: String) {
        guard let start = pendingStart(draft), focusedPending != draft else { return }
        show(start)
    }

    func startFailed(draft: String, message: String) {
        guard let index = pendingIndex(draft), pendings[index].thread == nil else { return }
        pendings[index].phase = .failed(message)
        pendings[index].info.busy = false
        publishPending(pendings[index])
    }

    func retryPending(_ draft: String) {
        guard let index = pendingIndex(draft), case .failed = pendings[index].phase else { return }
        pendings[index].phase = .launching
        pendings[index].info.busy = true
        pendings[index].info.runStartedAt = Date.now.epochMillis
        let start = pendings[index]
        publishPending(start)
        launch(start)
    }

    private func publishPending(_ start: PendingStart) {
        if focusedPending == start.draft {
            info = start.info
        }
        pendingsChanged?()
    }

    func editPending(_ draft: String) {
        guard let start = pendingStart(draft), start.thread == nil else { return }
        pendings.removeAll { $0.draft == draft }
        let composer = composer(key: Self.draftKey(start.project))
        let typed = drafts.removeValue(forKey: draft)?.stashed
        for prompt in [start.prompt] + start.followUps.map(\.restore) + [typed].compactMap(\.self) {
            composer.append(prompt)
        }
        if focusedPending == draft {
            focusedPending = nil
            entries = []
            rows = []
            anchors = []
            info = nil
            queued = []
            focusRequest += 1
        }
        pendingsChanged?()
    }

    func settlePendings(listed: (String) -> Bool) {
        let settled = pendings.filter { start in start.thread.map(listed) ?? false }
        guard !settled.isEmpty else { return }
        for start in settled {
            if let thread = start.thread {
                aliases[thread] = start.draft
            }
        }
        pendings.removeAll { start in start.thread.map(listed) ?? false }
        pendingsChanged?()
    }

    func pendingRows() -> [ThreadRow] {
        pendings.map { start in
            let at = start.at.epochMillis
            return ThreadRow(
                id: start.draft, project: start.project, title: start.info.title, shelf: .active,
                status: start.failure == nil ? .working : .failed, statusSince: at, updatedAt: at, snoozedUntil: nil,
                pinned: false, unread: false, branch: nil, worktree: nil, provider: start.info.model?.provider,
                model: start.info.model?.id, additions: 0, deletions: 0, note: start.failure, archived: false,
                autoSettle: true, liveAgents: 0, fanOut: nil, pullRequest: nil
            )
        }
    }

    private(set) var skills: [SkillEntry] = []
    private(set) var skillsLoaded = false
    private(set) var messageImages: [String: (mimeType: String, data: Data)] = [:]
    private(set) var messageImageErrors: [String: String] = [:]
    var gallery: ImageGallery?
    @ObservationIgnored private(set) var skillsRequest: String?
    @ObservationIgnored private var skillsProject: String??
    @ObservationIgnored private var pendingServiceTier: [String: String] = [:]

    func setSkills(request: String, skills: [SkillEntry]) {
        guard request == skillsRequest else { return }
        skillsRequest = nil
        self.skills = skills
        skillsLoaded = true
    }

    func loadSkills(project: String?) {
        guard skillsRequest == nil, skillsProject != .some(project) || !skillsLoaded else { return }
        let request = requests.issue { [weak self] _ in
            self?.skillsRequest = nil
            self?.skillsLoaded = true
        }
        skillsRequest = request
        skillsProject = .some(project)
        core.run { $0.listSkills(request: request, project: project) }
    }

    func setMessageImage(request: String, mimeType: String, data: Data) {
        messageImages[request] = (mimeType, data)
    }

    func loadMessageImage(entry: String, index: Int) -> String? {
        requestImage { $0.loadMessageImage(request: $1, thread: $2, entry: entry, index: UInt32(index)) }
    }

    func loadToolImage(call: String, index: Int) -> String? {
        requestImage { $0.loadToolImage(request: $1, thread: $2, call: call, index: UInt32(index)) }
    }

    private func requestImage(_ load: (Studio, String, String) -> Void) -> String? {
        guard let thread else { return nil }
        var request = ""
        request = requests.issue { [weak self] outcome in
            if case .failed(let message) = outcome {
                self?.messageImageErrors[request] = message
            }
        }
        let issued = request
        core.run { load($0, issued, thread) }
        return issued
    }

    func openGallery(entry: String, thumbnails: [ImageThumbnail], index: Int) {
        gallery = ImageGallery(entry: entry, thumbnails: thumbnails, index: index)
    }

    func openGallery(call: String, thumbnails: [ImageThumbnail], blocks: [Int], index: Int) {
        gallery = ImageGallery(entry: call, thumbnails: thumbnails, index: index, blocks: blocks)
    }

    func serviceTiers(settings: Settings?) -> [String] {
        if thread != nil {
            return info?.serviceTiers ?? []
        }
        return currentModel(settings: settings)?.serviceTiers ?? []
    }

    func serviceTier(settings: Settings?) -> String? {
        if thread != nil {
            return info?.serviceTier
        }
        guard let tier = newThread.serviceTier, serviceTiers(settings: settings).contains(tier) else { return nil }
        return tier
    }

    func setServiceTier(_ tier: String?) {
        guard let thread else {
            newThread.serviceTier = tier
            return
        }
        core.run { $0.setServiceTier(thread: thread, tier: tier) }
    }

    @ObservationIgnored private var infoCache: [String: ThreadInfo] = [:]
    @ObservationIgnored private var transcripts: [String: CachedTranscript] = [:]
    @ObservationIgnored private var recency: [String] = []
    @ObservationIgnored private var timelineUse: [String] = []
    @ObservationIgnored private var awaitingReset = false
    @ObservationIgnored private var seeded: Set<String> = []
    @ObservationIgnored private var unsent: [String: (thread: String, prompt: StashedPrompt)] = [:]
    @ObservationIgnored var scrollTop: UInt64?
    private(set) var timelines: [Timeline] = []
    private(set) var loading = false

    var showsLoading: Bool {
        rows.isEmpty && (info == nil || (loading && thread != nil))
    }

    static let cachedThreads = 12
    static let liveTimelines = 10

    func focus(_ thread: String?, row: ThreadRow? = nil) {
        guard thread != self.thread || focusedPending != nil else { return }
        park()
        focusedPending = nil
        self.thread = thread
        let cached = thread.flatMap { transcripts[$0] }
        let shown = cached ?? .empty
        info = thread.flatMap { infoCache[$0] }.map { Self.reconciled($0, row: row) }
        entries = shown.entries
        rows = shown.rows
        if anchors != shown.anchors {
            anchors = shown.anchors
        }
        if queued != shown.queued {
            queued = shown.queued
        }
        if expandedFolds != shown.expandedFolds {
            expandedFolds = shown.expandedFolds
        }
        if followsEnd != shown.scroll.followsEnd {
            followsEnd = shown.scroll.followsEnd
        }
        scrollTop = shown.scroll.top
        awaitingReset = cached != nil
        let loading = thread != nil && cached == nil
        if self.loading != loading {
            self.loading = loading
        }
        keepTimeline(thread)
        settleOutgoing()
    }

    func cachedRows(_ thread: String) -> [TimelineRow] {
        transcripts[thread]?.rows ?? []
    }

    func cachedAnchors(_ thread: String) -> [TimelineAnchor] {
        transcripts[thread]?.anchors ?? []
    }

    func cachedFollowsEnd(_ thread: String) -> Bool {
        transcripts[thread]?.scroll.followsEnd ?? true
    }

    private func keepTimeline(_ id: String?) {
        guard let id else { return }
        timelineUse.removeAll { $0 == id }
        timelineUse.insert(id, at: 0)
        timelineUse = Array(timelineUse.prefix(Self.liveTimelines))
        var next = timelines.filter { timelineUse.contains($0.thread) }
        if !next.contains(where: { $0.thread == id }) {
            next.append(Timeline(id: id, thread: id))
        }
        if next != timelines {
            timelines = next
        }
    }

    private func handTimeline(of draft: String, to thread: String) {
        timelineUse = timelineUse.map { $0 == draft ? thread : $0 }
        timelines = timelines.map { $0.thread == draft ? Timeline(id: $0.id, thread: thread) : $0 }
    }

    var restoredScroll: ThreadScroll {
        ThreadScroll(followsEnd: followsEnd, top: scrollTop)
    }

    private func park() {
        guard let thread, !entries.isEmpty else { return }
        transcripts[thread] = CachedTranscript(
            entries: entries, rows: rows, anchors: anchors, expandedFolds: expandedFolds, queued: queued,
            scroll: restoredScroll
        )
        recency.removeAll { $0 == thread }
        recency.insert(thread, at: 0)
        while recency.count > Self.cachedThreads {
            transcripts[recency.removeLast()] = nil
        }
    }

    private static func reconciled(_ info: ThreadInfo, row: ThreadRow?) -> ThreadInfo {
        guard let row else { return info }
        var info = info
        info.busy = row.status == .working
        if !row.title.isEmpty {
            info.title = row.title
        }
        return info
    }

    func threadStarted(draft: String, thread: String) -> Bool {
        if let tier = pendingServiceTier.removeValue(forKey: draft) {
            core.run { $0.setServiceTier(thread: thread, tier: tier) }
        }
        requests.settle(draft)
        guard let index = pendingIndex(draft) else { return false }
        pendings[index].phase = .started(thread: thread)
        let start = pendings[index]
        pendings[index].followUps = []
        var info = start.info
        info.thread = thread
        info.busy = true
        infoCache[thread] = info
        seeded.insert(thread)
        unsent[draft] = (thread, start.prompt)
        transcripts[thread] = CachedTranscript(
            entries: start.entries, rows: TimelineLayout.rows(for: start.entries, expanded: []), anchors: [], expandedFolds: [],
            queued: [], scroll: ThreadScroll()
        )
        recency.removeAll { $0 == thread }
        recency.insert(thread, at: 0)
        if let composer = drafts.removeValue(forKey: draft), drafts[thread] == nil {
            drafts[thread] = composer
        }
        handTimeline(of: draft, to: thread)
        for followUp in start.followUps {
            deliver(followUp, to: thread, delivery: .queue)
        }
        pendingsChanged?()
        return focusedPending == draft
    }

    func startSent(draft: String) {
        unsent[draft] = nil
    }

    func startRefused(draft: String) -> Bool {
        guard let start = unsent.removeValue(forKey: draft) else { return false }
        infoCache[start.thread]?.busy = false
        if seeded.remove(start.thread) != nil {
            transcripts[start.thread] = nil
            if start.thread == thread { reconcile([]) }
        }
        composer(key: start.thread).append(start.prompt)
        if start.thread == thread { focusRequest += 1 }
        return true
    }

    func setInfo(thread: String, info: ThreadInfo) {
        let info = Self.continued(info, previous: infoCache[thread])
        infoCache[thread] = info
        guard thread == self.thread, self.info != info else { return }
        self.info = info
    }

    private static let startSkew: Int64 = 2_000

    private static func continued(_ info: ThreadInfo, previous: ThreadInfo?) -> ThreadInfo {
        guard info.busy, let previous, previous.busy, let earlier = previous.runStartedAt, let start = info.runStartedAt,
              start > earlier, start - earlier < startSkew else { return info }
        var info = info
        info.runStartedAt = earlier
        return info
    }

    func runStart(_ thread: String, reported: Int64?) -> Int64? {
        guard let reported else { return nil }
        let shown = infoCache[thread] ?? pendingStart(thread)?.info
        guard let shown, shown.busy, let start = shown.runStartedAt, start <= reported, reported - start < Self.startSkew else { return reported }
        return start
    }

    func apply(thread: String, op: TranscriptOp) -> String? {
        if case .reset(let items) = op, outgoing[thread]?.contains(where: { $0.before == nil }) == true {
            arrived[thread] = items.compactMap(\.kind.userText)
        }
        guard thread == self.thread else { return nil }
        if loading {
            loading = false
        }
        switch op {
        case .reset(let items):
            awaitingReset = false
            if items.isEmpty, seeded.contains(thread) { return nil }
            seeded.remove(thread)
            reconcile(items)
        case .insert(let index, let item):
            guard !awaitingReset else { return nil }
            dropSeed(thread)
            guard let position = Int(exactly: index), position <= entries.count else { return outOfSync }
            entries.insert(TimelineEntry(item: item), at: position)
            rebuildRows()
        case .update(let index, let item):
            guard !awaitingReset else { return nil }
            dropSeed(thread)
            guard let position = Int(exactly: index), position < entries.count else { return outOfSync }
            let entry = entries[position]
            let restructures = entry.id != item.id || entry.item.turn != item.turn || entry.item.kind.shape != item.kind.shape
            if restructures {
                entries[position] = TimelineEntry(item: item)
                rebuildRows()
            } else {
                entry.item = item
            }
        }
        settleOutgoing()
        return nil
    }

    private func dropSeed(_ thread: String) {
        guard seeded.remove(thread) != nil else { return }
        entries = []
    }

    private func reconcile(_ items: [Item]) {
        let existing = Dictionary(entries.map { ($0.id, $0) }, uniquingKeysWith: { first, _ in first })
        let next = items.map { item -> TimelineEntry in
            guard let entry = existing[item.id] else { return TimelineEntry(item: item) }
            if entry.item != item {
                entry.item = item
            }
            return entry
        }
        if !next.elementsEqual(entries, by: ===) {
            entries = next
        }
        rebuildRows()
    }

    func setQueue(thread: String, queued: [QueuedMessage]) {
        if let texts = arrived.removeValue(forKey: thread) {
            settleOutgoing(thread, in: texts + queued.map(\.text), complete: true)
        }
        guard thread == self.thread, self.queued != queued else { return }
        self.queued = queued
        settleOutgoing()
    }

    private var suggestionComposer: String {
        thread ?? ""
    }

    func suggest(text: String, caret: Int) {
        let (before, after) = Self.split(text, at: caret)
        let composer = suggestionComposer
        core.run { $0.suggest(composer: composer, before: before, after: after) }
    }

    func setSuggestion(composer: String, suggestion: Suggestion?) {
        guard composer == suggestionComposer else { return }
        self.suggestion = suggestion
    }

    func ghost(text: String, caret: Int) -> String? {
        guard let suggestion else { return nil }
        let (before, after) = Self.split(text, at: caret)
        return ghostText(suggestion: suggestion, before: before, after: after)
    }

    func acceptSuggestion() {
        let composer = suggestionComposer
        core.run { $0.acceptSuggestion(composer: composer) }
    }

    private static func split(_ text: String, at caret: Int) -> (String, String) {
        let string = text as NSString
        let at = min(max(caret, 0), string.length)
        return (string.substring(to: at), string.substring(from: at))
    }

    func setComposerText(thread: String, text: String) {
        composer(key: thread).append(text)
        if thread == self.thread {
            focusRequest += 1
        }
    }

    func setModels(_ models: [ModelOption], favorites: [ModelKey], hidden: [ModelKey]) {
        self.models = models
        self.favorites = favorites
        self.hiddenModels = hidden
        modelsLoaded = true
    }

    func setDaemonDefault(model: ModelKey?, thinkingLevel: String?) {
        if daemonModel != model { daemonModel = model }
        if daemonThinkingLevel != thinkingLevel { daemonThinkingLevel = thinkingLevel }
    }

    func setCommands(request: String, commands: [SlashCommand]) {
        guard request == commandsRequest else { return }
        commandsRequest = nil
        self.commands = commands
        commandsLoaded = true
    }

    func loadModels() {
        core.run { $0.loadModels() }
    }

    func loadCommands(project: String?) {
        guard commandsProject != .some(project) else { return }
        if let commandsRequest {
            requests.settle(commandsRequest)
        }
        let request = requests.issue { [weak self] _ in
            self?.commandsRequest = nil
            self?.commandsProject = nil
        }
        commandsRequest = request
        commandsProject = .some(project)
        commands = []
        commandsLoaded = false
        core.run { $0.listCommands(request: request, project: project) }
    }

    func searchMentions(_ query: String, project: String) {
        let request = requests.issue()
        mentionRequest = request
        core.run { $0.searchFiles(request: request, project: project, query: query, limit: 12) }
    }

    func clearMentions() {
        mentionRequest = nil
    }

    func loadBranches(project: String, query: String) {
        let request = requests.issue()
        branchRequest = request
        core.run { $0.listBranches(request: request, project: project, query: query, limit: 60) }
    }

    func loadPullRequests(project: String) {
        pullsError = nil
        var request = ""
        request = requests.issue { [weak self] outcome in
            guard let self, request == pullsRequest, case .failed(let message) = outcome else { return }
            pullsError = message
            pullsProject = nil
        }
        pullsRequest = request
        pullsProject = project
        core.run { $0.listPullRequests(request: request, project: project) }
    }

    func composer(project: String?) -> ComposerDraft {
        composer(key: selectedID ?? Self.draftKey(project))
    }

    private static func draftKey(_ project: String?) -> String {
        "project:\(project ?? "")"
    }

    func promptHistory() -> [String] {
        var history: [String] = []
        for text in Self.userTexts(entries) + sentPrompts where history.last != text {
            history.append(text)
        }
        return history
    }

    func send(_ text: String, project: String?, steer: Bool) {
        let draft = ComposerDraft()
        draft.text = text
        send(draft, project: project, delivery: steer ? .steer : .queue, settings: nil)
    }

    func submit(project: String?, alternate: Bool, settings: Settings?) {
        let draft = composer(project: project)
        let opposite: Delivery = settings?.followUpBehavior == .steer ? .queue : .steer
        send(draft, project: project, delivery: alternate ? opposite : .default, settings: settings)
    }

    func steerQueuedMessage() -> Bool {
        guard let message = queued.first(where: { !$0.steering && !$0.sending }) else { return false }
        sendNow(message)
        return true
    }

    func attachContext(text: String, source: String) {
        let body = text.trimmingCharacters(in: .newlines)
        guard !body.isEmpty else { return }
        let lines = body.split(separator: "\n", omittingEmptySubsequences: false).count
        let title = "\(source) · \(lines.counted("line"))"
        let kind: ComposerContext.Kind = source.lowercased().contains("terminal") ? .terminal : .text
        composer(project: draftProject).contexts.append(ComposerContext(kind: kind, title: title, source: source, text: body))
        focusRequest += 1
    }

    func attachPullRequest(_ pull: PullRequest, to draft: ComposerDraft) {
        guard !draft.contexts.contains(where: { $0.kind == .pullRequest && $0.title.hasPrefix("#\(pull.number) ") }) else { return }
        let detail = [pull.title, pull.url, "\(pull.head) → \(pull.base) · \(pull.state.lowercased())"].joined(separator: "\n")
        draft.contexts.append(ComposerContext(
            kind: .pullRequest, title: "#\(pull.number) \(pull.title)", source: "Pull request #\(pull.number)", text: detail
        ))
    }

    func stashKey(project: String?) -> String {
        (thread != nil ? info?.project : project) ?? ""
    }

    @discardableResult
    func stashPrompt(project: String?) -> Bool {
        let draft = composer(project: project)
        guard !draft.isEmpty else { return false }
        stash.park(draft.stashed, project: stashKey(project: project))
        draft.clear()
        focusRequest += 1
        return true
    }

    func restoreStash(_ prompt: StashedPrompt, project: String?) {
        let key = stashKey(project: project)
        let draft = composer(project: project)
        if !draft.isEmpty || !draft.files.isEmpty {
            stash.park(draft.stashed, project: key)
        }
        draft.clear()
        draft.append(prompt)
        stash.remove(prompt.id, project: key)
        focusRequest += 1
    }

    private func runOnThread(_ call: (Studio, String) -> Void) {
        guard let thread else { return }
        core.run { call($0, thread) }
    }

    func abort() {
        runOnThread { $0.abort(thread: $1) }
    }

    func sendNow(_ message: QueuedMessage) {
        runOnThread { $0.sendQueuedNow(thread: $1, queued: message.id) }
    }

    func cancelQueued(_ message: QueuedMessage) {
        runOnThread { $0.removeQueued(thread: $1, queued: message.id) }
    }

    func editFromHere(entry: String) {
        runOnThread { $0.editFromHere(thread: $1, entry: entry) }
    }

    func compact() {
        runOnThread { $0.compact(thread: $1) }
    }

    func selectModel(_ model: ModelOption) {
        guard let thread else {
            newThread.model = model.modelKey
            if let level = newThread.thinkingLevel, !model.thinkingLevels.contains(level) {
                newThread.thinkingLevel = nil
            }
            return
        }
        core.run { $0.setModel(thread: thread, provider: model.provider, model: model.id) }
    }

    func setThinkingLevel(_ level: String) {
        guard let thread else {
            newThread.thinkingLevel = level
            return
        }
        core.run { $0.setThinkingLevel(thread: thread, level: level) }
    }

    func setFavorite(_ model: ModelOption, _ favorite: Bool) {
        core.run { $0.setFavoriteModel(provider: model.provider, model: model.id, favorite: favorite) }
    }

    func isFavorite(_ model: ModelOption) -> Bool {
        favorites.contains(model.modelKey)
    }

    func setHidden(_ model: ModelOption, _ hidden: Bool) {
        core.run { $0.setHiddenModel(provider: model.provider, model: model.id, hidden: hidden) }
    }

    func isHidden(_ model: ModelOption) -> Bool {
        hiddenModels.contains(model.modelKey)
    }

    var providerUnavailable: Bool {
        guard modelsLoaded else { return false }
        if thread != nil {
            return info?.model == nil && !models.contains(where: \.configured)
        }
        return currentModel(settings: nil) == nil
    }

    func toggleFold(_ summary: UInt64) {
        if expandedFolds.contains(summary) {
            expandedFolds.remove(summary)
        } else {
            expandedFolds.insert(summary)
        }
        rebuildRows()
    }

    func requestFocus() {
        focusRequest += 1
    }

    func scrollToEnd() {
        followsEnd = true
        endRequest += 1
    }

    func currentModel(settings: Settings?) -> ModelOption? {
        if thread != nil {
            guard let model = info?.model else { return nil }
            return models.option(ModelKey(provider: model.provider, model: model.id))
                ?? ModelOption(
                    provider: model.provider, id: model.id, name: model.name ?? model.id, reasoning: model.reasoning,
                    thinkingLevels: info?.thinkingLevels ?? [], contextWindow: info?.context?.window ?? 0, configured: true,
                    serviceTiers: info?.serviceTiers ?? []
                )
        }
        let selectable = models.filter { $0.configured && !isHidden($0) }
        let settingsModel = ModelKey.of(provider: settings?.defaultProvider, model: settings?.defaultModel)
        let preferred = [newThread.model, settingsModel, daemonModel].compactMap(\.self)
        let chosen = preferred.lazy.compactMap(selectable.option).first
        return chosen ?? selectable.first(where: isFavorite) ?? selectable.first
    }

    func thinkingLevel(settings: Settings?) -> String? {
        if thread != nil {
            return info?.thinkingLevel
        }
        if let level = newThread.thinkingLevel ?? settings?.defaultThinkingLevel {
            return level
        }
        let levels = thinkingLevels(settings: settings)
        return levels.first { $0 == daemonThinkingLevel } ?? levels.first
    }

    func thinkingLevels(settings: Settings?) -> [String] {
        if thread != nil {
            return info?.thinkingLevels ?? []
        }
        return currentModel(settings: settings)?.thinkingLevels ?? []
    }

    private func send(_ draft: ComposerDraft, project: String?, delivery: Delivery, settings: Settings?) {
        let text = draft.promptText
        guard !text.isEmpty || !draft.images.isEmpty else { return }
        let prompt = PromptDraft(text: text, images: draft.images.map(\.attachment), files: draft.files)
        let typed = draft.text.trimmingCharacters(in: .whitespacesAndNewlines)
        if !typed.isEmpty {
            sentPrompts.append(typed)
        }
        let snapshot = draft.stashed
        let images = draft.images
        draft.clear()
        followsEnd = true
        endRequest += 1
        guard let thread else {
            if let focusedPending, let index = pendingIndex(focusedPending) {
                pendings[index].followUps.append(OutgoingShape(text: text, restore: snapshot, queued: true, steering: false))
                queued = pendings[index].queued
                return
            }
            let id = UUID().uuidString
            let model = currentModel(settings: settings)
            let options = ThreadSettings(
                provider: model?.provider,
                model: model?.id,
                thinkingLevel: thinkingLevel(settings: settings),
                worktree: newThread.worktreeChoice(settings: settings)
            )
            let fanOut = newThread.fanOutModels(available: models)
            if let tier = serviceTier(settings: settings) {
                pendingServiceTier[id] = tier
                for index in fanOut.indices.dropFirst() {
                    pendingServiceTier["\(id)#\(index)"] = tier
                }
            }
            let info = pendingInfo(id, project: project, title: typed.isEmpty ? text : typed, settings: settings)
            let start = PendingStart(
                draft: id, project: project, prompt: snapshot, request: prompt, options: options, fanOut: fanOut,
                entries: [Self.pendingEntry(text: text, images: images)], info: info
            )
            begin(start)
            newThread.threadStarted()
            launch(start)
            return
        }
        let steering = busy && (delivery == .steer || (delivery == .default && settings?.followUpBehavior == .steer))
        let shown = OutgoingShape(text: text, restore: snapshot, queued: busy, steering: steering)
        deliver(shown, to: thread, delivery: busy ? delivery : .default)
    }

    private func deliver(_ shown: OutgoingShape, to thread: String, delivery: Delivery) {
        var request = ""
        request = requests.issue { [weak self] outcome in
            guard case .failed(let message) = outcome else { return }
            self?.restoreFailedSend(request, thread: thread, message: message)
        }
        let message = OutgoingMessage(
            id: request, shape: shown, thumbnails: Self.thumbnails(shown.images), createdAt: Date.now.epochMillis,
            before: sentBefore(thread, text: shown.text)
        )
        outgoing[thread, default: []].append(message)
        let id = request
        core.run { $0.send(request: id, thread: thread, prompt: shown.request, delivery: delivery) }
    }

    private func sentBefore(_ thread: String, text: String) -> SentCount? {
        let focused = thread == self.thread
        if focused, loading || awaitingReset, !seeded.contains(thread) { return nil }
        let shown = focused
            ? (entries: entries, queued: queued)
            : (entries: transcripts[thread]?.entries ?? [], queued: transcripts[thread]?.queued ?? [])
        let ahead = outgoing[thread] ?? []
        return SentCount(of: text, in: Self.userTexts(shown.entries) + shown.queued.map(\.text) + ahead.map(\.text))
    }

    private static func userTexts(_ entries: [TimelineEntry]) -> [String] {
        entries.compactMap(\.item.kind.userText)
    }

    private func settleOutgoing() {
        guard let thread, outgoing[thread] != nil else { return }
        settleOutgoing(thread, in: Self.userTexts(entries) + queued.map(\.text), complete: false)
    }

    private func settleOutgoing(_ thread: String, in texts: [String], complete: Bool) {
        guard let pending = outgoing[thread] else { return }
        var ahead = texts
        var waiting: [OutgoingMessage] = []
        for var message in pending {
            let now = SentCount(of: message.text, in: texts)
            if let before = message.before, now.same > before.same || now.all > before.all {
                requests.settle(message.id)
                continue
            }
            if complete, message.before == nil {
                message.before = SentCount(of: message.text, in: ahead)
            }
            ahead.append(message.text)
            waiting.append(message)
        }
        guard complete || waiting.count != pending.count else { return }
        outgoing[thread] = waiting.isEmpty ? nil : waiting
    }

    private func restoreFailedSend(_ request: String, thread: String, message: String) {
        defer { onSendFailure?(message) }
        guard var pending = outgoing[thread], let index = pending.firstIndex(where: { $0.id == request }) else { return }
        let failed = pending.remove(at: index)
        outgoing[thread] = pending.isEmpty ? nil : pending
        composer(key: thread).append(failed.shape.restore)
        if thread == self.thread {
            focusRequest += 1
        }
    }

    private static let pendingItem = UInt64.max

    private static func pendingEntry(text: String, images: [ComposerImage]) -> TimelineEntry {
        let kind = ItemKind.user(text: text, images: UInt32(images.count), entry: nil, thumbnails: thumbnails(images))
        return TimelineEntry(item: Item(id: pendingItem, turn: 1, createdAt: Date.now.epochMillis, kind: kind))
    }

    private static func thumbnails(_ images: [ComposerImage]) -> [ImageThumbnail] {
        images.map { image in
            let size = ThumbnailCache.image(image.data)?.size ?? .zero
            return ImageThumbnail(mimeType: image.mimeType, data: image.data, width: UInt32(size.width), height: UInt32(size.height))
        }
    }

    private func pendingInfo(_ draft: String, project: String?, title: String, settings: Settings?) -> ThreadInfo {
        let model = currentModel(settings: settings)
        return ThreadInfo(
            thread: draft, project: project, title: String(Self.firstLine(title).prefix(80)), cwd: "",
            model: model.map { ModelRef(provider: $0.provider, id: $0.id, name: $0.name, reasoning: $0.reasoning) },
            thinkingLevel: thinkingLevel(settings: settings) ?? "", thinkingLevels: thinkingLevels(settings: settings),
            busy: true, runStartedAt: Date.now.epochMillis,
            compacting: false, retryAttempt: 0, queued: 0, context: nil, branch: nil, worktree: nil,
            serviceTier: serviceTier(settings: settings), serviceTiers: serviceTiers(settings: settings),
            computer: .unknown
        )
    }

    private func begin(_ start: PendingStart) {
        pendings.insert(start, at: 0)
        show(start)
        pendingsChanged?()
    }

    private func show(_ start: PendingStart) {
        park()
        thread = nil
        entries = start.entries
        rebuildRows()
        info = start.info
        queued = start.queued
        expandedFolds = []
        followsEnd = true
        scrollTop = nil
        focusedPending = start.draft
        keepTimeline(start.draft)
    }

    private func launch(_ start: PendingStart) {
        let (id, project, prompt, options, fanOut) = (start.draft, start.project, start.request, start.options, start.fanOut)
        if fanOut.count >= 2 {
            core.run { $0.startThreads(draft: id, project: project, prompt: prompt, settings: options, models: fanOut) }
        } else {
            core.run { $0.startThread(draft: id, project: project, prompt: prompt, settings: options) }
        }
    }

    private func composer(key: String) -> ComposerDraft {
        if let draft = drafts[key] {
            return draft
        }
        let draft = ComposerDraft()
        drafts[key] = draft
        return draft
    }

    private func rebuildRows() {
        let layout = TimelineLayout.rows(for: entries, expanded: expandedFolds)
        if !layout.elementsEqual(rows, by: { $0.same(as: $1) }) {
            rows = layout
        }
        let next = rows.enumerated().compactMap { index, row -> TimelineAnchor? in
            guard case .entry(let entry, _) = row, case .user(let text, _, _, _) = entry.item.kind else { return nil }
            return TimelineAnchor(id: entry.id, order: index, preview: Self.firstLine(text))
        }
        if next != anchors {
            anchors = next
        }
    }

    private static func firstLine(_ text: String) -> String {
        text.split(whereSeparator: \.isNewline).first.map(String.init) ?? text
    }

    private var outOfSync: String {
        "The transcript went out of sync; reopen the thread."
    }
}

struct TimelineAnchor: Identifiable, Equatable {
    let id: UInt64
    let order: Int
    let preview: String
}

struct Timeline: Identifiable, Equatable {
    let id: String
    let thread: String
}

struct ThreadScroll: Equatable {
    var followsEnd = true
    var top: UInt64?
}

struct PendingStart {
    enum Phase {
        case launching
        case failed(String)
        case started(thread: String)
    }

    let draft: String
    let project: String?
    let prompt: StashedPrompt
    let request: PromptDraft
    let options: ThreadSettings
    let fanOut: [ModelKey]
    let entries: [TimelineEntry]
    var info: ThreadInfo
    var followUps: [OutgoingShape] = []
    var phase = Phase.launching
    let at = Date.now

    var queued: [QueuedMessage] {
        followUps.map { QueuedMessage(id: $0.restore.id.uuidString, text: $0.text, steering: false, sending: true) }
    }

    var thread: String? {
        guard case .started(let thread) = phase else { return nil }
        return thread
    }

    var failure: String? {
        guard case .failed(let message) = phase else { return nil }
        return message
    }
}

struct OutgoingShape {
    let text: String
    let restore: StashedPrompt
    let queued: Bool
    let steering: Bool

    var images: [ComposerImage] { restore.images ?? [] }

    var request: PromptDraft {
        PromptDraft(text: text, images: images.map(\.attachment), files: restore.files)
    }
}

struct OutgoingMessage: Identifiable {
    let id: String
    let shape: OutgoingShape
    let thumbnails: [ImageThumbnail]
    let createdAt: Int64
    var before: SentCount?

    var text: String { shape.text }
    var queued: Bool { shape.queued }
}

struct SentCount {
    let same: Int
    let all: Int

    init(of text: String, in texts: [String]) {
        same = texts.filter { $0 == text }.count
        all = texts.count
    }
}

private struct CachedTranscript {
    let entries: [TimelineEntry]
    let rows: [TimelineRow]
    let anchors: [TimelineAnchor]
    let expandedFolds: Set<UInt64>
    let queued: [QueuedMessage]
    let scroll: ThreadScroll

    static var empty: CachedTranscript {
        CachedTranscript(entries: [], rows: [], anchors: [], expandedFolds: [], queued: [], scroll: ThreadScroll())
    }
}

@MainActor
@Observable
final class TimelineEntry: Identifiable {
    let id: UInt64
    fileprivate(set) var item: Item

    init(item: Item) {
        id = item.id
        self.item = item
    }
}

enum TimelineRow: Identifiable {
    case entry(TimelineEntry, hidesThinking: Bool)
    case tools([TimelineEntry])
    case fold(TimelineEntry, expanded: Bool)

    var id: UInt64 {
        switch self {
        case .entry(let entry, _): entry.id
        case .tools(let entries): entries.first?.id ?? 0
        case .fold(let entry, _): entry.id
        }
    }

    func same(as other: TimelineRow) -> Bool {
        switch (self, other) {
        case let (.entry(lhs, lhsHides), .entry(rhs, rhsHides)): lhs === rhs && lhsHides == rhsHides
        case let (.tools(lhs), .tools(rhs)): lhs.elementsEqual(rhs, by: ===)
        case let (.fold(lhs, lhsExpanded), .fold(rhs, rhsExpanded)): lhs === rhs && lhsExpanded == rhsExpanded
        default: false
        }
    }
}

enum TimelineLayout {
    @MainActor
    static func rows(for entries: [TimelineEntry], expanded: Set<UInt64>) -> [TimelineRow] {
        var hidden = Set<Int>()
        var hidesThinking = Set<Int>()
        var folds: [Int: Int] = [:]
        for (index, entry) in entries.enumerated() {
            guard case .turnSummary = entry.item.kind else { continue }
            let turn = entry.item.turn
            var members: [Int] = []
            var cursor = index - 1
            while cursor >= 0, entries[cursor].item.turn == turn {
                switch entries[cursor].item.kind {
                case .user, .turnSummary: cursor = -1
                case .assistant, .tool: members.append(cursor)
                case .notice, .compaction, .runReport: break
                }
                cursor -= 1
            }
            var answer = entries[(index + 1)...].firstIndex { candidate in
                guard candidate.item.turn == turn, case .assistant = candidate.item.kind else { return false }
                return true
            }
            if answer == nil, let last = members.first(where: { if case .assistant = entries[$0].item.kind { true } else { false } }) {
                answer = last
                members.removeAll { $0 == last }
            }
            guard let anchor = members.last else { continue }
            folds[anchor] = index
            guard !expanded.contains(entry.id) else { continue }
            hidden.formUnion(members)
            if let answer {
                hidesThinking.insert(answer)
            }
        }
        var rows: [TimelineRow] = []
        var group: [TimelineEntry] = []
        func flush() {
            if !group.isEmpty {
                rows.append(.tools(group))
                group = []
            }
        }
        for (index, entry) in entries.enumerated() {
            if let summary = folds[index] {
                flush()
                rows.append(.fold(entries[summary], expanded: expanded.contains(entries[summary].id)))
            }
            guard !hidden.contains(index) else { continue }
            switch entry.item.kind {
            case .turnSummary:
                continue
            case .tool:
                group.append(entry)
            case .user, .assistant, .notice, .compaction, .runReport:
                flush()
                rows.append(.entry(entry, hidesThinking: hidesThinking.contains(index)))
            }
        }
        flush()
        return rows
    }
}

extension ModelOption {
    var modelKey: ModelKey {
        ModelKey(provider: provider, model: id)
    }
}

extension ModelKey {
    static func of(provider: String?, model: String?) -> ModelKey? {
        guard let provider, let model else { return nil }
        return ModelKey(provider: provider, model: model)
    }
}

extension [ModelOption] {
    func option(_ key: ModelKey) -> ModelOption? {
        first { $0.modelKey == key }
    }
}

extension ItemKind {
    var userText: String? {
        guard case .user(let text, _, _, _) = self else { return nil }
        return text
    }

    var shape: Int {
        switch self {
        case .user: 0
        case .assistant: 1
        case .tool: 2
        case .turnSummary: 3
        case .notice: 4
        case .compaction: 5
        case .runReport: 6
        }
    }
}

@MainActor
@Observable
final class NewThreadOptions {
    var model: ModelKey?
    var thinkingLevel: String?
    var worktree: Bool?
    var branch = ""
    var base: String?
    var existingWorktree: String?
    var existingBranch: String?
    var serviceTier: String?
    var multiModel = false
    var fanOut: [ModelKey] = []
    var branchPickerOpen = false

    func usesWorktree(_ settings: Settings?) -> Bool {
        worktree ?? (settings?.newThreadWorkspace == .worktree)
    }

    func worktreeChoice(settings: Settings?) -> WorktreeChoice {
        if let existingWorktree {
            return .existing(path: existingWorktree)
        }
        let name = branch.trimmingCharacters(in: .whitespacesAndNewlines)
        if worktree == nil, name.isEmpty, base == nil {
            return .default
        }
        guard usesWorktree(settings) else { return .local }
        return .newWorktree(branch: name.isEmpty ? Self.generatedBranch() : name, base: base)
    }

    func isFanOut(_ model: ModelOption) -> Bool {
        fanOut.contains(model.modelKey)
    }

    func toggleFanOut(_ model: ModelOption) {
        let key = model.modelKey
        if let index = fanOut.firstIndex(of: key) {
            fanOut.remove(at: index)
        } else {
            fanOut.append(key)
        }
    }

    func fanOutModels(available: [ModelOption]) -> [ModelKey] {
        guard multiModel else { return [] }
        return fanOut.filter { key in available.contains { $0.modelKey == key && $0.configured } }
    }

    func chooseWorkspace(worktree: Bool) {
        existingWorktree = nil
        existingBranch = nil
        self.worktree = worktree
    }

    func projectChanged() {
        worktree = nil
        base = nil
        branch = ""
        existingWorktree = nil
        existingBranch = nil
        branchPickerOpen = false
    }

    func threadStarted() {
        existingWorktree = nil
        existingBranch = nil
        branch = ""
        multiModel = false
        fanOut = []
        branchPickerOpen = false
    }

    static func generatedBranch() -> String {
        "local-studio/" + UUID().uuidString.prefix(8).lowercased()
    }
}

extension NewThreadWorkspace {
    var title: String {
        switch self {
        case .local: "Local checkout"
        case .worktree: "New worktree"
        }
    }
}

struct ImageGallery: Identifiable {
    let id = UUID()
    let entry: String
    let thumbnails: [ImageThumbnail]
    var index: Int
    var blocks: [Int]?
}

@MainActor
@Observable
final class ComposerDraft {
    var text = ""
    var images: [ComposerImage] = []
    var files: [String] = []
    var contexts: [ComposerContext] = []

    var isEmpty: Bool {
        text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty && images.isEmpty && contexts.isEmpty
    }

    var promptText: String {
        let body = text.trimmingCharacters(in: .whitespacesAndNewlines)
        let blocks = contexts.map(\.promptBlock)
        return ([body] + blocks).filter { !$0.isEmpty }.joined(separator: "\n\n")
    }

    var stashed: StashedPrompt {
        StashedPrompt(text: text, files: files, contexts: contexts, images: images)
    }

    func append(_ prompt: StashedPrompt) {
        append(prompt.text)
        files += prompt.files.filter { !files.contains($0) }
        contexts += prompt.contexts
        images += prompt.images ?? []
    }

    func append(_ added: String) {
        guard !added.isEmpty else { return }
        text = text.isEmpty ? added : text + "\n" + added
    }

    func clear() {
        text = ""
        images = []
        files = []
        contexts = []
    }

    func attach(image data: Data, mimeType: String) {
        images.append(ComposerImage(mimeType: mimeType, data: data))
    }

    func attach(urls: [URL], project: String?) {
        for url in urls {
            if UTType(filenameExtension: url.pathExtension)?.conforms(to: .image) == true, let data = try? Data(contentsOf: url),
               let image = ComposerImage(file: data) {
                images.append(image)
                continue
            }
            let path = url.standardizedFileURL.path
            let relative = project.flatMap { root in
                path.hasPrefix(root + "/") ? String(path.dropFirst(root.count + 1)) : nil
            }
            let file = relative ?? path
            if !files.contains(file) {
                files.append(file)
            }
        }
    }
}

struct ComposerImage: Identifiable, Equatable, Codable {
    var id = UUID()
    let mimeType: String
    let data: Data

    var attachment: ImageAttachment {
        ImageAttachment(mimeType: mimeType, data: data)
    }
}

extension ComposerImage {
    private static let accepted: Set<String> = ["image/png", "image/jpeg", "image/gif", "image/webp"]
    private static let longestSide = 2_000

    init?(file data: Data) {
        guard let source = CGImageSourceCreateWithData(data as CFData, nil), let type = CGImageSourceGetType(source) else { return nil }
        if let mimeType = UTType(type as String)?.preferredMIMEType, Self.accepted.contains(mimeType) {
            self.init(mimeType: mimeType, data: data)
            return
        }
        let options: [CFString: Any] = [
            kCGImageSourceCreateThumbnailFromImageAlways: true,
            kCGImageSourceCreateThumbnailWithTransform: true,
            kCGImageSourceThumbnailMaxPixelSize: Self.longestSide,
        ]
        guard let image = CGImageSourceCreateThumbnailAtIndex(source, 0, options as CFDictionary) else { return nil }
        let opaque = [CGImageAlphaInfo.none, .noneSkipFirst, .noneSkipLast].contains(image.alphaInfo)
        let bitmap = NSBitmapImageRep(cgImage: image)
        let encoded = opaque
            ? bitmap.representation(using: .jpeg, properties: [.compressionFactor: 0.9])
            : bitmap.representation(using: .png, properties: [:])
        guard let encoded else { return nil }
        self.init(mimeType: opaque ? "image/jpeg" : "image/png", data: encoded)
    }
}

struct ComposerContext: Identifiable, Equatable, Codable {
    enum Kind: String, Codable {
        case pullRequest
        case terminal
        case text
    }

    var id = UUID()
    let kind: Kind
    let title: String
    let source: String
    let text: String

    var symbol: String {
        switch kind {
        case .pullRequest: "arrow.triangle.pull"
        case .terminal: "terminal"
        case .text: "text.alignleft"
        }
    }

    var promptBlock: String {
        "\(source):\n```\n\(text)\n```"
    }
}

private extension Date {
    var epochMillis: Int64 {
        Int64(timeIntervalSince1970 * 1000)
    }
}
