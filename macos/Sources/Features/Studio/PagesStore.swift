import Foundation
import LocalStudioKit
import Observation

enum LocalPendingKey: Hashable {
    case scan
    case deploy(String)
    case connect(String)
    case rename(String)
    case load(String)
    case stopRun(String, String)
    case unload(String, UInt16)
    case registry
    case inspect(String)
    case download(String)
    case previewShare(String, UInt16)
    case share(String, UInt16)
    case optimize(String, UInt16)
}

struct OptimizerRun {
    let thread: String
    let controller: String
    let port: UInt16
    var outcome: OptimizeOutcome?
}

struct KeybindingIndex {
    private let byCommand: [String: Keybinding]
    private var byChord: [String: [Keybinding]] = [:]

    init(_ bindings: [Keybinding] = []) {
        byCommand = Dictionary(bindings.map { ($0.command, $0) }, uniquingKeysWith: { first, _ in first })
        for binding in bindings {
            if let chord = binding.shortcut {
                byChord[chord, default: []].append(binding)
            }
        }
    }

    func binding(_ command: String) -> Keybinding? {
        byCommand[command]
    }

    func sharing(_ chord: String) -> [Keybinding] {
        byChord[chord] ?? []
    }
}

@MainActor
@Observable
final class PagesStore {
    private(set) var archived: [ThreadRow] = []
    private(set) var archiveLoaded = false
    private(set) var usage: UsageReport?
    private(set) var usagePeriod: UsagePeriod = .week
    private(set) var usageError: String?
    private var usageRequest: String?
    private(set) var local: LocalSnapshot?
    private(set) var localError: String?
    private(set) var localActionError: String?
    private var localPending: [String: LocalPendingKey] = [:]
    private(set) var localDashboard: LocalDashboard?
    private(set) var providers: [ProviderStatus] = []
    private(set) var engines: [LocalEngine] = []
    private(set) var providerErrors: [String] = []
    private(set) var providersLoaded = false
    private var providerPending: Set<String> = []
    private(set) var providerActionError: String?
    private(set) var settings: Settings?
    private(set) var keybindings: [Keybinding] = []
    private(set) var keybindingIndex = KeybindingIndex()
    private(set) var pullsProject: String?
    private(set) var pullsRequest: String?
    private(set) var pullsError: String?
    private(set) var pullDetailNumber: UInt64?
    private(set) var pullDetailRequest: String?
    private(set) var pullDetailError: String?
    private(set) var distills: [DistillState] = []
    private var optimizerBundled = false
    private var optimizerRuns: [OptimizerRun] = []
    private(set) var remote: RemoteState?
    private(set) var remoteActionError: String?
    private(set) var pairing: Pairing?
    private(set) var pairedPhone: String?
    private var phonesBeforePairing: Set<String>?

    @ObservationIgnored var openThread: (String) -> Void = { _ in }
    @ObservationIgnored var onOptimizeFailure: (String) -> Void = { _ in }
    @ObservationIgnored private let core: CoreHandle
    @ObservationIgnored private let requests: RequestCenter
    @ObservationIgnored private var localRequest: String?
    @ObservationIgnored private var dashboardTarget: String?
    @ObservationIgnored private var discoveries: [String: (DiscoveryOutcome) -> Void] = [:]
    @ObservationIgnored private var skillStarts: Set<String> = []

    init(core: CoreHandle, requests: RequestCenter) {
        self.core = core
        self.requests = requests
    }

    var usageLoading: Bool {
        usageRequest != nil
    }

    private static let notConnected = "Local Studio is not connected to the agent daemon."

    private var live: Bool {
        core.studio != nil
    }

    private func issue(onFailure: @escaping (PagesStore, String) -> Void) -> String {
        requests.issue { [weak self] outcome in
            guard let self, case .failed(let message) = outcome else { return }
            onFailure(self, message)
        }
    }

    func setArchived(_ threads: [ThreadRow]) {
        archived = threads
        archiveLoaded = true
    }

