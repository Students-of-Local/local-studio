import Foundation

enum ThemeImportError: LocalizedError {
    case notJSON
    case noCanvas
    case noColors

    var errorDescription: String? {
        switch self {
        case .notJSON: "The file is not a JSON theme."
        case .noCanvas: "That VS Code theme has no \u{201C}editor.background\u{201D} color, so there is nothing to build a palette from."
        case .noColors: "The theme file has no colors."
        }
    }
}

enum ThemeImport {
    static func load(_ data: Data, taken: Set<String>) throws -> ThemeDefinition {
        guard let object = try? JSONSerialization.jsonObject(with: data, options: [.json5Allowed]) as? [String: Any] else {
            throw ThemeImportError.notJSON
        }
        if isVSCode(object) {
            return try vsCode(object, taken: taken)
        }
        return try themeFile(object, taken: taken)
    }

    static func isVSCode(_ object: [String: Any]) -> Bool {
        if (object["version"] as? Int) == 1 { return false }
        let colors = object["colors"] as? [String: Any] ?? [:]
        return colors.keys.contains { $0.contains(".") } || object["tokenColors"] is [Any]
    }

    private static func themeFile(_ object: [String: Any], taken: Set<String>) throws -> ThemeDefinition {
        guard let rawColors = object["colors"] as? [String: Any] else { throw ThemeImportError.noColors }
        let colors = rawColors.compactMapValues { value -> String? in
            guard let text = value as? String, ThemeColorParser.parse(text) != nil else { return nil }
            return text
        }
        guard !colors.isEmpty else { throw ThemeImportError.noColors }
        let name = (object["name"] as? String) ?? (object["label"] as? String) ?? "Imported theme"
        let appearance = (object["appearance"] as? String).flatMap(ThemeAppearance.init(rawValue:)) ?? colors["canvas"].flatMap(ThemeColorParser.parse)?.appearance ?? .dark
        var variants: [String: [String: String]] = [:]
        for (key, value) in object["variants"] as? [String: Any] ?? [:] {
            guard let mode = ThemeAppearance(rawValue: key), mode != appearance, let roles = value as? [String: Any] else { continue }
            variants[mode.rawValue] = roles.compactMapValues { $0 as? String }
        }
        let requested = (object["id"] as? String).map { $0.lowercased() }
        let id = requested.flatMap { taken.contains($0) ? nil : $0 }
            ?? ThemeLibrary.identifier(for: name, taken: taken)
        return ThemeDefinition(id: id, label: String(name.prefix(48)), appearance: appearance, colors: colors, variants: variants.isEmpty ? nil : variants)
    }

    private static func humanize(_ raw: String) -> String {
        let trimmed = raw.trimmingCharacters(in: .whitespaces)
        guard !trimmed.contains(" "), trimmed.contains(where: { "-_.".contains($0) }) else { return trimmed }
        return trimmed.split(whereSeparator: { "-_.".contains($0) })
            .map { $0.prefix(1).uppercased() + $0.dropFirst() }
            .joined(separator: " ")
    }

