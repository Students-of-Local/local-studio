import AppKit
import Foundation
import LocalStudioKit

@MainActor
final class SwarmSmoke {
    private struct Failure: Error {
        let message: String
    }

    private static let sum = """
    /swarm This needs a swarm of two workers. Worker one reads alpha.txt in the current folder and reports \
    the number in it. Worker two does the same with beta.txt. Then tell me the sum of the two numbers. Start the \
    swarm even though the work is trivial.
    """
    private static let slow = """
    /swarm This needs a swarm of two workers that each write one file. The job of worker one has the \
    scope one.txt, the job of worker two the scope two.txt. Each worker first runs the shell command `sleep 120` \
    with bash and then writes the word done into its file. Start the swarm even though the work is trivial.
    """
    private static let turn: TimeInterval = 300
    private static let stop: TimeInterval = 20

    private let store: StudioStore
    private let output: URL

    init(store: StudioStore, output: URL) {
        self.store = store
        self.output = output
    }

    func start() {
        Task {
            do {
                try await drive()
                finish(passed: true, "a swarm ran, opened its panel and was answered; Stop ended a second one; pictures in \(output.path)")
            } catch {
                finish(passed: false, (error as? Failure)?.message ?? error.localizedDescription)
            }
        }
    }

    private var panels: PanelState { store.workspace.panels }

    private func drive() async throws {
        try FileManager.default.createDirectory(at: output, withIntermediateDirectories: true)
        try await wait("the daemon is connected", 60) { store.connection == .ready }
        let project = try makeProject()
        store.inbox.addProject(path: project.path)
        try await wait("the project is open and \(SmokeModel.label) is configured", 60) {
            store.inbox.currentProject != nil && !store.inbox.projects.isEmpty && SmokeModel.select(store.conversation)
        }
        store.pages.update {
            $0.swarmWorkerProvider = SmokeModel.key.provider
            $0.swarmWorkerModel = SmokeModel.key.model
        }
        try await finished()
        try await stopped()
    }

    private func finished() async throws {
        store.conversation.send(Self.sum, project: store.inbox.currentProject, steer: false)
        try await wait("an agent of the swarm works", Self.turn) { working(besides: []) != nil }
        try await wait("the Agents panel opened by itself", 5) { panels.rightPanelOpen && panels.activeContent?.kind == .agents }
        try await picture("running")
        try await wait("the swarm ended", Self.turn) { panels.swarms.allSatisfy { $0.state != .running } }
        guard let run = panels.swarms.first(where: { $0.state == .done }) else {
            throw Failure(message: "no swarm ended as done: \(panels.swarms.map(\.state))")
        }
        let model = "\(SmokeModel.key.provider)/\(SmokeModel.key.model)"
        guard run.agents.count >= 2, run.agents.allSatisfy({ $0.status == .done && $0.model == model }) else {
            throw Failure(message: "the panel shows \(run.agents.map { "\($0.label) \($0.status) on \($0.model ?? "no model")" })")
        }
        try await wait("the lead answered after the swarm's report", Self.turn) { answered(after: run.id) }
        panels.expandedAgents = ["swarm:\(run.id):\(run.agents[0].ordinal)"]
        try await picture("done")
    }

    private func stopped() async throws {
        let known = Set(panels.swarms.map(\.id))
        store.conversation.send(Self.slow, project: store.inbox.currentProject, steer: false)
        try await wait("an agent of a second swarm works", Self.turn) { working(besides: known) != nil }
        guard let run = working(besides: known) else { throw Failure(message: "the second swarm ended before Stop") }
        try await picture("before-stop")
        panels.cancelSwarm(run)
        try await wait("Stop ended the swarm and every agent of it", Self.stop) {
            panels.swarms.contains { swarm in
                swarm.id == run && swarm.state == .cancelled && !swarm.agents.contains { $0.status == .queued || $0.status == .running }
            }
        }
        try await wait("the lead answered that the swarm was stopped", Self.turn) { answered(after: run) }
        guard panels.swarms.count == known.count + 1 else {
            throw Failure(message: "the lead started another swarm after Stop: \(panels.swarms.count) runs")
        }
        try await picture("stopped")
    }

    private func working(besides known: Set<String>) -> String? {
        panels.swarms.first { run in !known.contains(run.id) && run.agents.contains { $0.status == .running } }?.id
    }

    private func answered(after run: String) -> Bool {
        let items = store.conversation.items
        guard SmokeModel.settled(store.conversation) != nil, let report = items.lastIndex(where: { item in
            if case .notice(_, let text) = item.kind { text.contains("job:workflow-\(run) ") } else { false }
        }) else { return false }
        return items[report...].contains { item in
            guard case .assistant(let blocks, false, _, _) = item.kind else { return false }
            return blocks.contains { if case .text(let text) = $0 { !text.isEmpty } else { false } }
        }
    }

    private func wait(_ what: String, _ seconds: TimeInterval, _ condition: () -> Bool) async throws {
        let deadline = Date.now.addingTimeInterval(seconds)
        while !condition() {
            guard Date.now < deadline else {
                let runs = panels.swarms.map { "\($0.id) \($0.state) \($0.agents.map { "\($0.label) \($0.status)" })" }
                throw Failure(message: "not within \(Int(seconds)) s: \(what) (swarms \(runs), \(store.conversation.items.count) transcript items)")
            }
            try await Task.sleep(for: .milliseconds(50))
        }
        print("ok   \(what)")
    }

    private func picture(_ name: String) async throws {
        try await Task.sleep(for: .seconds(1))
        guard let view = store.mainWindow?.contentView, let bitmap = view.bitmapImageRepForCachingDisplay(in: view.bounds) else {
            throw Failure(message: "no main window to draw for \(name)")
        }
        view.cacheDisplay(in: view.bounds, to: bitmap)
        guard let data = bitmap.representation(using: .png, properties: [:]) else { throw Failure(message: "PNG encoding failed for \(name)") }
        let url = output.appending(path: "swarm-\(name).png")
        try data.write(to: url)
        print("     picture \(url.path)")
    }

    private func makeProject() throws -> URL {
        let home = ProcessInfo.processInfo.environment["HOME"] ?? NSHomeDirectory()
        let project = URL(fileURLWithPath: home, isDirectory: true).appending(path: "swarm-smoke", directoryHint: .isDirectory)
        try FileManager.default.createDirectory(at: project, withIntermediateDirectories: true)
        try Data("17\n".utf8).write(to: project.appending(path: "alpha.txt"))
        try Data("25\n".utf8).write(to: project.appending(path: "beta.txt"))
        return project
    }

    private func finish(passed: Bool, _ detail: String) {
        print(passed ? "PASS macOS swarm smoke: \(detail)" : "FAIL macOS swarm smoke: \(detail)")
        store.quitAutomation(passed: passed)
    }
}