    func setUsage(request: String, report: UsageReport) {
        if request == usageRequest {
            usageRequest = nil
            usageError = nil
        }
        guard report.period == usagePeriod else { return }
        usage = report
    }

    func setLocal(request: String, snapshot: LocalSnapshot) {
        local = snapshot
        localPending[request] = nil
        guard request == localRequest else { return }
        localRequest = nil
        localError = nil
    }

    func setLocalDashboard(_ dashboard: LocalDashboard) {
        guard dashboardTarget == nil || dashboard.controller == dashboardTarget, dashboard != localDashboard else { return }
        localDashboard = dashboard
    }

    func watchLocalDashboard(_ controller: String?) {
        guard controller != dashboardTarget else { return }
        dashboardTarget = controller
        if let controller, localDashboard?.controller != controller {
            localDashboard = nil
        }
        core.run { $0.watchLocalDashboard(controller: controller) }
    }

    func setProviders(_ providers: [ProviderStatus], engines: [LocalEngine], errors: [String]) {
        self.providers = providers
        self.engines = engines
        providerErrors = errors
        providersLoaded = true
    }

    func discovered(request: String, baseUrl: String, models: [ProviderModel]) {
        discoveries.removeValue(forKey: request)?(.models(baseUrl: baseUrl, models: models))
    }

    func discoverModels(baseUrl: String, api: ProviderApi, key: String?, provider: String?, finished: @escaping (DiscoveryOutcome) -> Void) {
        guard live else {
            finished(.failed(Self.notConnected))
            return
        }
        var request = ""
        request = issue { pages, message in
            pages.discoveries.removeValue(forKey: request)?(.failed(message))
        }
        discoveries[request] = finished
        core.run { $0.discoverProviderModels(request: request, baseUrl: baseUrl, api: api, key: key, provider: provider) }
    }

    func addCustomProvider(_ provider: CustomProvider, finished: @escaping (RequestOutcome) -> Void) {
        providerAction("add", finished: finished) { $0.addCustomProvider(request: $1, provider: provider) }
    }

    func updateCustomProvider(_ id: String, _ provider: CustomProvider, finished: @escaping (RequestOutcome) -> Void) {
        providerAction(id, finished: finished) { $0.updateCustomProvider(request: $1, id: id, provider: provider) }
    }

    func removeCustomProvider(_ id: String) {
        providerAction(id) { $0.removeCustomProvider(request: $1, id: id) }
    }

    func refreshProviderModels(_ id: String) {
        providerAction(id) { $0.refreshProviderModels(request: $1, id: id) }
    }

    func setProviderKey(_ provider: String, key: String?) {
        providerAction(provider) { $0.setProviderKey(request: $1, provider: provider, key: key) }
    }

    func useLocalEngine(_ engine: LocalEngine) {
        providerAction(engine.id) { $0.useLocalEngine(request: $1, engine: engine.id) }
    }

    func isProviderPending(_ id: String) -> Bool {
        providerPending.contains(id)
    }

    func dismissProviderActionError() {
        providerActionError = nil
    }

    private func providerAction(_ id: String, finished: ((RequestOutcome) -> Void)? = nil, _ call: @escaping (Studio, String) -> Void) {
        let report: (RequestOutcome) -> Void = finished ?? { [weak self] outcome in
            if case .failed(let message) = outcome {
                self?.providerActionError = message
            }
        }
        guard live else {
            report(.failed(Self.notConnected))
            return
        }
        providerActionError = nil
        providerPending.insert(id)
        let request = requests.issue { [weak self] outcome in
            self?.providerPending.remove(id)
            report(outcome)
        }
        core.run { call($0, request) }
    }

    func setSettings(_ settings: Settings) {
        self.settings = settings
        ThemeStore.shared.apply(settings)
        SnapShotService.shared.update(settings: settings, keybindings: keybindings)
    }

    func setKeybindings(_ bindings: [Keybinding]) {
        keybindings = bindings
        keybindingIndex = KeybindingIndex(bindings)
        SnapShotService.shared.update(settings: settings, keybindings: bindings)
    }

