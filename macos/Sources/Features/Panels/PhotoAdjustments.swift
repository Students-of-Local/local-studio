import CoreImage
import ImageIO
import LocalStudioKit
import SwiftUI
import UniformTypeIdentifiers

struct AdjustColorButton: View {
    let project: String
    let relative: String
    @State private var showing = false

    nonisolated static func supports(_ relative: String) -> Bool {
        ["jpg", "jpeg", "png"].contains((relative as NSString).pathExtension.lowercased())
    }

    var body: some View {
        PanelIconButton("Adjust Color", symbol: "slider.horizontal.3") { showing = true }
            .sheet(isPresented: $showing) {
                PhotoAdjustments(project: project, relative: relative)
            }
    }
}

private struct PhotoTuning: Equatable, Sendable {
    var exposure = 0.0
    var saturation = 1.0
    var contrast = 1.0
}

private struct PhotoAdjustments: View {
    let project: String
    let relative: String
    @Environment(\.dismiss) private var dismiss
    @State private var renderer: PhotoRender?
    @State private var preview: (tuning: PhotoTuning, image: CGImage)?
    @State private var tuning = PhotoTuning()
    @State private var comparing = false
    @State private var saving: Task<Void, Never>?
    @State private var committing = false
    @State private var failure: String?

    private var canSave: Bool {
        !comparing && saving == nil && tuning != PhotoTuning() && preview?.tuning == tuning
    }

    var body: some View {
        VStack(spacing: 14) {
            HStack {
                Text((relative as NSString).lastPathComponent).font(.headline).lineLimit(1).truncationMode(.middle)
                Spacer()
                Toggle("Show Original", isOn: $comparing)
                    .toggleStyle(.button)
                    .disabled(renderer == nil || saving != nil)
            }
            if let renderer {
                Image(comparing ? renderer.original : preview?.image ?? renderer.original, scale: 1, label: Text(comparing ? "Original photo" : "Adjusted photo"))
                    .resizable()
                    .scaledToFit()
                    .frame(maxWidth: .infinity, maxHeight: .infinity)
                    .background(Theme.sidebar, in: RoundedRectangle(cornerRadius: 8))
                    .task(id: tuning) { await update(renderer) }
                Grid(alignment: .leading, horizontalSpacing: 12, verticalSpacing: 8) {
                    adjustment("Exposure", $tuning.exposure, -2...2)
                    adjustment("Saturation", $tuning.saturation, 0...2)
                    adjustment("Contrast", $tuning.contrast, 0.5...1.5)
                }
                .disabled(comparing || saving != nil)
            } else if failure == nil {
                ProgressView("Preparing photo…").frame(maxWidth: .infinity, maxHeight: .infinity)
            }
            if let failure {
                Text(failure).foregroundStyle(Theme.danger)
            }
            HStack {
                Button("Reset") {
                    comparing = false
                    tuning = PhotoTuning()
                }
                .disabled(tuning == PhotoTuning() || saving != nil)
                Spacer()
                Button("Cancel", role: .cancel) {
                    guard !committing else { return }
                    saving?.cancel()
                    dismiss()
                }
                .keyboardShortcut(.cancelAction)
                .disabled(committing)
                if let renderer {
                    Button(saving == nil ? "Save Copy…" : "Saving…") { save(renderer) }
                        .keyboardShortcut(.defaultAction)
                        .disabled(!canSave)
                }
            }
        }
        .padding(20)
        .frame(width: 580, height: renderer == nil && failure != nil ? 180 : 540)
        .background(Theme.canvas)
        .task {
            do {
                let photo = try await PhotoRender.read(project: project, relative: relative)
                try Task.checkCancellation()
                renderer = photo
            } catch {
                if !Task.isCancelled { failure = "Choose a single JPEG or PNG up to 32 MiB, 16 megapixels and 8192 pixels per side." }
            }
        }
        .interactiveDismissDisabled(saving != nil)
        .onDisappear {
            if !committing { saving?.cancel() }
        }
    }

    private func adjustment(_ label: String, _ value: Binding<Double>, _ range: ClosedRange<Double>) -> some View {
        GridRow {
            Text(label)
            Slider(value: value, in: range).accessibilityLabel(label)
            Text(value.wrappedValue, format: .number.precision(.fractionLength(2)))
                .monospacedDigit()
                .foregroundStyle(Theme.secondaryText)
                .frame(width: 50, alignment: .trailing)
        }
    }

    private func update(_ renderer: PhotoRender) async {
        do {
            let request = tuning
            let result = try await renderer.preview(request)
            try Task.checkCancellation()
            preview = (request, result)
            failure = nil
        } catch {
            guard !Task.isCancelled else { return }
            preview = nil
            failure = "Couldn’t render the preview. Reset and try again."
        }
    }

    private func save(_ renderer: PhotoRender) {
        guard canSave, let request = preview?.tuning else { return }
        let panel = NSSavePanel()
        panel.allowedContentTypes = [.png]
        panel.directoryURL = URL(fileURLWithPath: project, isDirectory: true)
        panel.nameFieldStringValue = ((relative as NSString).lastPathComponent as NSString).deletingPathExtension + " adjusted.png"
        guard panel.runModal() == .OK, let destination = panel.url else { return }
        saving = Task {
            do {
                try await renderer.save(request, to: destination) {
                    try Task.checkCancellation()
                    committing = true
                }
                if !Task.isCancelled { dismiss() }
            } catch PhotoRender.Failure.render {
                if !Task.isCancelled { failure = "Couldn’t render the full-size photo. No copy was saved." }
            } catch CocoaError.fileReadCorruptFile {
                if !Task.isCancelled { failure = "The photo is damaged or incomplete. No copy was saved." }
            } catch {
                if !Task.isCancelled { failure = "Couldn’t save the copy. Choose a new name in a writable folder." }
            }
            committing = false
            saving = nil
        }
    }
}

