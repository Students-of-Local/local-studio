use std::borrow::Cow;
use std::cell::{Cell, Ref};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, Instant};

use adw::prelude::*;
use gtk::glib;
use local_studio_core::{
    Block, Connection, DistillPhase, ItemKind, KernelState, ModelKey, ProjectSettings, ThreadStatus, ToolState,
};

use crate::app::App;
use crate::panels::Surface;

const PROMPT: &str = "Use the bash tool to run exactly this command once: `echo smoke-ok > smoke.txt && cat smoke.txt`. Then reply with only the word done.";
const MARK: &str = "smoke-ok";
const PROVIDER: &str = "anthropic";
const MODEL: &str = "claude-haiku-5-5";
const THINKING: &str = "low";
const PROJECT_THINKING: &str = "medium";
const TIMEOUT: Duration = Duration::from_secs(300);
const TERMINAL_COMMAND: &str = "echo smoke-term-$((40 + 2))";
const TERMINAL_OUTPUT: &str = "smoke-term-42";
const STUB_KEY: &str = "smoke-key";
const STUB_NAME: &str = "Smoke Stub";
const FOLLOW_UP: &str = "Smoke follow-up: without using any tools, reply with only the word again.";
const REJECTED: &str = "smoke rejected send";
const REJECTED_NOTE: &str = "smoke rejected note";
const MISSING: &str = "smoke-missing-thread";
const GHOST_TYPED: &str = "Then reply with only the wo";
const KERNEL_PROMPT: &str =
    "List the files here and count them with Python: use the python tool once, then reply with only the count.";
const KERNEL_TIMEOUT: Duration = Duration::from_mins(15);
const DISTILL_TASK: &str = "Smoke distill: write a haiku about rust into haiku.txt";
const CANCEL_WITHIN: Duration = Duration::from_secs(20);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Phase {
    Kernel,
    Connecting,
    Project,
    ProjectDefault,
    Inherited,
    Opening,
    Replying,
    Undoing,
    Undone,
    FollowUp,
    Rejected,
    Ghost,
    Accepting,
    Workspace,
    Commands,
    PickingModel,
    Terminal,
    Typing,
    Chat,
    Endpoint,
    Discovering,
    Adding,
    Removing,
    Keys,
    Unstarted,
    Distill,
    DistillForm,
    DistillRunning,
    DistillCancelled,
    DistillForget,
    Finished,
}

pub fn start(app: &Rc<App>, failed: Rc<Cell<bool>>) {
    let phase = Rc::new(Cell::new(Phase::Connecting));
    let Some(project) = scratch_project(app, &phase, &failed, "smoke-project", &[]) else { return };
    let cancelled = Cell::new(None);
    drive(app, phase, failed, TIMEOUT, move |app, phase, failed| advance(app, phase, failed, &project, &cancelled));
}

pub fn start_providers(app: &Rc<App>, failed: Rc<Cell<bool>>) {
    let phase = Rc::new(Cell::new(Phase::Endpoint));
    let base = std::env::var("LS_SMOKE_PROVIDER").unwrap_or_default();
    if base.is_empty() {
        finish(app, &phase, &failed, false, "set LS_SMOKE_PROVIDER to the provider_stub endpoint");
        return;
    }
    drive(app, phase, failed, TIMEOUT, move |app, phase, failed| providers(app, phase, failed, &base));
}

fn scratch_project(
    app: &Rc<App>,
    phase: &Rc<Cell<Phase>>,
    failed: &Rc<Cell<bool>>,
    name: &str,
    files: &[&str],
) -> Option<String> {
    let project = std::env::var_os("HOME").map_or_else(std::env::temp_dir, PathBuf::from).join(name);
    let created = std::fs::create_dir_all(&project)
        .and_then(|()| files.iter().try_for_each(|file| std::fs::write(project.join(file), file)));
    if let Err(error) = created {
        finish(app, phase, failed, false, &format!("create {}: {error}", project.display()));
        return None;
    }
    Some(project.to_string_lossy().into_owned())
}

pub fn start_kernel(app: &Rc<App>, failed: Rc<Cell<bool>>, expect_install: bool) {
    let phase = Rc::new(Cell::new(Phase::Kernel));
    let files = ["alpha.txt", "beta.txt", "gamma.txt"];
    let Some(project) = scratch_project(app, &phase, &failed, "kernel-smoke", &files) else { return };
    let installing = Cell::new(false);
    drive(app, phase, failed, KERNEL_TIMEOUT, move |app, phase, failed| {
        kernel(app, phase, failed, &project, expect_install, &installing);
    });
}

