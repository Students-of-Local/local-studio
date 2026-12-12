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
                if opening != nil || current != nil {
                    PanelIconButton("Close Player", symbol: "xmark") { close() }
                } else {
                    Button(failure == nil ? "Open Player" : "Try Again") { prepare() }
                }
            }
            .padding(12)
            if let current {
                PanelHairline()
                PlayerSurface(recording: current)
                    .frame(height: current.video ? nil : 52)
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
    }

    private var isMovie: Bool {
        current?.video ?? (Self.formats[(relative as NSString).pathExtension.lowercased()]?.hasPrefix("video/") == true)
    }

    private var detail: String {
        if opening != nil { return "Preparing playback…" }
        let format = (relative as NSString).pathExtension.uppercased()
        let bytes = ByteCountFormatter.string(fromByteCount: Int64(clamping: size), countStyle: .file)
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
                let asset = AVURLAsset(url: file.url, options: [
                    AVURLAssetReferenceRestrictionsKey: AVAssetReferenceRestrictions.forbidAll.rawValue,
                    AVURLAssetOverrideMIMETypeKey: file.mime,
                ])
                let (duration, playable, tracks) = try await asset.load(.duration, .isPlayable, .tracks)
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

        init(url: URL, mime: String) {
            self.url = url
            self.mime = mime
        }

        deinit {
            do { try FileManager.default.removeItem(at: url.deletingLastPathComponent()) }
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
            let copy = Snapshot(url: folder.appendingPathComponent("recording.\(ext)"), mime: mime)
            if fclonefileat(descriptor, AT_FDCWD, copy.url.path, 0) != 0 {
                let limit = 64 * 1024 * 1024
                guard info.st_size <= limit, let data = try file.read(upToCount: Int(info.st_size)), data.count == info.st_size
                else { throw CocoaError(.fileReadTooLarge) }
                try Task.checkCancellation()
                try data.write(to: copy.url, options: .withoutOverwriting)
            }
            try Task.checkCancellation()
            return copy
        }
    }

    private struct Recording {
        let file: Snapshot
        let item: AVPlayerItem
        let player: AVPlayer
        let video: Bool
        let duration: String

        @MainActor init(file: Snapshot, asset: AVURLAsset, video: Bool, seconds: Double) {
            self.file = file
            self.video = video
            duration = Duration.seconds(seconds).formatted(.time(pattern: seconds >= 3600 ? .hourMinuteSecond : .minuteSecond))
            item = AVPlayerItem(asset: asset)
            player = AVPlayer(playerItem: item)
            player.allowsExternalPlayback = false
        }

        @MainActor func stop() {
            player.pause()
            player.replaceCurrentItem(with: nil)
        }
    }

    private struct PlayerSurface: NSViewRepresentable {
        let recording: Recording

        func makeNSView(context: Context) -> AVPlayerView {
            let view = AVPlayerView()
            view.controlsStyle = .inline
            view.showsFullScreenToggleButton = recording.video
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
