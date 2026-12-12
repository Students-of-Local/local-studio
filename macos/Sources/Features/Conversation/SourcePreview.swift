import SwiftUI
import WebKit

struct SourcePreview: View {
    enum Source: Hashable {
        case youtube(String)
        case post(URL)

        init?(_ language: String?, _ code: String) {
            guard code.utf8.count <= 128 else { return nil }
            let text = code.trimmingCharacters(in: .whitespacesAndNewlines)
            guard text.utf8.allSatisfy({ $0 < 128 }) else { return nil }
            switch language?.lowercased() {
            case "youtube":
                guard let match = text.wholeMatch(of: #/https:\/\/www\.youtube\.com\/watch\?v=([a-zA-Z0-9_-]{11})/#) else { return nil }
                self = .youtube(String(match.1))
            case "x-post":
                guard text.wholeMatch(of: #/https:\/\/x\.com\/[a-zA-Z0-9_]{1,15}\/status\/[1-9][0-9]{0,19}/#) != nil,
                      let url = URL(string: text) else { return nil }
                self = .post(url)
            default:
                return nil
            }
        }

        var provider: String {
            switch self {
            case .youtube: "YouTube"
            case .post: "X"
            }
        }

        var original: URL? {
            switch self {
            case .youtube(let id): URL(string: "https://www.youtube.com/watch?v=\(id)")
            case .post(let url): url
            }
        }

        var minimumWidth: CGFloat {
            switch self {
            case .youtube: 200
            case .post: 250
            }
        }

        func request(bundle: String?) -> URLRequest? {
            guard case .youtube(let id) = self, let bundle, !bundle.isEmpty,
                  let url = URL(string: "https://www.youtube-nocookie.com/embed/\(id)?playsinline=1") else { return nil }
            var request = URLRequest(url: url)
            request.setValue("https://\(bundle.lowercased())", forHTTPHeaderField: "Referer")
            return request
        }

        var postMarkup: String? {
            guard case .post(let url) = self else { return nil }
            return """
            <!doctype html><meta name="referrer" content="no-referrer"><style>body{margin:0}</style>
            <blockquote class="twitter-tweet" data-dnt="true" data-conversation="none" data-align="center">
            <a href="\(url.absoluteString)">View post on X</a></blockquote>
            <script async src="https://platform.twitter.com/widgets.js"></script>
            """
        }
    }

    let source: Source

    var body: some View {
        VStack(spacing: 0) {
            GeometryReader { area in
                if area.size.width < source.minimumWidth || area.size.height < 200 {
                    Text("Not enough room here. Open the original below.")
                        .font(.callout)
                        .padding()
                } else if case .youtube = source, source.request(bundle: Bundle.main.bundleIdentifier) == nil {
                    Text("Player unavailable. Open the video on YouTube.")
                        .font(.callout)
                        .padding()
                } else {
                    Embed(source: source)
                }
            }
            if let url = source.original {
                Link("Open on " + source.provider, destination: url)
                    .font(.callout)
                    .frame(height: 32)
            }
        }
        .frame(height: ArtifactPreview.height)
    }

    private struct Embed: NSViewRepresentable {
        let source: Source

        func makeCoordinator() -> Navigation { Navigation() }

        func makeNSView(context: Context) -> WKWebView {
            let configuration = WKWebViewConfiguration()
            configuration.websiteDataStore = .nonPersistent()
            configuration.mediaTypesRequiringUserActionForPlayback = .all
            let view = WKWebView(frame: .zero, configuration: configuration)
            view.navigationDelegate = context.coordinator
            view.uiDelegate = context.coordinator
            if let request = source.request(bundle: Bundle.main.bundleIdentifier) {
                context.coordinator.initial = request.url
                view.load(request)
            } else if let html = source.postMarkup {
                context.coordinator.initial = URL(string: "about:blank")
                view.loadHTMLString(html, baseURL: nil)
            }
            return view
        }

        func updateNSView(_ view: WKWebView, context: Context) {}

        static func dismantleNSView(_ view: WKWebView, coordinator: Navigation) {
            view.pauseAllMediaPlayback(completionHandler: nil)
            view.stopLoading()
            view.navigationDelegate = nil
            view.uiDelegate = nil
        }
    }

    final class Navigation: NSObject, WKNavigationDelegate, WKUIDelegate {
        var initial: URL?

        func allows(_ url: URL?, main: Bool?, download: Bool) -> Bool {
            guard let url, let main, !download else { return false }
            if main {
                guard url == initial else { return false }
                initial = nil
                return true
            }
            return url.absoluteString == "about:blank" || url.scheme == "https"
        }

        func webView(_ webView: WKWebView, decidePolicyFor action: WKNavigationAction) async -> WKNavigationActionPolicy {
            if action.navigationType == .linkActivated, !action.shouldPerformDownload,
               let url = action.request.url, url.scheme == "https" {
                NSWorkspace.shared.open(url)
                return .cancel
            }
            return allows(action.request.url, main: action.targetFrame?.isMainFrame, download: action.shouldPerformDownload) ? .allow : .cancel
        }

        func webView(_ webView: WKWebView, decidePolicyFor response: WKNavigationResponse) async -> WKNavigationResponsePolicy {
            response.canShowMIMEType ? .allow : .cancel
        }

        func webView(_ webView: WKWebView, decideMediaCapturePermissionsFor origin: WKSecurityOrigin,
                     initiatedBy frame: WKFrameInfo, type: WKMediaCaptureType) async -> WKPermissionDecision {
            .deny
        }
    }
}
