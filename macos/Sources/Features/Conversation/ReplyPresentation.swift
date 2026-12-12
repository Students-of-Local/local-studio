import SwiftUI

struct ReplyPresentation: View {
    private let source: Source
    private var code: String { source.code }

    init(code: String) {
        source = Source(code: code)
    }

    @State private var deck: Deck?
    @State private var invalid = false

    private struct Source: Equatable {
        let code: String

        static func == (lhs: Self, rhs: Self) -> Bool {
            lhs.code.utf8.elementsEqual(rhs.code.utf8)
        }
    }

    struct Slide: Decodable {
        let title: String
        let value: String?
        let body: String?
        let notes: String?

        var valid: Bool {
            let visible = title.unicodeScalars.contains {
                $0.value != 0x2800 && !$0.properties.isDefaultIgnorableCodePoint && !CharacterSet.whitespacesAndNewlines.contains($0)
                    && !CharacterSet.controlCharacters.contains($0) && !CharacterSet.nonBaseCharacters.contains($0)
            }
            return visible && title.count <= 64 && (value?.count ?? 0) <= 16 && (body?.count ?? 0) <= 160
                && (notes?.count ?? 0) <= 2000 && [title, value, body].compactMap { $0 }.allSatisfy { $0.rangeOfCharacter(from: .newlines) == nil }
        }
    }

    struct Deck: Identifiable {
        let id = UUID()
        let slides: [Slide]

        init?(_ code: String) {
            guard code.utf8.count <= 65536,
                  let slides = try? JSONDecoder().decode([Slide].self, from: Data(code.utf8)),
                  (1...60).contains(slides.count), slides.allSatisfy(\.valid) else { return nil }
            self.slides = slides
        }
    }

    var body: some View {
        if code.utf8.count > 65536 {
            Text("Split slides into 64 KiB decks")
                .font(.caption)
                .foregroundStyle(Theme.secondaryText)
        } else {
            action
        }
    }

    private var action: some View {
        Button("Present") {
            deck = Deck(code)
            invalid = deck == nil
        }
        .controlSize(.small)
        .sheet(item: $deck) { Presenter(deck: $0) }
        .alert("Check the slides", isPresented: $invalid) {
            Button("OK") {}
        } message: {
            Text("Use a JSON array of 1 to 60 slides up to 64 KiB. Give each a title up to 64 characters. Use one line each for title, body (160) and value (16). Notes can use 2,000 characters.")
        }
        .onChange(of: source) { deck = nil }
        .onDisappear { deck = nil }
    }

    struct Audience: View {
        let title: String
        let value: String?
        let detail: String?
        let page: Int
        let total: Int

        var body: some View {
            GeometryReader { area in
                let scale = min(area.size.width / 1280, area.size.height / 720)
                VStack(alignment: .leading, spacing: 18) {
                    HStack(spacing: 20) {
                        Text("\(page) / \(total)").font(.system(size: 26, weight: .medium, design: .monospaced))
                        ProgressView(value: Double(page), total: Double(total)).tint(Theme.primary)
                    }
                    .foregroundStyle(Theme.secondaryText)
                    Spacer(minLength: 0)
                    Text(verbatim: title)
                        .font(.system(size: value == nil ? 88 : 64, weight: .semibold, design: .serif))
                        .minimumScaleFactor(0.35)
                        .frame(maxHeight: value == nil ? 270 : 170, alignment: .bottomLeading)
                    if let value, !value.isEmpty {
                        Text(verbatim: value)
                            .font(.system(size: 124, weight: .bold))
                            .foregroundStyle(Theme.primary)
                            .lineLimit(2)
                            .minimumScaleFactor(0.25)
                            .frame(maxHeight: 148, alignment: .leading)
                    }
                    if let detail {
                        Text(verbatim: detail)
                            .font(.system(size: 42))
                            .minimumScaleFactor(0.4)
                            .frame(maxHeight: 190, alignment: .topLeading)
                    }
                    Spacer(minLength: 0)
                }
                .foregroundStyle(Theme.text)
                .padding(.horizontal, 88)
                .padding(.vertical, 52)
                .frame(width: 1280, height: 720)
                .background(Theme.card)
                .scaleEffect(scale)
                .position(x: area.size.width / 2, y: area.size.height / 2)
            }
            .background(Theme.canvas)
        }
    }

    private struct Anchor: NSViewRepresentable {
        let view: NSView
        func makeNSView(context: Context) -> NSView { view }
        func updateNSView(_ nsView: NSView, context: Context) {}
    }

    struct Presenter: View {
        let deck: Deck
        @Environment(\.dismiss) private var dismiss
        @State private var anchor = NSView()
        @State private var index = 0
        @State private var screen: NSScreen?
        @State private var output: NSWindow?
        @State private var choosing = false
        @State private var unavailable = false

        private var slide: Slide { deck.slides[index] }

        var audience: Audience {
            Audience(title: slide.title, value: slide.value, detail: slide.body, page: index + 1, total: deck.slides.count)
        }

