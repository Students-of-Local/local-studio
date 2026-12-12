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

    @concurrent func save(_ source: URL, to destination: URL) async throws -> FileHandle {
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
        let flags = copyfile_flags_t(COPYFILE_ALL | COPYFILE_EXCL | COPYFILE_NOFOLLOW_SRC | COPYFILE_CLONE)
        guard copyfile(source.path, staged.path, nil, flags) == 0 else {
            throw POSIXError(POSIXErrorCode(rawValue: errno) ?? .EIO)
        }
        guard try staged.resourceValues(forKeys: [.isRegularFileKey]).isRegularFile == true else {
            throw CocoaError(.fileReadUnsupportedScheme)
        }
        if type.conforms(to: .image) {
            let options: [CFString: Any] = [kCGImageSourceCreateThumbnailFromImageAlways: true, kCGImageSourceThumbnailMaxPixelSize: 128]
            guard let image = CGImageSourceCreateWithURL(staged as CFURL, nil),
                  CGImageSourceGetType(image) as String? == type.identifier,
                  CGImageSourceCreateThumbnailAtIndex(image, 0, options as CFDictionary) != nil,
                  CGImageSourceGetStatusAtIndex(image, 0) == .statusComplete
            else { throw CocoaError(.fileReadCorruptFile) }
        } else {
            let asset = AVURLAsset(url: staged)
            let tracks = try await asset.load(.tracks)
            guard try await asset.load(.isPlayable),
                  tracks.contains(where: { $0.mediaType == .audio || (!type.conforms(to: .audio) && $0.mediaType == .video) })
            else { throw CocoaError(.fileReadCorruptFile) }
        }
        let handle = try FileHandle(forReadingFrom: staged)
        try Task.checkCancellation()
        guard renamex_np(staged.path, destination.path, UInt32(RENAME_EXCL)) == 0 else {
            throw POSIXError(POSIXErrorCode(rawValue: errno) ?? .EIO)
        }
        return handle
    }

    func check(_ destination: URL, against handle: FileHandle) throws {
        var saved = stat(), current = stat()
        guard fstat(handle.fileDescriptor, &saved) == 0, lstat(destination.path, &current) == 0,
              saved.st_dev == current.st_dev, saved.st_ino == current.st_ino
        else { throw CocoaError(.fileReadUnknown) }
    }
}
