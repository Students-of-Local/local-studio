import AppKit
import LocalStudioKit
import SwiftUI

struct ComposerTrigger: Equatable, Hashable {
    enum Kind: Hashable {
        case command
        case mention
        case skill
        case pullRequest
    }

    let kind: Kind
    let query: String
    let start: Int
    let end: Int

    static func detect(in text: String, caret: Int, project: Bool) -> ComposerTrigger? {
        let string = text as NSString
        guard caret <= string.length else { return nil }
        let searched = NSRange(location: 0, length: caret)
        let space = string.rangeOfCharacter(from: .whitespacesAndNewlines, options: [.backwards, .literal], range: searched)
        let start = space.location == NSNotFound ? 0 : NSMaxRange(space)
        let token = string.substring(with: NSRange(location: start, length: caret - start))
        let kind: Kind? = switch token.first {
        case "/"? where start == 0: .command
        case "$"?: .skill
        case "@"? where project: .mention
        case "#"? where project: .pullRequest
        default: nil
        }
        return kind.map { ComposerTrigger(kind: $0, query: String(token.dropFirst()), start: start, end: caret) }
    }
}

struct ComposerSuggestion: Identifiable {
    enum Action {
        case insert(String)
        case models
        case compact
        case pullRequest(PullRequest)
    }

    let id: String
    let title: String
    let detail: String
    let symbol: String
    var badge: String?
    let action: Action
}

struct SuggestionMenu {
    let items: [ComposerSuggestion]
    let empty: String
}

@MainActor
struct ComposerSuggestionSource {
    let store: StudioStore

    func menu(for trigger: ComposerTrigger) -> SuggestionMenu {
        let query = trigger.query.lowercased()
        let conversation = store.conversation
        switch trigger.kind {
        case .command:
            var items = [
                ComposerSuggestion(id: "builtin:model", title: "/model", detail: "Switch response model for this thread", symbol: "command", badge: "Built-in", action: .models),
            ]
            if conversation.thread != nil {
                items.append(ComposerSuggestion(id: "builtin:compact", title: "/compact", detail: "Compact the conversation context", symbol: "command", badge: "Built-in", action: .compact))
            }
            let builtIn = Set(items.map(\.title))
            let showsSkills = store.pages.settings?.showSkillsInSlashMenu ?? true
            for command in conversation.commands where showsSkills || command.kind != .skill {
                let name = String(command.name.trimmingPrefix("/"))
                guard !builtIn.contains("/" + name) else { continue }
                let label = Self.label(command.kind)
                items.append(ComposerSuggestion(
                    id: "command:\(command.source):\(name)",
                    title: "/" + name,
                    detail: command.description,
                    symbol: label.symbol,
                    badge: label.badge,
                    action: .insert("/" + name + " ")
                ))
            }
            return SuggestionMenu(
                items: Self.ranked(items, query: query),
                empty: conversation.commandsLoaded ? "No matching command." : "Loading commands…"
            )
        case .skill:
            let items = conversation.skills.map { skill in
                ComposerSuggestion(
                    id: "skill:\(skill.path)", title: "$" + skill.name, detail: skill.description, symbol: "book",
                    badge: Self.source(skill.source), action: .insert("$" + skill.name + " ")
                )
            }
            return SuggestionMenu(
                items: Self.ranked(items, query: query),
                empty: conversation.skillsLoaded ? "No matching skill." : "Loading skills…"
            )
        case .mention:
            let hits = conversation.mentionRequest.flatMap { store.workspace.searchResults[$0] }
            let items: [ComposerSuggestion] = (hits ?? []).map { hit in
                let name = URL(fileURLWithPath: hit.relative).lastPathComponent
                return ComposerSuggestion(
                    id: "file:\(hit.relative)",
                    title: name,
                    detail: hit.preview,
                    symbol: hit.relative.hasSuffix("/") ? "folder" : "doc",
                    action: .insert("@" + hit.relative + " ")
                )
            }
            return SuggestionMenu(items: items, empty: hits == nil ? "Searching workspace files…" : "No matching files or folders.")
        case .pullRequest:
            let pulls = conversation.pullsRequest.flatMap { store.workspace.pullRequests[$0] }
            let matching = (pulls ?? []).filter { pull in
                String(pull.number).hasPrefix(query) || pull.title.lowercased().contains(query)
            }
            let items = matching.prefix(30).map { pull in
                ComposerSuggestion(
                    id: "pull:\(pull.number)", title: "#\(pull.number)", detail: pull.title,
                    symbol: "arrow.triangle.pull", badge: pull.state.capitalized, action: .pullRequest(pull)
                )
            }
            let unmatched = pulls == nil ? "Loading pull requests…" : "No matching pull requests."
            return SuggestionMenu(items: items, empty: conversation.pullsError.map { "Couldn’t load pull requests: \($0)" } ?? unmatched)
        }
    }

