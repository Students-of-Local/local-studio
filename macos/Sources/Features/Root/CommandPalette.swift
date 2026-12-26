import LocalStudioKit
import SwiftUI

struct PaletteItem: Identifiable {
    enum Icon {
        case symbol(String)
        case project(Project?)
        case status(ThreadRow)
    }

    let id: String
    let group: String
    let title: String
    var subtitle: String?
    var icon: Icon = .symbol("circle")
    var shortcut: String?
    var checked = false
    let action: @MainActor () -> Void
}

@MainActor
@Observable
final class PaletteSelection {
    var index = 0
    private(set) var reveal = 0
    @ObservationIgnored private var anchor = PaletteSelection.pointer

    func move(to target: Int, count: Int) {
        guard count > 0 else { return }
        let clamped = min(max(target, 0), count - 1)
        if index != clamped { index = clamped }
        anchor = Self.pointer
        reveal += 1
    }

    func reset() {
        if index != 0 { index = 0 }
        anchor = Self.pointer
        reveal += 1
    }

    func hover(_ offset: Int) {
        guard let event = NSApp.currentEvent, event.type == .mouseMoved, event.locationInWindow != anchor else { return }
        anchor = event.locationInWindow
        if index != offset { index = offset }
    }

    private static var pointer: NSPoint? {
        (NSApp.currentEvent?.window ?? NSApp.keyWindow)?.mouseLocationOutsideOfEventStream
    }
}

struct CommandPalette: View {
    private static let pageStep = 10

    let store: StudioStore
    let page: PalettePage
    @Environment(\.openSettings) private var openSettings
    @State private var query = ""
    @State private var selection = PaletteSelection()
    @State private var request: String?
    @State private var settled: String?
    @State private var failure: String?

    var body: some View {
        let items = items
        let heading = heading
        VStack(spacing: 0) {
            HStack(spacing: 8) {
                if let pageTitle = heading.title {
                    Button {
                        go(.root)
                    } label: {
                        Text(pageTitle)
                            .font(.system(size: 11.5, weight: .medium))
                            .foregroundStyle(Theme.secondaryText)
                            .padding(.horizontal, 7)
                            .frame(height: 20)
                            .background(Theme.input, in: RoundedRectangle(cornerRadius: 5, style: .continuous))
                    }
                    .buttonStyle(.plain)
                    .help("Back to all commands")
                } else {
                    Image(systemName: "magnifyingglass")
                        .icon(.control, .secondary)
                        .accessibilityHidden(true)
                }
                PaletteField(placeholder: heading.placeholder, text: query) { text in
                    query = text
                    selection.reset()
                } command: { command in
                    perform(command, items)
                }
                .frame(maxWidth: .infinity)
            }
            .padding(.horizontal, 14)
            .frame(height: 46)
            Divider()
            PaletteList(items: items, selection: selection, empty: emptyText)
        }
        .frame(width: 600)
        .background(Theme.overlay, in: RoundedRectangle(cornerRadius: 14, style: .continuous))
        .overlay(RoundedRectangle(cornerRadius: 14, style: .continuous).strokeBorder(Theme.hairline))
        .shadow(color: Theme.shadow, radius: 24, y: 10)
        .task(id: SearchToken(page: page, query: query)) {
            await search()
        }
        .onChange(of: arrived) { _, value in
            guard value else { return }
            settled = request
            selection.reset()
        }
    }

    private func perform(_ command: PaletteCommand, _ items: [PaletteItem]) -> Bool {
        let index = min(selection.index, max(items.count - 1, 0))
        switch command {
        case .up: selection.move(to: index - 1, count: items.count)
        case .down: selection.move(to: index + 1, count: items.count)
        case .pageUp: selection.move(to: index - Self.pageStep, count: items.count)
        case .pageDown: selection.move(to: index + Self.pageStep, count: items.count)
        case .first: selection.move(to: 0, count: items.count)
        case .last: selection.move(to: items.count - 1, count: items.count)
        case .submit:
            if items.indices.contains(index) {
                items[index].action()
            }
        case .cancel:
            if page != .root {
                go(.root)
            } else {
                store.shell.palette = nil
            }
        case .deleteBackward:
            guard query.isEmpty, page != .root else { return false }
            go(.root)
        }
        return true
    }

