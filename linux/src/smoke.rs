use std::cell::Cell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

use adw::prelude::*;
use gtk::glib;
use local_studio_core::{Block, Connection, ItemKind, KernelState, ModelKey, ToolState};

use crate::app::App;

const PROMPT: &str = "Use the bash tool to run exactly this command once: `echo smoke-ok > smoke.txt && cat smoke.txt`. Then reply with only the word done.";
const MARK: &str = "smoke-ok";
const PROVIDER: &str = "anthropic";
const MODEL: &str = "claude-haiku-5-5";
const THINKING: &str = "low";
const TIMEOUT: Duration = Duration::from_secs(300);
const TERMINAL_MARK: &str = "smoke-term";
const STUB_KEY: &str = "smoke-key";
const STUB_NAME: &str = "Smoke Stub";
const FOLLOW_UP: &str = "Smoke follow-up: without using any tools, reply with only the word again.";
const REJECTED: &str = "smoke rejected send";
const MISSING: &str = "smoke-missing-thread";
const GHOST_TYPED: &str = "Then reply with only the wo";
const KERNEL_PROMPT: &str =
    "List the files here and count them with Python: use the python tool once, then reply with only the count.";
const KERNEL_TIMEOUT: Duration = Duration::from_mins(15);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Phase {
    Kernel,
    Connecting,
    Project,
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
    Terminal,
    Typing,
    Chat,
    Endpoint,
    Discovering,
    Adding,
    Removing,
    Keys,
    Finished,
}

