import ModelIO
import RealityKit
import SwiftUI

struct STLPreview: View {
    struct Source: Identifiable {
        let id: URL
    }

    private enum Phase {
        case loading
        case ready(Entity)
        case failed
    }

    let url: URL
    @Environment(\.dismiss) private var dismiss
    @State private var phase = Phase.loading

    var body: some View {
        VStack {
            HStack {
                Text(url.lastPathComponent).lineLimit(1).truncationMode(.middle)
                Spacer()
                Button("Done") { dismiss() }.keyboardShortcut(.cancelAction)
            }
            VStack {
                switch phase {
                case .loading:
                    ProgressView("Loading model…")
                case .failed:
                    Text("Couldn’t preview this model. Choose a valid STL file up to 4 MiB.")
                case .ready(let model):
                    RealityView { content in
                        let camera = PerspectiveCamera()
                        camera.position = [0, 0, 1.5]
                        content.add(camera)
                        content.add(model)
                        content.cameraTarget = model
                    }
                    .realityViewCameraControls(.orbit)
                    .accessibilityLabel("3D model of \(url.lastPathComponent)")
                    Text("Drag to orbit").font(.caption)
                }
            }
            .frame(maxWidth: .infinity, maxHeight: .infinity)
        }
        .padding()
        .frame(width: 620, height: 480)
        .task(id: url) {
            do {
                let model = try await Self.load(url)
                try Task.checkCancellation()
                phase = .ready(model)
            } catch {
                if !Task.isCancelled { phase = .failed }
            }
        }
    }

    static func load(_ url: URL) async throws -> Entity {
        let files = FileManager.default
        let directory = files.temporaryDirectory.appendingPathComponent(UUID().uuidString, isDirectory: true)
        try files.createDirectory(at: directory, withIntermediateDirectories: false, attributes: [.posixPermissions: 0o700])
        defer {
            do { try files.removeItem(at: directory) } catch { NSLog("Could not remove the model preview: %@", error.localizedDescription) }
        }
        let converted = try await convert(url, in: directory)
        try Task.checkCancellation()
        let model = try await Entity(contentsOf: converted)
        try Task.checkCancellation()
        let bounds = model.visualBounds(relativeTo: nil)
        let diameter = simd_length(bounds.extents)
        guard bounds.extents.min() > 0, diameter.isFinite, (1 / diameter).isFinite, simd_length(bounds.center).isFinite else {
            throw CocoaError(.fileReadCorruptFile)
        }
        model.position -= bounds.center
        let pivot = Entity()
        pivot.addChild(model)
        pivot.scale = SIMD3(repeating: 1 / diameter)
        pivot.orientation = simd_quatf(angle: -.pi / 6, axis: [1, 0, 0])
        return pivot
    }

    @concurrent private static func convert(_ url: URL, in directory: URL) async throws -> URL {
        try Task.checkCancellation()
        let limit = 4 * 1024 * 1024
        guard url.pathExtension.lowercased() == "stl" else { throw CocoaError(.fileReadUnsupportedScheme) }
        let descriptor = open(url.path, O_RDONLY | O_NOFOLLOW_ANY | O_NONBLOCK)
        guard descriptor >= 0 else { throw CocoaError(.fileReadUnknown) }
        let file = FileHandle(fileDescriptor: descriptor, closeOnDealloc: true)
        var info = stat()
        guard fstat(descriptor, &info) == 0, info.st_mode & S_IFMT == S_IFREG,
              info.st_size > 0, info.st_size <= limit,
              let bytes = try file.read(upToCount: limit + 1), bytes.count == info.st_size
        else { throw CocoaError(.fileReadCorruptFile) }
        let snapshot = directory.appendingPathComponent("part.stl")
        try bytes.write(to: snapshot)
        let asset = MDLAsset(url: snapshot)
        guard let mesh = asset.childObjects(of: MDLMesh.self).first as? MDLMesh, mesh.vertexCount >= 3 else {
            throw CocoaError(.fileReadCorruptFile)
        }
        try Task.checkCancellation()
        let output = directory.appendingPathComponent("part.usdc")
        try asset.export(to: output)
        return output
    }
}