    private var heading: (title: String?, placeholder: String) {
        switch page {
        case .root: (nil, "Search commands, threads and projects")
        case .newThread: ("New thread in", "Search projects…")
        case .search(.files): ("Go to file", "Search files by name…")
        case .search(.text): ("Search project", "Search text in \(store.inbox.project(store.focusedProject)?.name ?? "the project")…")
        case .appearance: ("Appearance", "Choose appearance")
        }
    }

    private var emptyText: String {
        if let failure { return failure }
        switch page {
        case .search:
            if searchRoot == nil { return "Open a thread in a project to search its files." }
            if query.trimmingCharacters(in: .whitespaces).isEmpty { return "Type to search." }
            return request != nil && results == nil ? "Searching…" : "No matches."
        case .newThread: return "No matching projects."
        case .root, .appearance: return "No matching commands."
        }
    }

    private var items: [PaletteItem] {
        switch page {
        case .root: rootItems
        case .newThread: projectItems
        case .appearance: appearanceItems
        case .search: fileItems
        }
    }

    private var rootItems: [PaletteItem] {
        let needle = query.trimmingCharacters(in: .whitespaces)
        var result = actions.filter { Self.matches($0.title, needle) }
        let threads = store.inbox.threads
        if needle.isEmpty {
            result += threads.sorted { $0.updatedAt > $1.updatedAt }.prefix(6).map { threadItem($0, group: "Recent Threads") }
        } else {
            result += store.inbox.projects.filter { Self.matches($0.name, needle) }.map { project in
                PaletteItem(id: "project-\(project.id)", group: "Projects", title: project.name, subtitle: (project.path as NSString).abbreviatingWithTildeInPath, icon: .project(project)) {
                    store.newThread(in: project.id)
                }
            }
            result += threads.filter { Self.matches($0.title, needle) }.prefix(20).map { threadItem($0, group: "Threads") }
            result += commandItems.filter { Self.matches($0.title, needle) }
        }
        return result
    }

    private var commandItems: [PaletteItem] {
        let vim = store.vimKeys
        let toggle = PaletteItem(id: "vim", group: "Commands", title: vim ? "Turn Off Vim Keys" : "Turn On Vim Keys", icon: .symbol("keyboard")) {
            store.shell.palette = nil
            store.setVimMode(!vim)
        }
        return [toggle] + store.pages.keybindings.filter { store.canDispatch($0.command) }.map { binding in
            PaletteItem(id: "command-\(binding.command)", group: "Commands", title: binding.title, icon: .symbol("command"), shortcut: CoreShortcut.display(binding.shortcut)) {
                store.shell.palette = nil
                store.dispatch(binding.command)
            }
        }
    }

