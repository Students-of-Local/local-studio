import LocalStudioKit
import SwiftUI

struct UsagePage: View {
    let store: StudioStore
    var leadingInset: CGFloat = 0
    @State private var mode: UsageMode

    init(store: StudioStore, leadingInset: CGFloat = 0, mode: UsageMode = .tokens) {
        self.store = store
        self.leadingInset = leadingInset
        _mode = State(initialValue: mode)
    }

    private var pages: PagesStore { store.pages }

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 0) {
                content
            }
            .padding(.horizontal, 40)
            .padding(.top, 12)
            .padding(.bottom, 32)
            .frame(maxWidth: .infinity, alignment: .leading)
        }
        .pageHeader {
            PageHeader("Usage", subtitle: pages.usageLoading ? "Updating…" : "Saved agent sessions, all projects", leadingInset: leadingInset) {
                ChromeIconButton("Refresh", symbol: "arrow.clockwise") { pages.loadUsage(pages.usagePeriod) }
            }
        }
        .background(Theme.canvas)
        .studioCommand("usage.cost", in: store) { mode = .cost }
        .studioCommand("usage.tokens", in: store) { mode = .tokens }
        .studioCommand("usage.limits", in: store) { mode = .limits }
        .studioCommand("usage.period.day", in: store) { pages.loadUsage(.day) }
        .studioCommand("usage.period.week", in: store) { pages.loadUsage(.week) }
        .studioCommand("usage.period.month", in: store) { pages.loadUsage(.month) }
        .studioCommand("usage.period.quarter", in: store) { pages.loadUsage(.quarter) }
        .onAppear { pages.loadUsage(pages.usagePeriod) }
    }

    @ViewBuilder private var content: some View {
        HStack(alignment: .firstTextBaseline, spacing: 6) {
            ForEach(UsageMode.allCases, id: \.self) { tab in
                DashboardTab(title: tab.title, active: mode == tab) { mode = tab }
            }
            Spacer(minLength: 12)
            if mode.metric != nil, let report = pages.usage {
                Text(TokenSummary.since(report.lifetime))
                    .font(.system(size: 13))
                    .foregroundStyle(Theme.secondaryText)
                    .lineLimit(1)
            }
        }
        .padding(.leading, -7)
        if let report = pages.usage {
            if let metric = mode.metric {
                UsageDashboard(report: report, metric: metric, period: pages.usagePeriod) { pages.loadUsage($0) }
            } else {
                UsageLimits(limits: report.limits, providers: pages.providers)
                    .padding(.top, 34)
            }
        } else if let error = pages.usageError {
            PageEmptyState(symbol: "exclamationmark.triangle.fill", title: "Couldn’t load usage", message: error)
                .frame(minHeight: 360)
        } else {
            PageEmptyState.loading("Loading usage…")
                .frame(minHeight: 360)
        }
    }
}

enum UsagePeriods {
    static let all: [UsagePeriod] = [.day, .week, .month, .quarter]

    private static func names(_ period: UsagePeriod) -> (title: String, heading: String) {
        switch period {
        case .day: ("24h", "Last 24 hours")
        case .week: ("7 days", "Last 7 days")
        case .month: ("30 days", "Last 30 days")
        case .quarter: ("90 days", "Last 90 days")
        }
    }

    static func title(_ period: UsagePeriod) -> String {
        names(period).title
    }

    static func heading(_ period: UsagePeriod) -> String {
        names(period).heading
    }
}

enum UsageMode: CaseIterable {
    case tokens, cost, limits

    var metric: UsageMetric? {
        switch self {
        case .tokens: .tokens
        case .cost: .cost
        case .limits: nil
        }
    }

    var title: String {
        metric?.title ?? "Limits"
    }
}
