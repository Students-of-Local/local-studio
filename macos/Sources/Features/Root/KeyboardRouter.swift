import AppKit
import LocalStudioKit

struct NavInput: Equatable {
    enum Key: Equatable {
        case up, down, left, right, enter, space, delete, escape, home, end
        case text(String)
    }

    let key: Key
    let command: Bool
    let control: Bool
    let option: Bool

    init(_ key: Key, command: Bool = false, control: Bool = false, option: Bool = false) {
        self.key = key
        self.command = command
        self.control = control
        self.option = option
    }

    init?(_ event: NSEvent) {
        let flags = event.modifierFlags.intersection(.deviceIndependentFlagsMask)
        command = flags.contains(.command)
        control = flags.contains(.control)
        option = flags.contains(.option)
        switch event.keyCode {
        case 126: key = .up
        case 125: key = .down
        case 123: key = .left
        case 124: key = .right
        case 36, 76: key = .enter
        case 49: key = .space
        case 51, 117: key = .delete
        case 53: key = .escape
        case 115: key = .home
        case 119: key = .end
        default:
            guard let characters = event.charactersIgnoringModifiers, !characters.isEmpty,
                  characters.unicodeScalars.allSatisfy({ !CharacterSet.controlCharacters.contains($0) && $0.value < 0xF700 }) else { return nil }
            key = .text(characters)
        }
    }

    var plain: Bool {
        !command && !control && !option
    }
}

private enum CursorList {
    case sidebar
    case timeline
}

extension StudioStore {
    var vimKeys: Bool {
        pages.settings?.vimMode == true
    }

    func routeKey(_ input: NavInput, responder: NSResponder?) -> Bool {
        if responder?.handlesOwnKeys == true { return false }
        guard shell.route == .thread else { return false }
        switch shell.region {
        case .sidebar: return sidebarKey(input)
        case .timeline: return timelineKey(input)
        case .rightPanel:
            guard input.plain, input.key == .escape, responder == nil || responder is NSWindow else { return false }
            focus(.timeline)
            return true
        case .composer, .terminal: return false
        }
    }

    private func vimListKey(_ text: String, list: CursorList) {
        let keys = shell.keys
        let pending = keys.pendingG
        keys.pendingG = false
        switch text {
        case "j": moveCursor(list, 1)
        case "k": moveCursor(list, -1)
        case "G": cursorEdge(list, top: false)
        case "g":
            if pending { cursorEdge(list, top: true) } else { keys.pendingG = true }
        case "h": cycleFocus(-1)
        case "l": cycleFocus(1)
        case "/": focusSidebarSearch()
        case "i", "a": focus(.composer)
        default: break
        }
    }

    private func sidebarKey(_ input: NavInput) -> Bool {
        guard input.plain else { return false }
        switch input.key {
        case .down: moveCursor(.sidebar, 1)
        case .up: moveCursor(.sidebar, -1)
        case .home: cursorEdge(.sidebar, top: true)
        case .end: cursorEdge(.sidebar, top: false)
        case .right: cycleFocus(1)
        case .left: return false
        case .enter: openSidebarCursor(peek: false)
        case .space: openSidebarCursor(peek: true)
        case .delete: archiveSidebarCursor()
        case .escape: focus(.timeline)
        case .text(let text):
            if vimKeys {
                vimListKey(text, list: .sidebar)
                return true
            }
            if text == "/" {
                focus(.composer)
            } else {
                inbox.query += text
                focusSidebarSearch()
            }
        }
        return true
    }

