import LocalStudioKit
import SwiftUI

struct ComputerUseBar: View {
    let store: StudioStore

    var body: some View {
        if let driving = store.inbox.driving(preferring: store.conversation.selectedID),
           case .driving(let call, let target, let since, let screen) = driving.state {
            let thread = driving.thread
            let here = thread == store.conversation.selectedID
            HStack(spacing: 10) {
                Image(systemName: "desktopcomputer")
                    .icon(.control)
                    .foregroundStyle(Theme.working)
                    .accessibilityHidden(true)
                if let screen, let image = ThumbnailCache.image("computer-\(thread)-\(call)-\(screen.data.count)", data: screen.data) {
                    Image(nsImage: image)
                        .resizable()
                        .scaledToFit()
                        .frame(height: 56)
                        .clipShape(RoundedRectangle(cornerRadius: 6, style: .continuous))
                        .accessibilityLabel("Latest screenshot")
                }
                VStack(alignment: .leading, spacing: 2) {
                    Text("Using \(target ?? "your computer")")
                        .font(.system(size: 13, weight: .medium))
                        .lineLimit(1)
                    TimelineView(.periodic(from: .now, by: 1)) { context in
                        let seconds = max(0, Int64(context.date.timeIntervalSince1970 * 1000) - since) / 1000
                        Text("\(here ? "This thread" : "Another thread") · \(seconds) s")
                            .font(.system(size: 12))
                            .monospacedDigit()
                            .foregroundStyle(Theme.secondaryText)
                    }
                }
                Spacer(minLength: 8)
                if !here {
                    Button("Open Thread") { store.select(thread) }
                }
                Button("Stop", role: .destructive) { store.core.run { $0.abort(thread: thread) } }
                    .help("Stop using the computer")
            }
            .padding(.horizontal, 14)
            .padding(.vertical, 10)
            .frame(maxWidth: 520)
            .fixedSize(horizontal: false, vertical: true)
            .background(Theme.overlay, in: RoundedRectangle(cornerRadius: 12, style: .continuous))
            .overlay(RoundedRectangle(cornerRadius: 12, style: .continuous).strokeBorder(Theme.hairline))
            .shadow(color: Theme.shadow, radius: 14, y: 6)
        }
    }
}
