import SwiftUI

struct CanviGallery {
    enum Kind: String, CaseIterable {
        case all = "All"
        case design = "Designs"
        case whiteboard = "Whiteboards"
        case doc = "Documents"
        case slides = "Slides"

        var filter: String? {
            switch self {
            case .all: nil
            case .design: "design"
            case .whiteboard: "whiteboard"
            case .doc: "doc"
            case .slides: "slides"
            }
        }
    }

    let origin: URL

    init?(_ text: String) {
        let address = text.trimmingCharacters(in: .whitespacesAndNewlines)
        guard var parts = URLComponents(string: address, encodingInvalidCharacters: false),
              parts.scheme?.lowercased() == "https", let host = parts.host, !host.isEmpty,
              parts.user == nil, parts.password == nil, parts.query == nil, parts.fragment == nil,
              parts.percentEncodedPath.isEmpty || parts.percentEncodedPath == "/",
              !address.hasSuffix(":"), !address.hasSuffix(":/"),
              parts.rangeOfPort == nil || parts.port != nil,
              (1...65535).contains(parts.port ?? 443) else { return nil }
        parts.path = "/"
        guard let url = parts.url else { return nil }
        origin = url
    }

    func url(for kind: Kind) -> URL {
        guard let filter = kind.filter else { return origin }
        return origin.appending(queryItems: [URLQueryItem(name: "type", value: filter)])
    }

    func contains(_ url: URL?) -> Bool {
        guard let url, let parts = URLComponents(url: url, resolvingAgainstBaseURL: true),
              parts.scheme?.lowercased() == "https", parts.user == nil, parts.password == nil,
              parts.rangeOfPort == nil || parts.port != nil else { return false }
        return parts.host?.lowercased() == origin.host(percentEncoded: false)?.lowercased() && (parts.port ?? 443) == (origin.port ?? 443)
    }
}

struct CanviSheet: View {
    @Environment(\.dismiss) private var dismiss
    @Binding var saved: String
    let open: (CanviGallery, CanviGallery.Kind) -> Void
    @State private var address = ""
    @State private var kind = CanviGallery.Kind.all

    var body: some View {
        let gallery = CanviGallery(address)
        VStack(alignment: .leading, spacing: 16) {
            Text("Open Canvi").font(.headline)
            Grid(alignment: .leading, horizontalSpacing: 12, verticalSpacing: 10) {
                GridRow {
                    Text("Server")
                    TextField("https://canvi.example.com", text: $address)
                        .textFieldStyle(.roundedBorder)
                        .accessibilityLabel("Canvi server")
                }
                GridRow {
                    Text("Gallery")
                    Picker("Gallery", selection: $kind) {
                        ForEach(CanviGallery.Kind.allCases, id: \.self) { option in
                            Text(option.rawValue).tag(option)
                        }
                    }
                    .labelsHidden()
                }
            }
            if !address.isEmpty, gallery == nil {
                Text("Enter an HTTPS server address without a path or sign-in details.")
                    .foregroundStyle(Theme.danger)
            } else {
                Text("Create, edit and share in Canvi. Your conversation stays here.")
                    .foregroundStyle(Theme.secondaryText)
            }
            DisclosureGroup("Share with a team or publish a site") {
                VStack(alignment: .leading, spacing: 10) {
                    Text("In Share, set Everyone on the tailnet to no access. Add each teammate by email. Use comment for feedback or edit for trusted designers.")
                    Text("Use Open in Default Browser for downloads. In your browser, choose Export > Static site publishing on a document, sheet or page. Inspect the ZIP before uploading. Published copies can be public and do not inherit Canvi permissions.")
                    if let dashboard = URL(string: "https://dash.cloudflare.com/?to=/:account/workers-and-pages") {
                        Link("Open Cloudflare Workers & Pages", destination: dashboard)
                    }
                }
                .padding(.top, 6)
                .fixedSize(horizontal: false, vertical: true)
            }
            HStack {
                if let setup = URL(string: "https://canvi.sybilsolutions.ai/#setup") {
                    Link("Set up Canvi", destination: setup)
                }
                if !saved.isEmpty {
                    Button("Forget Server") {
                        saved = ""
                        address = ""
                    }
                }
                Spacer()
                Button("Cancel", role: .cancel) { dismiss() }
                    .keyboardShortcut(.cancelAction)
                Button("Open") {
                    guard let gallery else { return }
                    saved = gallery.origin.absoluteString
                    dismiss()
                    open(gallery, kind)
                }
                .keyboardShortcut(.defaultAction)
                .disabled(gallery == nil)
            }
        }
        .padding(20)
        .frame(width: 462)
        .background(Theme.canvas)
        .onAppear { address = saved }
    }
}
