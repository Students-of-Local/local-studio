import SwiftUI
import simd

struct MoleculePreview: View {
    typealias Point = SIMD3<Double>

    struct Model {
        private struct Input: Decodable {
            struct Frame: Decodable {
                let label: String
                let xyz: [[Double]]
            }
            let atoms: [String]
            let bonds: [[Int]]
            let frames: [Frame]
            let axis: [Int]?
        }

        let atoms: [String]
        let bonds: [[Int]]
        let frames: [(label: String, points: [Point])]
        let axis: [Int]?

        init?(_ code: String) {
            guard MoleculePreview.supports(code),
                  let input = try? JSONDecoder().decode(Input.self, from: Data(code.utf8)),
                  (2...64).contains(input.atoms.count),
                  input.atoms.allSatisfy({ $0.utf8.count <= 2 && $0.wholeMatch(of: #/[A-Z][a-z]?/#) != nil }),
                  (1...96).contains(input.bonds.count), (1...12).contains(input.frames.count) else { return nil }
            var pairs = Set<[Int]>()
            for bond in input.bonds {
                guard bond.count == 2, bond[0] != bond[1], bond.allSatisfy(input.atoms.indices.contains),
                      pairs.insert(bond.sorted()).inserted else { return nil }
            }
            if let axis = input.axis, axis.count != 2 || !pairs.contains(axis.sorted()) { return nil }
            var labels = Set<String>()
            var poses: [(String, [Point])] = []
            for frame in input.frames {
                let label = frame.label.trimmingCharacters(in: .whitespaces)
                guard frame.label.utf8.count <= 48, labels.insert(label).inserted,
                      label.rangeOfCharacter(from: .controlCharacters.union(.newlines)) == nil,
                      label.unicodeScalars.contains(where: {
                          !$0.properties.isWhitespace && !$0.properties.isDefaultIgnorableCodePoint && $0.value != 0x2800
                      }),
                      frame.xyz.count == input.atoms.count, frame.xyz.allSatisfy({
                          $0.count == 3 && $0.allSatisfy { $0.isFinite && abs($0) <= 10000 }
                      }) else { return nil }
                let points = frame.xyz.map { Point($0[0], $0[1], $0[2]) }
                guard input.bonds.allSatisfy({ simd_distance(points[$0[0]], points[$0[1]]) > 1e-6 }) else { return nil }
                let center = points.reduce(Point.zero, +) / Double(points.count)
                poses.append((label, points.map { $0 - center }))
            }
            atoms = input.atoms
            bonds = input.bonds
            axis = input.axis
            frames = poses
        }

        func name(_ index: Int) -> String { "\(atoms[index])\(index + 1)" }

        struct Ray {
            let front: Bool
            let atom: Int
            let direction: SIMD2<Double>
        }

        func projection(_ index: Int) -> [Ray]? {
            guard let axis else { return nil }
            let points = frames[index].points
            let z = simd_normalize(points[axis[0]] - points[axis[1]])
            let up = abs(z.y) < 0.99 ? Point(0, 1, 0) : Point(1, 0, 0)
            let x = simd_normalize(simd_cross(up, z))
            let y = simd_cross(z, x)
            var rays: [Ray] = []
            for origin in axis {
                for pair in bonds where pair.contains(origin) {
                    let other = pair[0] == origin ? pair[1] : pair[0]
                    if axis.contains(other) { continue }
                    let delta = simd_normalize(points[other] - points[origin])
                    let projected = SIMD2(simd_dot(delta, x), -simd_dot(delta, y))
                    guard simd_length(projected) > 1e-6 else { return nil }
                    rays.append(Ray(front: origin == axis[0], atom: other, direction: simd_normalize(projected)))
                }
            }
            return rays
        }
    }

    let code: String
    @State private var model: Model?

    nonisolated static func supports(_ code: String) -> Bool { code.utf8.count <= 32 * 1024 }

    var body: some View {
        Group {
            if let model {
                Viewer(model: model)
            } else {
                Text("Check the JSON. Use 2 to 64 atoms, zero-based bond pairs and up to 12 named frames with one xyz triple per atom. The optional axis must be a bond.")
                    .foregroundStyle(Theme.secondaryText)
            }
        }
        .padding(12)
        .frame(maxWidth: .infinity)
        .frame(height: ArtifactPreview.height)
        .background(Theme.card)
        .onAppear { model = Model(code) }
    }

    struct Viewer: View {
        let model: Model
        @State var frame = 0
        @State var newman = false
        @State var orbit = CGSize.zero
        @GestureState private var drag = CGSize.zero

        var caption: String {
            if newman, let axis = model.axis {
                if model.projection(frame) == nil { return "Undefined projection along this axis" }
                return "\(model.name(axis[0])) in front, \(model.name(axis[1])) behind"
            }
            return "\(model.atoms.count) atoms · \(model.bonds.count) bonds · Drag or use arrow keys"
        }

        var body: some View {
            VStack(spacing: 6) {
                HStack {
                    if model.frames.count > 1 {
                        Picker("Conformation", selection: $frame) {
                            ForEach(model.frames.indices, id: \.self) { i in
                                Text(verbatim: model.frames[i].label).tag(i)
                            }
                        }
                        .labelsHidden()
                        .help(model.frames[frame].label)
                    } else {
                        Text(verbatim: model.frames[frame].label).lineLimit(1)
                    }
                    Spacer(minLength: 0)
                    if model.axis != nil {
                        Toggle("Newman", isOn: $newman).toggleStyle(.button).fixedSize()
                    }
                    Button("Reset") { orbit = .zero; newman = false }
                        .fixedSize()
                        .help("Reset the camera")
                }
                .controlSize(.small)
                Group {
                    if newman {
                        if let rays = model.projection(frame) {
                            Canvas { context, size in diagram(&context, size, rays) }
                        } else {
                            Text("A bond points along the viewing axis. Its angle is undefined. Turn off Newman to see the model.")
                        }
                    } else {
                        Canvas { context, size in draw(&context, size) }
                            .contentShape(Rectangle())
                            .gesture(DragGesture().updating($drag) { value, state, _ in
                                state = value.translation
                            }.onEnded { rotate($0.translation.width, $0.translation.height) })
                            .focusable()
                            .onKeyPress(.leftArrow) { rotate(-16, 0); return .handled }
                            .onKeyPress(.rightArrow) { rotate(16, 0); return .handled }
                            .onKeyPress(.upArrow) { rotate(0, -16); return .handled }
                            .onKeyPress(.downArrow) { rotate(0, 16); return .handled }
                    }
                }
                .frame(maxWidth: .infinity, maxHeight: .infinity)
                .accessibilityElement(children: .combine)
                .accessibilityLabel(Text(verbatim: "\(model.frames[frame].label), \(caption)"))
                Text(verbatim: caption).font(.caption).foregroundStyle(Theme.secondaryText)
            }
        }

        private func rotate(_ dx: CGFloat, _ dy: CGFloat) {
            orbit.width += dx
            orbit.height += dy
        }

        func rotated() -> [Point] {
            let yaw = simd_quatd(angle: 2.45 + (orbit.width + drag.width) / 90, axis: Point(0, 1, 0))
            let pitch = simd_quatd(angle: -0.65 + (orbit.height + drag.height) / 90, axis: Point(1, 0, 0))
            let rotation = pitch * yaw
            return model.frames[frame].points.map { rotation.act($0) }
        }

        private func draw(_ context: inout GraphicsContext, _ size: CGSize) {
            let points = rotated()
            let extent = points.reduce(Point.zero) { simd_max($0, Point(abs($1.x), abs($1.y), simd_length($1))) }
            let width = max(0, size.width / 2 - 16)
            let height = max(0, size.height / 2 - 16)
            let scale = min(width / max(extent.x, 1e-9), height / max(extent.y, 1e-9), 1.7 * height / extent.z)
            func screen(_ p: Point) -> CGPoint {
                CGPoint(x: size.width / 2 + p.x * scale, y: size.height / 2 - p.y * scale)
            }
            func radius(_ index: Int) -> CGFloat { model.atoms[index] == "H" ? 6 : 12 }
            for i in points.indices.sorted(by: { points[$0].z < points[$1].z }) {
                let center = screen(points[i])
                for pair in model.bonds where pair.contains(i) {
                    let j = pair[0] == i ? pair[1] : pair[0]
                    if points[j].z > points[i].z || (points[j].z == points[i].z && j > i) { continue }
                    let end = screen(points[j])
                    let length = hypot(end.x - center.x, end.y - center.y)
                    let gap = radius(j)
                    guard length > gap else { continue }
                    let tip = CGPoint(x: end.x + (center.x - end.x) * gap / length, y: end.y + (center.y - end.y) * gap / length)
                    let color = model.axis.map { $0 == pair || $0.elementsEqual(pair.reversed()) } == true ? Theme.primary : Theme.secondaryText
                    context.stroke(Path { $0.move(to: center); $0.addLine(to: tip) }, with: .color(color), lineWidth: 4)
                }
                let atom = model.atoms[i]
                let r = radius(i)
                let disk = Path(ellipseIn: CGRect(x: center.x - r, y: center.y - r, width: 2*r, height: 2*r))
                let color = atom == "H" ? Theme.secondaryText : Theme.text
                context.fill(disk, with: .color(Theme.card))
                let highlight = CGPoint(x: center.x - r/3, y: center.y - r/3)
                context.fill(disk, with: .radialGradient(Gradient(colors: [color, color.opacity(0.67)]), center: highlight, startRadius: 0, endRadius: r*1.4))
                context.stroke(disk, with: .color(Theme.card), lineWidth: 1)
                if atom != "H" {
                    context.draw(Text(verbatim: model.name(i)).font(.system(size: model.name(i).count > 3 ? 8 : 10, weight: .semibold)).foregroundColor(Theme.card), at: center)
                }
            }
        }

        private func diagram(_ context: inout GraphicsContext, _ size: CGSize, _ rays: [Model.Ray]) {
            let r = max(0, min(size.width, size.height) / 2 - 15)
            let center = CGPoint(x: size.width / 2, y: size.height / 2)
            for radius in [r * 0.33, 4] {
                let circle = Path(ellipseIn: CGRect(x: center.x-radius, y: center.y-radius, width: 2*radius, height: 2*radius))
                if radius == 4 { context.fill(circle, with: .color(Theme.primary)) }
                else { context.stroke(circle, with: .color(Theme.secondaryText), lineWidth: 2) }
            }
            for ray in rays.reversed() {
                func point(_ distance: CGFloat) -> CGPoint {
                    CGPoint(x: center.x + distance * ray.direction.x, y: center.y + distance * ray.direction.y)
                }
                let end = ray.front ? r*0.65 : r
                let color = ray.front ? Theme.primary : Theme.text
                let line = Path { $0.move(to: point(ray.front ? 0 : r*0.33)); $0.addLine(to: point(end-12)) }
                context.stroke(line, with: .color(color), lineWidth: 2)
                let label = model.atoms[ray.atom] == "H" ? "H" : model.name(ray.atom)
                let position = point(end)
                context.fill(Path(ellipseIn: CGRect(x: position.x-13, y: position.y-10, width: 26, height: 20)), with: .color(Theme.card))
                context.draw(Text(verbatim: label).font(.system(size: 12, weight: .semibold)).foregroundColor(color), at: position)
            }
        }
    }
}
