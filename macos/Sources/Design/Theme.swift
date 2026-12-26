import AppKit
import LocalStudioKit
import SwiftUI

enum Theme {
    static var canvas: Color { ThemeTokens.shared.color(.canvas) }
    static var sidebar: Color { ThemeTokens.shared.color(.sidebar) }
    static var card: Color { ThemeTokens.shared.color(.card) }
    static var primary: Color { ThemeTokens.shared.color(.primary) }
    static var hairline: Color { ThemeTokens.shared.color(.hairline) }
    static var input: Color { ThemeTokens.shared.color(.input) }
    static var hover: Color { ThemeTokens.shared.color(.hover) }
    static var selection: Color { ThemeTokens.shared.color(.selection) }
    static var selectionStroke: Color { ThemeTokens.shared.color(.selectionStroke) }
    static var menuSelection: Color { Color(nsColor: .selectedContentBackgroundColor) }
    static var menuSelectionText: Color { Color(nsColor: .alternateSelectedControlTextColor) }
    static var message: Color { ThemeTokens.shared.color(.message) }
    static var text: Color { ThemeTokens.shared.color(.text) }
    static var secondaryText: Color { ThemeTokens.shared.color(.secondaryText) }
    static var chromeIcon: Color { ThemeTokens.shared.color(.chromeIcon) }
    static var tertiaryText: Color { ThemeTokens.shared.color(.tertiaryText) }
    static var success: Color { ThemeTokens.shared.color(.success) }
    static var warning: Color { ThemeTokens.shared.color(.warning) }
    static var danger: Color { ThemeTokens.shared.color(.danger) }
    static var working: Color { ThemeTokens.shared.color(.working) }
    static var woke: Color { ThemeTokens.shared.color(.woke) }
    static var overlay: Color { ThemeTokens.shared.color(.overlay) }
    static var shadow: Color { ThemeTokens.shared.color(.shadow) }
    static var code: Color { ThemeTokens.shared.color(.code) }
    static var codeText: Color { ThemeTokens.shared.color(.codeText) }
    static var terminal: Color { ThemeTokens.shared.color(.terminal) }
    static var diffAdded: Color { ThemeTokens.shared.color(.diffAdded) }
    static var diffRemoved: Color { ThemeTokens.shared.color(.diffRemoved) }
    static var diffAddedSurface: Color { ThemeTokens.shared.color(.diffAddedSurface) }
    static var diffRemovedSurface: Color { ThemeTokens.shared.color(.diffRemovedSurface) }
    static var diffAddedGutter: Color { ThemeTokens.shared.color(.diffAddedGutter) }
    static var diffRemovedGutter: Color { ThemeTokens.shared.color(.diffRemovedGutter) }
    static var diffHunk: Color { ThemeTokens.shared.color(.diffHunk) }
    static func syntax(_ kind: SyntaxKind) -> Color { ThemeTokens.shared.color(kind.token) }

    @MainActor static func codeFont(_ size: CGFloat) -> NSFont {
        ThemeStore.shared.codeFont?.withSize(size) ?? .monospacedSystemFont(ofSize: size, weight: .regular)
    }

    enum Metrics {
        static let titlebarHeight: CGFloat = 52
        static let trafficLightsWidth: CGFloat = 92
        static let rowHeight: CGFloat = 32
        static let cardRowHeight: CGFloat = 56
        static let rowRadius: CGFloat = 10
        static let tile: CGFloat = 18
        static let sidebarInset: CGFloat = 8
        static let chromeButton: CGFloat = 28
        static let chromeGlyphInset: CGFloat = 7
        static let chromeGlyph = CGSize(width: 16, height: 14)
        static let trailingChromeInset: CGFloat = 76
        static let threadMinWidth: CGFloat = 354
    }
}

extension NSFont {
    static func family(_ name: String, size: CGFloat) -> NSFont? {
        name.isEmpty ? nil : NSFontManager.shared.font(withFamily: name, traits: [], weight: 5, size: size)
    }
}

extension Font {
    @MainActor static func code(_ size: CGFloat) -> Font {
        ThemeStore.shared.codeFont.map { Font($0.withSize(size) as CTFont) } ?? .system(size: size, design: .monospaced)
    }
}

extension SyntaxKind {
    var token: ThemeToken {
        switch self {
        case .plain, .variable: .syntaxDefault
        case .comment: .syntaxComment
        case .keyword: .syntaxKeyword
        case .operator: .syntaxOperator
        case .string: .syntaxString
        case .function: .syntaxFunction
        case .type: .syntaxType
        case .property: .syntaxProperty
        case .constant: .syntaxConstant
        case .number: .syntaxNumber
        case .parameter: .syntaxParameter
        case .builtin: .syntaxBuiltin
        case .punctuation: .syntaxPunctuation
        }
    }
}

struct ChromeIconButton: View {
    let title: String
    let symbol: String
    let isOn: Bool
    let badge: Int
    let fitted: Bool
    let action: () -> Void
    @State private var hovering = false
    @Environment(\.accessibilityDifferentiateWithoutColor) private var differentiate