fn kernel(
    app: &Rc<App>,
    phase: &Rc<Cell<Phase>>,
    failed: &Rc<Cell<bool>>,
    project: &str,
    expect_install: bool,
    installing: &Cell<bool>,
) {
    let state = app.state.borrow().kernel.clone();
    if matches!(state, Some(KernelState::Installing { .. })) && !installing.get() {
        installing.set(true);
        println!("ok   kernel install started on launch");
    }
    match phase.get() {
        Phase::Kernel => {
            if !matches!(app.state.borrow().connection, Some(Connection::Ready)) {
                return;
            }
            match state {
                Some(KernelState::Failed { message }) => {
                    finish(app, phase, failed, false, &format!("the kernel install failed: {message}"));
                }
                Some(KernelState::Unavailable { reason }) => {
                    finish(app, phase, failed, false, &format!("the kernel is unavailable: {reason}"));
                }
                Some(KernelState::Installed { python }) => {
                    let (problem, how) = if expect_install {
                        ("the kernel was never installed on a launch without one", "installed by this launch")
                    } else {
                        ("a launch with an installed kernel installed it again", "no install on this launch")
                    };
                    if installing.get() != expect_install {
                        finish(app, phase, failed, false, problem);
                        return;
                    }
                    println!("ok   kernel installed at {python} ({how})");
                    phase.set(Phase::Project);
                    app.core.run(|studio| studio.add_project(project.to_string()));
                }
                _ => {}
            }
        }
        Phase::Project => send_kernel_prompt(app, phase),
        Phase::Opening => {
            if app.state.borrow().selected.is_some() {
                phase.set(Phase::Replying);
            }
        }
        Phase::Replying => kernel_reply(app, phase, failed),
        _ => {}
    }
}

fn send_kernel_prompt(app: &Rc<App>, phase: &Rc<Cell<Phase>>) {
    let first = app.state.borrow().projects.first().map(|project| project.id.clone());
    let Some(first) = first else { return };
    phase.set(Phase::Opening);
    app.new_thread(Some(first));
    {
        let mut state = app.state.borrow_mut();
        state.draft_settings.model = Some(ModelKey { provider: PROVIDER.to_string(), model: MODEL.to_string() });
        state.draft_settings.thinking = Some(THINKING.to_string());
    }
    println!("     real model {PROVIDER}/{MODEL} thinking {THINKING}");
    app.composer.set_text(KERNEL_PROMPT);
    app.composer.submit(app);
}

fn turn_done(app: &Rc<App>) -> Option<Ref<'_, Vec<local_studio_core::Item>>> {
    let busy = app.state.borrow().info.as_ref().is_none_or(|info| info.busy);
    let items = app.timeline.items();
    let answered = items.last().is_some_and(has_reply);
    if busy || !answered {
        return None;
    }
    for item in items.iter() {
        println!("     item {:?}", item.kind);
    }
    Some(items)
}

fn has_reply(item: &local_studio_core::Item) -> bool {
    matches!(&item.kind, ItemKind::Assistant { blocks, streaming: false, .. }
        if blocks.iter().filter_map(Block::text).any(|text| !text.trim().is_empty()))
}

fn kernel_reply(app: &Rc<App>, phase: &Rc<Cell<Phase>>, failed: &Rc<Cell<bool>>) {
    let (passed, detail) = {
        let Some(items) = turn_done(app) else { return };
        let python = items.iter().any(
            |item| matches!(&item.kind, ItemKind::Tool { name, state: ToolState::Succeeded, .. } if name == "python"),
        );
        if items.iter().any(|item| format!("{:?}", item.kind).contains("kernel is not installed")) {
            (false, Cow::Borrowed("the transcript reports the Python kernel as not installed"))
        } else if python {
            (true, Cow::Owned(format!("kernel: a real python call succeeded ({} transcript items)", items.len())))
        } else {
            (false, Cow::Borrowed("the turn finished without a succeeded python call"))
        }
    };
    finish(app, phase, failed, passed, &detail);
}

fn drive(
    app: &Rc<App>,
    phase: Rc<Cell<Phase>>,
    failed: Rc<Cell<bool>>,
    timeout: Duration,
    step: impl Fn(&Rc<App>, &Rc<Cell<Phase>>, &Rc<Cell<bool>>) + 'static,
) {
    let step = Rc::new(step);
    let (tick_phase, tick_failed, tick_step) = (Rc::clone(&phase), Rc::clone(&failed), Rc::clone(&step));
    app.on_tick.replace(Some(Rc::new(move |app: &Rc<App>| {
        tick_step(app, &tick_phase, &tick_failed);
    })));
    let (poll_phase, poll_failed, poll_app) = (Rc::clone(&phase), Rc::clone(&failed), Rc::downgrade(app));
    glib::timeout_add_local(Duration::from_millis(250), move || {
        let Some(app) = poll_app.upgrade() else { return glib::ControlFlow::Break };
        if poll_phase.get() == Phase::Finished {
            return glib::ControlFlow::Break;
        }
        if matches!(
            poll_phase.get(),
            Phase::Undoing
                | Phase::Undone
                | Phase::Endpoint
                | Phase::Discovering
                | Phase::Adding
                | Phase::Removing
                | Phase::Keys
                | Phase::Distill
                | Phase::DistillForm
                | Phase::DistillRunning
                | Phase::DistillCancelled
                | Phase::DistillForget
                | Phase::Ghost
                | Phase::Accepting
                | Phase::PickingModel
        ) {
            step(&app, &poll_phase, &poll_failed);
        }
        glib::ControlFlow::Continue
    });
    let weak = Rc::downgrade(app);
    glib::timeout_add_local_once(timeout, move || {
        let Some(app) = weak.upgrade() else { return };
        if phase.get() != Phase::Finished {
            let detail = format!("timed out while {:?}", phase.get());
            finish(&app, &phase, &failed, false, &detail);
        }
    });
}

