import LocalStudioKit
import SwiftUI

struct LocalPage: View {
    let store: StudioStore
    var leadingInset: CGFloat = 0
    @State private var selected: String?
    @Environment(\.scenePhase) private var scenePhase

    init(store: StudioStore, leadingInset: CGFloat = 0, selected: String? = nil) {
        self.store = store
        self.leadingInset = leadingInset
        _selected = State(initialValue: selected)
    }

    private var pages: PagesStore { store.pages }
    private var controllers: [LocalController] { pages.local?.controllers ?? [] }

    private var current: LocalController? {
        controllers.first { $0.url == selected }
            ?? controllers.first { $0.status == .serving }
            ?? controllers.first(where: \.reachable)
            ?? controllers.first
    }

    private var watchTarget: String? {
        guard scenePhase != .background, let current, current.controllerAnswers else { return nil }
        return current.target
    }

    var body: some View {
        ScrollView {
            content
                .padding(.horizontal, 40)
                .padding(.top, 12)
                .padding(.bottom, 32)
                .frame(maxWidth: .infinity, alignment: .leading)
        }
        .pageHeader {
            PageHeader("Local", subtitle: subtitle, leadingInset: leadingInset) {
                ChromeIconButton("Manage Machines", symbol: "server.rack") { store.openSettings(.local) }
                ChromeIconButton("Refresh", symbol: "arrow.clockwise") { pages.refreshLocal() }
            }
        }
        .background(Theme.canvas)
        .localPolling(pages)
        .task(id: watchTarget) { pages.watchLocalDashboard(watchTarget) }
        .onDisappear { pages.watchLocalDashboard(nil) }
    }

    private var subtitle: String {
        guard !controllers.isEmpty else { return LocalControllerAddress.effective(pages.settings) }
        let online = controllers.filter(\.reachable).count
        return "\(online) of \(controllers.count.counted("machine")) online"
    }

    @ViewBuilder private var content: some View {
        if let error = pages.localActionError {
            HStack(spacing: 8) {
                IconLabel(error, symbol: "exclamationmark.triangle.fill")
                    .foregroundStyle(Theme.danger)
                    .textSelection(.enabled)
                Spacer()
                Button("Dismiss") { pages.dismissLocalActionError() }
            }
            .font(.system(size: 12.5))
            .padding(.bottom, 12)
        }
        if let snapshot = pages.local, let current {
            if let error = snapshot.error {
                IconLabel(error, symbol: "exclamationmark.triangle.fill")
                    .font(.system(size: 12.5))
                    .foregroundStyle(Theme.warning)
                    .textSelection(.enabled)
                    .padding(.bottom, 10)
            }
            HStack(spacing: 6) {
                LocalMachineTabs(controllers: snapshot.controllers, selected: current.url) { selected = $0 }
                Spacer(minLength: 12)
                if current.controllerAnswers {
                    Text(TokenSummary.since(dashboard(current)?.tokens))
                        .font(.system(size: 13))
                        .foregroundStyle(Theme.secondaryText)
                        .lineLimit(1)
                }
            }
            .padding(.leading, -7)
            if let note = current.note {
                LocalEngineMachine(controller: current, note: note, select: { selected = $0 }, addController: { store.openSettings(.local) })
                    .id(current.url)
            } else if current.reachable {
                LocalMachineDashboard(
                    controller: current,
                    dashboard: dashboard(current),
                    pages: pages,
                    models: store.conversation.models,
                    select: { selected = $0 }
                )
                .id(current.url)
            } else {
                LocalOfflineMachine(controller: current)
            }
        } else if let error = pages.localError {
            PageEmptyState(symbol: "exclamationmark.triangle.fill", title: "No Local controller answers", message: error)
                .frame(minHeight: 360)
        } else {
            PageEmptyState(symbol: "server.rack", title: "Contacting the Local controller…")
                .frame(minHeight: 360)
        }
    }

    private func dashboard(_ controller: LocalController) -> LocalDashboard? {
        pages.localDashboard.flatMap { $0.controller == controller.target ? $0 : nil }
    }
}

extension LocalEndpoint {
    var isServing: Bool { state == .loaded && !controllerId.isEmpty }
    var modelList: String { models.isEmpty ? "No models listed" : models.joined(separator: ", ") }
}

