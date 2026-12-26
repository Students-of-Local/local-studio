import AppKit
import SwiftUI

struct EditorApp: Identifiable, Equatable {
    let id: String
    let name: String
    let url: URL
    let icon: NSImage

    init(id: String, name: String, url: URL) {
        self.id = id
        self.name = name
        self.url = url
        icon = NSWorkspace.shared.icon(forFile: url.path)
        icon.size = NSSize(width: 16, height: 16)
    }
}

@MainActor
enum EditorLauncher {
    static let favoriteKey = "favoriteEditor"

    private static let candidates: [(String, String)] = [
        ("com.apple.dt.Xcode", "Xcode"),
        ("com.microsoft.VSCode", "VS Code"),
        ("com.todesktop.230313mzl4w4u92", "Cursor"),
        ("dev.zed.Zed", "Zed"),
        ("com.apple.finder", "Finder"),
        ("com.apple.Terminal", "Terminal"),
        ("com.mitchellh.ghostty", "Ghostty"),
        ("com.googlecode.iterm2", "iTerm"),
    ]

    static let installed: [EditorApp] = candidates.compactMap { bundle, name in
        NSWorkspace.shared.urlForApplication(withBundleIdentifier: bundle).map { EditorApp(id: bundle, name: name, url: $0) }
    }

    static func favorite(_ stored: String?) -> EditorApp? {
        installed.first { $0.id == stored } ?? installed.first
    }

    static func open(_ path: String, with app: EditorApp) {
        let target = URL(fileURLWithPath: path, isDirectory: true)
        NSWorkspace.shared.open([target], withApplicationAt: app.url, configuration: NSWorkspace.OpenConfiguration())
    }

    static func openFavorite(_ path: String) {
        guard let app = favorite(UserDefaults.standard.string(forKey: favoriteKey)) else { return }
        open(path, with: app)
    }
}

struct OpenInEditorButton: View, Equatable {
    let store: StudioStore
    let enabled: Bool
    @AppStorage(EditorLauncher.favoriteKey) private var favoriteID = ""

    nonisolated static func == (lhs: Self, rhs: Self) -> Bool {
        lhs.store === rhs.store && lhs.enabled == rhs.enabled
    }

    var body: some View {
        let favorite = EditorLauncher.favorite(favoriteID)
        let title = favorite.map { "Open in \($0.name)" } ?? "Open in editor"
        SplitMenuButton(face: .init(title: "Open", icon: favorite.map { .image($0.icon) }, name: title, help: title)) {
            if let favorite {
                open(with: favorite)
            }
        } menu: {
            guard !EditorLauncher.installed.isEmpty else { return [.action("No installed editors found", enabled: false) {}] }
            return EditorLauncher.installed.map { app in
                .action("Open in \(app.name)", image: app.icon) {
                    favoriteID = app.id
                    open(with: app)
                }
            }
        }
        .fixedSize()
        .disabled(!enabled)
    }

    private func open(with app: EditorApp) {
        guard let path = store.workspacePath(for: store.focusedRow) else { return }
        EditorLauncher.open(path, with: app)
    }
}