fn advance(
    app: &Rc<App>,
    phase: &Rc<Cell<Phase>>,
    failed: &Rc<Cell<bool>>,
    project: &str,
    cancelled: &Cell<Option<Instant>>,
) {
    match phase.get() {
        Phase::Connecting => {
            if let Some(Connection::Lost { reason }) = &app.state.borrow().connection {
                println!("     connection lost: {reason}");
            }
            if !matches!(app.state.borrow().connection, Some(Connection::Ready)) {
                return;
            }
            println!("ok   connected to the Eukhe daemon");
            phase.set(Phase::Project);
            app.core.run(|studio| studio.add_project(project.to_string()));
        }
        Phase::Project => start_draft(app, phase, failed),
        Phase::ProjectDefault | Phase::Inherited => project_default(app, phase),
        Phase::Opening => {
            if app.state.borrow().selected.is_none() {
                return;
            }
            println!("ok   draft promoted to a thread and focused");
            phase.set(Phase::Replying);
        }
        Phase::Replying => {
            let checked = {
                let Some(items) = turn_done(app) else { return };
                verify_turn(app, &items, project).map(|()| items.len())
            };
            match checked {
                Ok(count) => {
                    println!(
                        "ok   real bash call wrote smoke.txt and the streamed reply rendered ({count} transcript items)"
                    );
                    phase.set(Phase::Undoing);
                }
                Err(problem) => finish(app, phase, failed, false, &problem),
            }
        }
        Phase::Undoing | Phase::Undone => undo(app, phase, failed, project),
        Phase::FollowUp => follow_up(app, phase, failed),
        Phase::Rejected => rejected_send(app, phase, failed),
        Phase::Ghost => ghost_drawn(app, phase, failed),
        Phase::Accepting => ghost_accepted(app, phase, failed),
        Phase::Workspace => {
            let mention = app.composer.extras.offered("@notes.md") == 1;
            let file = app.panel.files.has_entry("notes.md");
            let hits = app.sidebar.hit_count() > 0;
            if mention && file && hits {
                println!("ok   @ mention, Files surface and thread search answered through the core");
                phase.set(Phase::Commands);
                app.composer.type_text(app, "/gui");
            }
        }
        Phase::Commands => {
            if app.composer.extras.offered("/guide") == 1 {
                println!("ok   the slash menu offers the core's /guide");
                pick_model(app, phase, failed);
            }
        }
        Phase::PickingModel => {
            let mapped = &gtk::prelude::WidgetExt::is_mapped;
            let picker = descendant::<gtk::Popover>(app.composer.root.upcast_ref(), mapped);
            let Some(picker) = picker else { return };
            println!("ok   /model is offered once, leaves the composer empty and opens the model picker");
            picker.popdown();
            phase.set(Phase::Terminal);
            app.drawer.add(app, crate::drawer::Layout::SideBySide);
        }
        Phase::Terminal => open_terminal(app, phase),
        Phase::Typing => terminal_echo(app, phase),
        Phase::Chat => terminal_chat(app, phase),
        Phase::Keys => keys(app, phase, failed),
        Phase::Unstarted => unstarted(app, phase, failed),
        Phase::Distill
        | Phase::DistillForm
        | Phase::DistillRunning
        | Phase::DistillCancelled
        | Phase::DistillForget => distill(app, phase, failed, cancelled),
        Phase::Endpoint | Phase::Discovering | Phase::Adding | Phase::Removing | Phase::Kernel | Phase::Finished => {}
    }
}

fn button(root: &gtk::Widget, label: &str) -> Option<gtk::Button> {
    descendant::<gtk::Button>(root, &|found| found.is_mapped() && found.label().as_deref() == Some(label))
}

fn pick_model(app: &Rc<App>, phase: &Rc<Cell<Phase>>, failed: &Rc<Cell<bool>>) {
    app.composer.type_text(app, "/model");
    let offered = app.composer.extras.offered("/model");
    if offered != 1 {
        finish(app, phase, failed, false, &format!("the slash menu offers /model {offered} times"));
        return;
    }
    let taken = app.composer.extras.key(app, app.composer.view(), gtk::gdk::Key::Return);
    let left = app.composer.text();
    if taken == glib::Propagation::Proceed || !left.is_empty() {
        finish(app, phase, failed, false, &format!("accepting /model left {left:?} in the composer"));
        return;
    }
    phase.set(Phase::PickingModel);
}

