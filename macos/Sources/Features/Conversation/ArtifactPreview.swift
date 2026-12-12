import SwiftUI
import WebKit

struct ArtifactPreview: View {
    static let height: CGFloat = 280

    let code: String
    let isSVG: Bool
    @State private var page: WebPage?

    static func supports(_ language: String?, code: String) -> Bool {
        guard let language, ["html", "svg"].contains(language.lowercased()) else { return false }
        return code.utf8.count <= 256 * 1024 && code.contains { !$0.isWhitespace }
    }

    var body: some View {
        Group {
            if let page {
                WebView(page)
            } else {
                ProgressView().controlSize(.small)
            }
        }
        .frame(maxWidth: .infinity)
        .frame(height: Self.height)
        .onAppear {
            let preview = Self.makePage()
            page = preview
            preview.load(html: Self.document(code, isSVG: isSVG))
        }
        .onDisappear {
            page?.stopLoading()
            page = nil
        }
    }

    static func makePage() -> WebPage {
        var configuration = WebPage.Configuration()
        configuration.websiteDataStore = .nonPersistent()
        configuration.loadsSubresources = false
        return WebPage(configuration: configuration, navigationDecider: Navigation())
    }

    static func document(_ code: String, isSVG: Bool) -> String {
        let policy = "default-src 'none'; style-src 'unsafe-inline'; base-uri 'none'; form-action 'none'"
        let fit = isSVG ? "<style>body { margin: 0 } body > svg[viewBox]:only-child:not([width]):not([height]) { display: block; width: 100%; height: 100vh }</style>" : ""
        let content = """
        <!doctype html><html inert><meta http-equiv="Content-Security-Policy" content="\(policy)">
        <meta http-equiv="x-dns-prefetch-control" content="off">
        \(fit)
        \(code)
        """
        let escaped = content.replacingOccurrences(of: "&", with: "&amp;").replacingOccurrences(of: "\"", with: "&quot;")
        return """
        <!doctype html><meta http-equiv="Content-Security-Policy" content="\(policy); frame-src about:">
        <style>body { margin: 0 } iframe { display: block; width: 100%; height: 100vh; border: 0 }</style>
        <iframe title="Code preview" sandbox srcdoc="\(escaped)"></iframe>
        """
    }

    private struct Navigation: WebPage.NavigationDeciding {
        private var opened = false
        private var embedded = false

        mutating func decidePolicy(for action: WebPage.NavigationAction, preferences: inout WebPage.NavigationPreferences) async -> WKNavigationActionPolicy {
            guard let target = action.target, !action.shouldPerformDownload, action.navigationType == .other else { return .cancel }
            let url = action.request.url?.absoluteString
            if target.isMainFrame, !opened, url == "about:blank" {
                opened = true
                return .allow
            }
            if !target.isMainFrame, !embedded, url == "about:srcdoc" {
                preferences.allowsContentJavaScript = false
                embedded = true
                return .allow
            }
            return .cancel
        }
    }
}
