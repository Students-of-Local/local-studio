use std::cell::Cell;
use std::rc::Rc;

use adw::prelude::*;
use gtk::{gdk, gio, glib};
use local_studio_core::{Shelf, ThreadStatus};

use crate::app::App;
use crate::format;
use crate::panels::Surface;
use crate::state::{Page, State};

#[derive(Clone, Copy)]
enum Snooze {
    Hour,
    Evening,
    Tomorrow,
    Week,
}

const SNOOZES: [(Snooze, &str, &str); 4] = [
    (Snooze::Hour, "thread-snooze-hour", "For 1 hour"),
    (Snooze::Evening, "thread-snooze-evening", "Until this evening"),
    (Snooze::Tomorrow, "thread-snooze-tomorrow", "Until tomorrow morning"),
    (Snooze::Week, "thread-snooze-week", "Until next week"),
];

type AppAction = fn(&Rc<App>);
type ThreadAction = fn(&Rc<App>, String);

pub fn install(app: &Rc<App>) {
    install_window(app);
    install_threads(app);
    install_global(app);
    crate::commands::install(app);
    crate::workbench::install(app);
    crate::bindings::install(app);
    crate::flows::install(app);
    add_string_action(app, "copy-text", |app, text| {
        app.window.clipboard().set_text(&text);
        app.toast("Copied");
    });
}

fn install_window(app: &Rc<App>) {
    let plain: [(&str, AppAction); 10] = [
        ("new-thread", |app| app.new_thread(None)),
        ("new-thread-without-project", |app| {
            app.new_thread(None);
            app.state.borrow_mut().draft_project = None;
            app.render(crate::app::Dirty::all());
        }),
        ("add-project", |app| app.add_project()),
        ("toggle-sidebar", |app| app.split.set_show_sidebar(!app.split.shows_sidebar())),
        ("settings", |app| app.open_settings(None)),
        ("usage", |app| app.open_page(Page::Usage)),
        ("local", |app| app.open_page(Page::Local)),
        ("toggle-terminal", |app| app.drawer.toggle(app)),
        ("toggle-diff", |app| app.panel.toggle(Surface::Diff)),
        ("search", |app| {
            app.split.set_show_sidebar(true);
            app.sidebar.focus_search();
        }),
    ];
    add_actions(app, &plain);
}

pub fn add_actions(app: &Rc<App>, actions: &[(&str, AppAction)]) {
    for &(name, activate) in actions {
        let action = gio::SimpleAction::new(name, None);
        let weak = Rc::downgrade(app);
        action.connect_activate(move |_, _| {
            if let Some(app) = weak.upgrade() {
                activate(&app);
            }
        });
        app.window.add_action(&action);
    }
}

fn install_threads(app: &Rc<App>) {
    let threaded: [(&str, ThreadAction); 13] = [
        ("thread-open", |app, id| app.select_thread(Some(id))),
        ("thread-pin", |app, id| {
            let (pinned, confirm) = {
                let state = app.state.borrow();
                (state.row(&id).is_some_and(|row| row.pinned), state.settings.confirm_unpin)
            };
            if pinned && confirm {
                confirm_action(
                    app,
                    "Unpin Thread?",
                    "It moves back to the Active shelf.",
                    "Unpin",
                    adw::ResponseAppearance::Suggested,
                    move |app| {
                        let id = id.clone();
                        app.core.run(|studio| studio.set_pinned(id, false));
                    },
                );
                return;
            }
            let text = if pinned { "Thread unpinned" } else { "Thread pinned" };
            set_undoable(app, id, text, local_studio_core::Studio::set_pinned, !pinned, pinned);
        }),
        ("thread-settle", |app, id| {
            let settled = app.shelf_of(&id) == Some(Shelf::Settled);
            let text = if settled { "Thread un-settled" } else { "Thread settled" };
            set_undoable(app, id, text, local_studio_core::Studio::set_settled, !settled, settled);
        }),
        ("thread-wake", |app, id| app.core.run(|studio| studio.snooze(id, None))),
        ("thread-unread", |app, id| {
            let unread = app.state.borrow().row(&id).is_some_and(|row| row.unread);
            app.core.run(|studio| studio.mark_unread(id, !unread));
        }),
        ("thread-rename", rename),
        ("thread-archive", archive),
        ("thread-unarchive", |app, id| app.core.run(|studio| studio.set_archived(id, false))),
        ("thread-delete", delete),
        ("thread-fork", |app, id| app.core.run(|studio| studio.fork_thread(id))),
        ("thread-compact", |app, id| app.core.run(|studio| studio.compact(id))),
        ("thread-copy-id", |app, id| app.window.clipboard().set_text(&id)),
        ("thread-filter", |app, id| {
            let project = app.state.borrow().row(&id).and_then(|row| row.project.clone());
            let mut state = app.state.borrow_mut();
            state.filter = project.filter(|candidate| state.filter.as_ref() != Some(candidate));
            drop(state);
            app.render(crate::app::Dirty { sidebar: true, ..crate::app::Dirty::default() });
        }),
    ];
    for (name, activate) in threaded {
        add_string_action(app, name, activate);
    }
    for (preset, name, _) in SNOOZES {
        add_string_action(app, name, move |app, id| {
            let until = snooze_until(preset);
            set_undoable(app, id, "Thread snoozed", local_studio_core::Studio::snooze, Some(until), None);
        });
    }
    add_string_action(app, "project-new-thread", |app, project| app.new_thread(Some(project)));
    add_string_action(app, "project-remove", |app, project| app.core.run(|studio| studio.remove_project(project)));
}

