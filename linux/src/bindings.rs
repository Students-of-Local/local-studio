use std::borrow::Cow;
use std::rc::Rc;

use adw::prelude::*;
use gtk::{gio, glib, graphene};
use local_studio_core::UsagePeriod;

use crate::app::App;
use crate::composer::Pick;
use crate::pages::UsageMode;
use crate::panels::Surface;
use crate::state::{Page, State};

type AppAction = fn(&Rc<App>);

const BINDINGS: [(&str, &str); 46] = [
    ("sidebar.toggle", "win.toggle-sidebar"),
    ("navigation.back", "win.nav-back"),
    ("navigation.forward", "win.nav-forward"),
    ("terminal.toggle", "win.toggle-terminal"),
    ("rightPanel.toggle", "win.toggle-panel"),
    ("rightPanel.close", "win.close-tab"),
    ("diff.toggle", "win.toggle-diff"),
    ("preview.toggle", "win.preview-toggle"),
    ("commandPalette.toggle", "win.palette"),
    ("filePicker.toggle", "win.go-to-file"),
    ("projectSearch.toggle", "win.project-search"),
    ("usage.open", "win.usage"),
    ("theme.select", "win.theme-select"),
    ("appearance.cycle", "win.appearance-cycle"),
    ("themeEditor.toggle", "win.theme-editor"),
    ("composer.stash", "win.stash"),
    ("thread.steerQueuedMessage", "win.steer-queued"),
    ("chat.new", "win.new-thread"),
    ("chat.newLocal", "win.new-thread-local"),
    ("chat.newWithoutProject", "win.new-thread-without-project"),
    ("modelPicker.toggle", "win.model-picker"),
    ("composer.effort", "win.composer-effort"),
    ("composer.workspace", "win.composer-workspace"),
    ("composer.branch", "win.composer-branch"),
    ("pullRequest.copyNumber", "win.pr-copy-number"),
    ("editor.openFavorite", "win.open-editor"),
    ("thread.previous", "win.thread-previous"),
    ("thread.next", "win.thread-next"),
    ("thread.copyReference", "win.thread-copy-reference"),
    ("thread.settle", "win.current-settle"),
    ("thread.pin", "win.current-pin"),
    ("thread.undo", "win.undo"),
    ("snapshot.capture", "win.snapshot-capture"),
    ("composer.previousWorktree", "win.composer-workspace"),
    ("chat.newTab", crate::keyboard::NEW_THREAD_HERE),
    ("thread.close", "win.thread-close"),
    ("thread.recentNext", "win.thread-recent-next"),
    ("thread.recentPrevious", "win.thread-recent-previous"),
    ("focus.next", "win.focus-next"),
    ("focus.previous", "win.focus-previous"),
    ("focus.cycle", "win.focus-cycle"),
    ("focus.cycleBack", "win.focus-cycle-back"),
    ("focus.composer", "win.focus-composer"),
    ("rightPanel.previousTab", "win.panel-previous-tab"),
    ("rightPanel.nextTab", "win.panel-next-tab"),
    ("timeline.copyMessage", "win.timeline-copy-message"),
];

pub fn action_for(command: &str) -> Option<Cow<'static, str>> {
    BINDINGS
        .iter()
        .find(|(known, _)| *known == command)
        .map(|(_, action)| Cow::Borrowed(*action))
        .or_else(|| command.strip_prefix("thread.jump.").map(|index| Cow::Owned(format!("win.thread-jump({index})"))))
        .or_else(|| {
            command.strip_prefix("usage.period.").and_then(|period| {
                ["day", "week", "month", "quarter"]
                    .iter()
                    .position(|known| *known == period)
                    .map(|index| Cow::Owned(format!("win.usage-period({index})")))
            })
        })
}