    private var actions: [PaletteItem] {
        let group = "Actions"
        let current = store.inbox.project(store.focusedProject ?? store.inbox.currentProject)
        var items = [
            PaletteItem(id: "new", group: group, title: current.map { "New Thread in \($0.name)" } ?? "New Thread", icon: .symbol("square.and.pencil"), shortcut: store.shortcutText("chat.newLocal")) {
                store.newThread(in: current?.id)
            },
            PaletteItem(id: "new-in", group: group, title: "New Thread in…", icon: .symbol("square.and.pencil"), shortcut: store.shortcutText("chat.new")) { go(.newThread) },
            PaletteItem(id: "new-none", group: group, title: "New Thread Without a Project", icon: .symbol("square.and.pencil"), shortcut: store.shortcutText("chat.newWithoutProject")) {
                store.newThread(in: nil)
            },
            PaletteItem(id: "add-project", group: group, title: "Add Project…", icon: .symbol("folder")) {
                store.shell.palette = nil
                store.addProjectInteractively()
            },
            PaletteItem(id: "clone", group: group, title: "Clone Repository…", icon: .symbol("arrow.down")) {
                store.shell.palette = nil
                store.shell.cloneShown = true
            },
            PaletteItem(id: "file", group: group, title: "Go to File…", icon: .symbol("doc"), shortcut: store.shortcutText("filePicker.toggle")) { go(.goToFile) },
            PaletteItem(id: "search", group: group, title: "Search Project…", icon: .symbol("magnifyingglass"), shortcut: store.shortcutText("projectSearch.toggle")) { go(.searchProject) },
            PaletteItem(id: "settings", group: group, title: "Open Settings", icon: .symbol("gearshape"), shortcut: "⌘,") {
                store.shell.palette = nil
                openSettings()
            },
            PaletteItem(id: "sidebar", group: group, title: "Toggle Sidebar", icon: .symbol("sidebar.leading"), shortcut: store.shortcutText("sidebar.toggle")) {
                store.shell.palette = nil
                store.toggleSidebar()
            },
            PaletteItem(id: "terminal", group: group, title: "Toggle Terminal", icon: .symbol("terminal"), shortcut: store.shortcutText("terminal.toggle")) {
                store.shell.palette = nil
                store.panels.toggleTerminal()
            },
            PaletteItem(id: "panel", group: group, title: "Toggle Right Panel", icon: .symbol("sidebar.trailing"), shortcut: store.shortcutText("rightPanel.toggle")) {
                store.shell.palette = nil
                store.panels.toggleRightPanel()
            },
            PaletteItem(id: "appearance", group: group, title: "Change Appearance…", icon: .symbol("circle.lefthalf.filled"), shortcut: store.shortcutText("appearance.cycle")) { go(.appearance) },
            PaletteItem(id: "usage", group: group, title: "Show Usage", icon: .symbol("gauge.with.needle"), shortcut: store.shortcutText("usage.open")) { store.show(.usage) },
            PaletteItem(id: "local", group: group, title: "Show Local Models", icon: .symbol("server.rack")) { store.show(.local) },
            PaletteItem(id: "pulls", group: group, title: "Show Pull Requests", icon: .symbol("arrow.triangle.branch")) { store.show(.pullRequests) },
            PaletteItem(id: "archive", group: group, title: "Show Archived Threads", icon: .symbol("archivebox")) { store.show(.archive) },
        ]
        if let row = store.focusedRow {
            items += [
                PaletteItem(id: "pin", group: group, title: "\(row.pinVerb) Thread", icon: .symbol("pin"), shortcut: store.shortcutText("thread.pin")) {
                    store.shell.palette = nil
                    store.togglePin([row.id])
                },
                PaletteItem(id: "settle", group: group, title: "\(row.settleVerb) Thread", icon: .symbol("checkmark"), shortcut: store.shortcutText("thread.settle")) {
                    store.shell.palette = nil
                    store.toggleSettle([row.id])
                },
                PaletteItem(id: "rename", group: group, title: "Rename Thread", icon: .symbol("pencil")) {
                    store.shell.palette = nil
                    store.shell.headerRenaming = true
                },
                PaletteItem(id: "regenerate", group: group, title: "Regenerate Thread Title", icon: .symbol("sparkles")) {
                    store.shell.palette = nil
                    store.inbox.regenerateTitles([row.id])
                },
                PaletteItem(id: "restart", group: group, title: "Restart Agent Session", icon: .symbol("arrow.clockwise")) {
                    store.shell.palette = nil
                    store.inbox.restart(row.id)
                },
                PaletteItem(id: "copy-ref", group: group, title: "Copy Thread Reference", icon: .symbol("doc.on.doc"), shortcut: store.shortcutText("thread.copyReference")) {
                    store.shell.palette = nil
                    store.copyReference(row.id)
                },
            ]
        }
        let commands = ["terminal": "terminal.toggle", "panel": "rightPanel.toggle"]
        return items.filter { item in commands[item.id].map(store.canDispatch) ?? true }
    }