fn undo(app: &Rc<App>, phase: &Rc<Cell<Phase>>, failed: &Rc<Cell<bool>>, project: &str) {
    let dialog = app.window.visible_dialog().and_then(|dialog| dialog.downcast::<adw::AlertDialog>().ok());
    let written = Path::new(project).join("smoke.txt");
    match (phase.get(), dialog) {
        (Phase::Undoing, None) => {
            if let Some(found) = button(app.timeline.root.upcast_ref(), crate::flows::UNDO) {
                found.emit_clicked();
            }
        }
        (Phase::Undoing, Some(dialog)) => {
            if !written.exists() {
                finish(app, phase, failed, false, "Undo took smoke.txt back before it was confirmed");
                return;
            }
            if let Some(found) = button(dialog.upcast_ref(), crate::flows::UNDO) {
                phase.set(Phase::Undone);
                found.emit_clicked();
            }
        }
        (Phase::Undone, Some(dialog)) => {
            if written.exists() || !dialog.body().contains("smoke.txt") {
                return;
            }
            dialog.force_close();
            println!("ok   Undo on the turn that only wrote inside the project asked first, then took smoke.txt off disk and said so");
            let notes = Path::new(project).join("notes.md");
            if let Err(error) = std::fs::write(&notes, "smoke notes\n") {
                finish(app, phase, failed, false, &format!("write notes.md: {error}"));
                return;
            }
            app.composer.set_text(FOLLOW_UP);
            app.composer.extras.attach_paths(app, vec![notes]);
            app.composer.submit(app);
            if !app.timeline.has_local(|text| text == FOLLOW_UP) {
                finish(app, phase, failed, false, "the follow-up was not drawn when it was sent");
                return;
            }
            println!("ok   follow-up bubble drawn the moment it was sent");
            phase.set(Phase::FollowUp);
        }
        _ => {}
    }
}

fn start_draft(app: &Rc<App>, phase: &Rc<Cell<Phase>>, failed: &Rc<Cell<bool>>) {
    let first = {
        let state = app.state.borrow();
        if state.models.is_empty() || state.daemon_model.is_none() {
            return;
        }
        state.projects.first().map(|project| project.id.clone())
    };
    let Some(first) = first else { return };
    println!("ok   project added in the sidebar: {first}");
    app.new_thread(Some(first));
    let (chip, daemon, unset) = {
        let state = app.state.borrow();
        (
            (state.active_model().map(Cow::into_owned), state.active_thinking().map(str::to_owned)),
            (state.daemon_model.clone(), state.daemon_thinking.clone()),
            state.settings.default_model.is_none() && state.settings.default_thinking_level.is_none(),
        )
    };
    let real =
        (Some(ModelKey { provider: PROVIDER.to_string(), model: MODEL.to_string() }), Some(THINKING.to_string()));
    if !unset {
        finish(
            app,
            phase,
            failed,
            false,
            "the smoke needs Local Studio settings without a default model or thinking level",
        );
        return;
    }
    if daemon != real {
        let detail = format!("the daemon's default is {daemon:?}, expected {real:?} (set it in the agent settings)");
        finish(app, phase, failed, false, &detail);
        return;
    }
    if chip != daemon {
        let detail = format!("with no default set the composer shows {chip:?}, not the daemon's default {daemon:?}");
        finish(app, phase, failed, false, &detail);
        return;
    }
    println!("ok   with no default set the composer shows the daemon's default {PROVIDER}/{MODEL} thinking {THINKING}");
    phase.set(Phase::ProjectDefault);
    set_project_default(app, Some(PROJECT_THINKING.to_owned()));
}

fn set_project_default(app: &Rc<App>, default_thinking_level: Option<String>) {
    let project = app.state.borrow().current_project().map(str::to_owned);
    let Some(project) = project else { return };
    let own = ProjectSettings { default_thinking_level, ..ProjectSettings::default() };
    app.core.run(|studio| studio.update_project_settings(project, own));
}

fn project_default(app: &Rc<App>, phase: &Rc<Cell<Phase>>) {
    let expected = if phase.get() == Phase::ProjectDefault { PROJECT_THINKING } else { THINKING };
    if app.state.borrow().active_thinking() != Some(expected) {
        return;
    }
    if phase.get() == Phase::ProjectDefault {
        println!("ok   the composer shows the project's own default thinking {PROJECT_THINKING}");
        phase.set(Phase::Inherited);
        set_project_default(app, None);
        return;
    }
    println!("ok   without a default of its own the project shows the daemon's again");
    phase.set(Phase::Opening);
    app.composer.set_text(PROMPT);
    app.composer.submit(app);
}

fn replied_once(app: &Rc<App>) -> bool {
    let items = app.timeline.items();
    let mut after = items
        .split(|item| item.kind.user_text().is_some_and(|text| text.starts_with(FOLLOW_UP) && text != FOLLOW_UP))
        .skip(1);
    after.next().is_some_and(|after| after.iter().any(has_reply)) && after.next().is_none()
}

