import AppKit
import LocalStudioKit
import SwiftUI

struct KeybindingsSettings: View {
    let pages: PagesStore
    @State private var recording: String?
    @Environment(\.settingsQuery) private var query

    static func matches(_ binding: Keybinding, _ query: String) -> Bool {
        query.isEmpty || binding.title.localizedCaseInsensitiveContains(query) || binding.command.localizedCaseInsensitiveContains(query)
            || ShortcutFormat.display(binding.shortcut).localizedCaseInsensitiveContains(query)
    }

    var body: some View {
        SettingsForm {
            if pages.keybindings.isEmpty {
                Section {
                    Text("Waiting for the core…")
                        .foregroundStyle(Theme.secondaryText)
                }
            } else if areas.isEmpty {
                Section {
                    Text("No shortcuts match “\(query)”.")
                        .foregroundStyle(Theme.secondaryText)
                }
            }
            ForEach(areas, id: \.name) { area in
                Section {
                    ForEach(area.bindings, id: \.command) { binding in
                        KeybindingRow(binding: binding, pages: pages, recording: $recording)
                    }
                } header: {
                    Text(area.name)
                } footer: {
                    if area.name == areas.last?.name {
                        Text("Click a shortcut to record a new one; press Escape to cancel. Shortcuts marked Custom differ from the defaults.")
                            .font(.callout)
                            .foregroundStyle(Theme.secondaryText)
                    }
                }
            }
        }
    }

    private var areas: [(name: String, bindings: [Keybinding])] {
        pages.keybindings
            .filter { Self.matches($0, query) }
            .groupedInOrder(by: Self.area(of:))
            .map { (name: $0.key, bindings: $0.items) }
    }

    static func area(of binding: Keybinding) -> String {
        titleParts(binding.title).area
    }

    static func action(of binding: Keybinding) -> String {
        titleParts(binding.title).action
    }

    private static func titleParts(_ title: String) -> (area: String, action: String) {
        guard let colon = title.range(of: ": ") else { return (title, title) }
        return (String(title[..<colon.lowerBound]), String(title[colon.upperBound...]))
    }
}

private struct KeybindingRow: View {
    let binding: Keybinding
    let pages: PagesStore
    @Binding var recording: String?

    var body: some View {
        HStack(spacing: 10) {
            VStack(alignment: .leading, spacing: 2) {
                Text(KeybindingsSettings.action(of: binding))
                if let when = binding.when {
                    Text(WhenClause.describe(when))
                        .font(.system(size: 11.5))
                        .foregroundStyle(Theme.secondaryText)
                }
            }
            Spacer(minLength: 8)
            if binding.shortcut != binding.defaultShortcut {
                Text("Custom")
                    .font(.system(size: 10.5, weight: .medium))
                    .foregroundStyle(Theme.primary)
            }
            ShortcutRecorder(
                shortcut: binding.shortcut,
                recording: Binding(
                    get: { recording == binding.command },
                    set: { recording = $0 ? binding.command : nil }
                )
            ) { recorded in
                pages.setKeybinding(binding.command, shortcut: recorded)
            }
            Menu {
                Button("Reset to Default") {
                    pages.setKeybinding(binding.command, shortcut: binding.defaultShortcut)
                }
                .disabled(binding.shortcut == binding.defaultShortcut)
                Button("Remove Shortcut") {
                    pages.setKeybinding(binding.command, shortcut: nil)
                }
                .disabled(binding.shortcut == nil)
                Divider()
                Button("Copy Command ID") {
                    NSPasteboard.general.clearContents()
                    NSPasteboard.general.setString(binding.command, forType: .string)
                }
            } label: {
                Image(systemName: "ellipsis")
                    .icon(.control, .primary)
                    .frame(width: 28, height: 28)
                    .contentShape(Rectangle())
            }
            .menuStyle(.button)
            .buttonStyle(.plain)
            .menuIndicator(.hidden)
            .fixedSize()
            .help("Shortcut options")
            .accessibilityLabel("Shortcut options for \(binding.title)")
        }
    }
}

private struct ShortcutRecorder: View {
    let shortcut: String?
    @Binding var recording: Bool
    let record: (String) -> Void
    @State private var monitor: Any?

    var body: some View {
        Button {
            recording.toggle()
        } label: {
            Text(recording ? "Press shortcut…" : ShortcutFormat.label(shortcut))
                .font(.system(size: 12, weight: .medium, design: recording ? .default : .rounded))
                .foregroundStyle(recording ? Theme.primary : (shortcut == nil ? Theme.secondaryText : .primary))
                .padding(.horizontal, 8)
                .frame(minWidth: 64, minHeight: 22)
                .background(Theme.input, in: RoundedRectangle(cornerRadius: 6, style: .continuous))
                .overlay {
                    if recording {
                        RoundedRectangle(cornerRadius: 6, style: .continuous)
                            .strokeBorder(Theme.primary, lineWidth: 1)
                    }
                }
        }
        .buttonStyle(.plain)
        .accessibilityLabel(recording ? "Recording shortcut" : "Shortcut \(ShortcutFormat.label(shortcut))")
        .onChange(of: recording) { _, active in
            active ? start() : stop()
        }
        .onDisappear(perform: stop)
    }

