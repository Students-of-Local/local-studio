import SwiftUI

enum MainRoute: Hashable {
    case thread
    case usage
    case local
    case pullRequests
    case archive
}

struct PageSeam: View {
    let store: StudioStore
    let route: MainRoute
    let leadingInset: CGFloat

    var body: some View {
        switch route {
        case .thread: EmptyView()
        case .usage: UsagePage(store: store, leadingInset: leadingInset)
        case .local: LocalPage(store: store, leadingInset: leadingInset)
        case .pullRequests: PullRequestsPage(store: store, leadingInset: leadingInset)
        case .archive: ArchivePage(store: store, leadingInset: leadingInset)
        }
    }
}
