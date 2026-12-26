import LocalStudioKit
import SwiftUI

enum SyntaxStyle {
    static func attributed(_ segments: [CodeSegment]) -> AttributedString {
        var result = AttributedString()
        append(segments, to: &result)
        return result
    }

    static func append(_ segments: [CodeSegment], to result: inout AttributedString) {
        for segment in segments {
            var part = AttributedString(segment.text)
            part[AttributeScopes.SwiftUIAttributes.ForegroundColorAttribute.self] = Theme.syntax(segment.kind)
            if segment.kind == .comment {
                part[AttributeScopes.FoundationAttributes.InlinePresentationIntentAttribute.self] = .emphasized
            }
            result.append(part)
        }
    }

    static func plain(_ text: String) -> AttributedString {
        var part = AttributedString(text)
        part[AttributeScopes.SwiftUIAttributes.ForegroundColorAttribute.self] = Theme.syntax(.plain)
        return part
    }

    static func line(_ text: String, _ segments: [CodeSegment]) -> AttributedString {
        if text.isEmpty { return AttributedString(" ") }
        return segments.isEmpty ? plain(text) : attributed(segments)
    }
}

struct HighlightKey: Hashable, Sendable {
    let text: String
    let language: String?
}

@MainActor
final class SyntaxHighlighter {
    static let shared = SyntaxHighlighter()

    private static let capacity = 256
    private static let inlineLimit = 2_048

    private var entries: [HighlightKey: [CodeSegment]] = [:]
    private var order: [HighlightKey] = []
    private var inflight: [HighlightKey: Task<[CodeSegment], Never>] = [:]
    private var jobs = 0
    private var warmed = false

    private init() {}

    var busy: Bool {
        !inflight.isEmpty || jobs > 0
    }

    func warm() {
        Task {
            _ = await run { LocalStudioKit.highlight(code: "fn main() {}", language: "rust", path: nil) }
        }
    }

    func contains(_ key: HighlightKey) -> Bool {
        entries[key] != nil
    }

    func cachedSegments(_ key: HighlightKey) -> [CodeSegment]? {
        if let segments = entries[key] { return segments }
        guard warmed, key.text.utf8.count <= Self.inlineLimit else { return nil }
        return store(key, LocalStudioKit.highlight(code: key.text, language: key.language, path: nil))
    }

    func segments(_ key: HighlightKey) async -> [CodeSegment] {
        if let segments = entries[key] { return segments }
        if let task = inflight[key] { return await task.value }
        let task = Task.detached(priority: .userInitiated) {
            LocalStudioKit.highlight(code: key.text, language: key.language, path: nil)
        }
        inflight[key] = task
        let segments = await task.value
        inflight[key] = nil
        warmed = true
        return store(key, segments)
    }

    func lines(_ lines: [String], language: String?, path: String?) async -> [[CodeSegment]] {
        await run { highlightLines(lines: lines, language: language, path: path) }
    }

    func run<Value: Sendable>(_ work: @escaping @Sendable () -> Value) async -> Value {
        jobs += 1
        let value = await Task.detached(priority: .userInitiated, operation: work).value
        jobs -= 1
        warmed = true
        return value
    }

    @discardableResult
    private func store(_ key: HighlightKey, _ segments: [CodeSegment]) -> [CodeSegment] {
        if entries[key] == nil {
            order.append(key)
            if order.count > Self.capacity {
                entries[order.removeFirst()] = nil
            }
        }
        entries[key] = segments
        return segments
    }
}
