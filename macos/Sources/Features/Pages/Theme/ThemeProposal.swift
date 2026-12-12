import SwiftUI

struct ThemeProposal: View {
    let pages: PagesStore
    @State private var candidate: ThemeDefinition?
    @State private var failure: String?

    var body: some View {
        Button("Paste Theme…") {
            guard let source = NSPasteboard.general.string(forType: .string),
                  let theme = Self.decode(source) else {
                failure = "Copy a theme up to 16 KiB with a name, light or dark appearance and colors like #227766. Use one appearance and no ID."
                return
            }
            candidate = theme
        }
        .help("Preview a Local Studio theme copied from a reply")
        .sheet(item: $candidate) { theme in
            let store = ThemeStore.shared
            let palette = Self.palette(theme, contrast: store.contrast)
            let issue = Self.problem(theme, palette: palette, pages: pages)
            VStack(alignment: .leading, spacing: 16) {
                Text(theme.label).font(.title2).lineLimit(2)
                Sample(palette: palette)
                Text(issue ?? "Save a new theme and switch to it. Your previous theme stays in the picker.")
                    .foregroundStyle(issue == nil ? Theme.secondaryText : Theme.danger)
                    .fixedSize(horizontal: false, vertical: true)
                HStack {
                    Spacer()
                    Button("Cancel") { candidate = nil }.keyboardShortcut(.cancelAction)
                    Button("Save and Use") {
                        if Self.install(theme, pages: pages) { candidate = nil }
                    }
                    .disabled(issue != nil)
                    .keyboardShortcut(.defaultAction)
                }
            }
            .padding(20)
            .frame(width: 420)
        }
        .alert("Couldn’t preview theme", isPresented: Binding(get: { failure != nil }, set: { if !$0 { failure = nil } })) {
            Button("OK") { failure = nil }
        } message: { Text(failure ?? "") }
    }

    static func decode(_ source: String) -> ThemeDefinition? {
        guard source.utf8.count <= 16384,
              let file = try? JSONDecoder().decode(ThemeFile.self, from: Data(source.utf8)),
              file.id == nil, file.variants == nil, file.version == nil || file.version == 1,
              let label = file.name?.trimmingCharacters(in: .whitespacesAndNewlines),
              (1...48).contains(label.count), label.rangeOfCharacter(from: .controlCharacters) == nil,
              let appearance = file.appearance, !file.colors.isEmpty else { return nil }
        let roles = Set(ThemeToken.allCases.compactMap(\.role))
        guard file.colors.allSatisfy({ key, value in
            roles.contains(key) && value.utf8.count == 7 && value.first == "#" && value.dropFirst().allSatisfy { $0.isASCII && $0.isHexDigit }
        }) else { return nil }
        let id = ThemeLibrary.identifier(for: label, taken: Set(ThemeStore.shared.themes.map(\.id)))
        return ThemeDefinition(id: id, label: label, appearance: appearance, colors: file.colors)
    }

    static func palette(_ theme: ThemeDefinition, contrast: UInt32) -> ThemePalette {
        ThemeStore.adjust(ThemeStore.resolve(theme, theme.appearance), contrast: Double(contrast), appearance: theme.appearance)
    }

    static func contrastIssue(_ palette: ThemePalette) -> String? {
        func check(_ foreground: ThemeToken, _ background: ThemeToken, _ minimum: Double) -> String? {
            let base = palette[background].flattened(over: palette[.canvas])
            let ratio = palette[foreground].flattened(over: base).contrast(with: base)
            guard ratio < minimum else { return nil }
            return "Increase contrast between \(foreground.role ?? foreground.rawValue) and \(background.role ?? background.rawValue) to at least \(minimum):1."
        }
        for background in [ThemeToken.canvas, .card, .sidebar, .message] {
            for text in [ThemeToken.text, .secondaryText] {
                if let issue = check(text, background, 4.5) { return issue }
            }
        }
        for token in ThemeToken.allCases where token == .codeText || token.rawValue.hasPrefix("syntax") {
            if let issue = check(token, .code, 4.5) { return issue }
        }
        return check(.primary, .canvas, 3)
    }

    static func problem(_ theme: ThemeDefinition, palette: ThemePalette, pages: PagesStore) -> String? {
        let store = ThemeStore.shared
        guard pages.settings != nil else { return "Wait for settings to load." }
        guard !store.editorOpen else { return "Close the theme editor before switching themes." }
        guard !store.themes.contains(where: { $0.id == theme.id || $0.label.localizedCaseInsensitiveCompare(theme.label) == .orderedSame })
        else { return "Use a new theme name to keep the original." }
        return contrastIssue(palette)
    }

    static func install(_ theme: ThemeDefinition, pages: PagesStore) -> Bool {
        let current = palette(theme, contrast: ThemeStore.shared.contrast)
        guard problem(theme, palette: current, pages: pages) == nil else { return false }
        pages.installTheme(theme, select: true)
        return true
    }

    struct Sample: View {
        let palette: ThemePalette

        private func ink(_ token: ThemeToken) -> Color { Color(nsColor: palette[token].nsColor) }

        var body: some View {
            VStack(alignment: .leading, spacing: 10) {
                HStack {
                    Text("Lecture notes").fontWeight(.semibold)
                    Spacer()
                    Text("Today").foregroundStyle(ink(.secondaryText))
                }
                Text("How far does the signal travel?")
                    .padding(8).background(ink(.message), in: RoundedRectangle(cornerRadius: 8))
                HStack(spacing: 0) {
                    Text("let ").foregroundStyle(ink(.syntaxKeyword))
                    Text("distance = ").foregroundStyle(ink(.syntaxDefault))
                    Text("speed * time").foregroundStyle(ink(.syntaxProperty))
                }
                .font(.body.monospaced())
                .padding(10)
                .frame(maxWidth: .infinity, alignment: .leading)
                .background(ink(.code), in: RoundedRectangle(cornerRadius: 8))
                Text("View calculation").foregroundStyle(ink(.primary))
            }
            .padding(16)
            .foregroundStyle(ink(.text))
            .background(ink(.canvas), in: RoundedRectangle(cornerRadius: 12))
        }
    }
}