fn install_global(app: &Rc<App>) {
    let extra: [(&str, AppAction); 5] = [
        ("git-commit", crate::commit::present),
        ("git-push", |app| crate::commands::git(app, "Pushing…", local_studio_core::Studio::push)),
        ("git-pr", create_pull_request),
        ("git-view-pr", view_pull_request),
        ("palette", crate::palette::open),
    ];
    add_actions(app, &extra);
    app.application.add_action(&quick_chat(app));
    app.application.add_action(&value_action::<String>(app, "open-thread", |app, id| {
        app.window.present();
        app.select_thread(Some(id));
    }));
    app.application.add_action(&value_action::<String>(app, "thread-stop", |app, id| {
        app.core.run(|studio| studio.abort(id));
    }));

    for (action, accels) in [
        ("win.new-thread", &["<Control>n"][..]),
        ("win.new-thread-without-project", &["<Control><Alt>n"][..]),
        ("win.toggle-sidebar", &["<Control>b"][..]),
        ("win.settings", &["<Control>comma"][..]),
        ("win.usage", &["<Control>u"][..]),
        ("win.toggle-terminal", &["<Control>j"][..]),
        ("win.toggle-diff", &["<Control>d"][..]),
        ("win.search", &["<Control>f"][..]),
        ("win.palette", &["<Control>k"][..]),
    ] {
        app.application.set_accels_for_action(action, accels);
    }
}

struct ChatReturn {
    presented: bool,
    focus: Option<glib::WeakRef<gtk::Widget>>,
    state: gdk::ToplevelState,
}

impl ChatReturn {
    fn restore(&self, window: &adw::ApplicationWindow, surface: &gdk::Toplevel) {
        let focus = self
            .focus
            .as_ref()
            .and_then(glib::WeakRef::upgrade)
            .filter(|widget| widget.is_mapped() && widget.is_sensitive() && widget.is_ancestor(window));
        gtk::prelude::GtkWindowExt::set_focus(window, focus.as_ref());
        if self.state.contains(gdk::ToplevelState::MINIMIZED) {
            window.minimize();
        } else if !self.state.contains(gdk::ToplevelState::FOCUSED) {
            surface.lower();
        }
    }
}

fn quick_chat(app: &Rc<App>) -> gio::SimpleAction {
    let action = gio::SimpleAction::new("quick-chat", None);
    let weak = Rc::downgrade(app);
    let previous = Rc::new(Cell::<Option<ChatReturn>>::default());
    let activation = Rc::clone(&previous);
    app.window.connect_is_active_notify(move |window| {
        if !window.is_active() {
            return;
        }
        if let Some(mut saved) = activation.take() {
            saved.presented = true;
            activation.set(Some(saved));
        }
    });
    action.connect_activate(move |_, _| {
        let Some(app) = weak.upgrade() else { return };
        let window = &app.window;
        if window.visible_dialog().is_some() || app.file_dialogs.get() != 0 {
            return;
        }
        let Some(surface) = window.surface().and_downcast::<gdk::Toplevel>() else { return };
        let pending = previous.take();
        if let Some(saved) = pending.as_ref().filter(|saved| saved.presented) {
            return saved.restore(window, &surface);
        }
        let view = app.composer.view();
        if app.state.borrow().page != Page::Thread
            || (app.split.is_collapsed() && app.split.shows_sidebar())
            || !view.is_mapped()
            || !view.is_sensitive()
            || !view.is_editable()
        {
            previous.set(pending);
            return;
        }
        let focus = gtk::prelude::GtkWindowExt::focus(window).map(|widget| widget.downgrade());
        let state = surface.state();
        if view.grab_focus() {
            previous.set(Some(pending.unwrap_or(ChatReturn { presented: window.is_active(), focus, state })));
            window.present();
        } else {
            previous.set(pending);
        }
    });
    action
}