extension LocalController {
    var ready: [LocalRecipe] { recipes.filter(\.fits) }
    var serving: [LocalEndpoint] { endpoints.filter(\.isServing) }
    var servingModels: String { serving.flatMap(\.models).joined(separator: ", ") }
    var warns: Bool { status == .engineUnreachable || endpoints.contains(where: \.stale) }
    var controllerAnswers: Bool { hasController && reachable }
    var tone: Color { warns ? Theme.warning : Theme.secondaryText }
}

extension LocalMachineStatus {
    var presentation: (label: String, symbol: String) {
        switch self {
        case .serving: ("serving", "checkmark")
        case .loading: ("loading", "hourglass")
        case .engineUnreachable: ("engine not answering", "exclamationmark")
        case .noModel: ("idle", "minus")
        case .offline: ("offline", "xmark")
        }
    }
}

struct MachineDot: View {
    let status: LocalMachineStatus
    @Environment(\.accessibilityDifferentiateWithoutColor) private var differentiate

    var body: some View {
        if differentiate {
            Image(systemName: status.presentation.symbol)
                .icon(.inline, .primary)
                .accessibilityHidden(true)
        } else {
            Group {
                switch status {
                case .serving: Circle().fill(Theme.success)
                case .loading: Circle().fill(Theme.warning)
                case .engineUnreachable: Circle().strokeBorder(Theme.warning, lineWidth: 1.5)
                case .noModel: Circle().fill(Theme.tertiaryText)
                case .offline: Circle().strokeBorder(Theme.secondaryText, lineWidth: 1.5)
                }
            }
            .frame(width: 7, height: 7)
        }
    }
}

private struct LocalMachineTabs: View {
    let controllers: [LocalController]
    let selected: String?
    let select: (String) -> Void

    var body: some View {
        ScrollView(.horizontal) {
            HStack(spacing: 6) {
                ForEach(controllers, id: \.url) { controller in
                    DashboardTab(
                        title: controller.name,
                        active: controller.url == selected,
                        accessibility: "\(controller.name), \(controller.status.presentation.label)",
                        select: { select(controller.url) },
                        leading: { MachineDot(status: controller.status) }
                    )
                }
            }
        }
        .scrollIndicators(.hidden)
    }
}

private struct LocalOfflineMachine: View {
    let controller: LocalController

    var body: some View {
        VStack(spacing: 10) {
            Image(systemName: "xmark")
                .icon(.toolbar, .primary)
                .frame(width: 40, height: 40)
                .cardSurface(radius: 9)
                .padding(.bottom, 4)
            Text(controller.headline)
                .font(.system(size: 15, weight: .medium))
            Text(controller.detail)
                .font(.system(size: 13))
                .foregroundStyle(Theme.secondaryText)
                .multilineTextAlignment(.center)
                .textSelection(.enabled)
                .frame(maxWidth: 380)
        }
        .frame(maxWidth: .infinity, minHeight: 420)
    }
}

struct LocalElsewhereLink: View {
    let elsewhere: LocalElsewhere?
    let select: (String) -> Void

    var body: some View {
        if let elsewhere {
            Button("Show \(elsewhere.name)") { select(elsewhere.url) }
                .buttonStyle(.link)
                .font(.system(size: 13))
        }
    }
}

private struct LocalMachineDashboard: View {
    let controller: LocalController
    let dashboard: LocalDashboard?
    let pages: PagesStore
    let models: [ModelOption]
    let select: (String) -> Void
    @State private var switching = false
    @State private var stopping = false
    @State private var width: CGFloat = 900

