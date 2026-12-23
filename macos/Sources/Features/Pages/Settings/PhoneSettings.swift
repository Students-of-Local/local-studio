import CoreImage.CIFilterBuiltins
import LocalStudioKit
import SwiftUI

private extension RemoteState {
    var tunnelAddress: String {
        (tunnelUrl ?? "").replacingOccurrences(of: "wss://", with: "https://")
    }
}

struct PhoneSettings: View {
    let pages: PagesStore
    @State private var removing: RemoteDevice?

    var body: some View {
        SettingsForm {
            SettingsSection(.remoteAccess) {
                SettingRow(.remoteAccess) {
                    Toggle(isOn: Binding(
                        get: { pages.remote?.on ?? false },
                        set: { pages.setRemoteAccess($0) }
                    )) {
                        Text(SettingKey.remoteAccess.title)
                        Text(pages.remote?.error ?? "Paired phones can see and continue every thread on this machine. Everything is encrypted between the phone and this machine.")
                    }
                    .disabled(pages.remote == nil)
                    if let error = pages.remoteActionError {
                        IconLabel(error, symbol: "xmark.octagon.fill")
                            .foregroundStyle(Theme.danger)
                    }
                }
            }
            if let remote = pages.remote {
                if remote.on {
                    addresses(remote)
                }
                phones(remote)
                TunnelSection(remote: remote, pages: pages)
            }
        }
        .sheet(isPresented: Binding(get: { pages.pairingShown }, set: { if !$0 { pages.endPairing() } })) {
            if let pairing = pages.pairing {
                PairingSheet(pairing: pairing) { pages.pairDevice() }
            }
        }
        .confirmationDialog(
            "Remove \(removing?.name ?? "the phone")?",
            isPresented: Binding(get: { removing != nil }, set: { if !$0 { removing = nil } }),
            presenting: removing
        ) { device in
            Button("Remove", role: .destructive) { pages.removeDevice(device.id) }
        } message: { _ in
            Text("It loses access at once.")
        }
    }

    private func addresses(_ remote: RemoteState) -> some View {
        SettingsSection(.remoteAddresses) {
            SettingRow(.remoteAddresses) {
                EmptyNote(items: remote.routes, text: "This machine has no network address a phone could reach.")
                ForEach(remote.routes, id: \.self) { route in
                    LabeledContent(Self.kind(route)) {
                        Text(route)
                            .foregroundStyle(Theme.secondaryText)
                            .textSelection(.enabled)
                    }
                }
            }
        }
    }

    private func phones(_ remote: RemoteState) -> some View {
        SettingsSection(.pairedPhones) {
            SettingRow(.pairedPhones) {
                EmptyNote(items: remote.devices, text: "No phones are paired.")
                ForEach(remote.devices, id: \.id) { device in
                    LabeledContent {
                        Button("Remove", role: .destructive) { removing = device }
                            .accessibilityLabel("Remove \(device.name)")
                    } label: {
                        VStack(alignment: .leading, spacing: 2) {
                            Text(device.name)
                            Text("\(device.platform) · \(Self.seen(device))")
                                .font(.system(size: 11.5))
                                .foregroundStyle(Theme.secondaryText)
                        }
                    }
                }
                if let name = pages.pairedPhone {
                    IconLabel("\(name) is paired.", symbol: "checkmark")
                        .foregroundStyle(Theme.success)
                }
                HStack {
                    Spacer()
                    Button("Pair a Phone…") { pages.pairDevice() }
                        .disabled(!remote.on)
                }
            }
        }
    }

    private static func kind(_ route: String) -> String {
        guard route.hasPrefix("ws://") else { return "Cloudflare Tunnel" }
        let octets = (URL(string: route)?.host() ?? "").split(separator: ".").compactMap { UInt8($0) }
        return octets.count == 4 && octets[0] == 100 && (64..<128).contains(octets[1]) ? "Tailscale" : "Local network"
    }

    private static func seen(_ device: RemoteDevice) -> String {
        if device.connected { return "Connected now" }
        return device.lastSeen.map { "Last seen \(PageFormat.ago($0))" } ?? "Never seen"
    }
}

