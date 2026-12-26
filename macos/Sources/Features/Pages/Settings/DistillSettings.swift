import LocalStudioKit
import SwiftUI

extension DistillPhase {
    var running: Bool {
        switch self {
        case .writing, .trying: true
        case .capable, .notCapable, .failed, .cancelled: false
        }
    }

    var presentation: (title: String, symbol: String, tone: Color) {
        switch self {
        case .writing(let round):
            ("The teacher is writing the skill · round \(round)", "hourglass", Theme.secondaryText)
        case .trying(let round, let task, let tasks):
            ("The student is trying task \(task) of \(tasks) · round \(round)", "hourglass", Theme.secondaryText)
        case .capable(let confirmed):
            ("Capable · \(confirmed.checks.counted("check")) confirmed", "checkmark", Theme.success)
        case .notCapable: ("Not capable", "xmark", Theme.danger)
        case .failed(let message): ("Failed: \(message)", "xmark", Theme.danger)
        case .cancelled: ("Cancelled", "stop.fill", Theme.secondaryText)
        }
    }
}

struct DistillSheetRequest: Identifiable {
    let id = UUID()
    let student: ModelOption
}

struct DistillRow: View {
    let distill: DistillState
    let student: String
    let teacher: String
    let cancel: () -> Void
    let forget: () -> Void

    var body: some View {
        VStack(alignment: .leading, spacing: 4) {
            HStack(alignment: .firstTextBaseline, spacing: 8) {
                VStack(alignment: .leading, spacing: 2) {
                    Text(distill.task)
                        .lineLimit(2)
                    Text(detail)
                        .font(.system(size: 11.5))
                        .foregroundStyle(Theme.secondaryText)
                        .lineLimit(1)
                        .truncationMode(.middle)
                }
                Spacer()
                if distill.phase.running {
                    Button("Cancel", action: cancel)
                }
                Button("Forget", role: .destructive, action: forget)
            }
            IconLabel(status, symbol: distill.phase.presentation.symbol)
                .font(.system(size: 12))
                .foregroundStyle(distill.phase.presentation.tone)
                .textSelection(.enabled)
            if case .notCapable(let evidence) = distill.phase {
                Text(evidence.trimmingCharacters(in: .whitespacesAndNewlines))
                    .font(.system(size: 11.5))
                    .foregroundStyle(Theme.secondaryText)
                    .textSelection(.enabled)
                    .fixedSize(horizontal: false, vertical: true)
            }
            if case .capable = distill.phase {
                Text(distill.skillPath)
                    .font(.system(size: 11.5))
                    .foregroundStyle(Theme.secondaryText)
                    .lineLimit(1)
                    .truncationMode(.middle)
                    .textSelection(.enabled)
            }
        }
    }

    private var detail: String {
        let models = "\(student) · taught by \(teacher)"
        guard let skill = distill.skill else { return models }
        return "\(skill) · \(models)"
    }

    private var status: String {
        let title = distill.phase.presentation.title
        guard let judgedAt = distill.judgedAt else { return title }
        let date = Date(timeIntervalSince1970: Double(judgedAt) / 1000)
        return "\(title) · judged \(date.formatted(date: .abbreviated, time: .shortened))"
    }
}

struct DistillSheet: View {
    let pages: PagesStore
    let student: ModelOption
    let models: [ModelOption]
    @State private var teacher: ModelKey?
    @State private var task = ""
    @State private var submit = Submit.idle
    @Environment(\.dismiss) private var dismiss

    var body: some View {
        VStack(alignment: .leading, spacing: 14) {
            Text("Distill a skill for \(student.name)")
                .font(.system(size: 15, weight: .semibold))
            Text("The teacher writes a skill for the task. The student then tries it, and Eukhe's judge checks every try. The skill stays in Local Studio's data folder.")
                .font(.system(size: 12))
                .foregroundStyle(Theme.secondaryText)
                .fixedSize(horizontal: false, vertical: true)
            TextField("Task", text: $task, prompt: Text("Write release notes from a git log"), axis: .vertical)
                .lineLimit(3...6)
            Picker("Teacher", selection: $teacher) {
                Text("Choose a model").tag(ModelKey?.none)
                ForEach(teachers, id: \.self) { model in
                    Text(model.name).tag(Optional(model.modelKey))
                }
            }
            .pickerStyle(.menu)
            if case .failed(let error) = submit {
                IconLabel(error, symbol: "xmark.octagon.fill")
                    .foregroundStyle(Theme.danger)
                    .textSelection(.enabled)
            }
            HStack {
                Spacer()
                Button("Cancel", role: .cancel) { dismiss() }
                    .keyboardShortcut(.cancelAction)
                Button(submit == .starting ? "Starting…" : "Distill", action: start)
                    .keyboardShortcut(.defaultAction)
                    .disabled(request == nil)
            }
        }
        .padding(20)
        .frame(width: 480)
    }

    private enum Submit: Equatable {
        case idle
        case starting
        case failed(String)
    }

    private var teachers: [ModelOption] {
        models.filter { $0.configured && $0.modelKey != student.modelKey }
    }

    private var trimmed: String {
        task.trimmingCharacters(in: .whitespacesAndNewlines)
    }

    private var request: DistillRequest? {
        guard let teacher, !trimmed.isEmpty, submit != .starting else { return nil }
        return DistillRequest(student: student.modelKey, teacher: teacher, task: trimmed)
    }

    private func start() {
        guard let request else { return }
        submit = .starting
        pages.distillSkill(request) { outcome in
            switch outcome {
            case .done:
                submit = .idle
                dismiss()
            case .failed(let message):
                submit = .failed(message)
            }
        }
    }
}