    private var endpoint: LocalEndpoint? { controller.endpoints.first(where: \.isServing) }
    private var column: CGFloat { max(160, width / 3) }

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            HStack(alignment: .top, spacing: 0) {
                VStack(alignment: .leading, spacing: 0) {
                    header
                        .padding(.top, 34)
                    if let error = dashboard?.error {
                        IconLabel(error, symbol: "exclamationmark.triangle.fill")
                            .font(.system(size: 12.5))
                            .foregroundStyle(Theme.warning)
                            .padding(.top, 14)
                    }
                    HStack(alignment: .top, spacing: 0) {
                        DashboardHero(
                            label: "Decode",
                            value: dashboard?.decodeTps.map(LocalFormat.decimal),
                            unit: "tok/s",
                            hint: decodeHint
                        )
                        .frame(minWidth: 0, maxWidth: column, alignment: .leading)
                        VStack(alignment: .leading, spacing: 10) {
                            Text("Decode, last 24 hours")
                                .font(.system(size: 13))
                                .foregroundStyle(Theme.secondaryText)
                            DashboardSparkline(values: decodeSeries, color: Theme.primary, label: decodeLabel)
                                .frame(height: 76)
                        }
                        .frame(maxWidth: .infinity, alignment: .leading)
                    }
                    .padding(.top, 44)
                    DashboardFigureRow(column: column, figures: [firstToken, inFlight, kvCache])
                        .padding(.top, 48)
                    DashboardFigureRow(column: column, figures: [gpuFigure, memoryFigure, powerFigure])
                        .padding(.top, 40)
                }
                .frame(maxWidth: .infinity, alignment: .leading)
                .onGeometryChange(for: CGFloat.self) { $0.size.width } action: { width = $0 }
                Rectangle()
                    .fill(Theme.hairline)
                    .frame(width: 1)
                    .padding(.horizontal, 44)
                TokenSummary(
                    tokens: dashboard?.tokens,
                    empty: "Counted from engine metrics as models serve requests."
                )
                .padding(.top, 32)
                .frame(width: 244, alignment: .leading)
            }
            Hairline()
                .padding(.top, 36)
                .padding(.bottom, 44)
            DailyHeatmap(
                values: dashboard.map { $0.tokens.daily.map { Double($0) } },
                lastDay: dashboard?.tokens.lastDay,
                label: "Tokens per day, last year",
                format: LocalFormat.tokens
            )
        }
        .sheet(isPresented: $switching) {
            LocalSwitchModelSheet(controller: controller, pages: pages)
        }
    }

    private var header: some View {
        HStack(alignment: .top, spacing: 12) {
            VStack(alignment: .leading, spacing: 5) {
                Text(controller.headline)
                    .font(.system(size: 17, weight: .semibold))
                    .lineLimit(1)
                    .truncationMode(.middle)
                    .textSelection(.enabled)
                Text(headerDetail)
                    .font(.system(size: 13))
                    .foregroundStyle(detailTone)
                    .lineLimit(2)
                    .textSelection(.enabled)
                LocalElsewhereLink(elsewhere: controller.elsewhere, select: select)
            }
            Spacer(minLength: 12)
            actions
        }
    }

    private var detailTone: Color {
        controller.jobs.first?.failed == true ? Theme.danger : controller.tone
    }

    private var headerDetail: String {
        guard let endpoint, !endpoint.stale,
              let loaded = dashboard?.engines.first(where: { $0.port == endpoint.port })?.loadedAtMs.map(LocalFormat.loaded)
        else { return controller.detail }
        return "\(loaded) · \(controller.detail)"
    }

    @ViewBuilder private var actions: some View {
        let target = controller.target
        let loading = pages.isPending(.load(target))
        HStack(spacing: 10) {
            Button { switching = true } label: {
                IconLabel(loading ? "Switching…" : endpoint == nil ? "Load model…" : "Switch model…", symbol: "arrow.left.arrow.right")
            }
            .buttonStyle(DashboardButtonStyle(bordered: true))
            .disabled(loading)
            if let endpoint {
                OptimizeButton(controller: controller, endpoint: endpoint, pages: pages, models: models, symbol: "gauge.with.needle")
                    .buttonStyle(DashboardButtonStyle())
                let unloading = pages.isPending(.unload(target, endpoint.port))
                Button { stopping = true } label: {
                    IconLabel(unloading ? "Stopping…" : "Stop model…", symbol: "stop.fill")
                }
                .buttonStyle(DashboardButtonStyle())
                .disabled(unloading)
                .confirmationDialog("Stop \(endpoint.models.joined(separator: ", "))?", isPresented: $stopping) {
                    Button("Stop model", role: .destructive) {
                        pages.perform(.stopPort(controller: target, port: endpoint.port), pending: .unload(target, endpoint.port))
                    }
                    Button("Keep running", role: .cancel) {}
                } message: {
                    Text(stopMessage)
                }
            }
        }
    }

    private var stopMessage: String {
        let idle = "\(controller.name) serves nothing until a model loads again."
        guard let running = dashboard?.running, running > 0 else { return idle }
        return "Its \(running.counted("request")) in flight end\(running == 1 ? "s" : "") now, and \(idle)"
    }

    private var decodeSeries: [Double] { dashboard?.decodeSeries ?? [] }

    private var decodeLabel: String {
        "Decode, last 24 hours, peak \(LocalFormat.decimal(decodeSeries.max() ?? 0)) tokens per second"
    }

    private var decodeHint: String {
        guard let dashboard else { return " " }
        if let perRequest = dashboard.perRequestTps { return "\(LocalFormat.decimal(perRequest)) per request" }
        if dashboard.decodeTps != nil { return "No requests in flight" }
        return dashboard.engines.isEmpty ? "No engine running" : "The engine reports no metrics"
    }

    private var firstToken: DashboardFigure {
        DashboardFigure(
            label: "First token",
            value: dashboard?.firstTokenMs.map(LocalFormat.whole),
            unit: "ms",
            hint: dashboard?.firstTokenBestMs.map { "best \(LocalFormat.whole($0)) ms" }
        )
    }

    private var inFlight: DashboardFigure {
        let running = dashboard?.running
        let waiting = dashboard?.waiting.flatMap { $0 > 0 ? "\($0) waiting" : nil }
        let peak = dashboard?.runningPeak.map { "peak \($0)" }
        return DashboardFigure(
            label: "In flight",
            value: running.map { "\($0)" },
            unit: running == 1 ? "request" : "requests",
            hint: [peak, waiting].compactMap { $0 }.joined(separator: ", ").nonEmpty
        )
    }

    private var kvCache: DashboardFigure {
        DashboardFigure(
            label: "KV cache",
            value: dashboard?.kvPercent.map(LocalFormat.whole),
            unit: "% used",
            hint: dashboard?.kvPeakPercent.map { "peak \(LocalFormat.percent($0))" }
        )
    }

    private var gpuFigure: DashboardFigure {
        guard let dashboard else { return DashboardFigure(label: "GPUs", value: nil, unit: "cards") }
        let count = dashboard.gpus.count
        return DashboardFigure(
            label: "GPUs",
            value: "\(count)",
            unit: count.plural("card"),
            hint: dashboard.gpuName.isEmpty ? "No NVIDIA GPU reported" : dashboard.gpuName
        )
    }

    private var memoryFigure: DashboardFigure {
        guard let dashboard, dashboard.memoryTotalBytes > 0 else { return DashboardFigure(label: "Memory", value: nil, unit: "GB") }
        let used = LocalFormat.gigabytes(dashboard.memoryUsedBytes)
        let total = LocalFormat.gigabytes(dashboard.memoryTotalBytes)
        let free = LocalFormat.gigabytes(dashboard.memoryTotalBytes - min(dashboard.memoryUsedBytes, dashboard.memoryTotalBytes))
        return DashboardFigure(label: "Memory", value: used, unit: "of \(total) GB", hint: "\(free) GB free")
    }

    private var powerFigure: DashboardFigure {
        guard let dashboard, let watts = dashboard.powerWatts else { return DashboardFigure(label: "Power", value: nil, unit: "W") }
        let limit = dashboard.powerLimitWatts.map { "limit \(LocalFormat.whole($0)) W" }
        return DashboardFigure(label: "Power", value: LocalFormat.whole(watts), unit: "W", hint: limit, flag: LocalGpuFlag.worst(dashboard.gpus))
    }
}

