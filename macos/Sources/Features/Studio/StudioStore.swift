import Combine
import Foundation
import LocalStudioKit
import Observation

@MainActor
@Observable
final class StudioStore {
    private(set) var connection: Connection = .connecting
    private(set) var notice: StudioNotice?
    private(set) var kernel: KernelState?
    var kernelNoticeHidden = false
    private(set) var daemonMismatch: DaemonMismatch?

    let inbox: InboxStore
    let conversation: ConversationStore
    let workspace: WorkspaceStore
    let pages: PagesStore

    @ObservationIgnored let core = CoreHandle()
    @ObservationIgnored let requests = RequestCenter()
    @ObservationIgnored let didTick = PassthroughSubject<Void, Never>()
    @ObservationIgnored private(set) var ticks = 0
    @ObservationIgnored private(set) var appliedUpdates = 0
    @ObservationIgnored private let launch: DaemonLaunch?
    @ObservationIgnored private let controllerMain: String?
    @ObservationIgnored private let optimizerSkill: String?
    @ObservationIgnored private var pump: UpdatePump?

    init(launch: DaemonLaunch?, controllerMain: String? = nil, optimizerSkill: String? = nil) {
        self.launch = launch
        self.controllerMain = controllerMain
        self.optimizerSkill = optimizerSkill
        inbox = InboxStore(core: core, requests: requests)
        conversation = ConversationStore(core: core, requests: requests)
        workspace = WorkspaceStore(core: core, requests: requests)
        pages = PagesStore(core: core, requests: requests)
        workspace.panels.bind(conversation: conversation, inbox: inbox, pages: pages)
        conversation.pendingsChanged = { [weak self] in self?.syncPendings() }
        conversation.onSendFailure = { [weak self] in self?.post(.error, $0) }
        inbox.projectChanged = { [weak self] in self?.conversation.newThread.projectChanged() }
        pages.openThread = { [weak self] in self?.open($0) }
        pages.onOptimizeFailure = { [weak self] in self?.post(.error, $0) }
        conversation.threadChanged = { [weak self] thread in
            guard let self else { return }
            panels.focus(thread)
            if shell.headerRenaming {
                shell.headerRenaming = false
            }
        }
    }

    var composerSettings: Settings? {
        guard conversation.thread == nil, let project = inbox.currentProject.flatMap({ inbox.projectSettings[$0] }),
              project.settings != .inherited else { return pages.settings }
        return project.effective
    }

    func start() throws {
        let config = StudioConfig(socketPath: nil, sessionDir: nil, dataDir: nil, launch: launch, controllerMain: controllerMain, optimizerSkill: optimizerSkill, browserExecutable: nil)
        let pump = UpdatePump { [weak self] studio, updates in
            guard let self, self.core.studio === studio else { return }
            self.receive(updates)
        }
        let studio = try Studio(config: config, waker: pump)
        core.studio = studio
        pump.attach(studio)
        self.pump = pump
    }

    func stop() {
        pump?.attach(nil)
        pump = nil
        core.studio?.shutdown()
        core.studio = nil
        requests.reset()
    }

    func select(_ id: String?) {
        let thread = id.map(conversation.resolve)
        if let thread, let start = conversation.pendingStart(thread) {
            if let started = start.thread {
                select(started)
                return
            }
            conversation.showPending(thread)
            shell.touchRecent(thread)
            core.run { $0.selectThread(thread: nil) }
            return
        }
        conversation.focus(thread, row: inbox.thread(thread))
        shell.touchRecent(thread)
        core.run { $0.selectThread(thread: thread) }
    }

    func syncPendings() {
        inbox.setPending(conversation.pendingRows(), aliases: conversation.aliases, workingSection: pages.settings?.workingSection ?? true)
    }

    func post(_ level: NoticeLevel, _ text: String) {
        notice = StudioNotice(level: level, text: text)
    }

    func confirmUndoTurn() {
        guard let thread = conversation.thread else { return }
        shell.confirmation = .undoPrompt(thread)
    }