private struct TunnelSection: View {
    let remote: RemoteState
    let pages: PagesStore
    @State private var address: String
    @State private var clientID: String
    @State private var secret = ""
    @State private var error: String?

    init(remote: RemoteState, pages: PagesStore) {
        self.remote = remote
        self.pages = pages
        _address = State(initialValue: remote.tunnelAddress)
        _clientID = State(initialValue: remote.tunnelAccessId ?? "")
    }

    var body: some View {
        SettingsSection(
            .cloudflareTunnel,
            footer: "Run your own tunnel to http://localhost:\(remote.port) with cloudflared, then enter its address here. Phones use it when they cannot reach this machine directly."
        ) {
            SettingRow(.cloudflareTunnel) {
                TextField("Address (https URL)", text: $address, prompt: Text(verbatim: "https://studio.example.com"))
                TextField("Cloudflare Access client ID (optional)", text: $clientID)
                SecureField(
                    remote.tunnelAccessId == nil
                        ? "Cloudflare Access client secret (optional)"
                        : "Cloudflare Access client secret (saved, enter it again to save changes)",
                    text: $secret
                )
                if let error {
                    IconLabel(error, symbol: "xmark.octagon.fill")
                        .foregroundStyle(Theme.danger)
                }
                HStack {
                    Spacer()
                    if remote.tunnelUrl != nil {
                        Button("Remove", role: .destructive) { save(nil) }
                    }
                    Button("Save") { save(RemoteTunnel(url: address, accessId: clientID, accessSecret: secret)) }
                }
            }
        }
    }

    private func save(_ tunnel: RemoteTunnel?) {
        pages.setRemoteTunnel(tunnel) { outcome in
            switch outcome {
            case .done:
                address = pages.remote?.tunnelAddress ?? ""
                clientID = pages.remote?.tunnelAccessId ?? ""
                secret = ""
                error = nil
            case .failed(let message):
                error = message
            }
        }
    }
}

private struct PairingSheet: View {
    let pairing: Pairing
    let renew: () -> Void
    @Environment(\.dismiss) private var dismiss

    var body: some View {
        VStack(spacing: 16) {
            Text("Pair a Phone")
                .font(.headline)
            QRCode(pairing.link)
            Text("Scan this with Litter on your phone. The code works once, for ten minutes.")
                .multilineTextAlignment(.center)
                .fixedSize(horizontal: false, vertical: true)
            TimelineView(.periodic(from: .now, by: 1)) { context in
                let left = (pairing.expiresAt - Int64(context.date.timeIntervalSince1970 * 1000)) / 1000
                if left > 0 {
                    Text("Expires in \(Duration.seconds(left).formatted(.time(pattern: .minuteSecond)))")
                        .monospacedDigit()
                        .foregroundStyle(Theme.secondaryText)
                } else {
                    Button("New Code", action: renew)
                }
            }
            HStack {
                Button("Copy Link") { Desktop.copy(pairing.link) }
                Spacer()
                Button("Done") { dismiss() }
                    .keyboardShortcut(.cancelAction)
            }
        }
        .padding(20)
        .frame(width: 420)
        .background(Theme.canvas)
        .transaction { $0.disablesAnimations = true }
    }
}

private struct QRCode: View {
    private static let points: CGFloat = 260
    private static let quietZone: CGFloat = 4

    private let image: CGImage?

    init(_ text: String) {
        let filter = CIFilter.qrCodeGenerator()
        filter.message = Data(text.utf8)
        filter.correctionLevel = "L"
        image = filter.outputImage.flatMap { CIContext().createCGImage($0, from: $0.extent) }
    }

    var body: some View {
        if let image {
            let side = CGFloat(image.width)
            let module = (Self.points / side).rounded(.up)
            Image(image, scale: 1, label: Text("Pairing QR code"))
                .resizable()
                .interpolation(.none)
                .frame(width: side * module, height: side * module)
                .padding(Self.quietZone * module)
                .background(.white)
        }
    }
}
