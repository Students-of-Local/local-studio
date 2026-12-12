import SwiftUI

struct ThemeProposal: View {
    let pages: PagesStore
    @State private var candidate: ThemeDefinition?
    @State private var failure: String?

    var body: some View {
        Button("Paste Theme…") {
            do throws(Invalid) {
                candidate = try Self.decode(NSPasteboard.general.string(forType: .string) ?? "")
            } catch {
                failure = error.message
            }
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

    struct Invalid: Error {
        let message: String
        init(_ message: String) { self.message = message }
    }

    static func decode(_ source: String) throws(Invalid) -> ThemeDefinition {
        guard source.utf8.count <= 16384 else { throw Invalid("Use at most 16 KiB for a theme.") }
        func colorName(_ key: String) -> String {
            String(key.unicodeScalars.prefix(48).map { (33...126).contains($0.value) ? Character($0) : "?" })
        }
        let format = Invalid("Copy one JSON theme with a light or dark appearance and a colors object.")
        let file: ThemeFile
        do {
            file = try JSONDecoder().decode(ThemeFile.self, from: Data(source.utf8))
        } catch DecodingError.typeMismatch(_, let context), DecodingError.valueNotFound(_, let context) {
            let path = context.codingPath
            guard path.count == 2, path[0].stringValue == "colors" else { throw format }
            throw Invalid("Give \(colorName(path[1].stringValue)) a hex string such as #227766.")
        } catch {
            throw format
        }
        guard let appearance = file.appearance, !file.colors.isEmpty else { throw format }
        if let version = file.version, version != 1 { throw Invalid("Use theme version 1 instead of \(version).") }
        guard file.id == nil, file.variants == nil else { throw Invalid("Remove id and variants from the theme.") }
        let label = (file.name ?? "").trimmingCharacters(in: .whitespacesAndNewlines)
        guard label.count <= 48, label.rangeOfCharacter(from: .controlCharacters) == nil,
              !label.unicodeScalars.contains(where: { $0.value == 0x2800 || $0.properties.isDefaultIgnorableCodePoint }),
              label.rangeOfCharacter(from: .alphanumerics.union(.symbols).union(.punctuationCharacters)) != nil else { throw Invalid("Give the theme a visible name up to 48 characters.") }
        let roles = Set(ThemeToken.allCases.compactMap(\.role))
        for (key, value) in file.colors {
            guard roles.contains(key) else { throw Invalid("Unknown theme color “\(colorName(key))”.") }
            guard value.utf8.count == 7, value.first == "#", value.dropFirst().allSatisfy({ $0.isASCII && $0.isHexDigit })
            else { throw Invalid("Give \(key) a six-digit hex color such as #227766.") }
        }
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
