import AVFoundation
import CoreImage
import SwiftUI
import UniformTypeIdentifiers

struct MovieColorButton: View {
    let player: AVPlayer
    let relative: String
    let source: @Sendable () -> AVURLAsset
    @State private var showing = false

    var body: some View {
        PanelIconButton("Adjust Video", symbol: "slider.horizontal.3") {
            player.pause()
            showing = true
        }
        .sheet(isPresented: $showing) {
            MovieColor(relative: relative, time: player.currentTime(), source: source)
        }
    }
}

private struct MovieTuning: Sendable, Equatable {
    var exposure = 0.0
    var saturation = 1.0

    func apply(_ image: CIImage) -> CIImage {
        image.applyingFilter("CIExposureAdjust", parameters: [kCIInputEVKey: exposure])
            .applyingFilter("CIColorControls", parameters: [kCIInputSaturationKey: saturation])
    }
}

private struct MovieColor: View {
    let relative: String
    let time: CMTime
    let source: @Sendable () -> AVURLAsset
    @Environment(\.dismiss) private var dismiss
    @State private var clip: MovieClip?
    @State private var preview: (settings: MovieTuning, image: CGImage)?
    @State private var tuning = MovieTuning()
    @State private var comparing = false
    @State private var saving: Task<Void, Never>?
    @State private var committing = false
    @State private var failure: String?

    private var canSave: Bool {
        !comparing && saving == nil && tuning != MovieTuning() && preview?.settings == tuning
    }

    var body: some View {
        VStack(spacing: 14) {
            HStack {
                Text((relative as NSString).lastPathComponent).font(.headline).lineLimit(1).truncationMode(.middle)
                Spacer()
                if clip != nil {
                    Toggle("Show Original", isOn: $comparing).toggleStyle(.button).disabled(saving != nil)
                }
            }
            if let clip {
                Image(comparing ? clip.original : preview?.image ?? clip.original, scale: 1, label: Text("Paused frame"))
                    .resizable().scaledToFit()
                    .frame(maxWidth: .infinity, maxHeight: .infinity)
                    .background(Theme.sidebar, in: RoundedRectangle(cornerRadius: 8))
                    .task(id: tuning) { await update(clip) }
                Grid(alignment: .leading, horizontalSpacing: 12, verticalSpacing: 8) {
                    adjustment("Exposure", $tuning.exposure, -2...2)
                    adjustment("Saturation", $tuning.saturation, 0...2)
                }
                .disabled(comparing || saving != nil)
            } else if failure == nil {
                ProgressView("Preparing frame…").frame(maxWidth: .infinity, maxHeight: .infinity)
            }
            if let failure {
                Text(failure).foregroundStyle(Theme.danger).fixedSize(horizontal: false, vertical: true)
            }
            HStack {
                if clip != nil {
                    Button("Reset") {
                        comparing = false
                        tuning = MovieTuning()
                    }
                    .disabled(tuning == MovieTuning() || saving != nil)
                    Text(saving == nil ? "Applies to the whole movie" : "Exporting movie…")
                        .font(.caption).foregroundStyle(Theme.secondaryText)
                }
                Spacer()
                Button("Cancel", role: .cancel) {
                    guard !committing else { return }
                    saving?.cancel()
                    dismiss()
                }
                .keyboardShortcut(.cancelAction)
                .disabled(committing)
                if let clip {
                    Button("Save Copy…") { save(clip) }
                        .keyboardShortcut(.defaultAction)
                        .disabled(!canSave)
                }
            }
        }
        .padding(20)
        .frame(width: 580, height: clip == nil && failure != nil ? 180 : 500)
        .background(Theme.canvas)
        .interactiveDismissDisabled(saving != nil)
        .onDisappear {
            if !committing { saving?.cancel() }
        }
        .task {
            do {
                let opened = try await MovieClip(source: source, time: time)
                try Task.checkCancellation()
                clip = opened
            } catch {
                if !Task.isCancelled {
                    failure = "Choose a playable SDR H.264 movie up to 5 minutes and 1080p, with one video track and at most one audio track."
                }
            }
        }
    }

    private func adjustment(_ label: String, _ value: Binding<Double>, _ range: ClosedRange<Double>) -> some View {
        GridRow {
            Text(label)
            Slider(value: value, in: range).accessibilityLabel(label)
            Text(value.wrappedValue, format: .number.precision(.fractionLength(2)))
                .monospacedDigit().foregroundStyle(Theme.secondaryText).frame(width: 50, alignment: .trailing)
        }
    }

    private func update(_ clip: MovieClip) async {
        do {
            let settings = tuning
            let image = try await clip.preview(settings)
            try Task.checkCancellation()
            preview = (settings, image)
            failure = nil
        } catch {
            guard !Task.isCancelled else { return }
            preview = nil
            failure = "Couldn’t render this frame. Reset and try again."
        }
    }

