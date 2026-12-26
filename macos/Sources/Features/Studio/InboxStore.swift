import Foundation
import LocalStudioKit
import Observation

struct InboxSections: Equatable {
    private let rows: [Shelf: [ThreadRow]]

    init(_ rows: [ThreadRow] = []) {
        self.rows = Dictionary(grouping: rows, by: \.shelf)
    }

    var pinned: [ThreadRow] { rows[.pinned, default: []] }
    var active: [ThreadRow] { rows[.active, default: []] }
    var working: [ThreadRow] { rows[.working, default: []] }
    var snoozed: [ThreadRow] { rows[.snoozed, default: []] }
    var settled: [ThreadRow] { rows[.settled, default: []] }

    var isEmpty: Bool {
        rows.isEmpty
    }

    subscript(shelf: InboxShelf) -> [ThreadRow] {
        switch shelf {
        case .working: working
        case .snoozed: snoozed
        case .settled: settled
        }
    }
}

enum InboxShelf: String, CaseIterable {
    case working
    case snoozed
    case settled

    var title: String {
        switch self {
        case .working: "Working"
        case .snoozed: "Snoozed"
        case .settled: "Settled"
        }
    }
}

enum InboxChange: Equatable {
    case pinned(Bool)
    case settled(Bool)
    case archived(Bool)
    case snoozed(until: Int64?)
    case restoredSnooze([String: Int64?])
    case unread(Bool)

    func apply(to studio: Studio, thread: String) {
        switch self {
        case .pinned(let value): studio.setPinned(thread: thread, pinned: value)
        case .settled(let value): studio.setSettled(thread: thread, settled: value)
        case .archived(let value): studio.setArchived(thread: thread, archived: value)
        case .snoozed(let until): studio.snooze(thread: thread, until: until)
        case .restoredSnooze(let previous): studio.snooze(thread: thread, until: previous[thread] ?? nil)
        case .unread(let value): studio.markUnread(thread: thread, unread: value)
        }
    }
}

struct InboxUndo: Equatable {
    let label: String
    let threads: [String]
    let revert: InboxChange
}

struct InboxSearchEntry: Identifiable, Equatable {
    let id: String
    let title: String
    let project: String?
    let branch: String?
    let snippet: String?
    let updatedAt: Int64?
}

struct FanOutPosition: Equatable {
    let index: Int
    let count: Int
}

@MainActor
@Observable
final class InboxStore {
    static let settledPage = 10

    private(set) var projects: [Project] = []
    private(set) var threads: [ThreadRow] = []
    private(set) var sections = InboxSections()
    private(set) var visibleOrder: [String] = []
    private(set) var threadSearch: [ThreadSearchHit] = []
    private(set) var currentProject: String? {
        didSet { if currentProject != oldValue { projectChanged?() } }
    }
    private(set) var undo: InboxUndo?
    private(set) var receivedThreads = false
    private(set) var receivedProjects = false

    private(set) var searchEntries: [InboxSearchEntry] = []
    private(set) var searchingMessages = false

    var query = "" {
        didSet {
            guard query != oldValue else { return }
            search = nil
            threadSearch = []
            searchingMessages = !trimmedQuery.isEmpty
            rebuild()
        }
    }
    var projectFilter: String? {
        didSet { if projectFilter != oldValue { rebuild() } }
    }
    var collapsed: Set<InboxShelf> = [] {
        didSet { if collapsed != oldValue { rebuildOrder() } }
    }
    var settledLimit = InboxStore.settledPage {
        didSet { if settledLimit != oldValue { rebuildOrder() } }
    }
    var selection: Set<String> = []
    var selectionAnchor: String?
    var renaming: String?

    let shell = ShellState()
    let commands = CommandRouter()
    @ObservationIgnored let notifier = Notifier()
    @ObservationIgnored var projectChanged: (() -> Void)?

    @ObservationIgnored private let core: CoreHandle
    @ObservationIgnored private let requests: RequestCenter
    @ObservationIgnored private var projectChosen = false
    private var index: [String: ThreadRow] = [:]
    @ObservationIgnored private var titleMatches: [ThreadRow] = []
    @ObservationIgnored private var search: (request: String, query: String)?
    @ObservationIgnored private(set) var threadsRevision = 0
    @ObservationIgnored private var pendingRows: [ThreadRow] = []
    private var pendingIndex: [String: ThreadRow] = [:]
    @ObservationIgnored private var aliases: [String: String] = [:]

    init(core: CoreHandle, requests: RequestCenter) {
        self.core = core
        self.requests = requests
    }