pub fn apply(app: &App) {
    let state = app.state.borrow();
    let bindings = &state.keybindings;
    let closing = bindings
        .iter()
        .find(|binding| binding.command == "thread.close")
        .and_then(|binding| binding.shortcut.as_deref());
    for binding in bindings {
        let Some(action) = action_for(&binding.command) else { continue };
        let scoped = binding.when.as_deref() == Some("timelineFocus");
        let shadowed = binding.command == "rightPanel.close"
            && binding.shortcut.is_some()
            && binding.shortcut.as_deref() == closing;
        let owned = match binding.shortcut.as_deref() {
            Some(shortcut) if !scoped && !shadowed => accelerators(shortcut),
            _ => Vec::new(),
        };
        let accels: Vec<&str> = owned.iter().map(String::as_str).collect();
        app.application.set_accels_for_action(&action, &accels);
    }
}

fn accelerators(shortcut: &str) -> Vec<String> {
    let primary = crate::format::accelerator(shortcut);
    let alias = primary
        .strip_suffix("Tab")
        .filter(|prefix| prefix.contains("<Shift>"))
        .map(|prefix| format!("{prefix}ISO_Left_Tab"));
    let mut list = vec![primary];
    list.extend(alias);
    list
}

fn install_usage_keys(app: &Rc<App>) {
    let keys = gtk::EventControllerKey::new();
    let weak = Rc::downgrade(app);
    keys.connect_key_pressed(move |_, key, _, modifiers| {
        let Some(app) = weak.upgrade() else { return glib::Propagation::Proceed };
        if app.state.borrow().page != Page::Usage || !modifiers.is_empty() {
            return glib::Propagation::Proceed;
        }
        let Some(mode) = key.to_unicode().and_then(UsageMode::from_key) else {
            return glib::Propagation::Proceed;
        };
        app.usage.set_mode(mode);
        glib::Propagation::Stop
    });
    app.window.add_controller(keys);
}

pub fn install(app: &Rc<App>) {
    let plain: [(&str, AppAction); 15] = [
        ("nav-back", |app| app.navigate(-1)),
        ("nav-forward", |app| app.navigate(1)),
        ("back-to-thread", |app| app.open_page(Page::Thread)),
        ("preview-toggle", |app| app.panel.toggle(Surface::Browser)),
        ("theme-select", |app| app.open_settings(Some("appearance"))),
        ("stash", |app| app.composer.tools.stash_current(app)),
        ("steer-queued", steer_queued),
        ("new-thread-local", |app| {
            let project = app.state.borrow().current_project().map(str::to_owned);
            app.new_thread(project);
        }),
        ("model-picker", |app| app.composer.open_picker(Pick::Model)),
        ("composer-effort", |app| app.composer.open_picker(Pick::Thinking)),
        ("composer-workspace", |app| app.branches.open_mode()),
        ("composer-branch", |app| app.branches.open_branch()),
        ("pr-copy-number", |app| {
            let number = pull_request(&app.state.borrow()).map(|pull| pull.number);
            match number {
                Some(number) => {
                    app.window.clipboard().set_text(&format!("#{number}"));
                    app.toast(&format!("Copied #{number}"));
                }
                None => app.toast("This branch has no pull request."),
            }
        }),
        ("thread-copy-reference", |app| {
            let state = app.state.borrow();
            let reference = pull_request(&state).map(|pull| pull.url.as_str()).or(state.selected.as_deref());
            if let Some(reference) = reference {
                app.window.clipboard().set_text(reference);
                app.toast(&format!("Copied {reference}"));
            }
        }),
        ("snapshot-capture", snapshot),
    ];
    for (name, activate) in plain {
        let action = gio::SimpleAction::new(name, None);
        let weak = Rc::downgrade(app);
        action.connect_activate(move |_, _| {
            if let Some(app) = weak.upgrade() {
                activate(&app);
            }
        });
        app.window.add_action(&action);
    }
    let period = gio::SimpleAction::new("usage-period", Some(glib::VariantTy::INT32));
    let weak = Rc::downgrade(app);
    period.connect_activate(move |_, parameter| {
        let (Some(app), Some(index)) = (weak.upgrade(), parameter.and_then(glib::Variant::get::<i32>)) else { return };
        if app.state.borrow().page != Page::Usage {
            return;
        }
        let period = match index {
            0 => UsagePeriod::Day,
            2 => UsagePeriod::Month,
            3 => UsagePeriod::Quarter,
            _ => UsagePeriod::Week,
        };
        app.usage.set_period(&app, period);
    });
    app.window.add_action(&period);
    install_usage_keys(app);
    for (action, accel) in [
        ("win.nav-back", "<Control>bracketleft"),
        ("win.nav-forward", "<Control>bracketright"),
        ("win.preview-toggle", "<Control><Shift>j"),
        ("win.theme-select", "<Control><Alt>a"),
        ("win.stash", "<Control>s"),
        ("win.steer-queued", "<Control><Shift>Return"),
        ("win.new-thread-local", "<Control><Shift>n"),
        ("win.model-picker", "<Control><Shift>m"),
        ("win.composer-effort", "<Control><Shift>e"),
        ("win.composer-workspace", "<Control><Shift>x"),
        ("win.composer-branch", "<Control><Shift>g"),
        ("win.pr-copy-number", "<Control><Shift>k"),
        ("win.thread-copy-reference", "<Control><Shift>c"),
        ("win.snapshot-capture", "<Control><Alt><Shift>s"),
        ("win.usage-period(0)", "<Control><Shift>1"),
        ("win.usage-period(1)", "<Control><Shift>2"),
        ("win.usage-period(2)", "<Control><Shift>3"),
        ("win.usage-period(3)", "<Control><Shift>4"),
    ] {
        app.application.set_accels_for_action(action, &[accel]);
    }
    crate::keyboard::install(app);
}

