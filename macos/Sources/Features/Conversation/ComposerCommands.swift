import LocalStudioKit
import SwiftUI

struct ComposerCommands: ViewModifier {
    let store: StudioStore
    @State private var owner = CommandOwner()

    func body(content: Content) -> some View {
        content
            .onAppear { register() }
            .onDisappear { store.commands.unregister(owner: owner) }
    }

    private func register() {
        let store = store
        let conversation = store.conversation
        let options = conversation.newThread
        let commands = store.commands
        commands.register("composer.stash", owner: owner, enabled: { !conversation.composer(project: store.focusedProject).isEmpty }, perform: {
            conversation.stashPrompt(project: store.focusedProject)
        })
        commands.register("thread.steerQueuedMessage", owner: owner, enabled: { conversation.queued.contains { !$0.steering && !$0.sending } }, perform: {
            _ = conversation.steerQueuedMessage()
        })
        commands.register("modelPicker.toggle", owner: owner) { conversation.modelPickerPresented.toggle() }
        commands.register("composer.effort", owner: owner, enabled: { conversation.thinkingLevels(settings: store.composerSettings).count > 1 }, perform: {
            let levels = conversation.thinkingLevels(settings: store.composerSettings)
            let current = conversation.thinkingLevel(settings: store.composerSettings) ?? levels.first
            let index = current.flatMap { levels.firstIndex(of: $0) } ?? -1
            conversation.setThinkingLevel(levels[(index + 1) % levels.count])
        })
        commands.register("composer.workspace", owner: owner, enabled: { store.draftsInGit }, perform: {
            options.chooseWorkspace(worktree: !options.usesWorktree(store.composerSettings))
        })
        commands.register("composer.branch", owner: owner, enabled: {
            store.draftsInGit && options.existingWorktree == nil && options.fanOutModels(available: conversation.models).count < 2
        }, perform: {
            if !options.usesWorktree(store.composerSettings) {
                options.chooseWorkspace(worktree: true)
            }
            options.branchPickerOpen = true
        })
        commands.register("composer.previousWorktree", owner: owner, enabled: { store.previousWorktree != nil }, perform: {
            guard let previous = store.previousWorktree else { return }
            options.existingWorktree = previous.worktree
            options.existingBranch = previous.branch
        })
    }
}

private extension StudioStore {
    var draftsInGit: Bool {
        conversation.thread == nil && inbox.project(inbox.currentProject)?.isGit == true
    }

    var previousWorktree: ThreadRow? {
        guard draftsInGit else { return nil }
        return inbox.threads.filter { $0.project == inbox.currentProject && $0.worktree != nil }.max { $0.updatedAt < $1.updatedAt }
    }
}

struct ModelPickerJumpCommands: ViewModifier {
    let store: StudioStore
    let models: [ModelOption]
    let select: (ModelOption) -> Void
    @State private var owner = CommandOwner()

    func body(content: Content) -> some View {
        content
            .onAppear { register() }
            .onChange(of: models.map(\.key)) { register() }
            .onDisappear { store.commands.unregister(owner: owner) }
    }

    private func register() {
        store.commands.unregister(owner: owner)
        for (index, model) in models.prefix(9).enumerated() {
            store.commands.register("modelPicker.jump.\(index + 1)", owner: owner) { select(model) }
        }
    }
}
