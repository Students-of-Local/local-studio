import LocalStudioKit
import SwiftUI

extension StudioStore {
    func runProjectScript(_ script: ProjectScript, in project: String) {
        inbox.setLastScript(script.id, in: project)
        panels.runProjectScript(project: project, script: script)
    }
}

extension ProjectScript {
    @MainActor var symbol: String {
        guard let icon, NSImage(systemSymbolName: icon, accessibilityDescription: nil) != nil else { return "play.fill" }
        return icon
    }
}

struct ProjectScriptsControl: View {
    let store: StudioStore
    let project: String

    var body: some View {
        let scripts = store.inbox.projectScripts[project] ?? []
        let last = store.inbox.lastScript(project)
        let preferred = scripts.first { $0.id == last } ?? scripts.first
        let name = preferred.map { "Run \($0.name)" } ?? "Project actions"
        let face = SplitMenuButton.Face(
            title: preferred?.name ?? "", icon: .symbol(preferred?.symbol ?? "play.fill"), name: name, help: preferred.map { "\(name): \($0.command)" } ?? name
        )
        SplitMenuButton(face: face, primary: preferred.map { script in { store.runProjectScript(script, in: project) } }, menu: { menu(scripts) })
            .fixedSize()
            .task(id: project) {
                if store.inbox.projectScripts[project] == nil {
                    store.inbox.loadProjectSettings(project)
                }
            }
    }

    private func menu(_ scripts: [ProjectScript]) -> [MenuNode] {
        scripts.map { script in
            .action(script.name, detail: CoreShortcut.display(script.keybinding)) { store.runProjectScript(script, in: project) }
        } + (scripts.isEmpty ? [] : [.divider("scripts")]) + [
            .action("Add Action…") { store.openProjectSettings(project) },
            .action("Import from local-studio.json") { importScripts() },
        ]
    }

    private func importScripts() {
        store.inbox.importProjectScripts(project) { outcome in
            GitRunner.report(store, outcome)
        }
    }
}
