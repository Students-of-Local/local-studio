import AppKit
import LocalStudioKit
import SwiftUI

struct ProjectTile: View {
    let project: Project?
    var size: CGFloat = Theme.Metrics.tile

    var body: some View {
        Group {
            if let project {
                face(project)
            } else {
                symbol("minus")
            }
        }
        .frame(width: size, height: size)
        .background(color.gradient, in: RoundedRectangle(cornerRadius: size * 0.28, style: .continuous))
        .accessibilityHidden(true)
    }

    @ViewBuilder
    private func face(_ project: Project) -> some View {
        if let icon = project.icon, !icon.isEmpty {
            if NSImage(systemSymbolName: icon, accessibilityDescription: nil) != nil {
                symbol(icon)
            } else {
                Text(icon)
                    .font(.system(size: size * 0.7))
            }
        } else {
            Text(Self.initials(project.name))
                .font(.system(size: size * 0.47, weight: .bold, design: .rounded))
                .foregroundStyle(.white)
        }
    }

    private func symbol(_ name: String) -> some View {
        Image(systemName: name)
            .font(.system(size: size * 0.6, weight: .semibold))
            .symbolRenderingMode(.monochrome)
            .foregroundStyle(.white)
    }

    private static func initials(_ name: String) -> String {
        let words = name.split(whereSeparator: { !$0.isLetter && !$0.isNumber })
        let letters = words.count > 1 ? words.prefix(2).compactMap(\.first) : Array(name.prefix(2))
        return String(letters).uppercased()
    }

    private var color: Color {
        guard let project else { return Theme.tertiaryText }
        let palette: [Color] = [.indigo, .purple, .pink, .orange, .teal, .blue, .green, .brown]
        let hash = project.name.unicodeScalars.reduce(UInt32(5381)) { ($0 &* 33) &+ $1.value }
        return palette[Int(hash % UInt32(palette.count))]
    }
}

enum TimeFormatting {
    static func time(_ date: Date, _ format: TimeFormat?) -> String {
        switch format {
        case .locale, nil: date.formatted(date: .omitted, time: .shortened)
        case .twelveHour: fixed("h:mm a").string(from: date)
        case .twentyFourHour: fixed("HH:mm").string(from: date)
        }
    }

    static func dateTime(_ date: Date, _ format: TimeFormat?) -> String {
        "\(date.formatted(.dateTime.weekday(.abbreviated).day().month(.abbreviated))), \(time(date, format))"
    }

    private static func fixed(_ pattern: String) -> DateFormatter {
        let formatter = DateFormatter()
        formatter.locale = .current
        formatter.dateFormat = pattern
        return formatter
    }
}

enum AgeUnit: String {
    case minute, hour, day

    var letter: String {
        String(rawValue.prefix(1))
    }
}

enum RelativeAge {
    static func age(millis: Int64, now: Date = .now) -> (count: Int, unit: AgeUnit)? {
        let seconds = now.timeIntervalSince1970 - TimeInterval(millis) / 1_000
        switch seconds {
        case ..<60: return nil
        case ..<3_600: return (Int(seconds / 60), .minute)
        case ..<86_400: return (Int(seconds / 3_600), .hour)
        default: return (Int(seconds / 86_400), .day)
        }
    }

    static func text(millis: Int64, now: Date = .now) -> String {
        age(millis: millis, now: now).map { "\($0.count)\($0.unit.letter)" } ?? "now"
    }

    static func countdown(millis: Int64, now: Date = .now) -> String {
        let remaining = TimeInterval(millis) / 1_000 - now.timeIntervalSince1970
        guard remaining > 0 else { return "now" }
        switch remaining {
        case ..<3_600: return "\(Int((remaining / 60).rounded(.up)))m"
        case ..<86_400: return "\(Int((remaining / 3_600).rounded(.up)))h"
        default: return "\(Int((remaining / 86_400).rounded(.up)))d"
        }
    }

    static func duration(since millis: Int64, now: Date = .now) -> String {
        let seconds = Int(max(0, now.timeIntervalSince1970 - TimeInterval(millis) / 1_000))
        switch seconds {
        case ..<60: return "\(seconds)s"
        case ..<3_600: return "\(seconds / 60)m"
        default: return "\(seconds / 3_600)h \(seconds % 3_600 / 60)m"
        }
    }
}

extension String {
    var nonEmpty: String? { isEmpty ? nil : self }
}

extension BinaryInteger {
    func counted(_ noun: String) -> String {
        "\(self) \(plural(noun))"
    }

    func plural(_ noun: String) -> String {
        self == 1 ? noun : "\(noun)s"
    }
}

