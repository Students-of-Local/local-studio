import AVFoundation
import Speech
import SwiftUI

struct DictationTarget: Identifiable {
    let id = UUID()
    let draft: ComposerDraft
    let thread: String?
    let project: String?

    @MainActor func append(_ text: String, to current: ComposerDraft, thread: String?, project: String?) {
        let words = text.trimmingCharacters(in: .whitespacesAndNewlines)
        guard current === draft, self.thread == thread, self.project == project, !words.isEmpty else { return }
        if let last = draft.text.last, !last.isWhitespace { draft.text += " " }
        draft.text += words
    }
}

struct ComposerDictation: View {
    let append: (String) -> Void
    @State private var session = DictationSession()
    @Environment(\.dismiss) private var dismiss

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            Text("Dictate on this Mac").font(.headline)
            Text(session.language).foregroundStyle(Theme.secondaryText)
            ScrollView {
                Text(session.text.isEmpty ? session.prompt : session.text)
                    .textSelection(.enabled)
                    .frame(maxWidth: .infinity, alignment: .leading)
            }
            .frame(height: 100)
            if let error = session.error {
                Text(error).foregroundStyle(Theme.danger)
            }
            HStack {
                Button("Cancel", role: .cancel) { dismiss() }
                    .keyboardShortcut(.cancelAction)
                Spacer()
                switch session.phase {
                case .idle:
                    Button("Start") { session.start() }
                case .authorizing:
                    Text("Waiting for permission…")
                case .listening:
                    Button("Stop") { session.stop() }
                case .finishing:
                    Text("Finishing…")
                case .ready:
                    Button("Add to Draft") {
                        append(session.text)
                        dismiss()
                    }
                    .keyboardShortcut(.defaultAction)
                    .disabled(session.text.isEmpty)
                }
            }
        }
        .frame(width: 390)
        .padding(20)
        .background(Theme.canvas)
        .onDisappear { session.cancel() }
        .onReceive(NotificationCenter.default.publisher(for: NSApplication.didResignActiveNotification)) { _ in
            if session.phase == .listening { session.stop() }
        }
    }
}

@Observable @MainActor
final class DictationSession {
    enum Phase { case idle, authorizing, listening, finishing, ready }

    private(set) var phase = Phase.idle
    private(set) var text = ""
    private(set) var error: String?
    private let locale = Locale.current
    @ObservationIgnored private var engine: AVAudioEngine?
    @ObservationIgnored private var request: SFSpeechAudioBufferRecognitionRequest?
    @ObservationIgnored private var recognition: SFSpeechRecognitionTask?
    @ObservationIgnored private var timeout: Task<Void, Never>?

    var language: String { locale.localizedString(forIdentifier: locale.identifier) ?? locale.identifier }
    var prompt: String { phase == .listening ? "Listening…" : "Speak for up to one minute. Review the text before adding it to your message." }

    func start() {
        guard phase == .idle else { return }
        phase = .authorizing
        Task { [weak self, locale] in
            guard let recognizer = SFSpeechRecognizer(locale: locale),
                  recognizer.locale.language == locale.language, recognizer.supportsOnDeviceRecognition else {
                self?.finish("On-device dictation is unavailable for this language on this Mac.")
                return
            }
            let allowed = await withCheckedContinuation { continuation in
                SFSpeechRecognizer.requestAuthorization { continuation.resume(returning: $0 == .authorized) }
            }
            guard self?.phase == .authorizing else { return }
            guard allowed, await AVCaptureDevice.requestAccess(for: .audio) else {
                self?.finish("Allow Speech Recognition and Microphone in System Settings to dictate.")
                return
            }
            guard let self, phase == .authorizing else { return }
            guard NSApp.isActive, recognizer.isAvailable, recognizer.supportsOnDeviceRecognition else {
                finish("Dictation is unavailable. Reopen this sheet to try again.")
                return
            }
            listen(recognizer)
        }
    }

    private func listen(_ recognizer: SFSpeechRecognizer) {
        let engine = AVAudioEngine()
        let input = engine.inputNode
        let format = input.outputFormat(forBus: 0)
        guard format.sampleRate > 0, format.channelCount > 0 else {
            finish("No microphone is available.")
            return
        }
        let request = SFSpeechAudioBufferRecognitionRequest()
        request.requiresOnDeviceRecognition = true
        request.shouldReportPartialResults = true
        self.request = request
        self.engine = engine
        input.installTap(onBus: 0, bufferSize: 1024, format: format) { buffer, _ in request.append(buffer) }
        do {
            try engine.start()
        } catch {
            finish("Could not start the microphone.")
            return
        }
        phase = .listening
        recognition = recognizer.recognitionTask(with: request) { [weak self] result, error in
            let words = result?.bestTranscription.formattedString ?? ""
            let final = result?.isFinal == true
            let failed = error != nil
            Task { @MainActor in self?.receive(words, final: final, failed: failed) }
        }
        timeout = Task { [weak self] in
            try? await Task.sleep(for: .seconds(60))
            if !Task.isCancelled { self?.stop() }
        }
    }

    func receive(_ words: String, final: Bool, failed: Bool) {
        guard phase == .listening || phase == .finishing else { return }
        if !words.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty { text = words }
        if final || failed { finish(failed ? "Dictation stopped early." : nil) }
    }

    func stop() {
        guard phase == .listening else { return }
        phase = .finishing
        releaseInput()
        timeout?.cancel()
        timeout = Task { [weak self] in
            try? await Task.sleep(for: .seconds(3))
            if !Task.isCancelled { self?.finish("The final words may be missing.") }
        }
    }

    func cancel() {
        finish(nil)
        text = ""
    }

    private func releaseInput() {
        engine?.stop()
        engine?.inputNode.removeTap(onBus: 0)
        engine = nil
        request?.endAudio()
        request = nil
    }

    private func finish(_ message: String?) {
        guard phase != .ready else { return }
        phase = .ready
        timeout?.cancel()
        timeout = nil
        releaseInput()
        recognition?.cancel()
        recognition = nil
        error = message ?? (text.isEmpty ? "No speech detected." : nil)
    }
}