    private var projectItems: [PaletteItem] {
        let needle = query.trimmingCharacters(in: .whitespaces)
        var result = store.inbox.projects.filter { Self.matches($0.name, needle) }.map { project in
            PaletteItem(id: project.id, group: "Projects", title: project.name, subtitle: (project.path as NSString).abbreviatingWithTildeInPath, icon: .project(project), checked: project.id == store.inbox.currentProject) {
                store.newThread(in: project.id)
            }
        }
        if Self.matches("No project", needle) {
            result.append(PaletteItem(id: "none", group: "Other", title: "No project", icon: .symbol("minus")) { store.newThread(in: nil) })
        }
        return result
    }

    private var appearanceItems: [PaletteItem] {
        let current = store.pages.settings?.colorScheme
        let options: [(LocalStudioKit.ColorScheme, String, String)] = [(.system, "System", "circle.lefthalf.filled"), (.light, "Light", "sun.max"), (.dark, "Dark", "moon")]
        return options.map { scheme, title, symbol in
            PaletteItem(id: title, group: "Appearance", title: title, icon: .symbol(symbol), checked: current == scheme) {
                store.shell.palette = nil
                store.setColorScheme(scheme)
            }
        }
    }

    private var fileItems: [PaletteItem] {
        guard let root = searchRoot, let results else { return [] }
        return results.enumerated().map { offset, hit in
            let id = "\(offset)-\(hit.relative)-\(hit.line ?? 0)"
            if let line = hit.line {
                return PaletteItem(id: id, group: hit.relative, title: "\(line)  \(hit.preview)", icon: .symbol("text.alignleft")) {
                    openHit(hit, in: root)
                }
            }
            let name = (hit.relative as NSString).lastPathComponent
            return PaletteItem(id: id, group: "Files", title: name, subtitle: (hit.relative as NSString).deletingLastPathComponent, icon: .symbol("doc")) {
                openHit(hit, in: root)
            }
        }
    }

    private func openHit(_ hit: SearchHit, in root: String) {
        store.shell.palette = nil
        store.panels.openFile(project: root, relative: hit.relative, line: hit.line)
    }

    private static func matches(_ text: String, _ needle: String) -> Bool {
        needle.isEmpty || text.localizedCaseInsensitiveContains(needle)
    }

    private var searchRoot: String? {
        store.workspacePath(for: store.focusedRow)
    }

    private var results: [SearchHit]? {
        request.flatMap { store.workspace.searchResults[$0] } ?? settled.flatMap { store.workspace.searchResults[$0] }
    }

    private var arrived: Bool {
        request.flatMap { store.workspace.searchResults[$0] } != nil
    }

    private func threadItem(_ row: ThreadRow, group: String) -> PaletteItem {
        PaletteItem(id: "\(group)-\(row.id)", group: group, title: row.title.threadTitle, subtitle: store.inbox.projectName(row.project), icon: .status(row)) {
            store.open(row.id)
        }
    }

    private func go(_ page: PalettePage) {
        store.shell.palette = page
    }

    private func search() async {
        guard case .search(let kind) = page, let root = searchRoot else { return }
        let needle = query.trimmingCharacters(in: .whitespaces)
        guard !needle.isEmpty else {
            request = nil
            settled = nil
            return
        }
        try? await Task.sleep(for: .milliseconds(120))
        guard !Task.isCancelled else { return }
        failure = nil
        let id = store.requests.issue { outcome in
            if case .failed(let message) = outcome { failure = message }
        }
        request = id
        store.core.run { studio in
            switch kind {
            case .files: studio.searchFiles(request: id, project: root, query: needle, limit: 50)
            case .text: studio.searchText(request: id, project: root, query: needle, limit: 100)
            }
        }
    }

    private struct SearchToken: Hashable {
        let page: PalettePage
        let query: String
    }
}

private struct PaletteList: View {
    private static let top = "palette-top"
    private static let visibleRows = 12
    private static let firstRows = 5

    let items: [PaletteItem]
    let selection: PaletteSelection
    let empty: String
    @State private var complete = false

