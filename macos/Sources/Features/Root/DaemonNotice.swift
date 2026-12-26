import LocalStudioKit
import SwiftUI

struct DaemonNotice: View {
    let store: StudioStore

    var body: some View {
        if let mismatch = store.daemonMismatch {
            HStack(alignment: .firstTextBaseline, spacing: 10) {
                Image(systemName: "exclamationmark.triangle")
                    .icon(.control)
                    .foregroundStyle(Theme.danger)
                    .accessibilityHidden(true)
                VStack(alignment: .leading, spacing: 2) {
                    Text(mismatch.message)
                        .font(.system(size: 13, weight: .medium))
                        .textSelection(.enabled)
                    if mismatch.busySessions > 0 {
                        Text("\(mismatch.busySessions) sessions are running on it.")
                            .font(.system(size: 12))
                            .foregroundStyle(Theme.secondaryText)
                    }
                }
                Spacer(minLength: 8)
                Button("Restart Daemon") { store.restartDaemon(busySessions: mismatch.busySessions) }
            }
            .noticeCard(maxWidth: 460)
        }
    }
}