    private func start() {
        stop()
        monitor = NSEvent.addLocalMonitorForEvents(matching: .keyDown) { event in
            if event.keyCode == 53, event.modifierFlags.intersection(.deviceIndependentFlagsMask).isDisjoint(with: [.command, .control, .option, .shift]) {
                recording = false
                return nil
            }
            if let value = ShortcutFormat.record(event) {
                record(value)
                recording = false
            }
            return nil
        }
    }

    private func stop() {
        if let monitor {
            NSEvent.removeMonitor(monitor)
        }
        monitor = nil
    }
}

enum ShortcutFormat {
    private static let names: [String: String] = [
        "return": "↩", "up": "↑", "down": "↓", "left": "←", "right": "→",
        "escape": "⎋", "tab": "⇥", "space": "Space", "delete": "⌫",
    ]

    private static let keyCodes: [UInt16: String] = [
        36: "return", 76: "return", 126: "up", 125: "down", 123: "left", 124: "right",
        53: "escape", 48: "tab", 49: "space", 51: "delete",
        122: "f1", 120: "f2", 99: "f3", 118: "f4", 96: "f5", 97: "f6", 98: "f7", 100: "f8", 101: "f9", 109: "f10", 103: "f11", 111: "f12",
    ]

    private static let modifiers: [(name: String, flag: NSEvent.ModifierFlags, event: EventModifiers)] = [
        ("cmd", .command, .command), ("ctrl", .control, .control), ("option", .option, .option), ("shift", .shift, .shift),
    ]

    private static let modifierGlyphs: [(name: String, glyph: String)] = [
        ("ctrl", "⌃"), ("option", "⌥"), ("shift", "⇧"), ("cmd", "⌘"),
    ]

    private static func modifierNames(_ flags: NSEvent.ModifierFlags) -> [String] {
        modifiers.filter { flags.contains($0.flag) }.map(\.name)
    }

    static func display(_ shortcut: String?) -> String {
        guard let shortcut, !shortcut.isEmpty else { return "" }
        let (held, key) = parse(shortcut)
        let glyphs = modifierGlyphs.filter { held.contains($0.name) }.map(\.glyph).joined()
        return glyphs + (names[key] ?? key.uppercased())
    }

    static func label(_ shortcut: String?) -> String {
        shortcut.map { display($0) } ?? "None"
    }

    static func parse(_ shortcut: String) -> (modifiers: Set<String>, key: String) {
        if shortcut.hasSuffix("++") {
            let head = shortcut.dropLast(2).split(separator: "+").map(String.init)
            return (Set(head), "+")
        }
        var parts = shortcut.split(separator: "+").map(String.init)
        let key = parts.popLast() ?? ""
        return (Set(parts), key)
    }

    static func record(_ event: NSEvent) -> String? {
        let parts = modifierNames(event.modifierFlags.intersection(.deviceIndependentFlagsMask))
        let key: String
        if let named = keyCodes[event.keyCode] {
            key = named
        } else if let base = event.characters(byApplyingModifiers: [])?.lowercased(), let first = base.first, !first.isWhitespace {
            key = String(first)
        } else {
            return nil
        }
        return (parts + [key]).joined(separator: "+")
    }

    static func recordShifted(_ event: NSEvent) -> String? {
        let flags = event.modifierFlags.intersection(.deviceIndependentFlagsMask)
        guard flags.contains(.shift), keyCodes[event.keyCode] == nil,
              let shifted = event.charactersIgnoringModifiers, shifted.count == 1, let character = shifted.first,
              !character.isLetter, !character.isWhitespace, shifted != event.characters(byApplyingModifiers: []) else { return nil }
        return (modifierNames(flags.subtracting(.shift)) + [shifted]).joined(separator: "+")
    }

    static func keyboardShortcut(_ shortcut: String?) -> KeyboardShortcut? {
        guard let shortcut, !shortcut.isEmpty else { return nil }
        let (held, key) = parse(shortcut)
        let flags = EventModifiers(modifiers.filter { held.contains($0.name) }.map(\.event))
        let equivalents: [String: KeyEquivalent] = [
            "return": .return, "up": .upArrow, "down": .downArrow, "left": .leftArrow, "right": .rightArrow,
            "escape": .escape, "tab": .tab, "space": .space, "delete": .delete,
        ]
        if let named = equivalents[key] { return KeyboardShortcut(named, modifiers: flags) }
        guard key.count == 1, let character = key.first else { return nil }
        return KeyboardShortcut(KeyEquivalent(character), modifiers: flags)
    }
}

enum WhenClause {
    static func describe(_ clause: String) -> String {
        let terms: [(String, String)] = [
            ("!terminalFocus", "outside the terminal"), ("terminalFocus", "in the terminal"),
            ("!editableFocus", "outside text fields"), ("previewFocus", "in the browser"),
            ("modelPickerOpen", "with the model picker open"), ("usagePageOpen", "on the Usage page"),
            ("isDesktop", "in the app"),
        ]
        let described = clause.components(separatedBy: "&&").map { part -> String in
            let trimmed = part.trimmingCharacters(in: .whitespaces)
            return terms.first { $0.0 == trimmed }?.1 ?? trimmed
        }
        let joined = described.joined(separator: ", ")
        return joined.prefix(1).uppercased() + joined.dropFirst()
    }
}