fn create_pull_request(app: &Rc<App>) {
    let state = app.state.borrow();
    let Some(dir) = state.workspace_dir().map(str::to_owned) else { return };
    let title = state.info.as_ref().map_or("", |info| info.title.as_str());
    let entry = gtk::Entry::builder().text(title).placeholder_text("Title").activates_default(true).build();
    drop(state);
    let dialog = adw::AlertDialog::new(Some("Create Pull Request"), Some("The branch is pushed first when needed."));
    let fields = gtk::Box::new(gtk::Orientation::Vertical, 8);
    let draft = gtk::CheckButton::with_label("Open as draft");
    fields.append(&entry);
    fields.append(&draft);
    dialog.set_extra_child(Some(&fields));
    ask_text(app, &dialog, entry, "create", "Create", move |app, title| {
        let (request, dir, draft) = (app.core.request(), dir.clone(), draft.is_active());
        app.toast("Creating pull request…");
        app.core.run(|studio| studio.create_pull_request(request, dir, title, String::new(), draft));
    });
}

pub fn ask_text(
    app: &Rc<App>,
    dialog: &adw::AlertDialog,
    entry: impl IsA<gtk::Editable>,
    response: &str,
    verb: &str,
    accept: impl Fn(&Rc<App>, String) + 'static,
) {
    dialog.add_responses(&[("cancel", "Cancel"), (response, verb)]);
    dialog.set_response_appearance(response, adw::ResponseAppearance::Suggested);
    dialog.set_default_response(Some(response));
    dialog.set_close_response("cancel");
    let weak = Rc::downgrade(app);
    dialog.connect_response(Some(response), move |_, _| {
        let Some(app) = weak.upgrade() else { return };
        let title = entry.text().trim().to_string();
        if !title.is_empty() {
            accept(&app, title);
        }
    });
    dialog.present(Some(&app.window));
}

fn view_pull_request(app: &Rc<App>) {
    let state = app.state.borrow();
    if let Some(pull) = state.pull_request() {
        gtk::UriLauncher::new(&pull.url).launch(Some(&app.window), None::<&gio::Cancellable>, |_| {});
    }
}

pub fn add_string_action(app: &Rc<App>, name: &str, activate: impl Fn(&Rc<App>, String) + 'static) {
    app.window.add_action(&value_action::<String>(app, name, activate));
}

pub fn value_action<T: FromVariant>(
    app: &Rc<App>,
    name: &str,
    activate: impl Fn(&Rc<App>, T) + 'static,
) -> gio::SimpleAction {
    let action = gio::SimpleAction::new(name, Some(&T::static_variant_type()));
    let weak = Rc::downgrade(app);
    action.connect_activate(move |_, parameter| {
        let (Some(app), Some(value)) = (weak.upgrade(), parameter.and_then(glib::Variant::get::<T>)) else {
            return;
        };
        activate(&app, value);
    });
    action
}

