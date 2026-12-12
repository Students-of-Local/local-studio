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

        struct Invalid: Error { let message: String }
        let center: Point
        let extent: Double

        init(_ code: String) throws(Invalid) {
            guard MoleculePreview.supports(code),
                  let input = try? JSONDecoder().decode(Input.self, from: Data(code.utf8)) else {
                throw Invalid(message: "Use a JSON object with atoms, bonds and frames. Give each frame a label and xyz coordinates.")
            }
            guard (2...64).contains(input.atoms.count),
                  input.atoms.allSatisfy({ $0.utf8.count <= 2 && $0.wholeMatch(of: #/[A-Z][a-z]?/#) != nil }),
                  (1...96).contains(input.bonds.count), (1...12).contains(input.frames.count) else {
                throw Invalid(message: "Use 2 to 64 symbols like C or Cl, 1 to 96 bonds and 1 to 12 frames.")
            }
            var pairs = Set<[Int]>()
            for bond in input.bonds {
                guard bond.count == 2, bond[0] != bond[1], bond.allSatisfy(input.atoms.indices.contains),
                      pairs.insert(bond.sorted()).inserted else {
                    throw Invalid(message: "Use unique bonds between distinct zero-based atom indices.")
                }
            }
            if let axis = input.axis, axis.count != 2 || !pairs.contains(axis.sorted()) {
                throw Invalid(message: "Choose an existing bond for the axis, front atom first.")
            }
            var labels = Set<String>()
            var poses: [(String, [Point])] = []
            for frame in input.frames {
                let label = frame.label.trimmingCharacters(in: .whitespaces)
                guard frame.label.utf8.count <= 48, labels.insert(label).inserted,
                      label.rangeOfCharacter(from: .controlCharacters.union(.newlines)) == nil,
                      label.unicodeScalars.contains(where: {
                          !$0.properties.isWhitespace && !$0.properties.isDefaultIgnorableCodePoint && $0.value != 0x2800
                      }) else {
                    throw Invalid(message: "Give each frame a unique, visible, single-line label within 48 UTF-8 bytes.")
                }
                guard frame.xyz.count == input.atoms.count, frame.xyz.allSatisfy({
                    $0.count == 3 && $0.allSatisfy { $0.isFinite && abs($0) <= 10000 }
                }) else { throw Invalid(message: "Supply an xyz triple per atom with each value between -10000 and 10000.") }
                let points = frame.xyz.map { Point($0[0], $0[1], $0[2]) }
                guard input.bonds.allSatisfy({ points[$0[0]] != points[$0[1]] }) else {
                    throw Invalid(message: "Move bonded atoms to distinct coordinates.")
                }
                poses.append((label, points))
            }
            let all = poses.flatMap { $0.1 }
            let midpoint = all.reduce(Point.zero, +) / Double(all.count)
            center = midpoint
            extent = all.reduce(0.0) { radius, p in
                let d = p - midpoint
                return max(radius, hypot(hypot(d.x, d.y), d.z))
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
            func unit(_ v: Point) -> Point { simd_normalize(v / max(abs(v.x), abs(v.y), abs(v.z))) }
            let z = unit(points[axis[0]] - points[axis[1]])
            let up = abs(z.y) < 0.99 ? Point(0, 1, 0) : Point(1, 0, 0)
            let x = simd_normalize(simd_cross(up, z))
            let y = simd_cross(z, x)
            var rays: [Ray] = []
            for origin in axis {
                for pair in bonds where pair.contains(origin) {
                    let other = pair[0] == origin ? pair[1] : pair[0]
                    if axis.contains(other) { continue }
                    let delta = unit(points[other] - points[origin])
                    let projected = SIMD2(simd_dot(delta, x), -simd_dot(delta, y))
                    guard simd_length(projected) > 16 * Double.ulpOfOne else { return nil }
                    rays.append(Ray(front: origin == axis[0], atom: other, direction: simd_normalize(projected)))
                }
            }
            return rays
        }
    }

    let code: String
    @State private var model: Model?
    @State private var problem = ""

    nonisolated static func supports(_ code: String) -> Bool { code.utf8.count <= 32 * 1024 }

    var body: some View {
        Group {
            if let model {
                Viewer(model: model)
            } else {
                Text(verbatim: problem)
                    .foregroundStyle(Theme.secondaryText)
            }
        }
        .padding(12)
        .frame(maxWidth: .infinity)
        .frame(height: ArtifactPreview.height)
        .background(Theme.card)
        .onAppear {
            do throws(Model.Invalid) { model = try Model(code) }
            catch { problem = error.message }
        }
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
            let bonds = model.bonds.count == 1 ? "1 bond" : "\(model.bonds.count) bonds"
            return "\(model.atoms.count) atoms · \(bonds) · Drag or use arrow keys"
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
            let yaw = simd_quatd(angle: 2.5 + (orbit.width + drag.width) / 90, axis: Point(0, 1, 0))
            let pitch = simd_quatd(angle: -0.6 + (orbit.height + drag.height) / 90, axis: Point(1, 0, 0))
            let rotation = pitch * yaw
            return model.frames[frame].points.map { rotation.act(($0 - model.center) / model.extent) }
        }

        private func draw(_ context: inout GraphicsContext, _ size: CGSize) {
            let points = rotated()
            let scale = max(0, min(size.width, size.height) / 2 - 13)
            func screen(_ p: Point) -> CGPoint {
                CGPoint(x: size.width / 2 + p.x * scale, y: size.height / 2 - p.y * scale)
            }
            func radius(_ index: Int) -> CGFloat { model.atoms[index] == "H" ? 5 : 11 }
            let order = points.indices.sorted { points[$0].z < points[$1].z }
            let axis = model.bonds.firstIndex { pair in
                model.axis.map { $0 == pair || $0.elementsEqual(pair.reversed()) } == true
            }
            var occluders: [Int: Path] = [:]
            if let axis {
                let selected = model.bonds[axis]
                let p = points[selected[0]], u = points[selected[1]] - p
                func cross(_ a: Point, _ b: Point) -> Double { a.x * b.y - a.y * b.x }
                for (index, pair) in model.bonds.enumerated() where !pair.contains(where: selected.contains) {
                    let q = points[pair[0]], v = points[pair[1]] - q
                    let det = cross(u, v)
                    guard det != 0 else { continue }
                    let t = cross(q - p, v) / det, s = cross(q - p, u) / det
                    let length = hypot(u.x, u.y) * scale, other = hypot(v.x, v.y) * scale
                    guard t * length > radius(selected[0]), (1 - t) * length > radius(selected[1]),
                          s * other > radius(pair[0]), (1 - s) * other > radius(pair[1]) else { continue }
                    let nearer = p.z + t * u.z > q.z + s * v.z
                    let top = nearer ? selected : pair
                    let line = Path { $0.move(to: screen(points[top[0]])); $0.addLine(to: screen(points[top[1]])) }
                    occluders[nearer ? index : axis, default: Path()].addPath(line.strokedPath(StrokeStyle(lineWidth: 4)))
                }
            }
            var segments = Array(repeating: [(CGPoint, CGPoint, Int)](), count: points.count)
            for (index, pair) in model.bonds.enumerated() {
                let a = points[pair[0]].z <= points[pair[1]].z ? pair[0] : pair[1]
                let b = pair[0] == a ? pair[1] : pair[0]
                let start = screen(points[a]), end = screen(points[b])
                let dx = end.x - start.x, dy = end.y - start.y
                let length = hypot(dx, dy)
                guard length > radius(a) + radius(b) else { continue }
                func at(_ t: Double) -> CGPoint { CGPoint(x: start.x + t * dx, y: start.y + t * dy) }
                var previous = at(radius(a) / length)
                let limit = 1 - radius(b) / length
                for i in order where points[i].z > points[a].z && points[i].z < points[b].z {
                    let p = screen(points[i])
                    guard abs((p.x - start.x) * dy - (p.y - start.y) * dx) <= (radius(i) + 2) * length else { continue }
                    let fraction = (points[i].z - points[a].z) / (points[b].z - points[a].z)
                    guard fraction > radius(a) / length else { continue }
                    let next = at(min(fraction, limit))
                    segments[i].append((previous, next, index))
                    previous = next
                    if fraction >= limit { break }
                }
                segments[b].append((previous, at(limit), index))
            }
            for i in order {
                for (start, end, index) in segments[i] {
                    var layer = context
                    if let path = occluders[index] { layer.clip(to: path, options: .inverse) }
                    let color = index == axis ? Theme.primary : Theme.secondaryText
                    layer.stroke(Path { $0.move(to: start); $0.addLine(to: end) }, with: .color(color), lineWidth: 4)
                }
                let center = screen(points[i])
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
            func halfWidth(_ label: String) -> CGFloat { 3 + CGFloat(label.count) * 4 }
            var labels: [(CGPoint, String, Color)] = []
            for ray in rays.reversed() {
                func point(_ distance: CGFloat) -> CGPoint {
                    CGPoint(x: center.x + distance * ray.direction.x, y: center.y + distance * ray.direction.y)
                }
                let label = model.atoms[ray.atom] == "H" ? "H" : model.name(ray.atom)
                let distances = ray.front ? [0.59, 1.0, 0.78, 0.49] : [1.0, 0.59, 0.78, 0.49]
                guard let end = distances.map({ $0 * r }).first(where: { distance in
                    let p = point(distance)
                    return !labels.contains { abs($0.0.x - p.x) < halfWidth(label) + halfWidth($0.1) && abs($0.0.y - p.y) < 20 }
                }) else {
                    let rect = CGRect(origin: .zero, size: size)
                    context.fill(Path(rect), with: .color(Theme.card))
                    context.draw(Text("Labels overlap. Try another axis.").font(.caption).foregroundColor(Theme.text), at: center)
                    return
                }
                let color = ray.front ? Theme.primary : Theme.text
                let line = Path { $0.move(to: point(ray.front ? 0 : r*0.33)); $0.addLine(to: point(end-12)) }
                context.stroke(line, with: .color(color), lineWidth: 2)
                labels.append((point(end), label, color))
            }
            for (position, label, color) in labels {
                context.fill(Path(ellipseIn: CGRect(x: position.x-halfWidth(label), y: position.y-10, width: 2*halfWidth(label), height: 20)), with: .color(Theme.card))
                context.draw(Text(verbatim: label).font(.system(size: 12, weight: .semibold)).foregroundColor(color), at: position)
            }
        }
    }
}