    private static func label(_ kind: CommandKind) -> (badge: String, symbol: String) {
        switch kind {
        case .command: ("Command", "command")
        case .template: ("Template", "text.alignleft")
        case .skill: ("Skill", "book")
        }
    }

    private static func source(_ source: SkillSource) -> String {
        switch source {
        case .app: "App"
        case .repo: "Repo"
        case .project: "Project"
        case .personal: "Personal"
        case .system: "System"
        }
    }

    private static func ranked(_ items: [ComposerSuggestion], query: String) -> [ComposerSuggestion] {
        let name = { (item: ComposerSuggestion) in String(item.title.dropFirst()).lowercased() }
        let prefixed = items.filter { name($0).hasPrefix(query) }
        let contained = items.filter { !name($0).hasPrefix(query) && name($0).contains(query) }
        return prefixed + contained
    }
}

struct SuggestionList: View {
    let suggestions: [ComposerSuggestion]
    let highlighted: Int
    let empty: String
    let accept: (ComposerSuggestion) -> Void

    var body: some View {
        if suggestions.isEmpty {
            Text(empty)
                .font(.system(size: 12.5))
                .foregroundStyle(Theme.secondaryText)
                .padding(.horizontal, 16)
                .frame(maxWidth: .infinity, minHeight: 36, alignment: .leading)
        } else {
            ScrollViewReader { proxy in
                ScrollView {
                    LazyVStack(spacing: 0) {
                        ForEach(Array(suggestions.enumerated()), id: \.element.id) { index, suggestion in
                            SuggestionRow(suggestion: suggestion, selected: index == highlighted) { accept(suggestion) }
                                .id(suggestion.id)
                        }
                    }
                    .padding(6)
                }
                .frame(maxHeight: min(CGFloat(suggestions.count) * 30 + 12, 228))
                .onChange(of: highlighted) { _, index in
                    guard suggestions.indices.contains(index) else { return }
                    proxy.scrollTo(suggestions[index].id)
                }
            }
        }
    }
}

private struct SuggestionRow: View {
    let suggestion: ComposerSuggestion
    let selected: Bool
    let action: () -> Void
    @State private var hovering = false

    var body: some View {
        Button(action: action) {
            HStack(spacing: 8) {
                Image(systemName: suggestion.symbol)
                    .icon(.inline, .secondary)
                    .frame(width: 18)
                    .accessibilityHidden(true)
                Text(suggestion.title)
                    .font(.system(size: 13))
                    .lineLimit(1)
                Text(suggestion.detail)
                    .font(.system(size: 12))
                    .foregroundStyle(Theme.secondaryText)
                    .lineLimit(1)
                    .truncationMode(.middle)
                Spacer(minLength: 0)
                if let badge = suggestion.badge {
                    Text(badge)
                        .font(.system(size: 10.5))
                        .foregroundStyle(Theme.secondaryText)
                        .padding(.horizontal, 6)
                        .frame(height: 17)
                        .background(Theme.hover, in: Capsule())
                        .overlay(Capsule().strokeBorder(Theme.hairline))
                }
            }
            .padding(.horizontal, 8)
            .frame(height: 30)
            .contentShape(Rectangle())
            .rowSurface(selected: selected, hovering: hovering)
        }
        .buttonStyle(.plain)
        .onHover { hovering = $0 }
        .accessibilityLabel(suggestion.badge.map { "\(suggestion.title), \(suggestion.detail), \($0)" } ?? "\(suggestion.title), \(suggestion.detail)")
    }
}
