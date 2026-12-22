import AppKit
import LocalStudioKit
import SwiftUI

extension OptimizerAvailability {
    var reason: String? {
        switch self {
        case .ready: nil
        case .notBundled: "This build carries no inference-optimisation skill."
        case .remoteEngine: "The optimizer measures only engines on this machine."
        case .notLoaded: "Load a model on this engine first."
        }
    }
}

extension OptimizeGoal {
    static let choices: [OptimizeGoal] = [.singleUserDecode, .concurrentDecode, .prefill, .startup]

    var title: String {
        switch self {
        case .singleUserDecode: "Single-user decode speed"
        case .concurrentDecode: "Decode speed with concurrent requests"
        case .prefill: "Prefill speed"
        case .startup: "Startup time and time to first token"
        }
    }
}

extension OptimizeOutcome {
    var summary: String {
        switch self {
        case .measured: "The optimizer found a best configuration."
        case .noResult: "The optimizer run ended without a best configuration."
        case .failed(let message): "The optimizer run failed: \(message)"
        }
    }

    var noticeLevel: NoticeLevel {
        switch self {
        case .measured, .noResult: .info
        case .failed: .error
        }
    }
}

struct OptimizeButton: View {
    let controller: LocalController
    let endpoint: LocalEndpoint
    let pages: PagesStore
    let models: [ModelOption]
    var symbol: String?
    @State private var asking = false

    var body: some View {
        let availability = pages.optimizer(controller, endpoint)
        let title = busy ? "Optimizing…" : "Optimize…"
        Button { asking = true } label: {
            if let symbol {
                IconLabel(title, symbol: symbol)
            } else {
                Text(title)
            }
        }
        .disabled(availability != .ready || busy)
        .help(availability.reason ?? "Measure this engine with the inference-optimisation skill")
        .accessibilityHint(availability.reason ?? "")
        .sheet(isPresented: $asking) {
            OptimizeSheet(controller: controller, endpoint: endpoint, pages: pages, models: models)
        }
    }

    private var busy: Bool {
        if pages.isPending(.optimize(controller.target, endpoint.port)) { return true }
        guard let run = pages.optimizerRun(controller: controller.target, port: endpoint.port) else { return false }
        return run.outcome == nil
    }
}

private struct OptimizeSheet: View {
    let controller: LocalController
    let endpoint: LocalEndpoint
    let pages: PagesStore
    let models: [ModelOption]
    @State private var goal = OptimizeGoal.singleUserDecode
    @State private var driver: ModelKey?
    @Environment(\.dismiss) private var dismiss

    var body: some View {
        VStack(alignment: .leading, spacing: 14) {
            Text("Optimize \(endpoint.models.first ?? "the engine") on \(controller.name)")
                .font(.system(size: 15, weight: .semibold))
            Text("A thread on the driver model measures this engine with the inference-optimisation skill. It starts and stops no engine.")
                .font(.system(size: 12))
                .foregroundStyle(Theme.secondaryText)
                .fixedSize(horizontal: false, vertical: true)
            Picker("Goal", selection: $goal) {
                ForEach(OptimizeGoal.choices, id: \.self) { goal in
                    Text(goal.title).tag(goal)
                }
            }
            .pickerStyle(.menu)
            Picker("Driver model", selection: $driver) {
                Text("Default model").tag(ModelKey?.none)
                ForEach(drivers, id: \.self) { model in
                    Text(model.name).tag(Optional(ModelKey(provider: model.provider, model: model.id)))
                }
            }
            .pickerStyle(.menu)
            HStack {
                Spacer()
                Button("Cancel", role: .cancel) { dismiss() }
                    .keyboardShortcut(.cancelAction)
                Button("Optimize") {
                    pages.optimize(OptimizeTarget(controller: controller.target, port: endpoint.port, driver: driver, goal: goal))
                    dismiss()
                }
                .keyboardShortcut(.defaultAction)
            }
        }
        .padding(20)
        .frame(width: 480)
    }

    private var drivers: [ModelOption] {
        models.filter(\.configured)
    }
}

struct OptimizerResultRow: View {
    let run: OptimizerRun
    let pages: PagesStore

    var body: some View {
        HStack(spacing: 8) {
            Text(run.outcome?.summary ?? "The optimizer is measuring this engine.")
                .font(.system(size: 11.5))
                .foregroundStyle(failed ? Theme.danger : Theme.secondaryText)
                .lineLimit(2)
                .textSelection(.enabled)
            Spacer(minLength: 8)
            if case .measured(let config) = run.outcome {
                Button("Copy Configuration") {
                    NSPasteboard.general.clearContents()
                    NSPasteboard.general.setString(config, forType: .string)
                }
                .controlSize(.small)
            }
            Button("Open Thread") { pages.openThread(run.thread) }
                .controlSize(.small)
        }
        .padding(.leading, 15)
    }

    private var failed: Bool {
        if case .failed = run.outcome { return true }
        return false
    }
}