    private func save(_ clip: MovieClip) {
        guard canSave, let preview else { return }
        let panel = NSSavePanel()
        panel.allowedContentTypes = [.quickTimeMovie]
        panel.nameFieldStringValue = ((relative as NSString).lastPathComponent as NSString).deletingPathExtension + " adjusted.mov"
        guard panel.runModal() == .OK, let destination = panel.url else { return }
        saving = Task {
            do {
                try await clip.export(preview, to: destination) {
                    try Task.checkCancellation()
                    committing = true
                }
                dismiss()
            } catch MovieClip.Failure.orientation {
                if !Task.isCancelled { failure = "Couldn’t verify the movie’s orientation. Try a frame with more detail." }
            } catch MovieClip.Failure.nonlocal {
                if !Task.isCancelled { failure = "Choose a folder on a local drive." }
            } catch {
                if !Task.isCancelled { failure = "Couldn’t export a complete movie. Choose a new name in a writable folder." }
            }
            committing = false
            saving = nil
        }
    }
}

private struct MovieFormat {
    let size: CGSize
    let seconds: Double
    let videoEnd: CMTime
    let transformed: Bool
    let frame: Double
    let audio: CMTimeRange?

    init(_ asset: AVAsset) async throws {
        let (tracks, duration, playable, exportable) = try await asset.load(.tracks, .duration, .isPlayable, .isExportable)
        let videos = tracks.filter { $0.mediaType == .video }
        let sounds = tracks.filter { $0.mediaType == .audio }
        guard playable, exportable, duration.seconds > 0, duration.seconds <= 300,
              videos.count == 1, let video = videos.first, sounds.count <= 1, tracks.count == 1 + sounds.count
        else { throw CocoaError(.fileReadCorruptFile) }
        for track in tracks {
            let (enabled, local) = try await track.load(.isEnabled, .isSelfContained)
            guard enabled, local else { throw CocoaError(.fileReadCorruptFile) }
        }
        let (natural, transform, formats, traits, interval, range) = try await video.load(
            .naturalSize, .preferredTransform, .formatDescriptions, .mediaCharacteristics, .minFrameDuration, .timeRange
        )
        let bounds = CGRect(origin: .zero, size: natural).applying(transform).size
        guard !traits.contains(.containsHDRVideo), formats.count == 1, let format = formats.first,
              format.mediaSubType.rawValue == kCMVideoCodecType_H264,
              natural == CGSize(width: Int(format.dimensions.width), height: Int(format.dimensions.height)),
              max(natural.width, natural.height) <= 1920, min(natural.width, natural.height) <= 1080,
              [transform.a, transform.b, transform.c, transform.d].allSatisfy({ [-1, 0, 1].contains($0) }),
              abs(transform.a * transform.d - transform.b * transform.c) == 1,
              bounds == natural || bounds == CGSize(width: natural.height, height: natural.width),
              interval.seconds > 0, interval.seconds <= 1, range.start == .zero,
              abs(duration.seconds - range.duration.seconds) <= interval.seconds
        else { throw CocoaError(.fileReadCorruptFile) }
        size = bounds
        videoEnd = range.end
        transformed = !transform.isIdentity
        seconds = duration.seconds
        frame = interval.seconds
        audio = try await sounds.first?.load(.timeRange)
    }

    func matches(_ copy: MovieFormat) -> Bool {
        guard size == copy.size, abs(seconds - copy.seconds) <= frame,
              abs(videoEnd.seconds - copy.videoEnd.seconds) <= frame else { return false }
        switch (audio, copy.audio) {
        case (nil, nil): return true
        case let (source?, output?):
            return abs(source.start.seconds - output.start.seconds) <= frame
                && abs(source.end.seconds - output.end.seconds) <= frame
        default: return false
        }
    }
}