    func setProjects(_ projects: [Project]) {
        receivedProjects = true
        self.projects = projects
        if let filter = projectFilter, !projects.contains(where: { $0.id == filter }) {
            projectFilter = nil
        }
        if let current = currentProject, projects.contains(where: { $0.id == current }) { return }
        if currentProject == nil, projectChosen { return }
        currentProject = projects.first?.id
    }

    func renameProject(_ project: String, to name: String) {
        let trimmed = name.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty, self.project(project)?.name != trimmed else { return }
        core.run { $0.renameProject(project: project, name: trimmed) }
    }

    func setProjectIcon(_ project: String, _ icon: String?) {
        let value = icon?.trimmingCharacters(in: .whitespacesAndNewlines)
        core.run { $0.setProjectIcon(project: project, icon: value?.isEmpty == true ? nil : value) }
    }

    private(set) var projectScripts: [String: [ProjectScript]] = [:]
    private var lastScripts: [String: String] = [:]
    private(set) var projectSettings: [String: (settings: ProjectSettings, effective: Settings)] = [:]
    private(set) var fanOut: [String: FanOutPosition] = [:]
    private(set) var computer: [String: ComputerUse] = [:]
    private(set) var computerBar: String?
    private(set) var computerSwitch: Bool?

    var searchRequest: String? {
        search?.request
    }

    private var trimmedQuery: String {
        query.trimmingCharacters(in: .whitespacesAndNewlines)
    }

    func setProjectScripts(project: String, scripts: [ProjectScript]) {
        projectScripts[project] = scripts
    }

    func lastScript(_ project: String) -> String? {
        lastScripts[project] ?? UserDefaults.standard.string(forKey: Self.lastScriptKey(project))
    }

    func setLastScript(_ script: String, in project: String) {
        lastScripts[project] = script
        UserDefaults.standard.set(script, forKey: Self.lastScriptKey(project))
    }

    private static func lastScriptKey(_ project: String) -> String {
        "lastProjectScript.\(project)"
    }

    func setProjectSettings(project: String, settings: ProjectSettings, effective: Settings) {
        projectSettings[project] = (settings, effective)
    }

    func setThreadSearch(hits: [ThreadSearchHit]) {
        threadSearch = hits
        searchingMessages = false
        rebuildSearch()
        rebuildOrder()
    }

    func searchMessages() {
        let needle = trimmedQuery
        guard !needle.isEmpty else {
            search = nil
            searchingMessages = false
            return
        }
        guard search?.query != needle else { return }
        if let replaced = search?.request {
            requests.settle(replaced)
        }
        let request = requests.issue { [weak self] outcome in
            if case .failed = outcome { self?.searchingMessages = false }
        }
        search = (request, needle)
        searchingMessages = true
        core.run { $0.searchThreads(request: request, query: needle, limit: 40) }
    }

    func movePinned(_ id: String, before target: String?) {
        guard id != target else { return }
        var order = threads.filter { $0.shelf == .pinned }.map(\.id)
        let wasPinned = order.contains(id)
        order.removeAll { $0 == id }
        order.insert(id, at: target.flatMap { order.firstIndex(of: $0) } ?? order.endIndex)
        var local = threads.filter { $0.id != id }
        if var moved = index[id] {
            moved.pinned = true
            moved.shelf = .pinned
            local.append(moved)
        }
        let rank = Dictionary(order.enumerated().map { ($1, $0) }, uniquingKeysWith: { first, _ in first })
        apply(local.sorted { (rank[$0.id] ?? .max) < (rank[$1.id] ?? .max) })
        core.run { studio in
            if !wasPinned { studio.setPinned(thread: id, pinned: true) }
            studio.reorderPinned(threads: order)
        }
    }

    func setAutoSettle(_ id: String, _ enabled: Bool) {
        core.run { $0.setAutoSettle(thread: id, enabled: enabled) }
    }

    func regenerateTitles(_ ids: [String]) {
        core.run { studio in ids.forEach { studio.regenerateTitle(thread: $0) } }
    }

    func setThreads(_ threads: [ThreadRow]) {
        receivedThreads = true
        threadsRevision += 1
        apply(threads)
    }

    private func apply(_ threads: [ThreadRow]) {
        self.threads = threads
        index = Dictionary(threads.map { ($0.id, $0) }, uniquingKeysWith: { first, _ in first })
        selection.formIntersection(index.keys)
        var positions: [String: FanOutPosition] = [:]
        for (group, members) in Dictionary(grouping: threads, by: \.fanOut) where group != nil && members.count > 1 {
            for (offset, row) in members.sorted(by: { $0.id < $1.id }).enumerated() {
                positions[row.id] = FanOutPosition(index: offset + 1, count: members.count)
            }
        }
        if positions != fanOut { fanOut = positions }
        rebuild()
    }