struct LocalGpuFlag {
    let text: String
    let tone: Color
    let rank: Int

    static func worst(_ gpus: [LocalGpuTelemetry]) -> LocalGpuFlag? {
        var flags: [LocalGpuFlag] = []
        for gpu in gpus {
            let name = "G\(gpu.index)"
            if let temperature = gpu.temperatureC, temperature >= 80 {
                let shown = LocalFormat.whole(temperature)
                flags.append(
                    temperature >= 88
                        ? LocalGpuFlag(text: "\(name) too hot, \(shown) °C", tone: Theme.danger, rank: 3)
                        : LocalGpuFlag(text: "\(name) running warm, \(shown) °C", tone: Theme.warning, rank: 1)
                )
            }
            if let watts = gpu.powerWatts, let limit = gpu.powerLimitWatts, watts.rounded() > limit.rounded() {
                flags.append(LocalGpuFlag(text: "\(name) \(LocalFormat.whole(watts.rounded() - limit.rounded())) W over limit", tone: Theme.warning, rank: 2))
            }
        }
        guard let worst = flags.max(by: { $0.rank < $1.rank }) else { return nil }
        let others = flags.count - 1
        return others > 0 ? LocalGpuFlag(text: "\(worst.text), \(others) more", tone: worst.tone, rank: worst.rank) : worst
    }
}

