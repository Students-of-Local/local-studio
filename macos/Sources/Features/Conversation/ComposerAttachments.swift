import AppKit
import LocalStudioKit
import SwiftUI

struct AttachmentStrip: View {
    let draft: ComposerDraft

    var body: some View {
        ScrollView(.horizontal, showsIndicators: false) {
            HStack(spacing: 8) {
                ForEach(draft.images) { image in
                    ZStack(alignment: .topTrailing) {
                        Group {
                            if let thumbnail = ThumbnailCache.image(image.data) {
                                Image(nsImage: thumbnail)
                                    .resizable()
                                    .scaledToFill()
                            } else {
                                Image(systemName: "photo")
                                    .icon(.control, .secondary)
                                    .accessibilityHidden(true)
                            }
                        }
                        .frame(width: 52, height: 52)
                        .background(Theme.message)
                        .clipShape(RoundedRectangle(cornerRadius: 9, style: .continuous))
                        .overlay(RoundedRectangle(cornerRadius: 9, style: .continuous).strokeBorder(Theme.hairline))
                        .accessibilityElement()
                        .accessibilityLabel("Attached image")
                        RemoveBadge(title: "Remove image") {
                            draft.images.removeAll { $0.id == image.id }
                        }
                        .offset(x: 5, y: -5)
                    }
                    .padding(.top, 5)
                    .padding(.trailing, 5)
                }
                ForEach(draft.files, id: \.self) { file in
                    AttachmentChip(symbol: "doc", title: URL(fileURLWithPath: file).lastPathComponent, help: file) {
                        draft.files.removeAll { $0 == file }
                    }
                }
                ForEach(draft.contexts) { context in
                    AttachmentChip(symbol: context.symbol, title: context.title, help: context.text) {
                        draft.contexts.removeAll { $0.id == context.id }
                    }
                }
            }
        }
    }
}

private struct AttachmentChip: View {
    let symbol: String
    let title: String
    let help: String
    let remove: () -> Void

    var body: some View {
        HStack(spacing: 6) {
            Image(systemName: symbol)
                .icon(.inline, .secondary)
                .accessibilityHidden(true)
            Text(title)
                .font(.system(size: 12))
                .lineLimit(1)
                .truncationMode(.middle)
                .frame(maxWidth: 240, alignment: .leading)
                .fixedSize(horizontal: true, vertical: false)
            Button(action: remove) {
                Image(systemName: "xmark")
                    .icon(.inline, .primary)
                    .frame(width: 24, height: 24)
                    .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .help("Remove")
            .accessibilityLabel("Remove \(title)")
        }
        .padding(.leading, 9)
        .padding(.trailing, 2)
        .frame(height: 26)
        .background(Theme.message, in: Capsule())
        .help(help)
    }
}

private struct RemoveBadge: View {
    let title: String
    let action: () -> Void

    var body: some View {
        Button(action: action) {
            Image(systemName: "xmark")
                .icon(.inline, .primary)
                .frame(width: 22, height: 22)
                .background(Theme.card, in: Circle())
                .overlay(Circle().strokeBorder(Theme.input))
                .frame(width: 24, height: 24)
                .contentShape(Circle())
        }
        .buttonStyle(.plain)
        .help(title)
        .accessibilityLabel(title)
    }
}

struct StashMenu: View, Equatable {
    let store: StudioStore
    let project: String?
    let prompts: [StashedPrompt]
    let canStash: Bool

    nonisolated static func == (lhs: Self, rhs: Self) -> Bool {
        lhs.store === rhs.store && lhs.project == rhs.project && lhs.prompts == rhs.prompts && lhs.canStash == rhs.canStash
    }

    var body: some View {
        if !prompts.isEmpty {
            let conversation = store.conversation
            let label = prompts.count.counted("stashed prompt")
            PickerChipButton(
                title: "\(prompts.count)",
                symbol: "archivebox",
                help: label,
                label: label,
                width: 300,
                rows: Self.rows(
                    prompts: prompts,
                    canStash: canStash,
                    restore: { conversation.restoreStash($0, project: project) },
                    stash: { _ = conversation.stashPrompt(project: project) },
                    clear: { conversation.stash.clear(project: conversation.stashKey(project: project)) }
                )
            )
        }
    }

    static func rows(
        prompts: [StashedPrompt],
        canStash: Bool,
        restore: @escaping @MainActor (StashedPrompt) -> Void,
        stash: @escaping @MainActor () -> Void,
        clear: @escaping @MainActor () -> Void
    ) -> [PickerRow] {
        prompts.map { prompt in
            PickerRow(
                id: prompt.id.uuidString,
                title: prompt.title,
                symbol: "bubble.left",
                subtitle: prompt.created.formatted(.relative(presentation: .named)),
                section: "Stashed Prompts"
            ) { restore(prompt) }
        } + [
            PickerRow(id: "stash-current", title: "Stash Current Prompt", symbol: "archivebox", enabled: canStash, action: stash),
            PickerRow(id: "clear-stash", title: "Clear Stash", symbol: "trash", destructive: true, action: clear),
        ]
    }
}