    func restart(_ id: String) {
        core.run { $0.restartThread(thread: id) }
    }

    func loadProjectSettings(_ project: String) {
        core.run { $0.loadProjectSettings(project: project) }
    }

    func updateProjectSettings(_ project: String, _ settings: ProjectSettings) {
        core.run { $0.updateProjectSettings(project: project, settings: settings) }
    }

    func saveProjectScripts(_ project: String, _ scripts: [ProjectScript]) {
        core.run { $0.setProjectScripts(project: project, scripts: scripts) }
    }

    func importProjectScripts(_ project: String, done: @escaping (RequestOutcome) -> Void) {
        let request = requests.issue(onOutcome: done)
        core.run { $0.importProjectScripts(request: request, project: project) }
    }

    func cloneProject(url: String, parent: String, done: @escaping (RequestOutcome) -> Void) {
        let request = requests.issue(onOutcome: done)
        core.run { $0.cloneProject(request: request, url: url, parentDir: parent) }
    }

    func notify(thread: String, kind: NotificationKind, title: String, body: String) {
        notifier.deliver(thread: thread, kind: kind, title: title, body: body)
    }

    func setComputerUse(thread: String, state: ComputerUse) {
        computer[thread] = state
    }

    var driving: (thread: String, state: ComputerUse)? {
        guard let thread = computerBar, let state = computer[thread] else { return nil }
        return (thread, state)
    }

    func setComputerBar(_ thread: String?) {
        computerBar = thread
    }

    func setComputerSwitch(_ on: Bool) {
        computerSwitch = on
    }

    func computerLabel(_ thread: String) -> String? {
        guard case .driving(_, let label, _, _) = computer[thread] else { return nil }
        return label
    }

    func thread(_ id: String?) -> ThreadRow? {
        id.flatMap { index[$0] ?? pendingIndex[$0] }
    }

    func isPending(_ id: String) -> Bool {
        pendingIndex[id] != nil
    }

    func key(_ id: String) -> String {
        aliases[id] ?? id
    }

    func setPending(_ rows: [ThreadRow], aliases: [String: String], workingSection: Bool) {
        let shelved = rows.map { row in
            var row = row
            row.shelf = row.status == .working && workingSection ? .working : .active
            return row
        }
        self.aliases = aliases
        guard shelved != pendingRows else { return }
        pendingRows = shelved
        pendingIndex = Dictionary(shelved.map { ($0.id, $0) }, uniquingKeysWith: { first, _ in first })
        rebuild()
    }

    func project(_ id: String?) -> Project? {
        projects.first { $0.id == id }
    }

    func projectName(_ id: String?) -> String {
        project(id)?.name ?? "No project"
    }

    func selectProject(_ project: String?) {
        projectChosen = true
        currentProject = project
    }

    func addProject(path: String) {
        core.run { $0.addProject(path: path) }
        selectProject(path)
    }

    func removeProject(_ project: String) {
        core.run { $0.removeProject(project: project) }
    }

    func setPinned(_ ids: [String], _ pinned: Bool) {
        commit(ids.filter { index[$0]?.pinned != pinned }, .pinned(pinned), pinned ? "Pinned" : "Unpinned", revert: .pinned(!pinned))
    }

    func setSettled(_ ids: [String], _ settled: Bool) {
        commit(ids.filter { (index[$0]?.shelf == .settled) != settled }, .settled(settled), settled ? "Settled" : "Un-settled", revert: .settled(!settled))
    }

    func snooze(_ ids: [String], until: Int64?) {
        let previous = Dictionary(ids.map { ($0, index[$0]?.snoozedUntil) }, uniquingKeysWith: { first, _ in first })
        commit(ids, .snoozed(until: until), until == nil ? "Woke" : "Snoozed", revert: .restoredSnooze(previous))
    }

    func markUnread(_ ids: [String], _ unread: Bool) {
        commit(ids, .unread(unread), unread ? "Marked unread" : "Marked read", revert: .unread(!unread))
    }

    func setArchived(_ ids: [String], _ archived: Bool) {
        selection.subtract(ids)
        commit(ids, .archived(archived), archived ? "Archived" : "Unarchived", revert: .archived(!archived))
    }

    func delete(_ ids: [String]) {
        guard !ids.isEmpty else { return }
        core.run { studio in ids.forEach { studio.deleteThread(thread: $0) } }
        selection.subtract(ids)
        undo = nil
    }

    func rename(_ id: String, to title: String) {
        renaming = nil
        let trimmed = title.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty, index[id]?.title != trimmed else { return }
        core.run { $0.renameThread(thread: id, title: trimmed) }
    }

