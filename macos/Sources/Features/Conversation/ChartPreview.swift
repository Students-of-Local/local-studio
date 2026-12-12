import SwiftUI

struct ChartPreview: View {
    struct Series {
        private struct Input: Decodable {
            let title: String?
            let values: [Double]
        }

        let title: String
        let values: [Double]
        let low: Double
        let high: Double
        let points: [CGPoint]
        let line: Path

        init?(_ code: String) {
            guard ChartPreview.supports(code),
                  let input = try? JSONDecoder().decode(Input.self, from: Data(code.utf8)),
                  (input.title?.utf8.count ?? 0) <= 80, (2...512).contains(input.values.count),
                  input.values.allSatisfy({ $0.isFinite && abs($0) <= 1e12 }),
                  let min = input.values.min(), let max = input.values.max() else { return nil }
            let name = input.title?.components(separatedBy: .newlines).joined(separator: " ") ?? ""
            let visible = name.unicodeScalars.contains {
                !$0.properties.isWhitespace && !$0.properties.isDefaultIgnorableCodePoint && $0.properties.generalCategory != .control
            }
            title = visible ? name : "Samples"
            values = input.values
            low = min
            high = max
            points = input.values.enumerated().map { index, value in
                CGPoint(x: Double(index) / Double(input.values.count - 1), y: min == max ? 0.5 : (max - value) / (max - min))
            }
            var path = Path()
            path.addLines(points)
            line = path
        }

        func nearest(_ fraction: CGFloat) -> Int {
            Int((min(1, max(0, fraction)) * CGFloat(values.count - 1)).rounded())
        }
    }

    let code: String
    @State private var series: Series?

    nonisolated static func supports(_ code: String) -> Bool {
        code.utf8.count <= 64 * 1024
    }

    var body: some View {
        Group {
            if let series {
                Plot(series: series)
            } else {
                Text("Use a JSON object with 2 to 512 numbers in values, each between -1e12 and 1e12. The optional title can contain up to 80 UTF-8 bytes.")
                    .foregroundStyle(Theme.secondaryText)
            }
        }
        .padding(16)
        .frame(maxWidth: .infinity)
        .frame(height: ArtifactPreview.height)
        .background(Theme.card)
        .onAppear { series = Series(code) }
    }

    private struct Plot: View {
        let series: Series
        @State private var index = 0
        @FocusState private var focused: Bool

        private var sample: String { "Sample \(index + 1) of \(series.values.count)" }
        private var value: String { String(series.values[index]) }

        var body: some View {
            VStack(alignment: .leading, spacing: 8) {
                HStack(alignment: .firstTextBaseline) {
                    Text(verbatim: series.title).font(.headline).help(Text(verbatim: series.title))
                    Spacer(minLength: 6)
                    Text(sample).font(.caption).foregroundStyle(Theme.secondaryText).fixedSize()
                }
                .lineLimit(1)
                Text(verbatim: value).font(.title2.weight(.semibold))
                    .lineLimit(2).minimumScaleFactor(0.65).fixedSize(horizontal: false, vertical: true)
                HStack(alignment: .top, spacing: 8) {
                    VStack(alignment: .trailing, spacing: 0) {
                        if series.low == series.high {
                            Spacer()
                            Text(bound(series.low))
                            Spacer()
                        } else {
                            let top = bound(series.high), bottom = bound(series.low)
                            Text(top == bottom ? "Max" : top)
                            Spacer()
                            Text(top == bottom ? "Min" : bottom)
                        }
                    }
                    .padding(.bottom, 20)
                    VStack(spacing: 0) {
                        GeometryReader { proxy in
                            graph(proxy.size)
                        }
                        .padding(.vertical, 7)
                        HStack {
                            Text("1")
                            Spacer()
                            Text("Sample")
                            Spacer()
                            Text("\(series.values.count)")
                        }
                        .frame(height: 20)
                    }
                }
                .font(.caption)
                .foregroundStyle(Theme.secondaryText)
            }
            .monospacedDigit()
            .foregroundStyle(Theme.text)
            .focusable()
            .focused($focused)
            .onKeyPress(.leftArrow) { step(-1); return .handled }
            .onKeyPress(.rightArrow) { step(1); return .handled }
            .accessibilityElement(children: .ignore)
            .accessibilityLabel(Text(verbatim: series.title))
            .accessibilityValue("\(sample), \(value)")
            .accessibilityAdjustableAction { step($0 == .increment ? 1 : -1) }
        }

        private func bound(_ number: Double) -> String {
            String(format: "%.4g", number)
        }

        private func step(_ delta: Int) {
            index = min(series.values.count - 1, max(0, index + delta))
        }

        private func graph(_ size: CGSize) -> some View {
            let scale = CGAffineTransform(scaleX: size.width, y: size.height)
            let point = series.points[index].applying(scale)
            return ZStack(alignment: .topLeading) {
                Path { grid in
                    for y in [CGFloat.zero, size.height / 2, size.height] {
                        grid.move(to: CGPoint(x: 0, y: y))
                        grid.addLine(to: CGPoint(x: size.width, y: y))
                    }
                }
                .stroke(Theme.hairline)
                series.line.applying(scale)
                    .stroke(Theme.primary, style: StrokeStyle(lineWidth: 2, lineJoin: .round))
                Rectangle().fill(Theme.secondaryText.opacity(0.5))
                    .frame(width: 1).offset(x: point.x)
                Circle().fill(Theme.primary).overlay(Circle().stroke(Theme.card, lineWidth: 2))
                    .frame(width: 11, height: 11).position(point)
            }
            .contentShape(Rectangle())
            .gesture(DragGesture(minimumDistance: 0).onChanged { event in
                focused = true
                index = series.nearest(event.location.x / max(1, size.width))
            })
        }
    }
}