    private(set) var daemon: (socket: String, version: String?, pid: UInt32?)?

    func setDaemon(socket: String, version: String?, pid: UInt32?) {
        daemon = (socket, version, pid)
    }

    func update(_ change: (inout Settings) -> Void) {
        guard var next = settings else { return }
        change(&next)
        guard next != settings else { return }
        settings = next
        ThemeStore.shared.apply(next)
        core.run { $0.updateSettings(settings: next) }
    }

    func setKeybinding(_ command: String, shortcut: String?) {
        core.run { $0.setKeybinding(command: command, shortcut: shortcut) }
    }

    func loadProviders() {
        core.run { $0.loadProviders() }
    }

    func setFavorite(provider: String, model: String, favorite: Bool) {
        core.run { $0.setFavoriteModel(provider: provider, model: model, favorite: favorite) }
    }

    func loadArchived() {
        core.run { $0.listArchived(request: requests.issue()) }
    }

    func unarchive(_ thread: String) {
        archived.removeAll { $0.id == thread }
        core.run { $0.setArchived(thread: thread, archived: false) }
        loadArchived()
    }

    func deleteArchived(_ thread: String) {
        archived.removeAll { $0.id == thread }
        core.run { $0.deleteThread(thread: thread) }
        loadArchived()
    }

    func loadUsage(_ period: UsagePeriod) {
        if period != usagePeriod {
            usagePeriod = period
            usage = nil
        }
        core.run { studio in
            usageError = nil
            let request = issue { pages, message in
                pages.usageRequest = nil
                pages.usageError = message
            }
            usageRequest = request
            studio.loadUsage(request: request, period: period)
        }
    }

    func refreshLocal() {
        guard localRequest == nil else { return }
        core.run { studio in
            let request = issue { pages, message in
                pages.localRequest = nil
                pages.localError = message
            }
            localRequest = request
            studio.localSnapshot(request: request)
        }
    }

    private func localRequest(_ key: LocalPendingKey, onOutcome: @escaping (PagesStore, String, RequestOutcome) -> Void = { _, _, _ in }) -> String {
        localActionError = nil
        var request = ""
        request = requests.issue { [weak self] outcome in
            guard let self else { return }
            localPending[request] = nil
            if case .failed(let message) = outcome {
                localActionError = message
            }
            onOutcome(self, request, outcome)
        }
        localPending[request] = key
        return request
    }

    func perform(_ action: LocalAction, pending key: LocalPendingKey) {
        core.run { $0.localAction(request: localRequest(key), action: action) }
    }

    func isPending(_ key: LocalPendingKey) -> Bool {
        localPending.values.contains(key)
    }

    func dismissLocalActionError() {
        localActionError = nil
    }

    func loadPullRequests(project: String) {
        if project != pullsProject {
            pullDetailNumber = nil
            pullDetailRequest = nil
            pullDetailError = nil
        }
        pullsProject = project
        core.run { studio in
            pullsError = nil
            var request = ""
            request = issue { pages, message in
                guard request == pages.pullsRequest else { return }
                pages.pullsError = message
            }
            pullsRequest = request
            studio.listPullRequests(request: request, project: project)
        }
    }

    func showPullRequests(project: String, request: String) {
        pullsProject = project
        pullsRequest = request
    }

    func loadPullRequest(project: String, number: UInt64) {
        pullDetailNumber = number
        pullDetailError = nil
        core.run { studio in
            var request = ""
            request = issue { pages, message in
                guard request == pages.pullDetailRequest else { return }
                pages.pullDetailError = message
            }
            pullDetailRequest = request
            studio.loadPullRequest(request: request, project: project, number: number)
        }
    }

    func showPullRequest(number: UInt64, request: String) {
        pullDetailNumber = number
        pullDetailRequest = request
    }

    func setHiddenModel(provider: String, model: String, hidden: Bool) {
        core.run { $0.setHiddenModel(provider: provider, model: model, hidden: hidden) }
    }

