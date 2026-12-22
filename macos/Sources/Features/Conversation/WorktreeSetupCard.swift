import LocalStudioKit
import SwiftUI

struct WorktreeSetupCard: View {
    let stages: [SetupStage]
    let done: Bool
    let error: String?
    let cancel: () -> Void
    let workLocally: () -> Void

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            HStack(spacing: 6) {
                Image(systemName: "arrow.triangle.branch")
                    .icon(.inline, .secondary)
                    .accessibilityHidden(true)
                Text(title)
                    .font(.system(size: 12.5, weight: .medium))
                Spacer(minLength: 0)
            }
            VStack(alignment: .leading, spacing: 4) {
                ForEach(stages.indices, id: \.self) { index in
                    StageRow(stage: stages[index])
                }
            }
            if let error {
                Text(error)
                    .font(.system(size: 12))
                    .foregroundStyle(.red)
                    .textSelection(.enabled)
                    .fixedSize(horizontal: false, vertical: true)
            }
            if !done || error != nil {
                HStack(spacing: 8) {
                    Spacer(minLength: 0)
                    Button("Cancel", action: cancel)
                        .help("Stop setting up the worktree and keep the draft")
                    Button("Work Locally", action: workLocally)
                        .help("Skip the worktree and start the thread in the project checkout")
                }
                .controlSize(.small)
            }
        }
        .padding(12)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(Theme.card, in: RoundedRectangle(cornerRadius: 12, style: .continuous))
        .overlay(RoundedRectangle(cornerRadius: 12, style: .continuous).strokeBorder(error == nil ? Theme.hairline : Color.red.opacity(0.3)))
        .accessibilityElement(children: .contain)
        .accessibilityLabel(title)
    }

    private var title: String {
        if error != nil {
            return "Worktree setup failed"
        }
        return done ? "Worktree ready" : "Setting up worktree"
    }
}

private struct StageRow: View {
    let stage: SetupStage

    var body: some View {
        let look = stage.state.look
        HStack(spacing: 8) {
            Group {
                switch look.mark {
                case .progress:
                    LogoMark()
                        .frame(width: 12, height: 12)
                case .symbol(let symbol, let tint):
                    Image(systemName: symbol)
                        .icon(.inline)
                        .foregroundStyle(tint)
                }
            }
            .frame(width: 18)
            .accessibilityHidden(true)
            Text(stage.name)
                .font(.system(size: 12.5))
                .foregroundStyle(look.name)
            if look.showsTail, let line = stage.outputTail.split(whereSeparator: \.isNewline).last {
                Text(line)
                    .font(.system(size: 11.5, design: .monospaced))
                    .foregroundStyle(Theme.secondaryText)
                    .lineLimit(1)
                    .truncationMode(.head)
            }
            Spacer(minLength: 0)
        }
        .frame(minHeight: 20)
        .accessibilityElement(children: .ignore)
        .accessibilityLabel("\(stage.name), \(look.label)")
        .help(stage.outputTail)
    }
}

private struct StageLook {
    enum Mark {
        case progress
        case symbol(String, Color)
    }

    let mark: Mark
    let label: String
    let name: Color
    let showsTail: Bool
}

private extension SetupStageState {
    var look: StageLook {
        switch self {
        case .pending: StageLook(mark: .symbol("clock", Theme.secondaryText), label: "pending", name: Theme.secondaryText, showsTail: false)
        case .running: StageLook(mark: .progress, label: "running", name: .primary, showsTail: true)
        case .done: StageLook(mark: .symbol("checkmark", Theme.secondaryText), label: "done", name: .primary, showsTail: false)
        case .failed: StageLook(mark: .symbol("xmark", .red), label: "failed", name: .primary, showsTail: true)
        case .skipped: StageLook(mark: .symbol("minus", Theme.secondaryText), label: "skipped", name: Theme.secondaryText, showsTail: false)
        }
    }
}