fn follow_up(app: &Rc<App>, phase: &Rc<Cell<Phase>>, failed: &Rc<Cell<bool>>) {
    let busy = app.state.borrow().info.as_ref().is_none_or(|info| info.busy);
    if busy || app.timeline.has_local(|_| true) || !replied_once(app) {
        return;
    }
    println!("ok   the local bubble gave way to the core's user item, which names the attached file, and the real model answered the follow-up");
    app.state.borrow_mut().selected = Some(MISSING.to_string());
    app.composer.set_text(REJECTED);
    app.composer.extras.add_context("Note", REJECTED_NOTE);
    app.composer.submit(app);
    if !app.timeline.has_local(|text| text.ends_with(REJECTED)) {
        finish(app, phase, failed, false, "the rejected send was not drawn when it was sent");
        return;
    }
    phase.set(Phase::Rejected);
}

fn given_back(app: &Rc<App>) -> bool {
    app.composer.text() == REJECTED && app.composer.extras.has_context(REJECTED_NOTE)
}

fn rejected_send(app: &Rc<App>, phase: &Rc<Cell<Phase>>, failed: &Rc<Cell<bool>>) {
    if !app.state.borrow().pending.is_empty() {
        return;
    }
    if !given_back(app) || app.timeline.has_local(|_| true) {
        finish(app, phase, failed, false, "a rejected send did not remove its bubble and restore the composer");
        return;
    }
    println!("ok   a rejected send removed its bubble and returned the text and its attachment to the composer");
    let thread = app.state.borrow().threads.first().map(|row| row.id.clone());
    app.select_thread(thread);
    app.composer.type_text(app, GHOST_TYPED);
    phase.set(Phase::Ghost);
}

fn ghost_drawn(app: &Rc<App>, phase: &Rc<Cell<Phase>>, failed: &Rc<Cell<bool>>) {
    let Some(ghost) = app.composer.shown_ghost() else { return };
    if !ghost.starts_with("rd") {
        finish(app, phase, failed, false, &format!("the composer showed {ghost:?} after {GHOST_TYPED:?}"));
        return;
    }
    app.composer.type_text(app, &format!("{GHOST_TYPED}x"));
    if let Some(stale) = app.composer.shown_ghost() {
        finish(app, phase, failed, false, &format!("the ghost {stale:?} stayed up after the text left it"));
        return;
    }
    app.composer.type_text(app, GHOST_TYPED);
    phase.set(Phase::Accepting);
}

fn ghost_accepted(app: &Rc<App>, phase: &Rc<Cell<Phase>>, failed: &Rc<Cell<bool>>) {
    let Some(ghost) = app.composer.shown_ghost() else { return };
    let accepted = app.composer.take_ghost(app);
    let text = app.composer.text();
    if !accepted || text != format!("{GHOST_TYPED}{ghost}") || app.composer.shown_ghost().is_some() {
        finish(app, phase, failed, false, &format!("Tab on the ghost {ghost:?} left the composer at {text:?}"));
        return;
    }
    println!("ok   the composer drew the learned ghost {ghost:?} at the caret, dropped it when the text left it, and Tab took it");
    app.composer.set_text("");
    phase.set(Phase::Workspace);
    app.composer.type_text(app, "look at @notes");
    app.panel.show(Surface::Files);
    app.sidebar.search_text("smoke");
}

fn verify_turn(app: &Rc<App>, items: &[local_studio_core::Item], project: &str) -> Result<(), String> {
    let state = app.state.borrow();
    if !state.threads.iter().any(|row| Some(&row.id) == state.selected.as_ref()) {
        return Err("the thread is missing from the sidebar inbox".to_string());
    }
    let tool = items.iter().any(|item| {
        matches!(&item.kind, ItemKind::Tool { state: ToolState::Succeeded, output, .. } if output.contains(MARK))
    });
    let written = std::fs::read_to_string(std::path::Path::new(project).join("smoke.txt")).unwrap_or_default();
    if !tool || written.trim() != MARK {
        return Err("the turn finished without a real bash call writing smoke.txt".to_string());
    }
    let model = state.info.as_ref().and_then(|info| info.model.as_ref());
    if !model.as_ref().is_some_and(|model| smoke_model(&model.provider, &model.id)) {
        return Err(format!("the thread ran on {model:?}, not {PROVIDER}/{MODEL} as the composer showed"));
    }
    let thinking = state.info.as_ref().map(|info| info.thinking_level.as_str()).unwrap_or_default();
    if thinking != THINKING {
        return Err(format!("the thread runs at thinking {thinking:?}, not {THINKING} as the composer showed"));
    }
    Ok(())
}

fn open_terminal(app: &Rc<App>, phase: &Rc<Cell<Phase>>) {
    if app.drawer.focused_text().trim().is_empty() {
        return;
    }
    println!("ok   terminal opened and rendered a prompt");
    phase.set(Phase::Typing);
    app.drawer.type_text(app, TERMINAL_COMMAND);
}

fn terminal_echo(app: &Rc<App>, phase: &Rc<Cell<Phase>>) {
    if !app.drawer.focused_text().lines().any(|line| line.trim_end().ends_with(TERMINAL_OUTPUT)) {
        return;
    }
    println!("ok   keys reached the shell through the core encoder and the output came back as frames");
    phase.set(Phase::Chat);
    app.drawer.add_focused_to_chat(app);
}

