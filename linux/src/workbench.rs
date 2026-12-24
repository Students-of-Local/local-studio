use std::path::PathBuf;
use std::rc::Rc;

use adw::prelude::*;
use gtk::glib;

use crate::app::App;
use crate::drawer::Layout;
use crate::panels::Surface;

type AppAction = fn(&Rc<App>);
type StringAction = fn(&Rc<App>, String);

pub fn install(app: &Rc<App>) {
    let plain: [(&str, AppAction); 12] = [
        ("terminal-new", |app| app.drawer.add(app, Layout::SideBySide)),
        ("terminal-split", |app| app.drawer.add(app, Layout::SideBySide)),
        ("terminal-split-vertical", |app| app.drawer.add(app, Layout::Stacked)),
        ("terminal-close", |app| app.drawer.close_focused(app)),
        ("close-tab", |app| {
            app.panel.close_active();
        }),
        ("panel-close-all", |app| app.panel.close_where(|_, _| false)),
        ("panel-copy-path", |app| {
            if let Some(path) = app.panel.files.current_path() {
                app.window.clipboard().set_text(&path);
            }
        }),
        ("go-to-file", |app| app.goto.present(app)),
        ("open-editor", |app| {
            let id = app.editors.favorite().map(|editor| editor.id);
            match id {
                Some(id) => open_in(app, id),
                None => app.toast("No editor found. Install VS Code, Zed or Cursor, or use the Files app."),
            }
        }),
        ("theme-import", crate::themes::pick_import),
        ("theme-editor", crate::themes::editor),
        ("appearance-cycle", |app| {
            crate::settings::change(app, |settings| {
                settings.theme = None;
                settings.color_scheme = match settings.color_scheme {
                    local_studio_core::ColorScheme::System => local_studio_core::ColorScheme::Light,
                    local_studio_core::ColorScheme::Light => local_studio_core::ColorScheme::Dark,
                    local_studio_core::ColorScheme::Dark => local_studio_core::ColorScheme::System,
                };
            });
        }),
    ];
    crate::actions::add_actions(app, &plain);
    let strings: [(&str, StringAction); 7] = [
        ("run-script", |app, id| {
            let project = {
                let state = app.state.borrow();
                let current = state.current_project();
                current
                    .filter(|project| state.scripts.get(*project).is_some_and(|list| list.iter().any(|s| s.id == id)))
                    .or_else(|| {
                        state
                            .scripts
                            .iter()
                            .find(|(_, list)| list.iter().any(|script| script.id == id))
                            .map(|(project, _)| project.as_str())
                    })
                    .map(str::to_owned)
            };
            match project {
                Some(project) => app.drawer.run_script(app, &project, &id),
                None => app.toast("That script isn't defined for this project."),
            }
        }),
        ("project-settings", |app, project| crate::project::present(app, &project)),
        ("panel-open", |app, name| with_surface(app, &name, App::open_surface)),
        ("panel-close", |app, name| with_surface(app, &name, |app, kind| app.panel.close_tab(kind))),
        ("panel-close-others", |app, kind| {
            let kind = Surface::parse(&kind);
            app.panel.close_where(|_, open| Some(open) == kind);
        }),
        ("panel-close-right", |app, kind| {
            let index = Surface::parse(&kind).and_then(|kind| app.panel.index_of(kind)).unwrap_or(usize::MAX);
            app.panel.close_where(|position, _| position <= index);
        }),
        ("open-in", |app, id| open_in(app, &id)),
    ];
    for (name, activate) in strings {
        crate::actions::add_string_action(app, name, activate);
    }
    for (action, accel) in [
        ("win.close-tab", "<Control>w"),
        ("win.go-to-file", "<Control>p"),
        ("win.open-editor", "<Control>o"),
        ("win.theme-editor", "<Control><Alt><Shift>t"),
        ("win.appearance-cycle", "<Control><Alt><Shift>a"),
    ] {
        app.application.set_accels_for_action(action, &[accel]);
    }
    install_launcher_keys(app);
}

fn install_launcher_keys(app: &Rc<App>) {
    let keys = gtk::EventControllerKey::new();
    let weak = Rc::downgrade(app);
    keys.connect_key_pressed(move |_, key, _, modifiers| {
        let Some(app) = weak.upgrade() else { return glib::Propagation::Proceed };
        if !modifiers.is_empty() || !app.panel.launcher_visible() || crate::keyboard::editing(&app).is_some() {
            return glib::Propagation::Proceed;
        }
        let Some(kind) = key.to_unicode().and_then(|letter| Surface::from_letter(letter.to_ascii_lowercase())) else {
            return glib::Propagation::Proceed;
        };
        app.open_surface(kind);
        glib::Propagation::Stop
    });
    app.window.add_controller(keys);
}

fn open_in(app: &Rc<App>, id: &str) {
    let Some(dir) = app.state.borrow().workspace_dir().map(str::to_owned) else {
        app.toast("Open a project thread first.");
        return;
    };
    match app.editors.open(id, &PathBuf::from(dir)) {
        Ok(name) => app.toast(&format!("Opened in {name}")),
        Err(error) => app.toast(&error.to_string()),
    }
}

fn with_surface(app: &Rc<App>, name: &str, act: fn(&Rc<App>, Surface)) {
    if let Some(kind) = Surface::parse(name) {
        act(app, kind);
    }
}
