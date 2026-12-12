import SwiftUI

struct LocalSite: Identifiable {
    let id = UUID()
    let origin: URL
    let port: Int

    init?(_ url: URL?) {
        guard let url, let port = url.port, (49152...65535).contains(port),
              url.absoluteString == "http://127.0.0.1:\(port)/" else { return nil }
        self.port = port
        origin = url
    }

    var command: String { "tailscale serve --https=\(port) \(origin.absoluteString)" }
}

struct LocalSiteSharing: View {
    let site: LocalSite
    @State private var confirmed = false
    @State private var provider = Provider.tailscale
    @Environment(\.dismiss) private var dismiss

    private enum Provider { case tailscale, cloudflare }

    @ViewBuilder
    private func guide(_ title: String, _ address: String) -> some View {
        if let url = URL(string: address) {
            Link(title, destination: url)
        }
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 14) {
            Text("Share a static preview").font(.headline)
            Text(site.origin.absoluteString).monospaced().textSelection(.enabled)
            Text("Sharing covers every path on this port. Keep development servers, agents and private files off it.")
                .foregroundStyle(Theme.secondaryText)
            Toggle("This is a dedicated static preview. Every route is safe to share. There are no private files or APIs.", isOn: $confirmed)
            if confirmed {
                Picker("Service", selection: $provider) {
                    Text("Tailscale").tag(Provider.tailscale)
                    Text("Cloudflare").tag(Provider.cloudflare)
                }
                .pickerStyle(.segmented)
                .labelsHidden()
                switch provider {
                case .tailscale:
                    Text("People allowed by your tailnet policy can open this site. Run in Terminal and use the HTTPS link it prints.")
                    Text(site.command).monospaced().textSelection(.enabled)
                    Text("Press Control-C before closing the preview or reusing this port.")
                    guide("Tailscale Serve setup", "https://tailscale.com/kb/1312/serve")
                case .cloudflare:
                    Text("Protect the hostname with an Access policy for your viewers first. A public route without Access can let anyone in.")
                    guide("1. Set up Cloudflare Access", "https://developers.cloudflare.com/cloudflare-one/access-controls/applications/http-apps/self-hosted-public-app/")
                    Text("In your account, create a named tunnel to the address above. Require Access on the route. Remove the route before closing the preview or reusing the port.")
                    guide("2. Create a tunnel in your account", "https://developers.cloudflare.com/cloudflare-one/networks/connectors/cloudflare-tunnel/get-started/create-remote-tunnel/")
                    Text("Use --post-quantum on the connector to prevent fallback. Check each browser separately. Cloudflare terminates TLS.")
                    guide("Check both connections", "https://developers.cloudflare.com/use-cases/solutions/protect-traffic-post-quantum-encryption/")
                }
            }
            HStack {
                Text("Local Studio never opens a tunnel.").foregroundStyle(Theme.secondaryText)
                Spacer()
                Button("Done") { dismiss() }.keyboardShortcut(.cancelAction)
            }
        }
        .fixedSize(horizontal: false, vertical: true)
        .padding(20)
        .frame(width: 490)
        .background(Theme.canvas)
    }
}