fn terminal_chat(app: &Rc<App>, phase: &Rc<Cell<Phase>>) {
    if app.composer.extras.has_context(TERMINAL_OUTPUT) {
        println!("ok   Add to Chat put the recent terminal output in the composer");
        phase.set(Phase::Keys);
    }
}

fn providers(app: &Rc<App>, phase: &Rc<Cell<Phase>>, failed: &Rc<Cell<bool>>, base: &str) {
    let stub = |state: &crate::state::State| {
        state
            .providers
            .iter()
            .find(|provider| provider.name == STUB_NAME)
            .map(|provider| (provider.id.clone(), provider.model_count))
    };
    match phase.get() {
        Phase::Endpoint => {
            let ready = {
                let state = app.state.borrow();
                matches!(state.connection, Some(Connection::Ready)) && state.providers_loaded
            };
            if !ready {
                return;
            }
            println!("ok   connected to the Eukhe daemon and loaded providers");
            phase.set(Phase::Discovering);
            crate::providers::open_dialog_discover(app, base, STUB_KEY);
        }
        Phase::Discovering => {
            let Some((models, ready)) = crate::providers::dialog_state() else {
                finish(app, phase, failed, false, "the endpoint dialog closed before discovery");
                return;
            };
            if models == 0 || !ready {
                return;
            }
            println!("ok   Test Connection discovered {models} models from the stub endpoint");
            phase.set(Phase::Adding);
            crate::providers::dialog_save(app);
        }
        Phase::Adding => {
            let added = stub(&app.state.borrow());
            let Some((id, models)) = added.filter(|_| crate::providers::dialog_state().is_none()) else { return };
            println!("ok   endpoint added through the dialog ({models} models) and listed as a custom provider");
            phase.set(Phase::Removing);
            crate::providers::remove(app, &id);
        }
        Phase::Removing => {
            if stub(&app.state.borrow()).is_some() {
                return;
            }
            let agent = std::env::var_os("EUKHE_CODING_AGENT_DIR");
            if !agent.is_some_and(|agent| local_studio_core::stored_keys_empty(Path::new(&agent))) {
                finish(app, phase, failed, false, "auth.json still holds keys after the endpoint was removed");
                return;
            }
            finish(
                app,
                phase,
                failed,
                true,
                "custom endpoint discovered, added and removed through the dialog; auth.json holds no keys",
            );
        }
        _ => {}
    }
}

fn keys(app: &Rc<App>, phase: &Rc<Cell<Phase>>, failed: &Rc<Cell<bool>>) {
    let thread = app.state.borrow().selected.clone();
    if WidgetExt::activate_action(&app.window, crate::keyboard::NEW_THREAD_HERE, None).is_err() {
        finish(app, phase, failed, false, "the Ctrl+T action is not installed");
        return;
    }
    let draft = {
        let state = app.state.borrow();
        state.selected.is_none() && state.draft_project.is_some()
    };
    if !draft {
        finish(app, phase, failed, false, "Ctrl+T did not open a new thread in the current project");
        return;
    }
    println!("ok   Ctrl+T opened a new thread in the current project");
    app.composer.set_text("alpha beta gamma\nsecond line");
    let mut results = Vec::new();
    for keys in ["\u{1b}gg0dw", "dd", "u"] {
        crate::vim::vim_feed(app, keys);
        results.push(app.composer.text());
    }
    let expected = ["beta gamma\nsecond line", "second line", "beta gamma\nsecond line"];
    if results != expected {
        finish(app, phase, failed, false, &format!("vim produced {results:?} for dw, dd, u; expected {expected:?}"));
        return;
    }
    let mode = app.composer.vim.mode();
    println!("ok   vim composer edits (dw, dd, u), ending in {mode:?} mode");
    app.select_thread(thread);
    let thread_kept = app.composer.extras.has_context(TERMINAL_OUTPUT) && app.composer.text().is_empty();
    app.new_thread(None);
    let draft_kept = !app.composer.extras.has_attachments() && results.last() == Some(&app.composer.text());
    if !thread_kept || !draft_kept {
        let detail =
            format!("after a switch the thread kept its composer: {thread_kept}, the new thread: {draft_kept}");
        finish(app, phase, failed, false, &detail);
        return;
    }
    println!("ok   the thread and the new thread each kept their own unsent text and attachments");
    phase.set(Phase::Unstarted);
    app.new_thread(Some(MISSING.to_string()));
    app.composer.set_text(REJECTED);
    app.composer.extras.add_context("Note", REJECTED_NOTE);
    app.composer.submit(app);
}

