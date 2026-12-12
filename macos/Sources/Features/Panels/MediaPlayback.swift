import AVKit
import LocalStudioKit
import SwiftUI

struct MediaPlayback: View {
    let project: String
    let relative: String
    let size: UInt64

    @State private var opening: Task<Void, Never>?
    @State private var current: Recording?
    @State private var failure: String?

    nonisolated private static let formats = [
        "mp3": "audio/mpeg", "m4a": "audio/mp4", "wav": "audio/wav",
        "mp4": "video/mp4", "m4v": "video/mp4", "mov": "video/quicktime",
    ]

    static func supports(_ relative: String) -> Bool {
        formats[(relative as NSString).pathExtension.lowercased()] != nil
    }

    var body: some View {
        VStack(spacing: 0) {
            HStack(spacing: 10) {
                Image(systemName: isMovie ? "film" : "waveform")
                    .icon(.display, .secondary)
                    .accessibilityHidden(true)
                VStack(alignment: .leading, spacing: 2) {
                    Text((relative as NSString).lastPathComponent)
                        .lineLimit(1)
                        .truncationMode(.middle)
                        .fontWeight(.medium)
                    Text(detail)
                        .font(.caption)
                        .foregroundStyle(Theme.secondaryText)
                        .monospacedDigit()
                }
                Spacer(minLength: 0)
                if let current, current.video {
                    MovieColorButton(player: current.player, relative: relative) { [file = current.file] in file.asset() }
                }
                if opening != nil || current != nil {
                    PanelIconButton("Close Player", symbol: "xmark") { close() }
                } else {
                    Button(failure == nil ? "Open Player" : "Try Again") { prepare() }
                }
            }
            .padding(12)
            if let current {
                PanelHairline()
                if current.video {
                    PlayerSurface(recording: current)
                }
                Transport(recording: current)
                    .onReceive(current.item.publisher(for: \.status)) { status in
                        if status == .failed, self.current?.item === current.item { failed() }
                    }
                    .onReceive(NotificationCenter.default.publisher(for: AVPlayerItem.failedToPlayToEndTimeNotification, object: current.item)) { _ in
                        if self.current?.item === current.item { failed() }
                    }
            } else if let failure {
                Text(failure).foregroundStyle(Theme.secondaryText).padding([.horizontal, .bottom], 12)
            }
        }
        .frame(maxWidth: current?.video == true ? .infinity : 500)
        .background(Theme.card)
        .clipShape(RoundedRectangle(cornerRadius: 12))
        .overlay(RoundedRectangle(cornerRadius: 12).strokeBorder(Theme.hairline))
        .padding(12)
        .onDisappear { close() }
        .onReceive(NotificationCenter.default.publisher(for: NSApplication.willTerminateNotification)) { _ in close() }
    }

    private var isMovie: Bool {
        current?.video ?? (Self.formats[(relative as NSString).pathExtension.lowercased()]?.hasPrefix("video/") == true)
    }

    private var detail: String {
        if opening != nil { return "Preparing playback…" }
        let format = (relative as NSString).pathExtension.uppercased()
        let bytes = ByteCountFormatter.string(fromByteCount: current?.file.bytes ?? Int64(clamping: size), countStyle: .file)
        if let current { return "\(format) · \(bytes) · \(current.duration)" }
        return "\(format) · \(bytes)"
    }

    private func close() {
        opening?.cancel()
        opening = nil
        current?.stop()
        current = nil
        failure = nil
    }

    private func failed() {
        close()
        failure = "This recording can’t play here. Check the file or try Quick Look."
    }

    private func prepare() {
        close()
        opening = Task {
            do {
                let file = try await Snapshot.make(project: project, relative: relative)
                let asset = file.asset()
                let (duration, playable, tracks) = try await asset.load(.duration, .isPlayable, .tracks)
                try Task.checkCancellation()
                for track in tracks {
                    guard try await track.load(.isSelfContained) else { throw CocoaError(.fileReadCorruptFile) }
                }
                try Task.checkCancellation()
                let video = tracks.contains { $0.mediaType == .video }
                guard playable, duration.seconds.isFinite, duration.seconds > 0,
                      video || tracks.contains(where: { $0.mediaType == .audio })
                else { throw CocoaError(.fileReadCorruptFile) }
                current = Recording(file: file, asset: asset, video: video, seconds: duration.seconds)
                opening = nil
            } catch {
                if !Task.isCancelled { failed() }
            }
        }
    }

    private final class Snapshot: Sendable {
        let url: URL
        let mime: String

        let bytes: Int64

        init(url: URL, mime: String, bytes: Int64) {
            self.url = url
            self.mime = mime
            self.bytes = bytes
        }

        func asset() -> AVURLAsset {
            AVURLAsset(url: url, options: [
                AVURLAssetReferenceRestrictionsKey: AVAssetReferenceRestrictions.forbidAll.rawValue,
                AVURLAssetOverrideMIMETypeKey: mime,
            ])
        }

        deinit { remove() }

        func remove() {
            do { try FileManager.default.removeItem(at: url.deletingLastPathComponent()) }
            catch CocoaError.fileNoSuchFile { return }
            catch { NSLog("Could not remove the playback snapshot: %@", error.localizedDescription) }
        }

