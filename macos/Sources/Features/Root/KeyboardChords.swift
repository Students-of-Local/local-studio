import AppKit
import LocalStudioKit

enum ChordClause: String, CaseIterable {
    case terminalFocus
    case previewFocus
    case modelPickerOpen
    case usagePageOpen
    case timelineFocus
    case editableFocus
}

extension StudioStore {
    func routeChord(_ event: NSEvent, responder: NSResponder?) -> Bool {
        guard let spec = ShortcutFormat.record(event) else { return false }
        let flags = event.modifierFlags.intersection([.command, .control])
        let function = ShortcutFormat.parse(spec).key.range(of: "^f[0-9]+$", options: .regularExpression) != nil
        if responder?.handlesOwnKeys == true, flags.isEmpty, !function {
            return false
        }
        guard let command = chordCommand(spec, responder: responder) ?? ShortcutFormat.recordShifted(event).flatMap({ chordCommand($0, responder: responder) }) else {
            return false
        }
        dispatch(command)
        return true
    }

    func chordCommand(_ spec: String, responder: NSResponder?) -> String? {
        let chord = ShortcutFormat.parse(spec)
        let candidates = pages.keybindings.filter { binding in
            guard let shortcut = binding.shortcut else { return false }
            let parsed = ShortcutFormat.parse(shortcut)
            return parsed.key == chord.key && parsed.modifiers == chord.modifiers && clause(binding.when, responder: responder)
        }
        let ordered = candidates.sorted { Self.specificity($0.when) > Self.specificity($1.when) }
        return ordered.first { hasAction($0.command) }?.command
    }

    func clause(_ when: String?, responder: NSResponder?) -> Bool {
        guard let when else { return true }
        return when.components(separatedBy: "&&").allSatisfy { part in
            let token = part.trimmingCharacters(in: .whitespaces)
            let negated = token.hasPrefix("!")
            let name = String(token.trimmingPrefix("!"))
            return holds(name, responder: responder) != negated
        }
    }

    private func holds(_ name: String, responder: NSResponder?) -> Bool {
        guard let clause = ChordClause(rawValue: name) else { return true }
        switch clause {
        case .terminalFocus: return responder is TerminalSurfaceView
        case .previewFocus: return regionFocused(.rightPanel, responder: responder)
        case .modelPickerOpen: return conversation.modelPickerPresented
        case .usagePageOpen: return shell.route == .usage
        case .timelineFocus: return regionFocused(.timeline, responder: responder)
        case .editableFocus: return responder?.capturesKeys == true
        }
    }

    private func regionFocused(_ region: FocusRegion, responder: NSResponder?) -> Bool {
        shell.route == .thread && shell.region == region && responder?.capturesKeys != true
    }

    private static var specificities: [String: Int] = [:]

    static func specificity(_ when: String?) -> Int {
        guard let when else { return 0 }
        if let known = specificities[when] { return known }
        let clauses = ChordClause.allCases.filter(when.asserts).count
        specificities[when] = clauses
        return clauses
    }
}

extension String {
    func asserts(_ clause: ChordClause) -> Bool {
        contains(clause.rawValue) && !contains("!\(clause.rawValue)")
    }
}