    func performUndo() {
        guard let undo else { return }
        self.undo = nil
        send(undo.revert, to: undo.threads)
    }

    func dismissUndo() {
        undo = nil
    }

    func toggleShelf(_ shelf: InboxShelf) {
        collapsed.formSymmetricDifference([shelf])
    }

    func showMoreSettled() {
        settledLimit += Self.settledPage
    }

    func expandedRows(_ shelf: InboxShelf) -> [ThreadRow] {
        Array(sections[shelf].prefix(shelf == .settled ? settledLimit : .max))
    }

    func neighbor(of id: String?, offset: Int) -> String? {
        guard let id, let position = visibleOrder.firstIndex(of: id) else {
            return offset > 0 ? visibleOrder.first : visibleOrder.last
        }
        return visibleThread(at: position + offset)
    }

    func jumpTarget(_ number: Int) -> String? {
        visibleThread(at: number - 1)
    }

    private func visibleThread(at position: Int) -> String? {
        visibleOrder.indices.contains(position) ? visibleOrder[position] : nil
    }

    func extendSelection(to id: String) {
        guard let anchor = selectionAnchor ?? selection.first,
              let from = visibleOrder.firstIndex(of: anchor),
              let to = visibleOrder.firstIndex(of: id) else {
            selection = [id]
            selectionAnchor = id
            return
        }
        selection = Set(visibleOrder[min(from, to)...max(from, to)])
    }

    func toggleSelection(_ id: String, focused: String?) {
        if selection.isEmpty, let focused, focused != id, index[focused] != nil {
            selection.insert(focused)
        }
        selection.formSymmetricDifference([id])
        selectionAnchor = id
    }

    func clearSelection() {
        selection = []
        selectionAnchor = nil
    }

    func targets(for id: String) -> [String] {
        selection.count > 1 && selection.contains(id) ? visibleOrder.filter { selection.contains($0) } : [id]
    }

    private func send(_ change: InboxChange, to ids: [String]) {
        core.run { studio in ids.forEach { change.apply(to: studio, thread: $0) } }
    }

    private func commit(_ ids: [String], _ change: InboxChange, _ label: String, revert: InboxChange) {
        guard !ids.isEmpty else { return }
        send(change, to: ids)
        let noun = ids.count == 1 ? "thread" : "\(ids.count) threads"
        undo = InboxUndo(label: "\(label) \(noun)", threads: ids, revert: revert)
    }

    private func passesFilter(_ project: String?) -> Bool {
        projectFilter.map { project == $0 } ?? true
    }

    private func rebuild() {
        let next = InboxSections((pendingRows + threads).filter { passesFilter($0.project) })
        if next != sections {
            sections = next
        }
        let needle = trimmedQuery
        titleMatches = needle.isEmpty ? [] : threads.filter { row in
            passesFilter(row.project)
                && (row.title.localizedCaseInsensitiveContains(needle)
                    || projectName(row.project).localizedCaseInsensitiveContains(needle)
                    || (row.branch?.localizedCaseInsensitiveContains(needle) ?? false))
        }
        rebuildSearch()
        rebuildOrder()
    }

    private func rebuildSearch() {
        let hits = threadSearch
        let snippets = Dictionary(hits.map { ($0.thread, $0.snippet) }, uniquingKeysWith: { first, _ in first })
        var entries = titleMatches.map { row in
            InboxSearchEntry(id: row.id, title: row.title, project: row.project, branch: row.branch, snippet: snippets[row.id], updatedAt: row.updatedAt)
        }
        let titled = Set(entries.map(\.id))
        for hit in hits where !titled.contains(hit.thread) && passesFilter(hit.project) {
            let row = index[hit.thread]
            entries.append(InboxSearchEntry(id: hit.thread, title: hit.title, project: hit.project, branch: row?.branch, snippet: hit.snippet, updatedAt: row?.updatedAt))
        }
        if entries != searchEntries {
            searchEntries = entries
        }
    }

    private func rebuildOrder() {
        let order: [String] = if trimmedQuery.isEmpty {
            sections.pinned.map(\.id) + sections.active.map(\.id)
                + InboxShelf.allCases.filter { !collapsed.contains($0) }.flatMap { expandedRows($0).map(\.id) }
        } else {
            searchEntries.map(\.id)
        }
        if order != visibleOrder {
            visibleOrder = order
        }
    }
}

extension ThreadRow {
    var pinVerb: String { pinned ? "Unpin" : "Pin" }
    var settleVerb: String { shelf == .settled ? "Un-settle" : "Settle" }
    var readToggleTitle: String { unread ? "Mark as Read" : "Mark as Unread" }
    var archivable: Bool { status != .working }
}