    init(_ title: String, symbol: String, isOn: Bool = false, badge: Int = 0, fitted: Bool = false, action: @escaping () -> Void) {
        self.title = title
        self.symbol = symbol
        self.isOn = isOn
        self.badge = badge
        self.fitted = fitted
        self.action = action
    }

    var body: some View {
        Button(action: action) {
            Image(systemName: symbol)
                .toolbarIcon()
                .frame(
                    width: fitted ? Theme.Metrics.chromeGlyph.width + 2 * Theme.Metrics.chromeGlyphInset : Theme.Metrics.chromeButton,
                    height: Theme.Metrics.chromeButton
                )
                .background(isOn ? Theme.selection : hovering ? Theme.hover : .clear, in: RoundedRectangle(cornerRadius: 7, style: .continuous))
                .overlay {
                    if isOn, differentiate {
                        RoundedRectangle(cornerRadius: 7, style: .continuous).strokeBorder(Theme.text, lineWidth: 1.5)
                    }
                }
                .overlay(alignment: .topTrailing) {
                    if badge > 0 {
                        Text("\(badge)")
                            .font(.system(size: 9, weight: .semibold))
                            .monospacedDigit()
                            .foregroundStyle(.white)
                            .padding(.horizontal, 4)
                            .frame(minWidth: 14, minHeight: 14)
                            .background(Theme.primary, in: Capsule())
                            .offset(x: 3, y: -2)
                    }
                }
                .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .help(title)
        .accessibilityLabel(title)
        .onHover { hovering = $0 }
    }
}

struct RowSurface: ViewModifier {
    let selected: Bool
    let hovering: Bool

    func body(content: Content) -> some View {
        content
            .background {
                let shape = RoundedRectangle(cornerRadius: Theme.Metrics.rowRadius, style: .continuous)
                if selected {
                    shape.fill(Theme.selection)
                        .overlay(shape.strokeBorder(Theme.selectionStroke, lineWidth: 0.8))
                } else if hovering {
                    shape.fill(Theme.hover)
                }
            }
    }
}

extension View {
    func rowSurface(selected: Bool, hovering: Bool) -> some View {
        modifier(RowSurface(selected: selected, hovering: hovering))
    }

    func rowButton(_ label: String, value: String = "", selected: Bool = false, action: @escaping () -> Void) -> some View {
        contentShape(Rectangle())
            .onTapGesture(perform: action)
            .accessibilityElement(children: .ignore)
            .accessibilityLabel(label)
            .accessibilityValue(value)
            .accessibilityAddTraits(selected ? [.isButton, .isSelected] : .isButton)
            .accessibilityAction(.default, action)
    }

    func hoverRowSurface(selected: Bool) -> some View {
        modifier(HoverRowSurface(selected: selected))
    }

    func pane(minWidth: CGFloat = 0, maxWidth: CGFloat = .infinity) -> some View {
        Pane(minWidth: minWidth, maxWidth: maxWidth) { self }
    }

    func hoverSurface(_ hovering: Bool, radius: CGFloat) -> some View {
        background(hovering ? Theme.hover : .clear, in: RoundedRectangle(cornerRadius: radius, style: .continuous))
    }

    func cardSurface(radius: CGFloat = Theme.Metrics.rowRadius, stroke: Color = Theme.hairline) -> some View {
        let shape = RoundedRectangle(cornerRadius: radius, style: .continuous)
        return background(Theme.card, in: shape).overlay(shape.strokeBorder(stroke))
    }
}

struct Pane: Layout {
    let minWidth: CGFloat
    let maxWidth: CGFloat

    func sizeThatFits(proposal: ProposedViewSize, subviews _: Subviews, cache _: inout ()) -> CGSize {
        CGSize(width: max(min(proposal.width ?? minWidth, maxWidth), minWidth), height: proposal.height ?? 0)
    }

    func placeSubviews(in bounds: CGRect, proposal _: ProposedViewSize, subviews: Subviews, cache _: inout ()) {
        for subview in subviews {
            subview.place(at: bounds.origin, proposal: ProposedViewSize(bounds.size))
        }
    }

    func explicitAlignment(of _: HorizontalAlignment, in _: CGRect, proposal _: ProposedViewSize, subviews _: Subviews, cache _: inout ()) -> CGFloat? {
        nil
    }

    func explicitAlignment(of _: VerticalAlignment, in _: CGRect, proposal _: ProposedViewSize, subviews _: Subviews, cache _: inout ()) -> CGFloat? {
        nil
    }
}

struct Hairline: View {
    var body: some View {
        Rectangle()
            .fill(Theme.hairline)
            .frame(height: 1)
    }
}

struct HoverRowSurface: ViewModifier {
    let selected: Bool
    @State private var hovering = false

    func body(content: Content) -> some View {
        content
            .rowSurface(selected: selected, hovering: hovering)
            .onHover { hovering = $0 }
    }
}
