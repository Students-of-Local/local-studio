import AppKit
import AVFoundation
import ImageIO
import UniformTypeIdentifiers

struct MediaCopy {
    let type: UTType

    init?(relative: String) {
        guard let type = UTType(filenameExtension: (relative as NSString).pathExtension),
              [UTType.png, .jpeg, .tiff, .heic, .quickTimeMovie, .mpeg4Movie, .mpeg4Audio, .wav, .mp3].contains(type)
        else { return nil }
        self.type = type
    }

    var editor: String { type.conforms(to: .image) ? "Preview" : "QuickTime Player" }

    var application: URL {
        URL(fileURLWithPath: "/System/Applications/\(editor).app", isDirectory: true)
    }

    @MainActor func destination(for source: URL) -> URL? {
        let panel = NSSavePanel()
        panel.title = "Edit a Copy in \(editor)"
        panel.allowedContentTypes = [type]
        panel.directoryURL = source.deletingLastPathComponent()
        panel.nameFieldStringValue = "\(source.deletingPathExtension().lastPathComponent) copy.\(source.pathExtension)"
        return panel.runModal() == .OK ? panel.url : nil
    }

    @concurrent func save(_ source: URL, to destination: URL) async throws {
        let files = FileManager.default
        guard source.pathExtension.caseInsensitiveCompare(destination.pathExtension) == .orderedSame else {
            throw CocoaError(.fileWriteInvalidFileName)
        }
        let directory = try files.url(for: .itemReplacementDirectory, in: .userDomainMask, appropriateFor: destination, create: true)
        defer {
            do { try files.removeItem(at: directory) } catch { NSLog("Could not remove the temporary media copy: %@", error.localizedDescription) }
        }
        let staged = directory.appendingPathComponent(destination.lastPathComponent)
        try Task.checkCancellation()
        try files.copyItem(at: source, to: staged)
        guard try staged.resourceValues(forKeys: [.isRegularFileKey]).isRegularFile == true else {
            throw CocoaError(.fileReadUnsupportedScheme)
        }
        if type.conforms(to: .image) {
            guard let image = CGImageSourceCreateWithURL(staged as CFURL, nil),
                  CGImageSourceGetType(image) as String? == type.identifier, CGImageSourceGetCount(image) > 0
            else { throw CocoaError(.fileReadCorruptFile) }
        } else {
            let asset = AVURLAsset(url: staged)
            let track: AVMediaType = type.conforms(to: .audio) ? .audio : .video
            guard try await asset.load(.isPlayable), try await !asset.loadTracks(withMediaType: track).isEmpty else {
                throw CocoaError(.fileReadCorruptFile)
            }
        }
        try Task.checkCancellation()
        try files.linkItem(at: staged, to: destination)
    }
}