    private static func vsCode(_ object: [String: Any], taken: Set<String>) throws -> ThemeDefinition {
        let raw = object["colors"] as? [String: Any] ?? [:]
        func parsed(_ key: String) -> RGBA? {
            (raw[key] as? String).flatMap(ThemeColorParser.parse)
        }
        func pick(_ keys: [String]) -> RGBA? {
            keys.lazy.compactMap(parsed).first
        }
        guard let canvasColor = pick(["editor.background", "editorPane.background"]) else { throw ThemeImportError.noCanvas }
        let canvas = canvasColor.flattened(over: .black)
        let type = (object["type"] as? String)?.lowercased()
        let appearance: ThemeAppearance = switch type {
        case "light", "hc-light": .light
        case "dark", "hc-black": .dark
        default: canvas.appearance
        }
        let ink = appearance.ink
        func readable(_ surface: RGBA, _ fallback: RGBA, _ keys: String...) -> RGBA {
            let candidates = keys.compactMap(parsed).map { $0.flattened(over: surface) } + [fallback]
            return candidates.first { $0.contrast(with: surface) >= 4.5 } ?? surface.appearance.ink
        }
        func solid(_ base: RGBA, _ keys: String...) -> RGBA? {
            pick(keys)?.flattened(over: base)
        }
        func tinted(_ base: RGBA, _ foreground: RGBA, _ amount: Double, _ keys: String...) -> RGBA {
            pick(keys)?.flattened(over: base) ?? base.mixed(with: foreground, amount: amount)
        }
        let text = readable(canvas, canvas.mixed(with: ink, amount: 0.9), "editor.foreground", "foreground")
        let muted = readable(canvas, text.mixed(with: canvas, amount: 0.42), "descriptionForeground", "disabledForeground")
        let sidebar = solid(canvas, "sideBar.background", "activityBar.background")
            ?? (appearance == .dark ? canvas.mixed(with: .black, amount: 0.25) : canvas.mixed(with: text, amount: 0.02))
        let sidebarText = readable(sidebar, text, "sideBar.foreground")
        var colors = ThemeLibrary.standardColors(appearance)
        func standard(_ role: String) -> RGBA {
            colors[role].flatMap(ThemeColorParser.parse) ?? text
        }
        let accent = solid(canvas, "focusBorder", "button.background", "textLink.foreground", "activityBarBadge.background", "progressBar.background", "badge.background")
            ?? standard("accent")
        let action = solid(canvas, "button.background") ?? accent
        let terminal = solid(canvas, "terminal.background", "panel.background") ?? canvas
        let code = tinted(canvas, text, 0.035, "textCodeBlock.background")
        let roles: [String: RGBA] = [
            "canvas": canvas, "chrome": canvas, "toolbar": canvas, "toolbarForeground": text,
            "toolbarBorder": tinted(canvas, text, 0.1, "panel.border", "editorGroup.border"),
            "toolbarControl": canvas.mixed(with: text, amount: 0.04), "toolbarControlForeground": text,
            "toolbarControlHover": canvas.mixed(with: text, amount: 0.07),
            "surface": tinted(canvas, text, 0.035, "editorWidget.background"),
            "surfaceRaised": tinted(canvas, text, 0.035, "editorWidget.background", "dropdown.background"),
            "surfaceOverlay": tinted(canvas, text, 0.05, "menu.background", "quickInput.background", "dropdown.background"),
            "text": text, "textMuted": muted, "placeholder": readable(canvas, muted, "input.placeholderForeground"),
            "secondaryLabel": muted, "iconMuted": muted, "mutedForeground": muted,
            "border": tinted(canvas, text, 0.1, "panel.border", "editorGroup.border", "contrastBorder"),
            "input": tinted(canvas, text, 0.14, "input.border", "dropdown.border"),
            "focus": accent, "accent": accent, "accentForeground": readable(accent, .white, "button.foreground"),
            "errorForeground": readable(canvas, standard("errorForeground"), "editorError.foreground", "errorForeground"),
            "warningForeground": readable(canvas, standard("warningForeground"), "editorWarning.foreground"),
            "accentSurface": tinted(canvas, text, 0.07, "list.activeSelectionBackground", "list.hoverBackground"),
            "messageSurface": canvas.mixed(with: text, amount: 0.07), "messageForeground": text,
            "messageAction": action, "messageActionForeground": readable(action, .white, "button.foreground"),
            "codeBackground": code, "codeForeground": text,
            "sidebar": sidebar, "sidebarForeground": sidebarText, "sidebarMutedForeground": sidebarText.mixed(with: sidebar, amount: 0.4),
            "sidebarBorder": tinted(sidebar, sidebarText, 0.08, "sideBar.border"),
            "sidebarRowHover": tinted(sidebar, sidebarText, 0.05, "list.hoverBackground"),
            "sidebarRowActive": tinted(sidebar, sidebarText, 0.09, "list.inactiveSelectionBackground", "list.hoverBackground"),
            "sidebarRowSelected": tinted(sidebar, sidebarText, 0.07, "list.activeSelectionBackground"),
            "terminalBackground": terminal, "terminalForeground": readable(terminal, text, "terminal.foreground"),
            "terminalCursor": solid(terminal, "terminalCursor.foreground", "editorCursor.foreground") ?? accent,
            "terminalSelection": tinted(terminal, text, 0.2, "terminal.selectionBackground", "editor.selectionBackground"),
        ]
        for (role, color) in roles {
            colors[role] = color.hex
        }
        for token in ThemeToken.ansi {
            if let color = solid(terminal, "terminal." + token.rawValue.replacingOccurrences(of: "terminalAnsi", with: "ansi")) {
                colors[token.rawValue] = color.hex
            }
        }
        for (role, color) in syntaxRoles(object["tokenColors"] as? [Any] ?? [], over: code, text: text, standard: colors) {
            colors[role] = color.hex
        }
        let name = [object["displayName"], object["name"]].compactMap { $0 as? String }.map(humanize).first { !$0.isEmpty } ?? "VS Code theme"
        return ThemeDefinition(
            id: ThemeLibrary.identifier(for: name, taken: taken), label: String(name.prefix(48)),
            appearance: appearance, colors: colors, variants: nil
        )
    }