private actor MovieClip {
    enum Failure: Error { case nonlocal, orientation }

    let original: CGImage
    private let source: @Sendable () -> AVURLAsset
    private let format: MovieFormat
    private let position: CMTime
    private let context = CIContext(options: [.cacheIntermediates: false])

    init(source: @escaping @Sendable () -> AVURLAsset, time: CMTime) async throws {
        try Task.checkCancellation()
        let asset = source()
        let format = try await MovieFormat(asset)
        try Task.checkCancellation()
        let last = max(.zero, format.videoEnd - CMTime(seconds: format.frame / 2, preferredTimescale: 60_000))
        let position = time.isNumeric && time < format.videoEnd ? max(.zero, time) : last
        original = try await Self.frame(asset, at: position)
        self.position = position
        self.source = source
        self.format = format
    }

    private static func frame(_ asset: AVAsset, at time: CMTime, oriented: Bool = true) async throws -> CGImage {
        let generator = AVAssetImageGenerator(asset: asset)
        generator.appliesPreferredTrackTransform = oriented
        generator.maximumSize = CGSize(width: 960, height: 960)
        generator.requestedTimeToleranceBefore = .zero
        generator.requestedTimeToleranceAfter = .zero
        return try await generator.image(at: time).image
    }

    func preview(_ settings: MovieTuning) throws -> CGImage {
        try Task.checkCancellation()
        if settings == MovieTuning() { return original }
        return try render(original, settings)
    }

    private func render(_ source: CGImage, _ settings: MovieTuning) throws -> CGImage {
        let image = settings.apply(CIImage(cgImage: source))
        guard let output = context.createCGImage(image, from: image.extent) else { throw CocoaError(.fileReadUnknown) }
        return output
    }

    private func samples(_ image: CGImage) throws -> [UInt8] {
        var pixels = [UInt8](repeating: 0, count: 32 * 32 * 4)
        try pixels.withUnsafeMutableBytes { buffer in
            guard let space = CGColorSpace(name: CGColorSpace.sRGB),
                  let bitmap = CGContext(data: buffer.baseAddress, width: 32, height: 32, bitsPerComponent: 8, bytesPerRow: 128,
                                         space: space, bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue)
            else { throw CocoaError(.fileReadUnknown) }
            bitmap.interpolationQuality = .high
            bitmap.draw(image, in: CGRect(x: 0, y: 0, width: 32, height: 32))
        }
        return pixels
    }

    private func meanChannelError(_ a: [UInt8], _ b: [UInt8]) -> Double {
        let difference = zip(a, b).reduce(0) { $0 + abs(Int($1.0) - Int($1.1)) }
        return Double(difference) / (32 * 32 * 3)
    }

    private func verify(_ staged: URL, against approved: (settings: MovieTuning, image: CGImage)) async throws {
        let output = AVURLAsset(url: staged, options: [AVURLAssetReferenceRestrictionsKey: AVAssetReferenceRestrictions.forbidAll.rawValue])
        guard try await format.matches(MovieFormat(output)) else { throw CocoaError(.fileWriteUnknown) }
        let asset = source()
        let extra = [0.5, 0.25, 0.75].map { CMTime(seconds: format.videoEnd.seconds * $0, preferredTimescale: 60_000) }
        for time in [position] + extra {
            try Task.checkCancellation()
            let image = time == position ? approved.image : try await render(Self.frame(asset, at: time), approved.settings)
            let expected = try samples(image)
            let actual = try await samples(Self.frame(output, at: time))
            let error = meanChannelError(expected, actual)
            guard error <= 12 else { throw Failure.orientation }
            if !format.transformed { return }
            let raw = try await Self.frame(asset, at: time, oriented: false)
            let unrotated = try samples(render(raw, approved.settings))
            if meanChannelError(unrotated, actual) > error + 2 { return }
        }
        throw Failure.orientation
    }

    func export(_ approved: (settings: MovieTuning, image: CGImage), to destination: URL,
                beginCommit: @MainActor @Sendable () throws -> Void) async throws {
        try Task.checkCancellation()
        guard destination.isFileURL, (destination.host ?? "").isEmpty else { throw Failure.nonlocal }
        let parent = destination.deletingLastPathComponent().resolvingSymlinksInPath()
        guard (try? parent.resourceValues(forKeys: [.volumeIsLocalKey]).volumeIsLocal) == true
        else { throw Failure.nonlocal }
        let files = FileManager.default
        let asset = source()
        guard destination.pathExtension.lowercased() == "mov", !files.fileExists(atPath: destination.path),
              let session = AVAssetExportSession(asset: asset, presetName: AVAssetExportPresetHighestQuality)
        else { throw CocoaError(.fileWriteUnknown) }
        session.videoComposition = try await AVVideoComposition(applyingFiltersTo: asset) { [settings = approved.settings] frame in
            AVCIImageFilteringResult(resultImage: settings.apply(frame.sourceImage))
        }
        let folder = try files.url(for: .itemReplacementDirectory, in: .userDomainMask, appropriateFor: destination, create: true)
        defer {
            do { try files.removeItem(at: folder) }
            catch { NSLog("Could not remove the temporary movie: %@", error.localizedDescription) }
        }
        let staged = folder.appendingPathComponent("adjusted.mov")
        try Task.checkCancellation()
        try await session.export(to: staged, as: .mov)
        try Task.checkCancellation()
        try await verify(staged, against: approved)
        try await beginCommit()
        guard renamex_np(staged.path, destination.path, UInt32(RENAME_EXCL)) == 0 else {
            throw POSIXError(POSIXErrorCode(rawValue: errno) ?? .EIO)
        }
    }
}