private actor PhotoRender {
    enum Failure: Error { case render }

    let original: CGImage
    private let data: Data
    private let orientation: Int32
    private let context = CIContext(options: [.cacheIntermediates: false])

    @concurrent static func read(project: String, relative: String) async throws -> PhotoRender {
        try Task.checkCancellation()
        guard AdjustColorButton.supports(relative), let path = projectFilePath(project: project, relative: relative), AdjustColorButton.supports(path)
        else { throw CocoaError(.fileReadNoPermission) }
        let fd = open(path, O_RDONLY | O_NONBLOCK | O_NOFOLLOW_ANY)
        guard fd >= 0 else { throw CocoaError(.fileReadUnknown) }
        let file = FileHandle(fileDescriptor: fd, closeOnDealloc: true)
        defer { file.closeFile() }
        var info = stat()
        let limit = 32 * 1024 * 1024
        guard fstat(fd, &info) == 0, info.st_mode & S_IFMT == S_IFREG,
              info.st_size > 0, info.st_size <= limit,
              let data = try file.read(upToCount: Int(info.st_size) + 1), data.count == info.st_size
        else { throw CocoaError(.fileReadTooLarge) }
        try Task.checkCancellation()
        return try PhotoRender(data: data)
    }

    private init(data: Data) throws {
        let options = [kCGImageSourceShouldCache: false] as CFDictionary
        guard let source = CGImageSourceCreateWithData(data as CFData, options),
              let type = CGImageSourceGetType(source) as String?,
              [UTType.png.identifier, UTType.jpeg.identifier].contains(type),
              CGImageSourceGetCount(source) == 1,
              let properties = CGImageSourceCopyPropertiesAtIndex(source, 0, options) as? [CFString: Any],
              let width = properties[kCGImagePropertyPixelWidth] as? Int,
              let height = properties[kCGImagePropertyPixelHeight] as? Int,
              (1...8192).contains(width), (1...8192).contains(height), width * height <= 16_000_000
        else { throw CocoaError(.fileReadCorruptFile) }
        let thumb: [CFString: Any] = [
            kCGImageSourceCreateThumbnailFromImageAlways: true,
            kCGImageSourceCreateThumbnailWithTransform: true,
            kCGImageSourceThumbnailMaxPixelSize: 1024,
            kCGImageSourceShouldCacheImmediately: true,
        ]
        guard let original = CGImageSourceCreateThumbnailAtIndex(source, 0, thumb as CFDictionary),
              CGImageSourceGetStatusAtIndex(source, 0) == .statusComplete
        else { throw CocoaError(.fileReadCorruptFile) }
        self.original = original
        self.data = data
        orientation = properties[kCGImagePropertyOrientation] as? Int32 ?? 1
    }

    func preview(_ tuning: PhotoTuning) throws -> CGImage {
        try Task.checkCancellation()
        if tuning == PhotoTuning() { return original }
        return try render(CIImage(cgImage: original), tuning: tuning)
    }

    private func render(_ image: CIImage, tuning: PhotoTuning) throws -> CGImage {
        let result = image
            .applyingFilter("CIExposureAdjust", parameters: [kCIInputEVKey: tuning.exposure])
            .applyingFilter("CIColorControls", parameters: [
                kCIInputSaturationKey: tuning.saturation,
                kCIInputContrastKey: tuning.contrast,
            ])
        guard let space = CGColorSpace(name: CGColorSpace.sRGB),
              let output = context.createCGImage(result, from: result.extent, format: .RGBA8, colorSpace: space)
        else { throw Failure.render }
        return output
    }

    func save(_ tuning: PhotoTuning, to destination: URL, beginCommit: @MainActor @Sendable () throws -> Void) async throws {
        try Task.checkCancellation()
        let decode = [kCGImageSourceShouldCacheImmediately: true, kCGImageSourceShouldCache: true] as CFDictionary
        guard destination.isFileURL, destination.pathExtension.lowercased() == "png",
              let source = CGImageSourceCreateWithData(data as CFData, nil),
              let image = CGImageSourceCreateImageAtIndex(source, 0, decode),
              CGImageSourceGetStatusAtIndex(source, 0) == .statusComplete else { throw CocoaError(.fileReadCorruptFile) }
        let adjusted = try render(CIImage(cgImage: image).oriented(forExifOrientation: orientation), tuning: tuning)
        try Task.checkCancellation()
        let files = FileManager.default
        let folder = try files.url(for: .itemReplacementDirectory, in: .userDomainMask, appropriateFor: destination, create: true)
        defer {
            do { try files.removeItem(at: folder) }
            catch { NSLog("Could not remove the temporary photo: %@", error.localizedDescription) }
        }
        let staged = folder.appendingPathComponent("adjusted.png")
        guard let output = CGImageDestinationCreateWithURL(staged as CFURL, UTType.png.identifier as CFString, 1, nil)
        else { throw CocoaError(.fileWriteUnknown) }
        CGImageDestinationAddImage(output, adjusted, nil)
        guard CGImageDestinationFinalize(output) else { throw CocoaError(.fileWriteUnknown) }
        try await beginCommit()
        guard renamex_np(staged.path, destination.path, UInt32(RENAME_EXCL)) == 0 else {
            throw POSIXError(POSIXErrorCode(rawValue: errno) ?? .EIO)
        }
    }
}