    func cleanupWorktrees(_ finished: @escaping (RequestOutcome) -> Void) {
        let request = requests.issue(onOutcome: finished)
        core.run { $0.cleanupWorktrees(request: request) }
    }

    var pairingShown: Bool {
        phonesBeforePairing != nil
    }

    func setRemote(_ state: RemoteState) {
        remote = state
        guard let known = phonesBeforePairing, let phone = state.devices.first(where: { !known.contains($0.id) }) else { return }
        phonesBeforePairing = nil
        pairedPhone = phone.name
    }

    func setPairing(_ pairing: Pairing) {
        self.pairing = pairing
        phonesBeforePairing = Set(remote?.devices.map(\.id) ?? [])
    }

    func endPairing() {
        phonesBeforePairing = nil
    }

    func setRemoteAccess(_ on: Bool) {
        remoteAction { $0.setRemoteAccess(request: $1, on: on) }
    }

    func pairDevice() {
        remoteAction { $0.pairDevice(request: $1) }
    }

    func removeDevice(_ id: String) {
        remoteAction { $0.removeDevice(request: $1, device: id) }
    }

    func setRemoteTunnel(_ tunnel: RemoteTunnel?, finished: @escaping (RequestOutcome) -> Void) {
        let request = requests.issue(onOutcome: finished)
        core.run { $0.setRemoteTunnel(request: request, tunnel: tunnel) }
    }

    private func remoteAction(_ call: (Studio, String) -> Void) {
        remoteActionError = nil
        pairedPhone = nil
        let request = issue { pages, message in
            pages.remoteActionError = message
        }
        core.run { call($0, request) }
    }

    func setDistills(_ distills: [DistillState]) {
        self.distills = distills
    }

    func setOptimizer(bundled: Bool) {
        optimizerBundled = bundled
    }

    func setOptimization(thread: String, outcome: OptimizeOutcome) {
        guard let index = optimizerRuns.lastIndex(where: { $0.thread == thread }) else { return }
        optimizerRuns[index].outcome = outcome
    }

    func startsSkill(_ draft: String) -> Bool {
        skillStarts.contains(draft)
    }

    func distillSkill(_ distill: DistillRequest, finished: @escaping (RequestOutcome) -> Void) {
        guard live else {
            finished(.failed(Self.notConnected))
            return
        }
        var request = ""
        request = requests.issue { [weak self] outcome in
            self?.skillStarts.remove(request)
            finished(outcome)
        }
        skillStarts.insert(request)
        core.run { $0.distillSkill(request: request, distill: distill) }
    }

    func cancelDistill(_ id: String) {
        core.run { $0.cancelDistill(id: id) }
    }

    func forgetDistill(_ id: String) {
        distills.removeAll { $0.id == id }
        core.run { $0.forgetDistill(id: id) }
    }

    func optimizer(_ controller: LocalController, _ endpoint: LocalEndpoint) -> OptimizerAvailability {
        optimizerAvailability(
            bundled: optimizerBundled, localController: controller.local, state: endpoint.state, hasModel: !endpoint.models.isEmpty
        )
    }

    func optimizerRun(controller: String, port: UInt16) -> OptimizerRun? {
        optimizerRuns.last { $0.controller == controller && $0.port == port }
    }

    func optimize(_ target: OptimizeTarget) {
        core.run { studio in
            let request = localRequest(.optimize(target.controller, target.port)) { pages, request, outcome in
                pages.skillStarts.remove(request)
                switch outcome {
                case .done(let thread):
                    pages.optimizerRuns.append(OptimizerRun(thread: thread, controller: target.controller, port: target.port))
                    pages.openThread(thread)
                case .failed(let message):
                    pages.onOptimizeFailure("The optimizer could not start: \(message)")
                }
            }
            skillStarts.insert(request)
            studio.optimizeInference(request: request, target: target)
        }
    }
}

enum DiscoveryOutcome {
    case models(baseUrl: String, models: [ProviderModel])
    case failed(String)
}