struct TitlebarDragArea: View {
    var body: some View {
        Color.clear
            .contentShape(Rectangle())
            .gesture(WindowDragGesture())
            .allowsWindowActivationEvents(true)
    }
}

struct MenuNode: Identifiable {
    enum Kind {
        case action(@MainActor () -> Void)
        case submenu([MenuNode])
        case divider
    }

    let id: String
    var title = ""
    var symbol: String?
    var image: NSImage?
    var destructive = false
    var enabled = true
    var checked = false
    var detail: String?
    let kind: Kind

    static func action(_ title: String, symbol: String? = nil, image: NSImage? = nil, destructive: Bool = false, enabled: Bool = true, checked: Bool = false, detail: String? = nil, perform: @escaping @MainActor () -> Void) -> MenuNode {
        MenuNode(id: title, title: title, symbol: symbol, image: image, destructive: destructive, enabled: enabled, checked: checked, detail: detail, kind: .action(perform))
    }

    static func submenu(_ title: String, symbol: String? = nil, _ children: [MenuNode]) -> MenuNode {
        MenuNode(id: title, title: title, symbol: symbol, kind: .submenu(children))
    }

    static func divider(_ id: String) -> MenuNode {
        MenuNode(id: "divider-\(id)", kind: .divider)
    }

    var label: String {
        detail.map { "\(title)  \($0)" } ?? title
    }
}

struct MenuNodes: View {
    let nodes: [MenuNode]

    var body: some View {
        ForEach(nodes) { node in
            switch node.kind {
            case .divider:
                Divider()
            case .action(let perform):
                if node.checked {
                    Toggle(node.label, isOn: .constant(true))
                        .disabled(!node.enabled)
                } else {
                    Button(role: node.destructive ? .destructive : nil) {
                        perform()
                    } label: {
                        Self.label(node.label, symbol: node.symbol)
                    }
                    .disabled(!node.enabled)
                }
            case .submenu(let children):
                Menu {
                    MenuNodes(nodes: children)
                } label: {
                    Self.label(node.title, symbol: node.symbol)
                }
            }
        }
    }

    @ViewBuilder
    private static func label(_ text: String, symbol: String?) -> some View {
        if let symbol {
            Label { Text(text) } icon: { Image(systemName: symbol).accessibilityHidden(true) }
        } else {
            Text(text)
        }
    }
}

@MainActor
final class ClosureMenuItem: NSMenuItem {
    private let handler: @MainActor () -> Void

    init(title: String, handler: @escaping @MainActor () -> Void) {
        self.handler = handler
        super.init(title: title, action: #selector(fire), keyEquivalent: "")
        target = self
    }

    @available(*, unavailable)
    required init(coder: NSCoder) {
        fatalError("init(coder:) is not supported")
    }

    @objc private func fire() {
        handler()
    }
}

@MainActor
enum NativeMenu {
    static func build(_ nodes: [MenuNode]) -> NSMenu {
        let menu = NSMenu()
        menu.autoenablesItems = false
        for node in nodes {
            switch node.kind {
            case .divider:
                menu.addItem(.separator())
            case .action(let perform):
                let item = ClosureMenuItem(title: node.label, handler: perform)
                item.state = node.checked ? .on : .off
                menu.addItem(decorated(item, node))
            case .submenu(let children):
                let item = NSMenuItem(title: node.title, action: nil, keyEquivalent: "")
                item.submenu = build(children)
                menu.addItem(decorated(item, node))
            }
        }
        return menu
    }

    private static func decorated(_ item: NSMenuItem, _ node: MenuNode) -> NSMenuItem {
        item.isEnabled = node.enabled
        item.image = node.image ?? node.symbol.flatMap { NSImage(systemSymbolName: $0, accessibilityDescription: node.title) }
        return item
    }

    static func popUp(_ nodes: [MenuNode], below view: NSView?) {
        guard let view else { return }
        let menu = build(nodes)
        let location = NSPoint(x: 0, y: -4)
        menu.popUp(positioning: nil, at: location, in: view)
    }
}

@MainActor
final class ViewAnchor {
    weak var view: NSView?
}

struct AnchorView: NSViewRepresentable {
    let anchor: ViewAnchor

    func makeNSView(context: Context) -> NSView {
        let view = NSView()
        anchor.view = view
        return view
    }

    func updateNSView(_ nsView: NSView, context: Context) {
        anchor.view = nsView
    }
}

struct SplitMenuButton: NSViewRepresentable {
    enum Icon: Equatable {
        case symbol(String)
        case image(NSImage)

