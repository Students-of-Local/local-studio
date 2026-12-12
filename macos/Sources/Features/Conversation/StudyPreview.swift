import SwiftUI

struct StudyPreview: View {
    struct Card: Decodable {
        let question: String
        let answer: String
        let choices: [String]?
        let explanation: String?

        var valid: Bool {
            guard StudyPreview.nonblank(question), StudyPreview.nonblank(answer) else { return false }
            guard let choices else { return true }
            return (2...8).contains(choices.count) && choices.allSatisfy(StudyPreview.nonblank)
                && Set(choices).count == choices.count && choices.contains(answer)
        }
    }

    let code: String
    @State private var cards: [Card] = []
    @State private var index = 0
    @State private var response: String?
    @State private var scrollID = UUID()

    nonisolated private static func nonblank(_ text: String) -> Bool {
        text.unicodeScalars.contains {
            !$0.properties.isWhitespace && !$0.properties.isDefaultIgnorableCodePoint && $0.properties.generalCategory != .control
        }
    }

    static func supports(_ code: String) -> Bool {
        code.utf8.count <= 64 * 1024 && nonblank(code)
    }

    static func decode(_ code: String) -> [Card] {
        guard supports(code),
              let deck = try? JSONDecoder().decode([Card].self, from: Data(code.utf8)),
              (1...100).contains(deck.count), deck.allSatisfy(\.valid) else { return [] }
        return deck
    }

    var body: some View {
        VStack(spacing: 0) {
            if cards.indices.contains(index) {
                ScrollView {
                    content(cards[index])
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .padding(16)
                }
                .id(scrollID)
                Divider()
                HStack {
                    Button("Back") { move(to: index - 1) }.disabled(index == 0)
                    Spacer()
                    Text("Card \(index + 1) of \(cards.count)").monospacedDigit()
                    Spacer()
                    Button(index + 1 == cards.count ? "Restart" : "Next") { advance() }
                }
                .padding(10)
                .controlSize(.small)
            } else {
                Text("Use a JSON array of 1 to 100 cards with a nonblank question and answer. For multiple choice, include 2 to 8 distinct, nonblank choices with the answer listed once.")
                    .foregroundStyle(Theme.secondaryText)
                    .padding()
            }
        }
        .frame(maxWidth: .infinity)
        .frame(height: ArtifactPreview.height)
        .background(Theme.card)
        .onKeyPress(.leftArrow) {
            guard index > 0 else { return .ignored }
            move(to: index - 1)
            return .handled
        }
        .onKeyPress(.rightArrow) {
            guard index + 1 < cards.count else { return .ignored }
            advance()
            return .handled
        }
        .onAppear { cards = Self.decode(code) }
    }

    @ViewBuilder private func content(_ card: Card) -> some View {
        VStack(alignment: .leading, spacing: 12) {
            Text(verbatim: card.question).font(.headline).accessibilityAddTraits(.isHeader)
            if let response {
                if card.choices != nil {
                    Text(response == card.answer ? "Correct" : "Not quite")
                        .foregroundStyle(response == card.answer ? Theme.success : Theme.warning)
                }
                Text(verbatim: card.answer).fontWeight(.medium)
                if let explanation = card.explanation {
                    Text(verbatim: explanation).foregroundStyle(Theme.secondaryText)
                }
            } else if let choices = card.choices {
                ForEach(choices, id: \.self) { choice in
                    Button { response = choice } label: {
                        Text(verbatim: choice).multilineTextAlignment(.leading)
                            .fixedSize(horizontal: false, vertical: true)
                            .frame(maxWidth: .infinity, alignment: .leading)
                    }
                }
            } else {
                Button("Reveal answer") { response = card.answer }
            }
        }
        .foregroundStyle(Theme.text)
    }

    private func advance() {
        move(to: index + 1 == cards.count ? 0 : index + 1)
    }

    private func move(to next: Int) {
        index = next
        response = nil
        scrollID = UUID()
    }
}
