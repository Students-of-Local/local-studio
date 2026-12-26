import AppKit
import LocalStudioKit
@preconcurrency import UserNotifications

struct NotifyContext {
    let mode: NotificationMode
    let inApp: Bool
    let focusedThread: String?
}

private extension NotificationMode {
    var posts: Bool {
        self == .notifications || self == .notificationsAndSound
    }

    var plays: Bool {
        self == .sound || self == .notificationsAndSound
    }
}

@MainActor
final class Notifier: NSObject, UNUserNotificationCenterDelegate {
    var context: () -> NotifyContext? = { nil }
    var openThread: (String) -> Void = { _ in }
    var toast: (NoticeLevel, String) -> Void = { _, _ in }

    private lazy var authorization: Task<Bool, Never> = Task {
        (try? await UNUserNotificationCenter.current().requestAuthorization(options: [.alert, .sound])) ?? false
    }

    func deliver(thread: String, kind: NotificationKind, title: String, body: String) {
        guard let context = self.context() else { return }
        let appActive = NSApp.isActive
        let threadFocused = appActive && context.focusedThread == thread
        guard !threadFocused else { return }
        let heading = Self.heading(kind, title: title)
        if appActive {
            if context.inApp {
                toast(kind == .failed ? .error : .info, body.isEmpty ? heading : "\(heading): \(body)")
            }
        } else if context.mode.posts {
            post(thread: thread, heading: heading, body: body)
        }
        if context.mode.plays {
            play(kind)
        }
    }

    private func play(_ kind: NotificationKind) {
        let name = "notification-completion"
        guard let url = Bundle.main.url(forResource: name, withExtension: "mp3") else {
            NSSound(named: kind == .turnDone ? "Glass" : "Ping")?.play()
            return
        }
        let sound = completionSound ?? NSSound(contentsOf: url, byReference: true)
        completionSound = sound
        sound?.stop()
        sound?.play()
    }

    private var completionSound: NSSound?

    private func post(thread: String, heading: String, body: String) {
        let center = UNUserNotificationCenter.current()
        center.delegate = self
        let authorization = authorization
        let content = UNMutableNotificationContent()
        content.title = heading
        content.body = body
        content.threadIdentifier = thread
        content.userInfo = ["thread": thread]
        let request = UNNotificationRequest(identifier: "\(thread)-\(UUID().uuidString)", content: content, trigger: nil)
        Task {
            guard await authorization.value else { return }
            try? await center.add(request)
        }
    }

    nonisolated func userNotificationCenter(_ center: UNUserNotificationCenter, didReceive response: UNNotificationResponse) async {
        guard let thread = response.notification.request.content.userInfo["thread"] as? String else { return }
        await MainActor.run {
            NSApp.activate()
            openThread(thread)
        }
    }

    nonisolated func userNotificationCenter(_ center: UNUserNotificationCenter, willPresent notification: UNNotification) async -> UNNotificationPresentationOptions {
        [.banner, .sound]
    }

    private static func heading(_ kind: NotificationKind, title: String) -> String {
        switch kind {
        case .turnDone: return "\(title) finished"
        case .failed: return "\(title) failed"
        case .computerInUse: return "\(title) is using your computer"
        }
    }
}