    private func timelineKey(_ input: NavInput) -> Bool {
        if input == NavInput(.text("c"), command: true) {
            return copyTimelineMessage()
        }
        guard input.plain else { return false }
        switch input.key {
        case .down: moveCursor(.timeline, 1)
        case .up: moveCursor(.timeline, -1)
        case .home: cursorEdge(.timeline, top: true)
        case .end: cursorEdge(.timeline, top: false)
        case .left: cycleFocus(-1)
        case .right: return false
        case .enter, .space: activateTimelineCursor()
        case .escape: focus(.composer)
        case .delete: return false
        case .text(let text):
            if vimKeys {
                vimListKey(text, list: .timeline)
                return true
            }
            focus(.composer)
            if text != "/", let composer = mainWindow?.firstResponder as? ComposerNSTextView {
                composer.insertText(text, replacementRange: composer.selectedRange())
            }
        }
        return true
    }

    func focusSidebarSearch() {
        if !shell.sidebarVisible { shell.sidebarVisible = true }
        shell.region = .sidebar
        shell.searchFocusRequest += 1
    }

    private func moveCursor(_ list: CursorList, _ offset: Int) {
        switch list {
        case .sidebar:
            let order = inbox.visibleOrder
            guard !order.isEmpty else { return }
            shell.sidebarCursor = Self.step(order, from: shell.sidebarCursor, by: offset, unplaced: offset > 0 ? order.first : order.last)
        case .timeline:
            let ids = conversation.rows.map(\.id)
            guard !ids.isEmpty else { return }
            shell.timelineCursor = Self.step(ids, from: shell.timelineCursor, by: offset, unplaced: ids.last)
        }
    }

    private static func step<ID: Equatable>(_ ids: [ID], from cursor: ID?, by offset: Int, unplaced: ID?) -> ID? {
        guard let cursor, let index = ids.firstIndex(of: cursor) else { return unplaced }
        return ids[min(max(index + offset, 0), ids.count - 1)]
    }

    private func cursorEdge(_ list: CursorList, top: Bool) {
        switch list {
        case .sidebar:
            shell.sidebarCursor = top ? inbox.visibleOrder.first : inbox.visibleOrder.last
        case .timeline:
            shell.timelineCursor = top ? conversation.rows.first?.id : conversation.rows.last?.id
        }
    }

    func openSidebarCursor(peek: Bool) {
        guard let cursor = shell.sidebarCursor, inbox.thread(cursor) != nil else { return }
        open(cursor)
        if peek {
            shell.region = .sidebar
        } else {
            focus(.composer)
        }
    }

    func archiveSidebarCursor() {
        guard let cursor = shell.sidebarCursor, let row = inbox.thread(cursor), row.status != .working else { return }
        shell.confirmation = .archive([row.id])
    }

    private var timelineCursorRow: TimelineRow? {
        shell.timelineCursor.flatMap { cursor in conversation.rows.first { $0.id == cursor } }
    }

    func activateTimelineCursor() {
        if case .fold(let entry, _) = timelineCursorRow {
            conversation.toggleFold(entry.id)
        }
    }

    func copyTimelineMessage() -> Bool {
        guard let text = timelineCursorRow?.copyText, !text.isEmpty else { return false }
        copy(text)
        return true
    }
}

extension NSResponder {
    var handlesOwnKeys: Bool {
        capturesKeys || self is TerminalSurfaceView
    }
}

extension TimelineRow {
    @MainActor var copyText: String {
        switch self {
        case .entry(let entry, _): entry.item.kind.copyText
        case .tools(let entries): entries.map { $0.item.kind.copyText }.filter { !$0.isEmpty }.joined(separator: "\n")
        case .fold: ""
        }
    }
}

extension ItemKind {
    var copyText: String {
        switch self {
        case .user(let text, _, _, _): text
        case .assistant(let blocks, _, let error, _):
            blocks.compactMap { block in
                if case .text(let text) = block { return text }
                return nil
            }
            .joined(separator: "\n\n") + (error.map { "\n\n" + $0 } ?? "")
        case .tool(_, _, _, let summary, _, _, _, _, _, _, _): summary
        case .notice(_, let text): text
        case .compaction(let summary, _): summary
        case .runReport(_, _, let text): text
        case .turnSummary: ""
        }
    }
}