    func undoTurn(_ thread: String) {
        let request = requests.issue { [weak self] outcome in
            if case .failed(let message) = outcome {
                self?.post(.error, message)
            }
        }
        core.run { $0.undoTurn(request: request, thread: thread) }
    }

    func setComputerUse(_ on: Bool) {
        let request = requests.issue { [weak self] outcome in
            guard let self else { return }
            GitRunner.report(self, outcome)
        }
        core.run { $0.setComputerUse(request: request, enabled: on) }
    }

    func dismissNotice() {
        notice = nil
    }

    func installKernel() {
        kernelNoticeHidden = false
        core.run { $0.installKernel() }
    }

    func restartDaemon() {
        let busy = daemonMismatch?.busySessions ?? 0
        if busy > 0 {
            shell.confirmation = .restartDaemon(busy)
        } else {
            core.run { $0.restartDaemon(force: false) }
        }
    }

    func receive(_ updates: [Update]) {
        ticks += 1
        appliedUpdates += updates.count
        for update in updates {
            apply(update)
        }
        didTick.send()
    }

    private func apply(_ update: Update) {
        switch update {
        case .connection(let state):
            connection = state
        case .projects(let projects):
            inbox.setProjects(projects)
        case .threads(let threads):
            let listed = Set(threads.map(\.id))
            conversation.settlePendings { listed.contains($0) }
            inbox.setThreads(threads)
        case .threadSearch(let request, let hits):
            requests.settle(request)
            inbox.setThreadSearch(hits: hits)
        case .archivedThreads(let request, let threads):
            requests.settle(request)
            pages.setArchived(threads)
        case .threadStarted(let draft, let thread):
            if !pages.startsSkill(draft), conversation.threadStarted(draft: draft, thread: thread) {
                select(thread)
            }
        case .thread(let thread, let info):
            conversation.setInfo(thread: thread, info: info)
        case .transcript(let thread, let op):
            if let problem = conversation.apply(thread: thread, op: op) {
                post(.error, problem)
            }
        case .queue(let thread, let queued):
            conversation.setQueue(thread: thread, queued: queued)
        case .sent(let request, _):
            conversation.startSent(draft: request)
        case .composerText(let thread, let text):
            conversation.setComposerText(thread: thread, text: text)
        case .suggestion(let composer, let suggestion):
            conversation.setSuggestion(composer: composer, suggestion: suggestion)
        case .models(let models, let favorites, let hidden):
            conversation.setModels(models, favorites: favorites, hidden: hidden)
        case .daemonDefault(let model, let thinkingLevel):
            conversation.setDaemonDefault(model: model, thinkingLevel: thinkingLevel)
        case .commands(let request, let commands):
            requests.settle(request)
            conversation.setCommands(request: request, commands: commands)
        case .skills(let request, let skills):
            requests.settle(request)
            conversation.setSkills(request: request, skills: skills)
        case .subagents(let thread, let agents):
            workspace.setSubagents(thread: thread, agents: agents)
        case .swarms(let thread, let runs):
            workspace.setSwarms(thread: thread, runs: runs)
        case .messageImage(let request, let mimeType, let data):
            requests.settle(request)
            conversation.setMessageImage(request: request, mimeType: mimeType, data: data)
        case .notification(let thread, let kind, let title, let body):
            inbox.notify(thread: thread, kind: kind, title: title, body: body)
        case .computerUse(let thread, let state):
            inbox.setComputerUse(thread: thread, state: state)
        case .computerBar(let thread):
            inbox.setComputerBar(thread)
        case .computerSwitch(let on):
            inbox.setComputerSwitch(on)
        case .browserUse, .lssUse:
            break
        case .release:
            break
        case .remote(let state):
            pages.setRemote(state)
        case .remotePairing(let request, let pairing):
            requests.settle(request)
            pages.setPairing(pairing)
        case .gitStatus(let project, let status):
            workspace.setGitStatus(project: project, status: status)
        case .branches(let request, let branches, let total):
            requests.settle(request)
            workspace.setBranches(request: request, branches: branches, total: total)
        case .diff(let request, let files):
            requests.settle(request)
            workspace.setDiff(request: request, files: files)
        case .turnUndone(let request, _, let outcome):
            requests.settle(request)
            switch outcome {
            case .restored(_, _, _, let text):
                post(.info, text.trimmingCharacters(in: .whitespacesAndNewlines))
            case .nothingToUndo:
                post(.info, "Nothing to undo.")
            case .runInProgress:
                post(.warning, "A run is going. Undo works once it ends.")
            }
            panels.reloadTurnDiff()
        case .turnDiff(let request, _, let outcome):
            requests.settle(request)
            workspace.setTurnDiff(request: request, outcome: outcome)
        case .files(let request, let entries):
            requests.settle(request)
            workspace.setFiles(request: request, entries: entries)
        case .fileContent(let request, let path, let content):
            requests.settle(request)
            workspace.setFileContent(request: request, path: path, content: content)
        case .searchResults(let request, let results):
            requests.settle(request)
            workspace.setSearchResults(request: request, results: results)
        case .pullRequests(let request, let pulls):
            requests.settle(request)
            workspace.setPullRequests(request: request, pulls: pulls)
        case .pullRequestDetail(let request, let detail):
            requests.settle(request)
            workspace.setPullRequestDetail(request: request, detail: detail)
        case .devices(let request, let devices):
            requests.settle(request)
            workspace.setDevices(request: request, devices: devices)
        case .terminalOpened(let request, let terminal):
            requests.settle(request)
            workspace.terminalOpened(request: request, terminal: terminal)
        case .terminalFrame(let terminal, let frame):
            workspace.terminalFrame(terminal: terminal, frame: frame)
        case .terminalText(let request, _, let text):
            requests.settle(request)
            workspace.terminalText(request: request, text: text)
        case .terminalExited(let terminal, let code):
            workspace.terminalExited(terminal: terminal, code: code)
        case .usage(let request, let report):
            requests.settle(request)
            pages.setUsage(request: request, report: report)
        case .local(let request, let snapshot):
            requests.settle(request)
            pages.setLocal(request: request, snapshot: snapshot)
        case .localDashboard(let dashboard):
            pages.setLocalDashboard(dashboard)
        case .providers(let providers, let engines, let errors):
            pages.setProviders(providers, engines: engines, errors: errors)
        case .providerModels(let request, let baseUrl, let models):
            requests.settle(request)
            pages.discovered(request: request, baseUrl: baseUrl, models: models)
        case .settings(let settings):
            pages.setSettings(settings)
        case .keybindings(let bindings):
            pages.setKeybindings(bindings)
        case .projectScripts(let project, let scripts):
            inbox.setProjectScripts(project: project, scripts: scripts)
        case .projectSettings(let project, let settings, let effective):
            inbox.setProjectSettings(project: project, settings: settings, effective: effective)
        case .worktreeSetup(let thread, let stages, let done, let error):
            conversation.setWorktreeSetup(thread: thread, stages: stages, done: done, error: error)
        case .daemon(let socket, let version, let pid, let mismatch):
            pages.setDaemon(socket: socket, version: version, pid: pid)
            daemonMismatch = mismatch
        case .kernel(let state):
            if !state.installing || kernel?.installing != true {
                kernelNoticeHidden = false
            }
            kernel = state
        case .requestDone(let request, let message):
            requests.complete(request, .done(message))
        case .requestFailed(let request, let message):
            requests.complete(request, .failed(message))
            if conversation.startRefused(draft: request) {
                post(.error, message)
            } else if conversation.pendingStart(request) != nil {
                conversation.startFailed(draft: request, message: message)
            } else if request.contains("#") {
                post(.error, message)
            }
        case .distills(let distills):
            pages.setDistills(distills)
        case .optimizer(let bundled):
            pages.setOptimizer(bundled: bundled)
        case .optimization(let thread, let outcome):
            pages.setOptimization(thread: thread, outcome: outcome)
            post(outcome.noticeLevel, outcome.summary)
        case .notice(let level, let text):
            post(level, text)
        }
    }
}