    private static let syntaxScopes: [(String, [String])] = [
        ("syntaxComment", ["comment"]),
        ("syntaxKeyword", ["keyword.control", "keyword", "storage.type", "storage"]),
        ("syntaxOperator", ["keyword.operator"]),
        ("syntaxString", ["string.quoted", "string"]),
        ("syntaxFunction", ["entity.name.function", "support.function"]),
        ("syntaxType", ["entity.name.type", "support.type", "entity.name.class", "support.class"]),
        ("syntaxProperty", ["variable.other.property", "variable.other.object.property", "support.type.property-name", "meta.object-literal.key"]),
        ("syntaxConstant", ["constant.language", "variable.other.constant", "constant"]),
        ("syntaxNumber", ["constant.numeric"]),
        ("syntaxParameter", ["variable.parameter"]),
        ("syntaxBuiltin", ["variable.language", "support.variable", "support.constant"]),
        ("syntaxPunctuation", ["punctuation"]),
    ]

    private static func syntaxRoles(_ tokenColors: [Any], over code: RGBA, text: RGBA, standard: [String: String]) -> [String: RGBA] {
        var rules: [(selector: String, color: RGBA)] = []
        for case let entry as [String: Any] in tokenColors {
            guard let settings = entry["settings"] as? [String: Any], let raw = settings["foreground"] as? String,
                  let color = ThemeColorParser.parse(raw) else { continue }
            let scopes: [String]
            if let list = entry["scope"] as? [String] {
                scopes = list
            } else if let single = entry["scope"] as? String {
                scopes = single.split(separator: ",").map(String.init)
            } else {
                continue
            }
            for scope in scopes {
                rules.append((scope.trimmingCharacters(in: .whitespaces), color.flattened(over: code)))
            }
        }
        func match(_ target: String) -> RGBA? {
            let candidates = rules.filter { target == $0.selector || target.hasPrefix($0.selector + ".") }
            return candidates.max { $0.selector.count < $1.selector.count }?.color
        }
        var roles: [String: RGBA] = ["syntaxDefault": text]
        for (role, targets) in syntaxScopes {
            if let found = targets.lazy.compactMap(match).first {
                roles[role] = found
            } else if let fallback = standard[role].flatMap(ThemeColorParser.parse), fallback.contrast(with: code) >= 4.5 {
                roles[role] = fallback
            } else {
                roles[role] = text
            }
        }
        return roles
    }
}