fn pull_request(state: &State) -> Option<&local_studio_core::PullRequest> {
    let dir = state.workspace_dir()?;
    state.git.get(dir).and_then(|status| status.pull_request.as_ref())
}

fn steer_queued(app: &Rc<App>) {
    let (thread, queued) = {
        let state = app.state.borrow();
        let queued =
            state.queue.iter().find(|queued| !queued.steering && !queued.sending).map(|queued| queued.id.clone());
        (state.selected.clone(), queued)
    };
    match (thread, queued) {
        (Some(thread), Some(queued)) => app.core.run(|studio| studio.send_queued_now(thread, queued)),
        _ => app.composer.submit_steer(app),
    }
}

fn snapshot(app: &Rc<App>) {
    let (enabled, include_text, play_sound, flash) = {
        let state = app.state.borrow();
        let settings = &state.settings;
        (
            settings.snapshot_enabled,
            settings.snapshot_include_text,
            settings.snapshot_play_sound,
            settings.snapshot_flash,
        )
    };
    if !enabled {
        app.toast("Turn on SnapShots in Settings → Appearance to capture the window.");
        return;
    }
    let window = &app.window;
    let (width, height) = (window.width(), window.height());
    let paintable = gtk::WidgetPaintable::new(Some(window));
    let snapshot = gtk::Snapshot::new();
    paintable.snapshot(&snapshot, f64::from(width), f64::from(height));
    let (Some(node), Some(renderer)) = (snapshot.to_node(), window.renderer()) else { return };
    #[expect(clippy::cast_precision_loss, reason = "a window size is exact in f32")]
    let texture = renderer.render_texture(&node, Some(&graphene::Rect::new(0.0, 0.0, width as f32, height as f32)));
    app.composer.extras.attach_texture(&texture);
    if include_text {
        let text = app.timeline.visible_text();
        if !text.trim().is_empty() {
            app.composer.extras.add_context("SnapShot text", &text);
        }
    }
    if play_sound {
        crate::sound::play(crate::sound::Sound::Completion);
    }
    if flash {
        app.window.add_css_class("ls-flash");
        let flashed = app.window.clone();
        glib::timeout_add_local_once(std::time::Duration::from_millis(160), move || {
            flashed.remove_css_class("ls-flash");
        });
    }
    app.toast("SnapShot attached to the composer");
}