        var body: some View {
            VStack(alignment: .leading, spacing: 14) {
                HStack {
                    Text(screen.map { displayName($0, screens: NSScreen.screens.filter(eligible)) } ?? "Rehearsal")
                        .font(.headline).lineLimit(2)
                    Spacer()
                    if screen == nil {
                        Button("Choose Display…") { choosing = true }
                            .popover(isPresented: $choosing) { displayPicker }
                    } else {
                        Button("Stop Projecting") { stop() }
                    }
                    Button("End") { stop(); dismiss() }.keyboardShortcut(.cancelAction)
                }
                audience.aspectRatio(16 / 9, contentMode: .fit)
                    .clipShape(RoundedRectangle(cornerRadius: 10))
                HStack {
                    Text("Presenter notes").font(.headline)
                    Spacer()
                    Text("\(index + 1) of \(deck.slides.count)").monospacedDigit()
                    Button("Back") { move(-1) }.keyboardShortcut(.leftArrow, modifiers: []).disabled(index == 0)
                    Button("Next") { move(1) }.keyboardShortcut(.rightArrow, modifiers: []).disabled(index + 1 == deck.slides.count)
                }
                ScrollView {
                    Text(verbatim: slide.notes ?? "No notes for this slide.")
                        .font(.system(size: 16))
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .textSelection(.enabled)
                }
                .id(index)
                .frame(height: 84)
                Text(index + 1 < deck.slides.count ? "Next: " + deck.slides[index + 1].title : "Last slide")
                    .lineLimit(1).foregroundStyle(Theme.secondaryText)
            }
            .padding(20)
            .frame(width: 620)
            .background(Anchor(view: anchor))
            .onDisappear { stop() }
            .onReceive(NotificationCenter.default.publisher(for: NSApplication.didChangeScreenParametersNotification)) { _ in
                choosing = false
                if screen != nil { stop(); dismiss() }
            }
            .onReceive(NotificationCenter.default.publisher(for: NSWindow.didMoveNotification)) { _ in verifyDisplay() }
            .onReceive(NotificationCenter.default.publisher(for: NSWindow.didResizeNotification)) { _ in verifyDisplay() }
            .alert("Choose another extended display", isPresented: $unavailable) { Button("OK") {} }
        }

        @ViewBuilder private var displayPicker: some View {
            let screens = NSScreen.screens.filter(eligible)
            VStack(alignment: .leading, spacing: 10) {
                if screens.isEmpty {
                    Text("Connect an extended display and turn off mirroring.")
                }
                ForEach(screens, id: \.self) { candidate in
                    Button(displayName(candidate, screens: screens)) {
                        choosing = false
                        project(candidate)
                    }
                }
            }.padding()
        }

        private func displayName(_ candidate: NSScreen, screens: [NSScreen]) -> String {
            let matches = screens.filter { $0.localizedName == candidate.localizedName }.sorted {
                if $0.frame.minX == $1.frame.minX { return $0.frame.maxY > $1.frame.maxY }
                return $0.frame.minX < $1.frame.minX
            }
            guard matches.count > 1, let index = matches.firstIndex(of: candidate) else { return candidate.localizedName }
            return "\(index + 1) of \(matches.count) · \(candidate.localizedName) (left to right, then top to bottom)"
        }

        static func separate(_ target: CGRect, mirrored: Bool, sheet: CGRect, host: CGRect) -> Bool {
            !mirrored && !target.intersects(sheet) && !target.intersects(host)
        }

        private func eligible(_ candidate: NSScreen) -> Bool {
            guard let sheet = anchor.window, let parent = sheet.sheetParent ?? sheet.parent,
                  NSScreen.screens.contains(where: { $0 === candidate }),
                  let number = candidate.deviceDescription[NSDeviceDescriptionKey("NSScreenNumber")] as? NSNumber else { return false }
            return Self.separate(candidate.frame, mirrored: CGDisplayIsInMirrorSet(number.uint32Value) != 0, sheet: sheet.frame, host: parent.frame)
        }

        private func verifyDisplay() {
            if let screen, !eligible(screen) { stop(); dismiss() }
        }

        private func project(_ target: NSScreen) {
            guard output == nil, eligible(target) else { unavailable = true; return }
            let window = NSWindow(contentRect: target.frame, styleMask: .borderless, backing: .buffered, defer: false)
            window.isReleasedWhenClosed = false
            window.level = .mainMenu + 1
            window.isExcludedFromWindowsMenu = true
            window.contentView = NSHostingView(rootView: audience)
            window.setFrame(target.frame, display: true)
            output = window
            screen = target
            window.orderFront(nil)
            if window.screen !== target || window.frame != target.frame {
                stop()
                unavailable = true
            }
        }

        private func move(_ delta: Int) {
            guard deck.slides.indices.contains(index + delta) else { return }
            index += delta
            if let output {
                guard let screen, eligible(screen) else { stop(); dismiss(); return }
                (output.contentView as? NSHostingView<Audience>)?.rootView = audience
            }
        }

        private func stop() {
            screen = nil
            let previous = output
            output = nil
            previous?.close()
        }
    }
}
