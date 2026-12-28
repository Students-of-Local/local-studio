import SwiftUI

@main
struct LocalStudioApp: App {
    static let minimumSize = CGSize(width: 760, height: 480)

    @NSApplicationDelegateAdaptor(AppDelegate.self) private var appDelegate

    var body: some Scene {
        Window("Local Studio", id: "main") {
            RootView(store: appDelegate.store)
                .frame(minWidth: Self.minimumSize.width, minHeight: Self.minimumSize.height)
        }
        .windowToolbarStyle(.unified(showsTitle: false))
        .defaultSize(width: 1280, height: 820)
        .defaultLaunchBehavior(.presented)
        .restorationBehavior(.disabled)
        .commands {
            StudioCommands(store: appDelegate.store, refresh: appDelegate.commandRefresh)
        }
        Settings {
            SettingsView(store: appDelegate.store)
        }
    }
}