fn unstarted(app: &Rc<App>, phase: &Rc<Cell<Phase>>, failed: &Rc<Cell<bool>>) {
    if app.state.borrow().selected.is_some() || !given_back(app) {
        return;
    }
    println!("ok   a thread that could not start returned its first prompt and attachment to the composer");
    let thread = app.state.borrow().threads.first().map(|row| row.id.clone());
    app.select_thread(thread);
    app.composer.focus();
    app.composer.view().buffer().insert_at_cursor(REJECTED);
    app.undo.replace(Some(Rc::new(|_: &Rc<App>| {})));
    WidgetExt::activate_action(&app.window, "win.undo", None).ok();
    if app.composer.text() == REJECTED || app.undo.take().is_none() {
        finish(app, phase, failed, false, "Ctrl+Z in the composer undid the last thread action, not the text");
        return;
    }
    println!("ok   Ctrl+Z in the composer undid the text and left the last thread action alone");
    if !edit_ends_recall(app) {
        finish(app, phase, failed, false, "Up did not walk the sent prompts, or replaced a recalled one after an edit");
        return;
    }
    println!("ok   Up walked the sent prompts and left a recalled one alone once it was edited");
    app.composer.set_text("");
    phase.set(Phase::Distill);
    app.open_settings(Some("providers"));
}

fn edit_ends_recall(app: &Rc<App>) -> bool {
    let view = app.composer.view();
    let up = || app.composer.extras.key(app, view, gtk::gdk::Key::Up);
    app.composer.set_text("");
    let newest = (up(), app.composer.text());
    let older = (up(), app.composer.text());
    view.buffer().insert_at_cursor("x");
    let edited = app.composer.text();
    newest.0 == glib::Propagation::Stop
        && older.0 == glib::Propagation::Stop
        && newest.1 != older.1
        && up() == glib::Propagation::Proceed
        && app.composer.text() == edited
}

fn descendant<W: IsA<gtk::Widget>>(root: &gtk::Widget, found: &impl Fn(&W) -> bool) -> Option<W> {
    root.downcast_ref::<W>().filter(|widget| found(widget)).cloned().or_else(|| {
        std::iter::successors(root.first_child(), gtk::prelude::WidgetExt::next_sibling)
            .find_map(|widget| descendant(&widget, found))
    })
}

fn named(root: &gtk::Widget, name: &str) -> Option<gtk::Widget> {
    descendant::<gtk::Widget>(root, &|widget| widget.widget_name() == name)
}

fn labelled(root: &gtk::Widget, label: &str) -> Option<gtk::Button> {
    descendant::<gtk::Button>(root, &|button| button.label().as_deref() == Some(label))
}

fn smoke_model(provider: &str, model: &str) -> bool {
    provider == PROVIDER && model == MODEL
}

fn student(state: &crate::state::State) -> Option<&local_studio_core::ModelOption> {
    let teacher = state.models.iter().any(|model| model.configured && smoke_model(&model.provider, &model.id));
    state
        .models
        .iter()
        .filter(|_| teacher)
        .find(|model| model.configured && model.provider == PROVIDER && model.id != MODEL)
}

fn distill_row(settings: &gtk::Widget, distill: &local_studio_core::DistillState) -> Option<adw::ActionRow> {
    named(settings, &format!("distill-row:{}", distill.id)).and_downcast::<adw::ActionRow>()
}

fn distill(app: &Rc<App>, phase: &Rc<Cell<Phase>>, failed: &Rc<Cell<bool>>, cancelled: &Cell<Option<Instant>>) {
    let Some(settings) = app.settings.borrow().as_ref().map(crate::settings::SettingsDialog::widget) else { return };
    let alert = app.window.visible_dialog().and_then(|dialog| dialog.downcast::<adw::AlertDialog>().ok());
    let ours = app.state.borrow().distills.iter().find(|distill| distill.task == DISTILL_TASK).cloned();
    let outcome = match phase.get() {
        Phase::Distill => {
            let name = student(&app.state.borrow()).map(|model| format!("distill:{}/{}", model.provider, model.id));
            if let Some(button) = name.and_then(|name| named(&settings, &name)).and_downcast::<gtk::Button>() {
                phase.set(Phase::DistillForm);
                button.emit_clicked();
            }
            Ok(())
        }
        Phase::DistillForm => alert
            .filter(|alert| alert.heading().is_some_and(|text| text.starts_with("Distill")))
            .map_or(Ok(()), |alert| distill_form(app, phase, &alert)),
        Phase::DistillRunning => ours.map_or(Ok(()), |distill| distill_running(phase, &settings, &distill, cancelled)),
        Phase::DistillCancelled => match ours {
            None => Err(Cow::Borrowed("the distill vanished before Forget")),
            Some(distill) => distill_cancelled(app, phase, &settings, &distill, cancelled),
        },
        Phase::DistillForget => {
            distill_forget(app, phase, failed, &settings, alert.as_ref(), ours.is_some());
            Ok(())
        }
        _ => Ok(()),
    };
    if let Err(problem) = outcome {
        finish(app, phase, failed, false, &problem);
    }
}