pub fn thread_menu(state: &State, id: &str) -> gio::Menu {
    let row = state.row(id);
    let pinned = row.is_some_and(|row| row.pinned);
    let settled = row.is_some_and(|row| row.shelf == Shelf::Settled);
    let snoozed = row.is_some_and(|row| row.shelf == Shelf::Snoozed);
    let unread = row.is_some_and(|row| row.unread);
    let archived = row.is_some_and(|row| row.archived);
    let project = row.and_then(|row| row.project.as_deref());
    let filtering = state.filter.as_deref() == project;
    let project_name = state.project_name(project);
    let menu = gio::Menu::new();
    let target = id.to_variant();
    let item = |section: &gio::Menu, label: &str, action: &str| {
        let item = gio::MenuItem::new(Some(label), None);
        item.set_action_and_target_value(Some(&format!("win.{action}")), Some(&target));
        section.append_item(&item);
    };
    let first = gio::Menu::new();
    item(&first, if pinned { "Unpin Thread" } else { "Pin Thread" }, "thread-pin");
    item(&first, if settled { "Un-settle Thread" } else { "Settle Thread" }, "thread-settle");
    if snoozed {
        item(&first, "Wake Thread", "thread-wake");
    } else {
        let snooze = gio::Menu::new();
        for (_, action, label) in SNOOZES {
            item(&snooze, label, action);
        }
        item(&snooze, "Custom…", "thread-snooze-custom");
        first.append_submenu(Some("Snooze"), &snooze);
    }
    if pinned {
        item(&first, "Move Up", "thread-move-up");
        item(&first, "Move Down", "thread-move-down");
    }
    let auto = gio::Menu::new();
    let auto_settle = row.is_none_or(|row| row.auto_settle);
    let (enabled, disabled) = if auto_settle { ("Enabled ✓", "Disabled") } else { ("Enabled", "Disabled ✓") };
    item(&auto, enabled, "thread-auto-settle-on");
    item(&auto, disabled, "thread-auto-settle-off");
    first.append_submenu(Some("Auto-settle"), &auto);
    menu.append_section(None, &first);
    let second = gio::Menu::new();
    item(&second, "Rename Thread…", "thread-rename");
    item(&second, "Regenerate Title", "thread-regenerate-title");
    item(&second, if unread { "Mark as Read" } else { "Mark Unread" }, "thread-unread");
    item(&second, "Fork Thread", "thread-fork");
    let branch = row.and_then(|row| row.branch.as_deref());
    if let Some(branch) = branch {
        item(&second, &format!("New Thread on {branch}"), "thread-new-on-branch");
    }
    item(&second, "Restart Agent Session", "thread-restart");
    if let Some(name) = project_name {
        if filtering {
            item(&second, "Show All Projects", "thread-filter");
        } else {
            item(&second, &format!("Filter by {name}"), "thread-filter");
        }
    }
    let copy = gio::Menu::new();
    item(&copy, "Thread ID", "thread-copy-id");
    let path = row.and_then(|row| row.worktree.as_deref()).or(project);
    for (label, value) in [("Path", path), ("Branch", branch)] {
        if let Some(value) = value {
            let entry = gio::MenuItem::new(Some(label), None);
            entry.set_action_and_target_value(Some("win.copy-text"), Some(&value.to_variant()));
            copy.append_item(&entry);
        }
    }
    second.append_submenu(Some("Copy"), &copy);
    if let Some(project) = project {
        let entry = gio::MenuItem::new(Some("Project Settings…"), None);
        entry.set_action_and_target_value(Some("win.project-settings"), Some(&project.to_variant()));
        second.append_item(&entry);
    }
    menu.append_section(None, &second);
    let third = gio::Menu::new();
    if archived {
        item(&third, "Unarchive Thread", "thread-unarchive");
    } else {
        item(&third, "Archive Thread", "thread-archive");
    }
    item(&third, "Delete Thread…", "thread-delete");
    menu.append_section(None, &third);
    menu
}

pub fn draft_menu(state: &State) -> gio::Menu {
    let menu = gio::Menu::new();
    let projects = gio::Menu::new();
    for project in &state.projects {
        let item = gio::MenuItem::new(Some(&project.name), None);
        item.set_action_and_target_value(Some("win.project-new-thread"), Some(&project.id.to_variant()));
        projects.append_item(&item);
    }
    menu.append_section(Some("Start in"), &projects);
    let other = gio::Menu::new();
    other.append(Some("No Project"), Some("win.new-thread-without-project"));
    other.append(Some("Add Project…"), Some("win.add-project"));
    menu.append_section(None, &other);
    menu
}

pub fn popup_menu(parent: &impl IsA<gtk::Widget>, model: &gio::Menu, x: f64, y: f64) {
    let popover = gtk::PopoverMenu::from_model(Some(model));
    popover.set_parent(parent);
    popover.set_has_arrow(false);
    popover.set_halign(gtk::Align::Start);
    #[expect(clippy::cast_possible_truncation, reason = "a pointer position fits a pixel rectangle")]
    popover.set_pointing_to(Some(&gdk::Rectangle::new(x as i32, y as i32, 1, 1)));
    popover.connect_closed(|popover| {
        let popover = popover.clone();
        glib::idle_add_local_once(move || popover.unparent());
    });
    popover.popup();
}

fn rename(app: &Rc<App>, id: String) {
    let entry = {
        let state = app.state.borrow();
        let title = state.row(&id).map_or("", |row| row.title.as_str());
        gtk::Entry::builder().text(title).activates_default(true).build()
    };
    let dialog = adw::AlertDialog::new(Some("Rename Thread"), None);
    dialog.set_extra_child(Some(&entry));
    ask_text(app, &dialog, entry, "rename", "Rename", move |app, title| {
        let id = id.clone();
        app.core.run(|studio| studio.rename_thread(id, title));
    });
}