        fileprivate var image: NSImage? {
            switch self {
            case .symbol(let name):
                NSImage(systemSymbolName: name, accessibilityDescription: nil)?
                    .withSymbolConfiguration(.init(pointSize: IconSize.inline.points, weight: .regular))
            case .image(let image): image
            }
        }
    }

    struct Face: Equatable {
        let title: String
        let icon: Icon?
        let name: String
        let help: String
    }

    let face: Face
    let primary: (@MainActor () -> Void)?
    let menu: @MainActor () -> [MenuNode]

    func makeNSView(context _: Context) -> SplitMenuControl {
        SplitMenuControl()
    }

    func updateNSView(_ control: SplitMenuControl, context: Context) {
        control.show(face, enabled: context.environment.isEnabled, primary: primary, menu: menu)
    }

    func sizeThatFits(_: ProposedViewSize, nsView control: SplitMenuControl, context _: Context) -> CGSize? {
        control.intrinsicContentSize
    }
}

final class SplitMenuControl: NSView {
    private static let height: CGFloat = 20
    private static let arrowWidth: CGFloat = 24
    private static let padding: CGFloat = 11

    private let main = NSButton()
    private let arrow = NSButton()
    private var face: SplitMenuButton.Face?
    private var primary: (@MainActor () -> Void)?
    private var menuNodes: (@MainActor () -> [MenuNode])?

    init() {
        super.init(frame: .zero)
        for (button, action) in [(main, #selector(runPrimary)), (arrow, #selector(openMenu))] {
            button.isBordered = false
            button.target = self
            button.action = action
            button.contentTintColor = .secondaryLabelColor
            addSubview(button)
        }
        main.font = .systemFont(ofSize: NSFont.systemFontSize)
        main.imageHugsTitle = true
        arrow.imagePosition = .imageOnly
        arrow.image = NSImage(systemSymbolName: "chevron.down", accessibilityDescription: nil)?
            .withSymbolConfiguration(.init(pointSize: 9, weight: .bold))
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) {
        nil
    }

    override var isFlipped: Bool { true }

    override var intrinsicContentSize: NSSize {
        NSSize(width: mainWidth + Self.arrowWidth, height: Self.height)
    }

    private var mainWidth: CGFloat {
        ceil(main.intrinsicContentSize.width) + Self.padding
    }

    override func layout() {
        super.layout()
        main.frame = NSRect(x: 0, y: 0, width: bounds.width - Self.arrowWidth, height: bounds.height)
        arrow.frame = NSRect(x: main.frame.maxX, y: 0, width: Self.arrowWidth, height: bounds.height)
    }

    func show(_ face: SplitMenuButton.Face, enabled: Bool, primary: (@MainActor () -> Void)?, menu: @escaping @MainActor () -> [MenuNode]) {
        self.primary = primary
        menuNodes = menu
        main.isEnabled = enabled
        arrow.isEnabled = enabled
        guard face != self.face else { return }
        self.face = face
        main.title = face.title.isEmpty ? "" : "\u{2009}" + face.title
        main.image = face.icon?.image
        main.imagePosition = face.title.isEmpty ? .imageOnly : .imageLeading
        main.setAccessibilityLabel(face.name)
        arrow.setAccessibilityLabel("\(face.name), more actions")
        main.toolTip = face.help
        arrow.toolTip = face.help
        needsLayout = true
    }

    @objc private func runPrimary() {
        if let primary {
            primary()
        } else {
            openMenu()
        }
    }

    @objc private func openMenu() {
        NativeMenu.popUp(menuNodes?() ?? [], below: self)
    }
}

struct CoreShortcut {
    private struct Modifier {
        let names: [String]
        let flag: EventModifiers
        let eventFlag: NSEvent.ModifierFlags
        let glyph: String
    }

    private static let modifiers = [
        Modifier(names: ["ctrl"], flag: .control, eventFlag: .control, glyph: "⌃"),
        Modifier(names: ["option", "alt"], flag: .option, eventFlag: .option, glyph: "⌥"),
        Modifier(names: ["shift"], flag: .shift, eventFlag: .shift, glyph: "⇧"),
        Modifier(names: ["cmd"], flag: .command, eventFlag: .command, glyph: "⌘"),
    ]

    private struct NamedKey {
        let names: [String]
        let key: KeyEquivalent
        let glyph: String
    }