private struct LocalSwitchModelSheet: View {
    let controller: LocalController
    let pages: PagesStore
    @State private var choice: String?
    @Environment(\.dismiss) private var dismiss

    private var replacing: Bool { !controller.serving.isEmpty }
    private var recipe: String? { choice ?? controller.ready.first?.id }

    var body: some View {
        VStack(alignment: .leading, spacing: 14) {
            Text(replacing ? "Switch the model on \(controller.name)" : "Load a model on \(controller.name)")
                .font(.system(size: 15, weight: .semibold))
            if controller.ready.isEmpty {
                Text(controller.recipes.isEmpty
                    ? "The registry has no recipes for this machine's hardware yet."
                    : "None of the \(controller.recipes.count) registry recipes for this hardware can load automatically yet.")
                    .foregroundStyle(Theme.secondaryText)
            } else {
                Picker("Model", selection: Binding(get: { recipe }, set: { choice = $0 })) {
                    ForEach(controller.ready, id: \.id) { recipe in
                        VStack(alignment: .leading, spacing: 2) {
                            Text(recipe.model)
                            Text(recipe.detail)
                                .font(.system(size: 11.5))
                                .foregroundStyle(Theme.secondaryText)
                        }
                        .tag(Optional(recipe.id))
                    }
                }
                .pickerStyle(.radioGroup)
                .labelsHidden()
            }
            if replacing {
                Text("Switching stops \(controller.servingModels) first; its requests in flight end.")
                    .font(.system(size: 12))
                    .foregroundStyle(Theme.secondaryText)
            }
            HStack {
                Spacer()
                Button("Cancel", role: .cancel) { dismiss() }
                    .keyboardShortcut(.cancelAction)
                Button(replacing ? "Switch" : "Load") {
                    if let recipe {
                        pages.perform(.runRecipe(controller: controller.target, recipe: recipe, replace: replacing), pending: .load(controller.target))
                    }
                    dismiss()
                }
                .keyboardShortcut(.defaultAction)
                .disabled(controller.ready.isEmpty)
            }
        }
        .padding(20)
        .frame(width: 480)
    }
}

enum LocalFormat {
    private static let dayParser: DateFormatter = {
        let formatter = DateFormatter()
        formatter.dateFormat = "yyyy-MM-dd"
        formatter.timeZone = .gmt
        formatter.locale = Locale(identifier: "en_US_POSIX")
        return formatter
    }()

    static func compact(_ value: UInt64) -> String {
        compact(Double(value))
    }

    static func compact(_ value: Double) -> String {
        value.formatted(.number.notation(.compactName).precision(.fractionLength(0...1)))
    }

    static func tokens(_ value: Double) -> String {
        "\(compact(value)) token\(value == 1 ? "" : "s")"
    }

    static func measuredTokens(_ tokens: UInt64, measured: Bool) -> String {
        measured ? PageFormat.tokens(tokens) : "—"
    }

    static func decimal(_ value: Double) -> String {
        value.formatted(.number.precision(.fractionLength(1)))
    }

    static func whole(_ value: Double) -> String {
        value.formatted(.number.precision(.fractionLength(0)))
    }

    static func percent(_ value: Double) -> String {
        (value / 100).formatted(.percent.precision(.fractionLength(0)))
    }

    static func gigabytes(_ bytes: UInt64) -> String {
        whole(Double(bytes) / 1_073_741_824)
    }

    static func date(_ day: String) -> Date? {
        dayParser.date(from: day)
    }

    static var dayMonth: Date.FormatStyle {
        Date.FormatStyle.dateTime.day().month(.abbreviated)
    }

    static func day(_ date: Date, _ format: Date.FormatStyle = LocalFormat.dayMonth.year()) -> String {
        var style = format
        style.timeZone = .gmt
        return date.formatted(style)
    }

    static func ago(_ milliseconds: Int64) -> String {
        let seconds = Int(max(0, Date.now.timeIntervalSince1970 - TimeInterval(milliseconds) / 1000))
        return switch seconds {
        case ..<60: "\(seconds) s ago"
        case ..<3600: "\(seconds / 60) min ago"
        case ..<86_400: "\(seconds / 3600) h ago"
        default: "\(seconds / 86_400) d ago"
        }
    }

    static func loaded(_ milliseconds: Int64) -> String {
        guard let age = RelativeAge.age(millis: milliseconds) else { return "Loaded just now" }
        return "Loaded \(age.count.formatted()) \(age.count.plural(age.unit.rawValue)) ago"
    }
}