fn archive(app: &Rc<App>, id: String) {
    let confirm = app.state.borrow().settings.confirm_archive;
    if !confirm {
        archive_now(app, id);
        return;
    }
    confirm_archive(app, id);
}

pub fn confirm_archive(app: &Rc<App>, id: String) {
    confirm_action(
        app,
        "Archive Thread?",
        "You can restore it from Settings → Archive.",
        "Archive",
        adw::ResponseAppearance::Suggested,
        move |app| archive_now(app, id.clone()),
    );
}

fn archive_now(app: &Rc<App>, id: String) {
    set_undoable(app, id, "Thread archived", local_studio_core::Studio::set_archived, true, false);
}

fn set_undoable<T: Copy + 'static>(
    app: &Rc<App>,
    id: String,
    text: &str,
    set: fn(&local_studio_core::Studio, String, T),
    value: T,
    undo: T,
) {
    app.core.run(|studio| set(studio, id.clone(), value));
    undoable(app, text, move |app| {
        let id = id.clone();
        app.core.run(|studio| set(studio, id, undo));
    });
}

pub fn undoable(app: &Rc<App>, text: &str, undo: impl Fn(&Rc<App>) + 'static) {
    let undo: crate::app::Hook = Rc::new(undo);
    app.undo.replace(Some(Rc::clone(&undo)));
    let toast = adw::Toast::builder().title(text).button_label("Undo").timeout(5).build();
    let weak = Rc::downgrade(app);
    toast.connect_button_clicked(move |_| {
        if let Some(app) = weak.upgrade() {
            app.undo.replace(None);
            undo(&app);
        }
    });
    app.toasts.add_toast(toast);
}

fn delete(app: &Rc<App>, id: String) {
    let state = app.state.borrow();
    let confirm = state.settings.confirm_delete;
    let row = state.row(&id);
    let title = row.map_or("", |row| row.title.as_str());
    let running = row.is_some_and(|row| matches!(row.status, ThreadStatus::Working));
    if !confirm && !running {
        drop(state);
        app.core.run(|studio| studio.delete_thread(id));
        app.list_archived();
        return;
    }
    let (heading, body, verb) = if running {
        (
            "Stop and Delete Thread?",
            format!("“{title}” is running. It will be stopped, then it and its history will be deleted permanently."),
            "Stop and Delete",
        )
    } else {
        ("Delete Thread?", format!("“{title}” and its history will be deleted permanently."), "Delete")
    };
    drop(state);
    confirm_action(app, heading, &body, verb, adw::ResponseAppearance::Destructive, move |app| {
        let id = id.clone();
        app.core.run(|studio| studio.delete_thread(id));
        app.list_archived();
    });
}

pub fn confirm_action(
    app: &Rc<App>,
    heading: &str,
    body: &str,
    verb: &str,
    appearance: adw::ResponseAppearance,
    accept: impl Fn(&Rc<App>) + 'static,
) {
    let dialog = adw::AlertDialog::new(Some(heading), Some(&format::escape(body)));
    dialog.add_responses(&[("cancel", "Cancel"), ("accept", verb)]);
    dialog.set_response_appearance("accept", appearance);
    dialog.set_close_response("cancel");
    let weak = Rc::downgrade(app);
    dialog.connect_response(Some("accept"), move |_, _| {
        if let Some(app) = weak.upgrade() {
            accept(&app);
        }
    });
    dialog.present(Some(&app.window));
}

fn snooze_until(preset: Snooze) -> i64 {
    let now = format::now_ms();
    let Ok(local) = glib::DateTime::now_local() else {
        return now + 3_600_000;
    };
    let at = |date: &glib::DateTime, hour: i32| {
        glib::DateTime::from_local(date.year(), date.month(), date.day_of_month(), hour, 0, 0.0)
            .map_or(now + 3_600_000, |time| time.to_unix() * 1000)
    };
    match preset {
        Snooze::Hour => now + 3_600_000,
        Snooze::Evening => {
            let evening = at(&local, 18);
            if evening > now + 600_000 {
                evening
            } else {
                now + 3 * 3_600_000
            }
        }
        Snooze::Tomorrow => local.add_days(1).map_or(now + 86_400_000, |tomorrow| at(&tomorrow, 9)),
        Snooze::Week => {
            let days = 8 - local.day_of_week();
            local.add_days(days).map_or(now + 7 * 86_400_000, |monday| at(&monday, 9))
        }
    }
}
