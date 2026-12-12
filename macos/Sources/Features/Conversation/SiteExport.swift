import SwiftUI
import UniformTypeIdentifiers

struct SiteExport: View {
    enum Format: String { case html, svg }

    let code: String
    let format: Format
    @State private var activePanel: NSSavePanel?
    @State private var destination: URL?

    var body: some View {
        Button(format == .svg ? "Save SVG…" : "Save ZIP…") {
            let panel = NSSavePanel()
            switch format {
            case .svg:
                panel.allowedContentTypes = [.svg]
                panel.nameFieldStringValue = "Artwork.svg"
                panel.message = "Save this SVG source as shown. Opening it outside Preview can run scripts and load external content. Check the source before sharing."
            case .html:
                panel.allowedContentTypes = [.zip]
                panel.nameFieldStringValue = "Site.zip"
                panel.message = "Save just this HTML as index.html. Check the source for private data. Publishing can make it public and allow scripts and external requests blocked in Preview. Nothing uploads here."
            }
            activePanel = panel
            panel.begin { [weak panel] response in
                guard let panel, activePanel === panel else { return }
                activePanel = nil
                if response == .OK { destination = panel.url }
            }
        }
        .controlSize(.small)
        .disabled(destination != nil || activePanel != nil)
        .help(format == .svg ? "Save this SVG source" : "Save this HTML as a site ZIP")
        .onDisappear {
            let panel = activePanel
            activePanel = nil
            panel?.cancel(nil)
        }
        .task(id: destination) {
            guard let destination else { return }
            defer { self.destination = nil }
            do {
                try await Self.save(code, format: format, to: destination)
                if format == .html, !Task.isCancelled { offerDashboard() }
            } catch {
                if !Task.isCancelled { NSApp.presentError(error) }
            }
        }
    }

    private func offerDashboard() {
        let alert = NSAlert()
        alert.messageText = "Site ZIP saved"
        alert.informativeText = "To publish, open Workers & Pages in your Cloudflare account. Choose a Pages Direct Upload project, drag in the ZIP and review before deploying. Local Studio sends no file."
        alert.addButton(withTitle: "Done")
        alert.addButton(withTitle: "Open Workers & Pages")
        if alert.runModal() == .alertSecondButtonReturn,
           let dashboard = URL(string: "https://dash.cloudflare.com/?to=/:account/workers-and-pages") {
            if !NSWorkspace.shared.open(dashboard) {
                NSApp.presentError(URLError(.cannotOpenFile, userInfo: [NSLocalizedDescriptionKey: "Could not open Workers & Pages. Visit dash.cloudflare.com to upload the ZIP."]))
            }
        }
    }

    @concurrent static func save(_ code: String, format: Format, to destination: URL) async throws {
        try Task.checkCancellation()
        guard destination.isFileURL, await ArtifactPreview.supports(format.rawValue, code: code) else {
            throw CocoaError(.fileWriteInvalidFileName)
        }
        let data: Data
        switch format {
        case .svg:
            guard destination.pathExtension.lowercased() == "svg" else { throw CocoaError(.fileWriteInvalidFileName) }
            data = Data(code.utf8)
        case .html:
            data = try archive(code)
        }
        let files = FileManager.default
        let staging = try files.url(for: .itemReplacementDirectory, in: .userDomainMask, appropriateFor: destination, create: true)
        defer { try? files.removeItem(at: staging) }
        let output = staging.appending(path: "export")
        guard files.createFile(atPath: output.path, contents: data, attributes: [.posixPermissions: 0o600]) else {
            throw CocoaError(.fileWriteUnknown)
        }
        try Task.checkCancellation()
        guard rename(output.path, destination.path) == 0 else { throw POSIXError(POSIXErrorCode(rawValue: errno) ?? .EIO) }
    }

    nonisolated private static func archive(_ code: String) throws -> Data {
        let files = FileManager.default
        let folder = files.temporaryDirectory.appending(path: UUID().uuidString, directoryHint: .isDirectory)
        try files.createDirectory(at: folder, withIntermediateDirectories: false, attributes: [.posixPermissions: 0o700])
        let data: Data
        do {
            try Data(code.utf8).write(to: folder.appending(path: "index.html"), options: .withoutOverwriting)
            let zip = Process()
            zip.executableURL = URL(filePath: "/usr/bin/zip")
            zip.currentDirectoryURL = folder
            zip.environment = [:]
            zip.arguments = ["-Xq", "site.zip", "index.html"]
            try zip.run()
            zip.waitUntilExit()
            guard zip.terminationStatus == 0 else { throw CocoaError(.fileWriteUnknown) }
            data = try Data(contentsOf: folder.appending(path: "site.zip"))
        } catch {
            try files.removeItem(at: folder)
            throw error
        }
        try files.removeItem(at: folder)
        return data
    }
}
