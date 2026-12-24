import LocalStudioKit
import SwiftUI

struct SwarmCard: View {
    let run: SwarmRun
    let agents: [Subagent]
    @Bindable var panels: PanelState

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            HStack(alignment: .top, spacing: 8) {
                VStack(alignment: .leading, spacing: 2) {
                    Text(run.description)
                        .font(.system(size: 13, weight: .medium))
                    Text("\(finished) of \(run.agents.count) agents finished")
                        .font(.system(size: 11.5))
                        .foregroundStyle(Theme.secondaryText)
                        .monospacedDigit()
                }
                Spacer(minLength: 4)
                SwarmPill(style: SwarmStyle(run.state))
                if run.state == .running {
                    Button("Stop") { panels.cancelSwarm(run.id) }
                        .controlSize(.small)
                        .disabled(panels.cancelling.contains(run.id))
                        .accessibilityLabel("Stop Swarm")
                }
            }
            if case .failed(let error) = run.state {
                Text(error)
                    .font(.system(size: 12))
                    .foregroundStyle(Theme.diffRemoved)
                    .textSelection(.enabled)
            }
            ForEach(run.phases, id: \.title) { phase in
                Text(phase.title)
                    .font(.system(size: 11.5, weight: phase.state == .active ? .semibold : .regular))
                    .foregroundStyle(Theme.secondaryText)
                rows(run.agents.filter { $0.phase == phase.title })
            }
            rows(run.agents.filter { agent in !run.phases.contains { $0.title == agent.phase } })
            if let last = run.log.last {
                Text(last)
                    .font(.system(size: 11.5))
                    .foregroundStyle(Theme.secondaryText)
            }
        }
        .padding(10)
        .background(Theme.card, in: RoundedRectangle(cornerRadius: 8, style: .continuous))
    }

    private var finished: Int {
        run.agents.filter { $0.status != .queued && $0.status != .running }.count
    }

    private func rows(_ members: [SwarmAgent]) -> some View {
        ForEach(members, id: \.ordinal) { member in
            let key = "swarm:\(run.id):\(member.ordinal)"
            SwarmAgentRow(
                member: member,
                live: agents.first { $0.id == member.child },
                expanded: panels.expandedAgents.contains(key)
            ) {
                panels.expandedAgents.formSymmetricDifference([key])
            }
        }
    }
}

private struct SwarmAgentRow: View {
    let member: SwarmAgent
    let live: Subagent?
    let expanded: Bool
    let toggle: () -> Void

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            HStack(spacing: 8) {
                VStack(alignment: .leading, spacing: 2) {
                    Text(member.label)
                        .font(.system(size: 13))
                    if let model = member.model {
                        Text(model)
                            .font(.system(size: 11.5))
                            .foregroundStyle(Theme.secondaryText)
                    }
                }
                Spacer(minLength: 4)
                SwarmPill(style: SwarmStyle(member.status))
            }
            if expanded {
                MarkdownView(text: live?.answer ?? member.note ?? "No output yet.", size: 12.5)
                    .textSelection(.enabled)
            }
        }
        .padding(.vertical, 4)
        .contentShape(Rectangle())
        .onTapGesture(perform: toggle)
        .accessibilityElement(children: .contain)
        .accessibilityLabel(member.label)
        .accessibilityAction(named: expanded ? "Hide Details" : "Show Details") { toggle() }
    }
}

private struct SwarmPill: View {
    let style: SwarmStyle

    var body: some View {
        Text(style.label)
            .font(.system(size: 11))
            .foregroundStyle(style.tint)
    }
}

private struct SwarmStyle {
    let label: String
    let tint: Color

    init(_ state: SwarmState) {
        switch state {
        case .running: (label, tint) = ("Working", Color.accentColor)
        case .done: (label, tint) = ("Done", Theme.diffAdded)
        case .failed: (label, tint) = ("Incomplete", Theme.diffRemoved)
        case .cancelled: (label, tint) = ("Stopped", Theme.secondaryText)
        }
    }

    init(_ status: SwarmAgentStatus) {
        switch status {
        case .queued: (label, tint) = ("Waiting", Theme.secondaryText)
        case .running: (label, tint) = ("Working", Color.accentColor)
        case .done: (label, tint) = ("Done", Theme.diffAdded)
        case .reused: (label, tint) = ("Reused", Theme.diffAdded)
        case .failed: (label, tint) = ("Failed", Theme.diffRemoved)
        case .cancelled: (label, tint) = ("Stopped", Theme.secondaryText)
        }
    }
}