    private static let namedKeys = [
        NamedKey(names: ["return", "enter"], key: .return, glyph: "↩"),
        NamedKey(names: ["up"], key: .upArrow, glyph: "↑"),
        NamedKey(names: ["down"], key: .downArrow, glyph: "↓"),
        NamedKey(names: ["left"], key: .leftArrow, glyph: "←"),
        NamedKey(names: ["right"], key: .rightArrow, glyph: "→"),
        NamedKey(names: ["escape"], key: .escape, glyph: "⎋"),
        NamedKey(names: ["tab"], key: .tab, glyph: "⇥"),
        NamedKey(names: ["space"], key: .space, glyph: "Space"),
        NamedKey(names: ["delete", "backspace"], key: .delete, glyph: "⌫"),
    ]

    static func parse(_ value: String?) -> KeyboardShortcut? {
        guard let value, let parts = split(value), let flags = modifierFlags(parts.modifiers, \.flag), let key = key(parts.key) else { return nil }
        return KeyboardShortcut(key, modifiers: flags)
    }

    static func split(_ spec: String) -> (modifiers: [String], key: String)? {
        var parts = spec.split(separator: "+", omittingEmptySubsequences: false).map(String.init)
        if spec.hasSuffix("++") {
            parts.removeLast(2)
            parts.append("+")
        }
        guard let key = parts.popLast(), !key.isEmpty else { return nil }
        return (parts, key)
    }

    static func eventFlags(_ names: [String]) -> NSEvent.ModifierFlags? {
        modifierFlags(names, \.eventFlag)
    }

    private static func modifierFlags<Flags: OptionSet>(_ names: [String], _ flag: KeyPath<Modifier, Flags>) -> Flags? where Flags.Element == Flags {
        var flags: Flags = []
        for name in names {
            guard let modifier = modifiers.first(where: { $0.names.contains(name) }) else { return nil }
            flags.insert(modifier[keyPath: flag])
        }
        return flags
    }

    static func display(_ value: String?) -> String? {
        guard let shortcut = parse(value) else { return nil }
        let glyphs = modifiers.filter { shortcut.modifiers.contains($0.flag) }.map(\.glyph).joined()
        return glyphs + glyph(shortcut.key)
    }

    private static func key(_ name: String) -> KeyEquivalent? {
        if let named = namedKeys.first(where: { $0.names.contains(name) }) { return named.key }
        if name.first == "f", let number = Int(name.dropFirst()), (1...12).contains(number),
           let scalar = UnicodeScalar(NSF1FunctionKey + number - 1) {
            return KeyEquivalent(Character(scalar))
        }
        guard name.count == 1, let character = name.first else { return nil }
        return KeyEquivalent(character)
    }

    private static func functionKeyName(_ key: KeyEquivalent) -> String? {
        guard let scalar = key.character.unicodeScalars.first else { return nil }
        let offset = Int(scalar.value) - NSF1FunctionKey
        return (0..<12).contains(offset) ? "F\(offset + 1)" : nil
    }

    private static func glyph(_ key: KeyEquivalent) -> String {
        namedKeys.first { $0.key == key }?.glyph ?? functionKeyName(key) ?? String(key.character).uppercased()
    }
}

struct ShortcutHint: View {
    let text: String

    var body: some View {
        Text(text)
            .font(.system(size: 11))
            .foregroundStyle(Theme.secondaryText)
    }
}

@MainActor
enum Desktop {
    static func copy(_ text: String) {
        NSPasteboard.general.clearContents()
        NSPasteboard.general.setString(text, forType: .string)
    }

    static func open(_ link: String) {
        if let url = URL(string: link) {
            NSWorkspace.shared.open(url)
        }
    }

    static func chooseFolder(prompt: String, configure: @MainActor (NSOpenPanel) -> Void = { _ in }) -> URL? {
        let panel = NSOpenPanel()
        panel.canChooseDirectories = true
        panel.canChooseFiles = false
        panel.allowsMultipleSelection = false
        panel.prompt = prompt
        configure(panel)
        return panel.runModal() == .OK ? panel.url : nil
    }

    static func openTerminal() {
        guard let terminal = NSWorkspace.shared.urlForApplication(withBundleIdentifier: "com.apple.Terminal") else { return }
        NSWorkspace.shared.openApplication(at: terminal, configuration: NSWorkspace.OpenConfiguration())
    }

    static func reveal(_ path: String) {
        NSWorkspace.shared.activateFileViewerSelecting([URL(fileURLWithPath: path)])
    }
}

struct IconMenuButton<Content: View>: View {
    let symbol: String
    let side: CGFloat
    @ViewBuilder let content: Content

    var body: some View {
        Menu {
            content
        } label: {
            Image(systemName: symbol)
                .icon(.control, .primary)
                .frame(width: side, height: side)
                .contentShape(Rectangle())
        }
        .menuStyle(.button)
        .buttonStyle(.plain)
        .menuIndicator(.hidden)
    }
}
