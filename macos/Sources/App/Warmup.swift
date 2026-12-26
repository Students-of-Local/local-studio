enum Idle {
    static func nextRefresh() async {
        try? await Task.sleep(for: .milliseconds(16))
    }
}