fn distill_form(app: &Rc<App>, phase: &Rc<Cell<Phase>>, alert: &adw::AlertDialog) -> Result<(), Cow<'static, str>> {
    let root = alert.upcast_ref::<gtk::Widget>();
    let (Some(task), Some(teacher)) =
        (descendant::<adw::EntryRow>(root, &|_| true), descendant::<adw::ComboRow>(root, &|_| true))
    else {
        return Err(Cow::Borrowed("the Distill dialog has no task entry or teacher choice"));
    };
    let index = {
        let state = app.state.borrow();
        let picked = student(&state).map(|model| (model.provider.as_str(), model.id.as_str()));
        state
            .models
            .iter()
            .filter(|model| model.configured && picked != Some((model.provider.as_str(), model.id.as_str())))
            .position(|model| smoke_model(&model.provider, &model.id))
            .and_then(|index| u32::try_from(index).ok())
    };
    let index = index.ok_or(Cow::Borrowed("the Distill dialog does not offer the smoke model as teacher"))?;
    let Some(start) = labelled(root, "Distill") else { return Ok(()) };
    if start.is_sensitive() {
        return Err(Cow::Borrowed("Distill was enabled before a task was typed"));
    }
    teacher.set_selected(index);
    task.set_text(DISTILL_TASK);
    if !start.is_sensitive() {
        return Err(Cow::Borrowed("Distill stayed disabled with a task and a teacher"));
    }
    phase.set(Phase::DistillRunning);
    start.emit_clicked();
    Ok(())
}

fn distill_running(
    phase: &Rc<Cell<Phase>>,
    settings: &gtk::Widget,
    distill: &local_studio_core::DistillState,
    cancelled: &Cell<Option<Instant>>,
) -> Result<(), Cow<'static, str>> {
    if !matches!(distill.phase, DistillPhase::Writing { .. }) {
        return Err(Cow::Owned(format!("the distill was {:?} before Cancel, not Writing", distill.phase)));
    }
    if !smoke_model(&distill.teacher.provider, &distill.teacher.model) {
        return Err(Cow::Borrowed("the distill's teacher is not the model chosen in the dialog"));
    }
    let Some(row) = distill_row(settings, distill) else { return Ok(()) };
    let shown = row.subtitle().is_some_and(|text| text.contains("The teacher is writing the skill"));
    let Some(cancel) = labelled(row.upcast_ref(), crate::skills::CANCEL).filter(|_| shown) else { return Ok(()) };
    println!("ok   Distill Skill… started a distill the Settings row shows as writing");
    cancelled.set(Some(Instant::now()));
    phase.set(Phase::DistillCancelled);
    cancel.emit_clicked();
    Ok(())
}

fn distill_cancelled(
    app: &Rc<App>,
    phase: &Rc<Cell<Phase>>,
    settings: &gtk::Widget,
    distill: &local_studio_core::DistillState,
    cancelled: &Cell<Option<Instant>>,
) -> Result<(), Cow<'static, str>> {
    let late = cancelled.get().is_some_and(|at| at.elapsed() > CANCEL_WITHIN);
    let row = distill_row(settings, distill);
    let idle = !app.state.borrow().threads.iter().any(|thread| thread.status == ThreadStatus::Working);
    let shown = row.as_ref().is_some_and(|row| {
        row.subtitle().is_some_and(|text| text.contains("Cancelled"))
            && labelled(row.upcast_ref(), crate::skills::CANCEL).is_none()
    });
    if !(distill.phase == DistillPhase::Cancelled && idle && shown) {
        if late {
            return Err(Cow::Owned(format!(
                "Cancel left the distill {:?} after 20 s (threads idle: {idle}, row shown: {shown})",
                distill.phase
            )));
        }
        return Ok(());
    }
    println!("ok   Cancel ended the distill within 20 s with no thread working, and the row says Cancelled");
    if let Some(forget) = row.and_then(|row| labelled(row.upcast_ref(), crate::skills::FORGET)) {
        phase.set(Phase::DistillForget);
        forget.emit_clicked();
    }
    Ok(())
}

fn distill_forget(
    app: &Rc<App>,
    phase: &Rc<Cell<Phase>>,
    failed: &Rc<Cell<bool>>,
    settings: &gtk::Widget,
    alert: Option<&adw::AlertDialog>,
    listed: bool,
) {
    if let Some(alert) = alert.filter(|alert| alert.heading().is_some_and(|text| text.starts_with("Forget"))) {
        if let Some(confirm) = labelled(alert.upcast_ref(), crate::skills::FORGET) {
            confirm.emit_clicked();
        }
        return;
    }
    let empty = descendant::<adw::ActionRow>(settings, &|row| row.title().as_str() == crate::skills::NO_DISTILLS);
    if listed || !app.state.borrow().distills.is_empty() || empty.is_none() {
        return;
    }
    println!("ok   Forget removed the distill from the core and from Settings");
    let open = app.settings.borrow().clone();
    if let Some(dialog) = open {
        dialog.close();
    }
    finish(
        app,
        phase,
        failed,
        true,
        "inbox, timeline, composer, workspace, terminal, keyboard and Skill Distill exercised",
    );
}

fn finish(app: &Rc<App>, phase: &Rc<Cell<Phase>>, failed: &Rc<Cell<bool>>, passed: bool, detail: &str) {
    phase.set(Phase::Finished);
    failed.set(!passed);
    println!("{} linux smoke: {detail}", if passed { "PASS" } else { "FAIL" });
    app.on_tick.replace(None);
    app.application.quit();
}