    var body: some View {
        let selected = min(selection.index, items.count - 1)
        let full = items.count > Self.visibleRows
        ScrollViewReader { proxy in
            ScrollView {
                LazyVStack(alignment: .leading, spacing: 1) {
                    Color.clear.frame(height: 5).id(Self.top)
                    if items.isEmpty {
                        Text(empty)
                            .font(.system(size: 12.5))
                            .foregroundStyle(Theme.secondaryText)
                            .frame(maxWidth: .infinity)
                            .padding(.vertical, 22)
                    }
                    ForEach(Array(items.enumerated().prefix(complete || !full ? items.count : Self.firstRows)), id: \.element.id) { offset, item in
                        VStack(alignment: .leading, spacing: 1) {
                            if offset == 0 || items[offset - 1].group != item.group {
                                Text(item.group)
                                    .font(.system(size: 11, weight: .semibold))
                                    .foregroundStyle(Theme.secondaryText)
                                    .padding(.horizontal, 10)
                                    .padding(.top, offset == 0 ? 4 : 10)
                                    .padding(.bottom, 3)
                            }
                            PaletteRow(item: item, selected: offset == selected)
                                .onContinuousHover { phase in
                                    if case .active = phase { selection.hover(offset) }
                                }
                                .onTapGesture { item.action() }
                                .accessibilityElement(children: .combine)
                                .accessibilityAddTraits(offset == selected ? [.isButton, .isSelected] : .isButton)
                                .accessibilityAction { item.action() }
                        }
                        .id(item.id)
                    }
                }
                .padding([.horizontal, .bottom], 6)
            }
            .frame(minHeight: full ? 400 : 0, maxHeight: 400)
            .fixedSize(horizontal: false, vertical: !full)
            .scrollIndicators(.never)
            .task {
                await Idle.nextRefresh()
                complete = true
            }
            .onChange(of: selection.reveal) {
                guard !items.isEmpty else { return }
                let index = min(selection.index, items.count - 1)
                if index == 0 {
                    proxy.scrollTo(Self.top, anchor: .top)
                } else {
                    proxy.scrollTo(items[index].id)
                }
            }
        }
    }
}

private struct PaletteRow: View {
    let item: PaletteItem
    let selected: Bool

    var body: some View {
        HStack(spacing: 10) {
            icon
                .frame(width: 18)
            Text(item.title)
                .font(.system(size: 13))
                .foregroundStyle(tone(Theme.text))
                .lineLimit(1)
            if let subtitle = item.subtitle, !subtitle.isEmpty {
                Text(subtitle)
                    .font(.system(size: 12))
                    .foregroundStyle(detailTone)
                    .lineLimit(1)
                    .truncationMode(.middle)
            }
            Spacer(minLength: 8)
            if item.checked {
                Image(systemName: "checkmark")
                    .icon(.inline)
                    .foregroundStyle(tone(Theme.primary))
                    .accessibilityLabel("Selected")
            }
            if let shortcut = item.shortcut {
                Text(shortcut)
                    .font(.system(size: 11))
                    .foregroundStyle(detailTone)
            }
        }
        .padding(.horizontal, 10)
        .frame(height: 32)
        .contentShape(Rectangle())
        .background {
            if selected {
                RoundedRectangle(cornerRadius: 8, style: .continuous).fill(Theme.menuSelection)
            }
        }
    }

    private func tone(_ resting: Color) -> Color {
        selected ? Theme.menuSelectionText : resting
    }

    private var detailTone: Color {
        selected ? Theme.menuSelectionText.opacity(0.8) : Theme.secondaryText
    }

    @ViewBuilder private var icon: some View {
        switch item.icon {
        case .symbol(let name):
            Image(systemName: name)
                .icon(.inline)
                .foregroundStyle(tone(Theme.secondaryText))
                .accessibilityHidden(true)
        case .project(let project):
            ProjectTile(project: project, size: 16)
        case .status(let row):
            if let glyph = StatusBadge.glyph(row.status) {
                Image(systemName: glyph.symbol)
                    .icon(.inline)
                    .foregroundStyle(tone(glyph.tint))
                    .accessibilityLabel(glyph.title)
            } else {
                Image(systemName: "bubble.left")
                    .icon(.inline)
                    .foregroundStyle(tone(Theme.secondaryText))
                    .accessibilityHidden(true)
            }
        }
    }
}