        @concurrent static func make(project: String, relative: String) async throws -> Snapshot {
            try Task.checkCancellation()
            let ext = (relative as NSString).pathExtension.lowercased()
            guard let mime = formats[ext], let path = projectFilePath(project: project, relative: relative),
                  (path as NSString).pathExtension.lowercased() == ext else { throw CocoaError(.fileReadNoPermission) }
            let descriptor = open(path, O_RDONLY | O_NOFOLLOW_ANY | O_NONBLOCK)
            guard descriptor >= 0 else { throw CocoaError(.fileReadUnknown) }
            let file = FileHandle(fileDescriptor: descriptor, closeOnDealloc: true)
            defer { file.closeFile() }
            var info = stat()
            guard fstat(descriptor, &info) == 0, info.st_mode & S_IFMT == S_IFREG, info.st_size > 0 else {
                throw CocoaError(.fileReadCorruptFile)
            }
            let files = FileManager.default
            let folder = files.temporaryDirectory.appendingPathComponent(UUID().uuidString, isDirectory: true)
            try files.createDirectory(at: folder, withIntermediateDirectories: false, attributes: [.posixPermissions: 0o700])
            let copy = Snapshot(url: folder.appendingPathComponent("recording.\(ext)"), mime: mime, bytes: info.st_size)
            if fclonefileat(descriptor, AT_FDCWD, copy.url.path, 0) != 0 {
                guard info.st_size <= 64 * 1024 * 1024 else { throw CocoaError(.fileReadTooLarge) }
                try Data().write(to: copy.url, options: .withoutOverwriting)
                let output = try FileHandle(forWritingTo: copy.url)
                var remaining = Int(info.st_size)
                while remaining > 0 {
                    try Task.checkCancellation()
                    guard let chunk = try file.read(upToCount: min(remaining, 1_048_576)), !chunk.isEmpty
                    else { throw CocoaError(.fileReadCorruptFile) }
                    try output.write(contentsOf: chunk)
                    remaining -= chunk.count
                }
                try output.close()
            }
            try Task.checkCancellation()
            guard try copy.url.resourceValues(forKeys: [.fileSizeKey]).fileSize == Int(copy.bytes) else {
                throw CocoaError(.fileReadCorruptFile)
            }
            return copy
        }
    }

    private struct Recording {
        let file: Snapshot
        let item: AVPlayerItem
        let player: AVPlayer
        let video: Bool
        let seconds: Double
        var duration: String { time(seconds.rounded()) }

        func time(_ value: Double) -> String {
            Duration.seconds(value.rounded(.down)).formatted(.time(pattern: seconds >= 3600 ? .hourMinuteSecond : .minuteSecond))
        }

        @MainActor init(file: Snapshot, asset: AVURLAsset, video: Bool, seconds: Double) {
            self.file = file
            self.video = video
            self.seconds = seconds
            item = AVPlayerItem(asset: asset)
            player = AVPlayer(playerItem: item)
            player.allowsExternalPlayback = false
        }

        @MainActor func stop() {
            player.pause()
            player.replaceCurrentItem(with: nil)
            file.remove()
        }
    }

    private struct Transport: View {
        let recording: Recording
        @State private var seconds = 0.0
        @State private var dragging = false
        @State private var playing = false
        @State private var clock: Any?

        var body: some View {
            HStack(spacing: 10) {
                PanelIconButton(playing ? "Pause" : "Play", symbol: playing ? "pause.fill" : "play.fill") {
                    if playing {
                        recording.player.pause()
                    } else {
                        if recording.player.currentTime() >= recording.item.duration { seek(0) }
                        recording.player.play()
                    }
                }
                Slider(value: Binding(get: { seconds }, set: { value in
                    seconds = value
                    if !dragging { seek(value) }
                }), in: 0...recording.seconds, onEditingChanged: { editing in
                    dragging = editing
                    if !editing { seek(seconds) }
                })
                .accessibilityLabel("Playback position")
                .accessibilityValue(recording.time(seconds))
                Text(recording.time(seconds))
                    .monospacedDigit()
                    .foregroundStyle(Theme.secondaryText)
            }
            .padding(.horizontal, 10)
            .padding(.vertical, 6)
            .onReceive(recording.player.publisher(for: \.rate)) { playing = $0 != 0 }
            .onAppear {
                let step = CMTime(value: 1, timescale: 4)
                clock = recording.player.addPeriodicTimeObserver(forInterval: step, queue: .main) { time in
                    MainActor.assumeIsolated {
                        if !dragging, time.seconds.isFinite { seconds = min(max(0, time.seconds), recording.seconds) }
                    }
                }
            }
            .onDisappear {
                if let clock { recording.player.removeTimeObserver(clock) }
                clock = nil
            }
        }

        private func seek(_ target: Double) {
            recording.player.seek(to: CMTime(seconds: target, preferredTimescale: 600), toleranceBefore: .zero, toleranceAfter: .zero)
        }
    }

    private struct PlayerSurface: NSViewRepresentable {
        let recording: Recording

        func makeNSView(context: Context) -> AVPlayerView {
            let view = AVPlayerView()
            view.controlsStyle = .none
            view.allowsPictureInPicturePlayback = false
            return view
        }

        func updateNSView(_ view: AVPlayerView, context: Context) {
            if view.player !== recording.player { view.player = recording.player }
        }

        static func dismantleNSView(_ view: AVPlayerView, coordinator: ()) {
            view.player = nil
        }
    }
}
