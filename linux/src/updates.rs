use std::borrow::Cow;
use std::rc::Rc;

use adw::prelude::*;
use local_studio_core::{AppUpdate, ThreadStatus};
use serde::{Deserialize, Serialize};

use crate::app::App;
use crate::composer::ComposerDraft;
use crate::prefs;

pub const RESTART: u8 = 75;
const RESUME: &str = "resume";

#[derive(Serialize, Deserialize)]
pub struct Resume {
    thread: Option<String>,
    drafts: Vec<(Option<String>, String)>,
    pub local: bool,
}

impl Resume {
    pub fn load() -> Option<Self> {
        serde_json::from_str(&prefs::get(RESUME)?).ok()
    }
}

pub fn shown_in_sidebar(state: &AppUpdate) -> bool {
    !matches!(state, AppUpdate::Checking | AppUpdate::Current | AppUpdate::CheckFailed { .. })
}

pub fn status(state: &AppUpdate) -> Cow<'_, str> {
    match state {
        AppUpdate::Checking => "Checking for updates…".into(),
        AppUpdate::Current => "Up to date".into(),
        AppUpdate::Available { version } => format!("Version {version} is available").into(),
        AppUpdate::Downloading { version, percent } => format!("Downloading version {version}… {percent}%").into(),
        AppUpdate::Installing { version } => format!("Installing version {version}…").into(),
        AppUpdate::Installed { version } => format!("Version {version} is installed. Restart to use it.").into(),
        AppUpdate::CheckFailed { message } => format!("Could not check for updates: {message}").into(),
        AppUpdate::Failed { version, message } => format!("Version {version} was not installed: {message}").into(),
    }
}

pub fn render(button: &gtk::Button, state: &AppUpdate) {
    let (label, action): (Cow<'_, str>, Option<&str>) = match state {
        AppUpdate::Checking => ("Check for Updates".into(), None),
        AppUpdate::Current | AppUpdate::CheckFailed { .. } => ("Check for Updates".into(), Some("win.check-update")),
        AppUpdate::Available { .. } => ("Update".into(), Some("win.install-update")),
        AppUpdate::Failed { .. } => ("Retry Update".into(), Some("win.install-update")),
        AppUpdate::Downloading { percent, .. } => (format!("Updating… {percent}%").into(), None),
        AppUpdate::Installing { .. } => ("Updating…".into(), None),
        AppUpdate::Installed { .. } => ("Restart".into(), Some("win.restart-app")),
    };
    button.set_label(&label);
    button.set_action_name(action);
    button.set_sensitive(action.is_some());
    button.set_tooltip_text(Some(&status(state)));
}

fn interrupted(app: &App) -> String {
    let state = app.state.borrow();
    let mut lost = String::new();
    if app.drawer.running() > 0 {
        lost.push_str("Open terminals close. ");
    }
    if app.composer.extras.has_attachments() || state.composers.values().any(|draft| !draft.attached.is_empty()) {
        lost.push_str("What is attached to an unsent message is removed. ");
    }
    if state.setup.values().any(|setup| !setup.done && setup.error.is_none()) {
        lost.push_str("The worktree being set up stops. ");
    }
    if !state.pending.is_empty() || !state.starting.is_empty() {
        lost.push_str("A message is still being sent and may be lost. ");
    }
    let mut working = state.threads.iter().filter(|row| row.status == ThreadStatus::Working);
    if working.any(|row| state.engines.iter().any(|engine| row.provider.as_deref() == Some(engine.provider.as_str()))) {
        lost.push_str(
            "A working thread uses a model from the Local page, which pauses for a few seconds, and may stop. ",
        );
    }
    lost
}

pub fn restart_if_idle(app: &Rc<App>) {
    if interrupted(app).is_empty() {
        restart(app);
    }
}

pub fn confirm_restart(app: &Rc<App>) {
    let lost = interrupted(app);
    if lost.is_empty() {
        return restart(app);
    }
    let dialog = adw::AlertDialog::new(
        Some("Restart Local Studio?"),
        Some(&format!("{lost}Other threads that are working keep working.")),
    );
    dialog.add_responses(&[("cancel", "Cancel"), ("restart", "Restart")]);
    dialog.set_response_appearance("restart", adw::ResponseAppearance::Suggested);
    dialog.set_close_response("cancel");
    let weak = Rc::downgrade(app);
    dialog.connect_response(Some("restart"), move |_, _| {
        if let Some(app) = weak.upgrade() {
            restart(&app);
        }
    });
    dialog.present(Some(&app.window));
}

fn restart(app: &Rc<App>) {
    let resume = {
        let mut state = app.state.borrow_mut();
        let left = std::mem::take(&mut state.composers).into_iter().map(|(thread, draft)| (thread, draft.text));
        let open = (state.selected.clone(), app.composer.text());
        Resume {
            drafts: left.chain([open]).filter(|(_, text)| !text.is_empty()).collect(),
            thread: state.selected.clone(),
            local: !state.engines.is_empty(),
        }
    };
    if let Ok(resume) = serde_json::to_string(&resume) {
        prefs::set(RESUME, &resume);
    }
    app.restarting.set(true);
    app.application.quit();
}

pub fn resume(app: &Rc<App>) {
    let ready =
        app.resume.borrow().as_ref().is_some_and(|resume| {
            resume.thread.as_deref().is_none_or(|thread| app.state.borrow().row(thread).is_some())
        });
    if !ready {
        return;
    }
    let Some(Resume { thread, drafts, .. }) = app.resume.take() else { return };
    prefs::set(RESUME, "");
    let untouched = app.state.borrow().selected.is_none() && app.composer.text().is_empty();
    for (thread, text) in drafts {
        app.give_back(thread, ComposerDraft { text, ..ComposerDraft::default() });
    }
    if untouched && thread.is_some() {
        app.select_thread(thread);
    }
}