pub fn start(app: &Rc<App>, failed: Rc<Cell<bool>>) {
    let phase = Rc::new(Cell::new(Phase::Connecting));
    let project = std::env::var_os("HOME").map_or_else(std::env::temp_dir, PathBuf::from).join("smoke-project");
    if let Err(error) = std::fs::create_dir_all(&project) {
        finish(app, &phase, &failed, false, &format!("create {}: {error}", project.display()));
        return;
    }
    let project = project.to_string_lossy().into_owned();
    drive(app, phase, failed, TIMEOUT, move |app, phase, failed| advance(app, phase, failed, &project));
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

fn kernel_project(app: &Rc<App>, phase: &Rc<Cell<Phase>>, failed: &Rc<Cell<bool>>) -> Option<String> {
    let project = std::env::var_os("HOME").map_or_else(std::env::temp_dir, PathBuf::from).join("kernel-smoke");
    let created = std::fs::create_dir_all(&project).and_then(|()| {
        ["alpha.txt", "beta.txt", "gamma.txt"].iter().try_for_each(|name| std::fs::write(project.join(name), name))
    });
    if let Err(error) = created {
        finish(app, phase, failed, false, &format!("create {}: {error}", project.display()));
        return None;
    }
    Some(project.to_string_lossy().into_owned())
}

pub fn start_kernel(app: &Rc<App>, failed: Rc<Cell<bool>>, expect_install: bool) {
    let phase = Rc::new(Cell::new(Phase::Kernel));
    let Some(project) = kernel_project(app, &phase, &failed) else { return };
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
                    if installing.get() != expect_install {
                        let problem = if expect_install {
                            "the kernel was never installed on a launch without one"
                        } else {
                            "a launch with an installed kernel installed it again"
                        };
                        finish(app, phase, failed, false, problem);
                        return;
                    }
                    let how = if installing.get() { "installed by this launch" } else { "no install on this launch" };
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

fn turn_done(app: &Rc<App>) -> Option<Vec<local_studio_core::Item>> {
    let busy = app.state.borrow().info.as_ref().is_none_or(|info| info.busy);
    let items = app.timeline.items().clone();
    let answered = items.last().is_some_and(|item| {
        matches!(&item.kind, ItemKind::Assistant { blocks, streaming: false, .. }
            if blocks.iter().any(|block| matches!(block, Block::Text { text } if !text.trim().is_empty())))
    });
    if busy || !answered {
        return None;
    }
    for item in &items {
        println!("     item {:?}", item.kind);
    }
    Some(items)
}

fn kernel_reply(app: &Rc<App>, phase: &Rc<Cell<Phase>>, failed: &Rc<Cell<bool>>) {
    let Some(items) = turn_done(app) else { return };
    if items.iter().any(|item| format!("{:?}", item.kind).contains("kernel is not installed")) {
        finish(app, phase, failed, false, "the transcript reports the Python kernel as not installed");
        return;
    }
    let python = items
        .iter()
        .any(|item| matches!(&item.kind, ItemKind::Tool { name, state: ToolState::Succeeded, .. } if name == "python"));
    if !python {
        finish(app, phase, failed, false, "the turn finished without a succeeded python call");
        return;
    }
    finish(
        app,
        phase,
        failed,
        true,
        &format!("kernel: a real python call succeeded ({} transcript items)", items.len()),
    );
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
                | Phase::Ghost
                | Phase::Accepting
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

fn advance(app: &Rc<App>, phase: &Rc<Cell<Phase>>, failed: &Rc<Cell<bool>>, project: &str) {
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
        Phase::Opening => {
            if app.state.borrow().selected.is_none() {
                return;
            }
            println!("ok   draft promoted to a thread and focused");
            phase.set(Phase::Replying);
        }
        Phase::Replying => {
            let busy = app.state.borrow().info.as_ref().is_none_or(|info| info.busy);
            let items = app.timeline.items().clone();
            let answered = items.last().is_some_and(|item| {
                matches!(&item.kind, ItemKind::Assistant { blocks, streaming: false, .. }
                    if blocks.iter().any(|block| matches!(block, Block::Text { text } if !text.trim().is_empty())))
            });
            if busy || !answered {
                return;
            }
            for item in &items {
                println!("     item {:?}", item.kind);
            }
            if let Err(problem) = verify_turn(app, &items, project) {
                finish(app, phase, failed, false, &problem);
                return;
            }
            println!(
                "ok   real bash call wrote smoke.txt and the streamed reply rendered ({} transcript items)",
                items.len()
            );
            phase.set(Phase::Undoing);
        }
        Phase::Undoing | Phase::Undone => undo(app, phase, failed, project),
        Phase::FollowUp | Phase::Rejected | Phase::Ghost | Phase::Accepting => {
            follow_up(app, phase, failed, project);
        }
        Phase::Workspace => {
            let mention = app.composer.extras.suggestions().iter().any(|item| item == "@notes.md");
            let file = app.panel.files.names().iter().any(|name| name == "notes.md");
            let hits = app.sidebar.hit_count() > 0;
            if mention && file && hits {
                println!("ok   @ mention, Files surface and thread search answered through the core");
                phase.set(Phase::Commands);
                app.composer.type_text(app, "/gui");
            }
        }
        Phase::Commands => {
            if app.composer.extras.suggestions().iter().any(|item| item == "/guide") {
                println!("ok   the slash menu offers the core's /guide");
                app.composer.set_text("");
                phase.set(Phase::Terminal);
                app.drawer.add(app, crate::drawer::Layout::SideBySide);
            }
        }
        Phase::Terminal | Phase::Typing | Phase::Chat => terminal(app, phase),
        Phase::Keys => keys(app, phase, failed),
        Phase::Endpoint | Phase::Discovering | Phase::Adding | Phase::Removing | Phase::Kernel | Phase::Finished => {}
    }
}

fn button(root: &gtk::Widget, label: &str) -> Option<gtk::Button> {
    if let Some(found) = root.downcast_ref::<gtk::Button>() {
        if found.is_mapped() && found.label().as_deref() == Some(label) {
            return Some(found.clone());
        }
    }
    let mut child = root.first_child();
    while let Some(widget) = child {
        if let Some(found) = button(&widget, label) {
            return Some(found);
        }
        child = widget.next_sibling();
    }
    None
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
            app.composer.set_text(FOLLOW_UP);
            app.composer.submit(app);
            if !app.timeline.local_texts().iter().any(|text| text == FOLLOW_UP) {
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
            (state.active_model(), state.active_thinking()),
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
    phase.set(Phase::Opening);
    app.composer.set_text(PROMPT);
    app.composer.submit(app);
}

fn follow_up(app: &Rc<App>, phase: &Rc<Cell<Phase>>, failed: &Rc<Cell<bool>>, project: &str) {
    match phase.get() {
        Phase::FollowUp => {
            let busy = app.state.borrow().info.as_ref().is_none_or(|info| info.busy);
            if busy || !app.timeline.local_texts().is_empty() || app.timeline.user_count(FOLLOW_UP) != 1 {
                return;
            }
            let items = app.timeline.items().clone();
            let asked = items
                .iter()
                .rposition(|item| matches!(&item.kind, ItemKind::User { text, .. } if text.trim() == FOLLOW_UP));
            let replied = asked.is_some_and(|asked| {
                items[asked..].iter().any(|item| {
                    matches!(&item.kind, ItemKind::Assistant { blocks, streaming: false, .. }
                        if blocks.iter().any(|block| matches!(block, Block::Text { text } if !text.trim().is_empty())))
                })
            });
            if !replied {
                return;
            }
            println!(
                "ok   the local bubble gave way to the core's user item and the real model answered the follow-up"
            );
            app.state.borrow_mut().selected = Some(MISSING.to_string());
            app.composer.set_text(REJECTED);
            app.composer.submit(app);
            if !app.timeline.local_texts().iter().any(|text| text == REJECTED) {
                finish(app, phase, failed, false, "the rejected send was not drawn when it was sent");
                return;
            }
            phase.set(Phase::Rejected);
        }
        Phase::Rejected => {
            if !app.state.borrow().pending.is_empty() {
                return;
            }
            let restored = app.composer.text() == REJECTED && app.timeline.local_texts().is_empty();
            if !restored {
                finish(app, phase, failed, false, "a rejected send did not remove its bubble and restore the composer");
                return;
            }
            println!("ok   a rejected send removed its bubble and returned the text to the composer");
            let thread = app.state.borrow().threads.first().map(|row| row.id.clone());
            app.select_thread(thread);
            app.composer.type_text(app, GHOST_TYPED);
            phase.set(Phase::Ghost);
        }
        Phase::Ghost => {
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
        Phase::Accepting => {
            let Some(ghost) = app.composer.shown_ghost() else { return };
            let accepted = app.composer.take_ghost(app);
            let text = app.composer.text();
            if !accepted || text != format!("{GHOST_TYPED}{ghost}") || app.composer.shown_ghost().is_some() {
                finish(app, phase, failed, false, &format!("Tab on the ghost {ghost:?} left the composer at {text:?}"));
                return;
            }
            println!("ok   the composer drew the learned ghost {ghost:?} at the caret, dropped it when the text left it, and Tab took it");
            app.composer.set_text("");
            if let Err(error) = std::fs::write(std::path::Path::new(project).join("notes.md"), "smoke notes\n") {
                finish(app, phase, failed, false, &format!("write notes.md: {error}"));
                return;
            }
            phase.set(Phase::Workspace);
            app.composer.type_text(app, "look at @notes");
            app.panel.show("files");
            app.sidebar.search_text("smoke");
        }
        _ => {}
    }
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
    let model = state.info.as_ref().and_then(|info| info.model.clone());
    if !model.as_ref().is_some_and(|model| model.provider == PROVIDER && model.id == MODEL) {
        return Err(format!("the thread ran on {model:?}, not {PROVIDER}/{MODEL} as the composer showed"));
    }
    let thinking = state.info.as_ref().map(|info| info.thinking_level.clone()).unwrap_or_default();
    if thinking != THINKING {
        return Err(format!("the thread runs at thinking {thinking:?}, not {THINKING} as the composer showed"));
    }
    Ok(())
}

fn terminal(app: &Rc<App>, phase: &Rc<Cell<Phase>>) {
    let expected = format!("{TERMINAL_MARK}-42");
    match phase.get() {
        Phase::Terminal => {
            if app.drawer.focused_text().trim().is_empty() {
                return;
            }
            println!("ok   terminal opened and rendered a prompt");
            phase.set(Phase::Typing);
            app.drawer.type_text(app, &format!("echo {TERMINAL_MARK}-$((40 + 2))"));
        }
        Phase::Typing => {
            if !app.drawer.focused_text().lines().any(|line| line.trim() == expected) {
                return;
            }
            println!("ok   keys reached the shell through the core encoder and the output came back as frames");
            phase.set(Phase::Chat);
            app.drawer.add_focused_to_chat(app);
        }
        Phase::Chat if app.composer.extras.context_texts().iter().any(|text| text.contains(&expected)) => {
            println!("ok   Add to Chat put the recent terminal output in the composer");
            phase.set(Phase::Keys);
        }
        _ => {}
    }
}

fn providers(app: &Rc<App>, phase: &Rc<Cell<Phase>>, failed: &Rc<Cell<bool>>, base: &str) {
    let stub = |state: &crate::state::State| {
        state.providers.iter().find(|provider| provider.name == STUB_NAME).map(|provider| provider.id.clone())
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
            let Some(id) = added.filter(|_| crate::providers::dialog_state().is_none()) else { return };
            let models =
                app.state.borrow().providers.iter().find(|provider| provider.id == id).map_or(0, |p| p.model_count);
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
    app.composer.set_text("");
    finish(app, phase, failed, true, "inbox, timeline, composer, workspace, terminal and keyboard exercised");
}

fn finish(app: &Rc<App>, phase: &Rc<Cell<Phase>>, failed: &Rc<Cell<bool>>, passed: bool, detail: &str) {
    phase.set(Phase::Finished);
    failed.set(!passed);
    println!("{} linux smoke: {detail}", if passed { "PASS" } else { "FAIL" });
    app.on_tick.replace(None);
    app.application.quit();
}
