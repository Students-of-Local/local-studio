use std::borrow::Cow;
use std::cell::RefCell;
use std::fmt::Write as _;
use std::rc::{Rc, Weak};

use adw::prelude::*;
use local_studio_core::{
    ChatWidth, ColorScheme, DiffColors, DiffLayout, FollowUpBehavior, KernelState, LinkTarget, MergeMethod,
    ModelOption, NewThreadWorkspace, NotificationMode, QuitConfirmation, ResponseStreaming, SendShortcut, Settings,
    TimeFormat, WritingStyle,
};

use crate::app::App;
use crate::format;
use crate::icons;
use crate::state::{Page, State};

const CLEANUP_DAYS: [Option<u32>; 6] = [None, Some(1), Some(3), Some(7), Some(14), Some(30)];

#[derive(Clone)]
pub struct SettingsDialog {
    inner: Rc<Inner>,
}

struct Inner {
    dialog: adw::PreferencesDialog,
    providers_page: adw::PreferencesPage,
    providers: RefCell<Vec<adw::PreferencesGroup>>,
    providers_shown: RefCell<String>,
    keys_page: adw::PreferencesPage,
    keys: RefCell<Vec<adw::PreferencesGroup>>,
    archive_page: adw::PreferencesPage,
    archive: RefCell<Vec<adw::PreferencesGroup>>,
    fleet: crate::fleet::Fleet,
    kernel: adw::ActionRow,
    kernel_button: gtk::Button,
    computer: adw::SwitchRow,
}

impl SettingsDialog {
    pub fn new(app: &Rc<App>) -> Self {
        let dialog = adw::PreferencesDialog::builder().content_width(900).content_height(720).build();
        dialog.set_search_enabled(true);
        let weak = Rc::downgrade(app);
        let state = app.state.borrow();
        let (general, computer) = general_page(&weak, &state);
        let diagnostics = group(&general, "Diagnostics");
        let kernel_button =
            gtk::Button::builder().action_name("win.install-kernel").valign(gtk::Align::Center).visible(false).build();
        let kernel = adw::ActionRow::builder().title("Python kernel").subtitle_selectable(true).build();
        kernel.add_suffix(&kernel_button);
        diagnostics.add(&kernel);
        dialog.add(&general);
        dialog.add(&appearance_page(&weak));
        let keys_page = page("keybindings", "Keybindings", icons::KEYBOARD);
        dialog.add(&keys_page);
        let providers_page = page("providers", "Providers", icons::PROVIDERS);
        dialog.add(&providers_page);
        dialog.add(&source_control_page(&weak, &state));
        dialog.add(&storage_page(&weak));
        let fleet = crate::fleet::Fleet::new(&weak);
        fleet.render(&state);
        dialog.add(&local_page(&weak, &fleet));
        let archive_page = page("archive", "Archive", icons::ARCHIVE);
        dialog.add(&archive_page);
        drop(state);
        let settings = Self {
            inner: Rc::new(Inner {
                dialog,
                providers_page,
                providers: RefCell::new(Vec::new()),
                providers_shown: RefCell::new(String::new()),
                keys_page,
                keys: RefCell::new(Vec::new()),
                archive_page,
                archive: RefCell::new(Vec::new()),
                fleet,
                kernel,
                kernel_button,
                computer,
            }),
        };
        settings.refresh(app);
        let weak = Rc::downgrade(app);
        settings.inner.dialog.connect_closed(move |_| {
            if let Some(app) = weak.upgrade() {
                app.settings.replace(None);
            }
        });
        settings
    }

    pub fn show_page(&self, name: &str) {
        self.inner.dialog.set_visible_page_name(name);
    }

    pub fn close(&self) {
        self.inner.dialog.close();
    }

    pub fn render_local(&self, state: &State) {
        self.inner.fleet.render(state);
    }

    pub fn present(&self, app: &App) {
        self.inner.dialog.present(Some(&app.window));
    }

    pub fn refresh(&self, app: &Rc<App>) {
        let state = app.state.borrow();
        let weak = Rc::downgrade(app);
        self.refresh_providers(&weak, &state);
        self.refresh_keys(&weak, &state);
        self.refresh_archive(&state);
        self.refresh_kernel(&state);
        self.refresh_computer(&state);
    }

    fn refresh_computer(&self, state: &State) {
        self.inner.computer.set_sensitive(state.computer_switch.is_some());
        self.inner.computer.set_active(state.computer_switch == Some(true));
    }

    fn refresh_kernel(&self, state: &State) {
        let (subtitle, button) = match &state.kernel {
            Some(KernelState::Installed { python }) => (Cow::Owned(format!("Installed · {python}")), None),
            Some(KernelState::Installing { detail }) => {
                (Cow::Owned(format!("Installing… {}", detail.as_deref().unwrap_or_default())), None)
            }
            Some(KernelState::Missing) => (Cow::Borrowed("Not installed"), Some("Install")),
            Some(KernelState::Failed { message }) => (Cow::Owned(format!("Install failed: {message}")), Some("Retry")),
            Some(KernelState::Unavailable { reason }) => (Cow::Borrowed(reason.as_str()), Some("Retry")),
            Some(KernelState::Checking) | None => (Cow::Borrowed("Checking…"), None),
        };
        self.inner.kernel.set_subtitle(&format::escape(subtitle.trim()));
        self.inner.kernel_button.set_visible(button.is_some());
        if let Some(label) = button {
            self.inner.kernel_button.set_label(label);
        }
    }

    fn refresh_providers(&self, app: &Weak<App>, state: &State) {
        let shown = format!(
            "{:?}{:?}{:?}{:?}{:?}{:?}{:?}{:?}{}",
            state.providers,
            state.engines,
            state.provider_errors,
            state.provider_error,
            state.provider_pending,
            state.models,
            state.favorites,
            state.hidden,
            state.daemon.as_ref().map(|daemon| daemon.socket.as_str()).unwrap_or_default()
        );
        if *self.inner.providers_shown.borrow() == shown && !self.inner.providers.borrow().is_empty() {
            return;
        }
        self.inner.providers_shown.replace(shown);
        for group in self.inner.providers.take() {
            self.inner.providers_page.remove(&group);
        }
        let mut groups = crate::providers::groups(app, state);
        let group = adw::PreferencesGroup::builder()
            .title("Models")
            .description("Star models to pin them to the top of the model picker; hide models you never use to keep them out of it.")
            .build();
        let refresh = gtk::Button::builder().label("Refresh Providers").valign(gtk::Align::Center).build();
        refresh.add_css_class("flat");
        let weak = Weak::clone(app);
        refresh.connect_clicked(move |_| {
            if let Some(app) = weak.upgrade() {
                app.core.run(local_studio_core::Studio::load_providers);
            }
        });
        group.set_header_suffix(Some(&refresh));
        if let Some(daemon) = &state.daemon {
            let mut subtitle = String::new();
            if let Some(version) = &daemon.version {
                write!(subtitle, "Version {version} · ").ok();
            }
            if let Some(pid) = daemon.pid {
                write!(subtitle, "Supervisor PID {pid} · ").ok();
            }
            subtitle.push_str(&daemon.socket);
            let row = adw::ActionRow::builder()
                .title("Eukhe daemon")
                .subtitle(format::escape(&subtitle))
                .subtitle_selectable(true)
                .build();
            let dot = gtk::Box::new(gtk::Orientation::Horizontal, 0);
            dot.add_css_class("ls-dot");
            dot.add_css_class("serving");
            dot.set_valign(gtk::Align::Center);
            row.add_prefix(&dot);
            group.add(&row);
        }
        let mut usable =
            state.providers.iter().filter(|provider| provider.configured && provider.model_count > 0).peekable();
        if usable.peek().is_none() {
            group.add(
                &adw::ActionRow::builder()
                    .title(if state.providers_loaded {
                        "No provider is configured yet."
                    } else {
                        "Loading providers…"
                    })
                    .build(),
            );
        }
        for provider in usable {
            let hidden = state.hidden.iter().filter(|key| key.provider == provider.id).count();
            let count = if provider.model_count == 1 {
                Cow::Borrowed("1 model")
            } else {
                Cow::Owned(format!("{} models", provider.model_count))
            };
            let subtitle = if hidden > 0 { Cow::Owned(format!("{count} · {hidden} hidden")) } else { count };
            let row = adw::ExpanderRow::builder().title(format::escape(&provider.name)).subtitle(&*subtitle).build();
            let mut models = state.models.iter().filter(|model| model.provider == provider.id).peekable();
            if models.peek().is_none() {
                row.add_row(&adw::ActionRow::builder().title("No models in the catalog.").build());
            }
            for model in models {
                row.add_row(&model_row(app, state, model));
            }
            group.add(&row);
        }
        groups.push(group);
        groups.push(crate::providers::signin_group());
        for group in &groups {
            self.inner.providers_page.add(group);
        }
        self.inner.providers.replace(groups);
    }

    fn refresh_keys(&self, app: &Weak<App>, state: &State) {
        for group in self.inner.keys.take() {
            self.inner.keys_page.remove(&group);
        }
        let group = adw::PreferencesGroup::builder()
            .title("Keyboard shortcuts")
            .description("Shortcuts use Ctrl where the macOS app uses ⌘.")
            .build();
        for binding in &state.keybindings {
            let row = adw::ActionRow::builder().title(format::escape(&binding.title)).build();
            if let Some(when) = &binding.when {
                row.set_subtitle(&format::escape(when));
            }
            match &binding.shortcut {
                Some(shortcut) => {
                    let label = gtk::Label::new(Some(&format::shortcut_label(shortcut)));
                    label.add_css_class("ls-pill");
                    label.add_css_class("ls-mono");
                    label.set_valign(gtk::Align::Center);
                    row.add_suffix(&label);
                }
                None => row.add_suffix(&dim("Unbound")),
            }
            let customized = binding.shortcut != binding.default_shortcut;
            let record = icons::flat(icons::KEYBOARD, &format!("Record Shortcut for {}", binding.title));
            record.set_valign(gtk::Align::Center);
            let weak = Weak::clone(app);
            let (command, title) = (binding.command.clone(), binding.title.clone());
            record.connect_clicked(move |_| {
                if let Some(app) = weak.upgrade() {
                    crate::commands::record_shortcut(&app, command.clone(), &title);
                }
            });
            row.add_suffix(&record);
            let button = icons::flat(
                if customized { icons::RESET } else { icons::CLOSE },
                &if customized {
                    format!("Reset {} to Default", binding.title)
                } else {
                    format!("Remove Shortcut for {}", binding.title)
                },
            );
            button.set_valign(gtk::Align::Center);
            button.set_sensitive(customized || binding.shortcut.is_some());
            let weak = Weak::clone(app);
            let command = binding.command.clone();
            let next = if customized { binding.default_shortcut.clone() } else { None };
            button.connect_clicked(move |_| {
                if let Some(app) = weak.upgrade() {
                    let (command, next) = (command.clone(), next.clone());
                    app.core.run(|studio| studio.set_keybinding(command, next));
                }
            });
            row.add_suffix(&button);
            group.add(&row);
        }
        if state.keybindings.is_empty() {
            group.add(&adw::ActionRow::builder().title("Keybindings load with the core").build());
        }
        self.inner.keys_page.add(&group);
        self.inner.keys.replace(vec![group]);
    }

    fn refresh_archive(&self, state: &State) {
        for group in self.inner.archive.take() {
            self.inner.archive_page.remove(&group);
        }
        let mut stored: Vec<adw::PreferencesGroup> = Vec::new();
        let mut projects: Vec<Option<&str>> = Vec::new();
        for row in &state.archived {
            if !projects.contains(&row.project.as_deref()) {
                projects.push(row.project.as_deref());
            }
        }
        for project in projects {
            let title = state.project_name(project).unwrap_or(Cow::Borrowed("No project"));
            let group = adw::PreferencesGroup::builder().title(format::escape(&title)).build();
            for thread in state.archived.iter().filter(|row| row.project.as_deref() == project) {
                let row = adw::ActionRow::builder()
                    .title(format::escape(if thread.title.is_empty() { "Untitled thread" } else { &thread.title }))
                    .subtitle(format::relative(thread.updated_at, format::now_ms()))
                    .build();
                let unarchive = gtk::Button::with_label("Unarchive");
                unarchive.add_css_class("flat");
                unarchive.set_valign(gtk::Align::Center);
                unarchive.set_action_name(Some("win.thread-unarchive"));
                unarchive.set_action_target_value(Some(&thread.id.to_variant()));
                let delete = icons::flat(icons::DELETE, "Delete");
                delete.set_valign(gtk::Align::Center);
                delete.set_action_name(Some("win.thread-delete"));
                delete.set_action_target_value(Some(&thread.id.to_variant()));
                row.add_suffix(&unarchive);
                row.add_suffix(&delete);
                group.add(&row);
            }
            self.inner.archive_page.add(&group);
            stored.push(group);
        }
        if stored.is_empty() {
            let group = adw::PreferencesGroup::new();
            let status = adw::StatusPage::builder()
                .icon_name(icons::ARCHIVE)
                .title("No archived threads")
                .description("Archived threads appear here, grouped by project.")
                .build();
            status.add_css_class("compact");
            group.add(&status);
            self.inner.archive_page.add(&group);
            stored.push(group);
        }
        self.inner.archive.replace(stored);
    }
}

fn page(name: &str, title: &str, icon: &str) -> adw::PreferencesPage {
    adw::PreferencesPage::builder().name(name).title(title).icon_name(icon).build()
}

fn group(page: &adw::PreferencesPage, title: &str) -> adw::PreferencesGroup {
    let group = adw::PreferencesGroup::builder().title(title).build();
    page.add(&group);
    group
}

fn update(app: &Weak<App>, edit: impl FnOnce(&mut Settings)) {
    let Some(app) = app.upgrade() else { return };
    if app.syncing.get() {
        return;
    }
    change(&app, edit);
}

pub fn change(app: &Rc<App>, edit: impl FnOnce(&mut Settings)) {
    let settings = {
        let mut state = app.state.borrow_mut();
        edit(&mut state.settings);
        state.settings.clone()
    };
    app.apply_settings(&settings);
    app.render(crate::app::Dirty { composer: true, sidebar: true, ..crate::app::Dirty::default() });
    app.core.run(|studio| studio.update_settings(settings));
}

fn read<R>(app: &Weak<App>, get: impl FnOnce(&Settings) -> R) -> R {
    match app.upgrade() {
        Some(app) => get(&app.state.borrow().settings),
        None => get(&Settings::default()),
    }
}

fn switch(
    group: &adw::PreferencesGroup,
    app: &Weak<App>,
    title: &str,
    subtitle: &str,
    get: fn(&Settings) -> bool,
    set: fn(&mut Settings, bool),
) {
    let row = adw::SwitchRow::builder().title(title).active(read(app, get)).build();
    if !subtitle.is_empty() {
        row.set_subtitle(subtitle);
    }
    let weak = Weak::clone(app);
    row.connect_active_notify(move |row| {
        let active = row.is_active();
        update(&weak, |settings| set(settings, active));
    });
    group.add(&row);
}

fn combo(
    group: &adw::PreferencesGroup,
    app: &Weak<App>,
    title: &str,
    subtitle: &str,
    options: &[&str],
    get: impl Fn(&Settings) -> usize,
    set: impl Fn(&mut Settings, usize) + 'static,
) {
    let row = adw::ComboRow::builder().title(title).model(&gtk::StringList::new(options)).build();
    if !subtitle.is_empty() {
        row.set_subtitle(subtitle);
    }
    row.set_selected(u32::try_from(read(app, &get)).unwrap_or(0));
    let weak = Weak::clone(app);
    row.connect_selected_notify(move |row| {
        let index = usize::try_from(row.selected()).unwrap_or(0);
        update(&weak, |settings| set(settings, index));
    });
    group.add(&row);
}

fn spin(
    group: &adw::PreferencesGroup,
    app: &Weak<App>,
    title: &str,
    subtitle: &str,
    range: (u32, u32, u32),
    get: fn(&Settings) -> u32,
    set: fn(&mut Settings, u32),
) {
    let row = adw::SpinRow::with_range(f64::from(range.0), f64::from(range.1), f64::from(range.2));
    row.set_title(title);
    if !subtitle.is_empty() {
        row.set_subtitle(subtitle);
    }
    row.set_value(f64::from(read(app, get)));
    let weak = Weak::clone(app);
    row.connect_value_notify(move |row| {
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "a spin row value is small and rounded"
        )]
        let value = row.value().round().max(0.0) as u32;
        update(&weak, |settings| set(settings, value));
    });
    group.add(&row);
}

fn entry(
    group: &adw::PreferencesGroup,
    app: &Weak<App>,
    title: &str,
    secret: bool,
    get: fn(&Settings) -> &str,
    set: fn(&mut Settings, String),
) {
    let row: adw::EntryRow = if secret {
        adw::PasswordEntryRow::builder().title(title).build().upcast()
    } else {
        adw::EntryRow::builder().title(title).build()
    };
    read(app, |settings| row.set_text(get(settings)));
    row.set_show_apply_button(true);
    let weak = Weak::clone(app);
    row.connect_apply(move |row| {
        let text = row.text().to_string();
        update(&weak, |settings| set(settings, text));
    });
    group.add(&row);
}

fn model_combo(
    group: &adw::PreferencesGroup,
    app: &Weak<App>,
    title: &str,
    subtitle: &str,
    models: &[ModelOption],
    get: fn(&Settings) -> (Option<&str>, Option<&str>),
    set: fn(&mut Settings, Option<String>, Option<String>),
) {
    let keys: Rc<[(String, String)]> = models.iter().map(|model| (model.provider.clone(), model.id.clone())).collect();
    let names: Vec<String> = models
        .iter()
        .map(|model| format!("{} · {}", if model.name.is_empty() { &model.id } else { &model.name }, model.provider))
        .collect();
    let mut refs = Vec::with_capacity(names.len() + 1);
    refs.push("Automatic");
    refs.extend(names.iter().map(String::as_str));
    let lookup = Rc::clone(&keys);
    combo(
        group,
        app,
        title,
        subtitle,
        &refs,
        move |settings| match get(settings) {
            (Some(provider), Some(model)) => {
                lookup.iter().position(|key| key.0 == provider && key.1 == model).map_or(0, |index| index + 1)
            }
            _ => 0,
        },
        move |settings, index| match index.checked_sub(1).and_then(|index| keys.get(index)) {
            Some((provider, model)) => set(settings, Some(provider.clone()), Some(model.clone())),
            None => set(settings, None, None),
        },
    );
}

#[expect(clippy::too_many_lines, reason = "one general page built in place")]
fn general_page(app: &Weak<App>, state: &State) -> (adw::PreferencesPage, adw::SwitchRow) {
    let page = page("general", "General", icons::SETTINGS);
    let defaults = group(&page, "Project defaults");
    model_combo(
        &defaults,
        app,
        "Default model",
        "Used for new threads",
        &state.models,
        |settings| (settings.default_provider.as_deref(), settings.default_model.as_deref()),
        |settings, provider, model| {
            settings.default_provider = provider;
            settings.default_model = model;
        },
    );
    combo(
        &defaults,
        app,
        "New threads",
        "Where new threads work",
        &["Local checkout", "New worktree"],
        |settings| usize::from(settings.new_thread_workspace == NewThreadWorkspace::Worktree),
        |settings, index| {
            settings.new_thread_workspace =
                if index == 1 { NewThreadWorkspace::Worktree } else { NewThreadWorkspace::Local };
        },
    );
    switch(
        &defaults,
        app,
        "Start new worktrees from origin",
        "",
        |settings| settings.new_worktrees_start_from_origin,
        |settings, value| {
            settings.new_worktrees_start_from_origin = value;
        },
    );

    let computer = group(&page, "Computer use");
    let computer_row = adw::SwitchRow::builder()
        .title("Computer use for new threads")
        .subtitle("Lets agents see and act in the apps listed in computer.apps of the global settings.json. A thread gets the tools when it opens with this on; turning it off stops every thread from using them.")
        .sensitive(false)
        .build();
    let weak = Weak::clone(app);
    computer_row.connect_active_notify(move |row| {
        let Some(app) = weak.upgrade() else { return };
        let on = row.is_active();
        if app.state.borrow().computer_switch == Some(on) {
            return;
        }
        let request = app.core.request();
        app.core.run(|studio| studio.set_computer_use(request, on));
    });
    computer.add(&computer_row);

    let organization = group(&page, "Organization");
    switch(
        &organization,
        app,
        "Working section",
        "Running threads fold into their own shelf",
        |settings| settings.working_section,
        |settings, value| {
            settings.working_section = value;
        },
    );
    switch(
        &organization,
        app,
        "Auto-settle merged threads",
        "",
        |settings| settings.auto_settle_merged,
        |settings, value| {
            settings.auto_settle_merged = value;
        },
    );
    switch(
        &organization,
        app,
        "Auto-settle inactive threads",
        "",
        |settings| settings.auto_settle_inactive,
        |settings, value| {
            settings.auto_settle_inactive = value;
        },
    );
    spin(
        &organization,
        app,
        "Days of inactivity",
        "",
        (1, 90, 1),
        |settings| settings.auto_settle_inactive_days,
        |settings, value| {
            settings.auto_settle_inactive_days = value;
        },
    );

    let behavior = group(&page, "Behavior");
    combo(
        &behavior,
        app,
        "Thread notifications",
        "When a turn finishes or fails",
        &["Off", "Notifications", "Sound", "Notifications and sound"],
        |settings| match settings.notifications {
            NotificationMode::Off => 0,
            NotificationMode::Notifications => 1,
            NotificationMode::Sound => 2,
            NotificationMode::NotificationsAndSound => 3,
        },
        |settings, index| {
            settings.notifications = match index {
                1 => NotificationMode::Notifications,
                2 => NotificationMode::Sound,
                3 => NotificationMode::NotificationsAndSound,
                _ => NotificationMode::Off,
            };
        },
    );
    switch(
        &behavior,
        app,
        "In-app notifications",
        "",
        |settings| settings.in_app_notifications,
        |settings, value| {
            settings.in_app_notifications = value;
        },
    );
    combo(
        &behavior,
        app,
        "Time format",
        "",
        &["System", "12-hour", "24-hour"],
        |settings| match settings.time_format {
            TimeFormat::Locale => 0,
            TimeFormat::TwelveHour => 1,
            TimeFormat::TwentyFourHour => 2,
        },
        |settings, index| {
            settings.time_format = match index {
                1 => TimeFormat::TwelveHour,
                2 => TimeFormat::TwentyFourHour,
                _ => TimeFormat::Locale,
            };
        },
    );
    combo(
        &behavior,
        app,
        "Response streaming",
        "How replies appear while they stream",
        &["Whole turn", "By paragraph", "By token"],
        |settings| match settings.response_streaming {
            ResponseStreaming::Turn => 0,
            ResponseStreaming::Paragraph => 1,
            ResponseStreaming::Token => 2,
        },
        |settings, index| {
            settings.response_streaming = match index {
                0 => ResponseStreaming::Turn,
                2 => ResponseStreaming::Token,
                _ => ResponseStreaming::Paragraph,
            };
        },
    );
    switch(
        &behavior,
        app,
        "Hide whitespace changes",
        "",
        |settings| settings.hide_whitespace,
        |settings, value| {
            settings.hide_whitespace = value;
        },
    );
    switch(
        &behavior,
        app,
        "Collapse diff files by default",
        "",
        |settings| settings.diff_files_collapsed,
        |settings, value| {
            settings.diff_files_collapsed = value;
        },
    );
    combo(
        &behavior,
        app,
        "Diff layout",
        "",
        &["Stacked", "Split"],
        |settings| usize::from(settings.diff_layout == DiffLayout::Split),
        |settings, index| settings.diff_layout = if index == 1 { DiffLayout::Split } else { DiffLayout::Stacked },
    );
    switch(
        &behavior,
        app,
        "Proactive panels",
        "Open the diff when a turn changes files",
        |settings| settings.proactive_panels,
        |settings, value| {
            settings.proactive_panels = value;
        },
    );
    switch(
        &behavior,
        app,
        "Show skills in slash menu",
        "",
        |settings| settings.show_skills_in_slash_menu,
        |settings, value| {
            settings.show_skills_in_slash_menu = value;
        },
    );
    switch(
        &behavior,
        app,
        "Rich text composer",
        "",
        |settings| settings.rich_text_composer,
        |settings, value| {
            settings.rich_text_composer = value;
        },
    );
    switch(
        &behavior,
        app,
        "Autocomplete",
        "Ghost text learned from the prompts you send; Tab accepts",
        |settings| settings.autocomplete,
        |settings, value| {
            settings.autocomplete = value;
        },
    );
    switch(
        &behavior,
        app,
        "Collapse composer on scroll",
        "",
        |settings| settings.collapse_composer_on_scroll,
        |settings, value| {
            settings.collapse_composer_on_scroll = value;
        },
    );
    combo(
        &behavior,
        app,
        "Send shortcut",
        "",
        &["Enter (Shift+Enter for a new line)", "Ctrl+Enter, Enter for a new line", "Ctrl+Enter only"],
        |settings| match settings.send_shortcut {
            SendShortcut::Enter => 0,
            SendShortcut::ModEnterMultiline => 1,
            SendShortcut::ModEnter => 2,
        },
        |settings, index| {
            settings.send_shortcut = match index {
                1 => SendShortcut::ModEnterMultiline,
                2 => SendShortcut::ModEnter,
                _ => SendShortcut::Enter,
            };
        },
    );
    combo(
        &behavior,
        app,
        "Follow-up behavior",
        "What sending does while a turn runs",
        &["Queue", "Steer"],
        |settings| usize::from(settings.follow_up_behavior == FollowUpBehavior::Steer),
        |settings, index| {
            settings.follow_up_behavior = if index == 1 { FollowUpBehavior::Steer } else { FollowUpBehavior::Queue };
        },
    );
    switch(
        &behavior,
        app,
        "Continue threads after restarts",
        "",
        |settings| settings.continue_threads_after_restart,
        |settings, value| {
            settings.continue_threads_after_restart = value;
        },
    );

    let keyboard = group(&page, "Keyboard");
    switch(
        &keyboard,
        app,
        "Vim keys",
        "Normal and Insert modes in the composer; j/k, gg/G and h/l in lists",
        |settings| settings.vim_mode,
        |settings, value| settings.vim_mode = value,
    );

    let projects = group(&page, "Projects and threads");
    entry(
        &projects,
        app,
        "Add project starts in",
        false,
        |settings| settings.add_project_base_directory.as_str(),
        |settings, value| {
            settings.add_project_base_directory = value;
        },
    );

    let confirmations = group(&page, "Confirmations");
    switch(
        &confirmations,
        app,
        "Confirm unpin",
        "",
        |settings| settings.confirm_unpin,
        |settings, value| settings.confirm_unpin = value,
    );
    switch(
        &confirmations,
        app,
        "Confirm archive",
        "",
        |settings| settings.confirm_archive,
        |settings, value| {
            settings.confirm_archive = value;
        },
    );
    switch(
        &confirmations,
        app,
        "Confirm delete",
        "",
        |settings| settings.confirm_delete,
        |settings, value| {
            settings.confirm_delete = value;
        },
    );
    combo(
        &confirmations,
        app,
        "Quit shortcut",
        "",
        &["Quit immediately", "Hold to quit", "Press twice to quit"],
        |settings| match settings.quit_confirmation {
            QuitConfirmation::Direct => 0,
            QuitConfirmation::Hold => 1,
            QuitConfirmation::DoubleClick => 2,
        },
        |settings, index| {
            settings.quit_confirmation = match index {
                0 => QuitConfirmation::Direct,
                2 => QuitConfirmation::DoubleClick,
                _ => QuitConfirmation::Hold,
            };
        },
    );

    let generation = group(&page, "Text generation");
    model_combo(
        &generation,
        app,
        "Text generation model",
        "Titles, commit messages and pull requests",
        &state.models,
        |settings| (settings.text_generation_provider.as_deref(), settings.text_generation_model.as_deref()),
        |settings, provider, model| {
            settings.text_generation_provider = provider;
            settings.text_generation_model = model;
        },
    );
    group(&page, "About").add(
        &adw::ActionRow::builder()
            .title("Version")
            .subtitle(local_studio_core::VERSION)
            .subtitle_selectable(true)
            .build(),
    );
    let legacy = group(&page, "Legacy features");
    switch(
        &legacy,
        app,
        "Context window indicator",
        "",
        |settings| settings.context_window_meter,
        |settings, value| {
            settings.context_window_meter = value;
        },
    );
    (page, computer_row)
}

#[expect(clippy::too_many_lines, reason = "one appearance page built in place")]
fn appearance_page(app: &Weak<App>) -> adw::PreferencesPage {
    let page = page("appearance", "Appearance", icons::APPEARANCE);
    let themes = group(&page, "Theme");
    let names: Rc<[String]> = read(app, crate::themes::all).into_iter().map(|theme| theme.name.into_owned()).collect();
    let mut refs = Vec::with_capacity(names.len() + 1);
    refs.push("Default (follows color scheme)");
    refs.extend(names.iter().map(String::as_str));
    let lookup = Rc::clone(&names);
    let choices = Rc::clone(&names);
    combo(
        &themes,
        app,
        "Theme",
        "Colors for the whole window",
        &refs,
        move |settings| {
            settings
                .theme
                .as_ref()
                .and_then(|theme| lookup.iter().position(|name| name == theme))
                .map_or(0, |index| index + 1)
        },
        move |settings, index| settings.theme = index.checked_sub(1).and_then(|index| choices.get(index).cloned()),
    );
    let actions =
        adw::ActionRow::builder().title("Custom themes").subtitle("Import a VS Code theme or edit your own").build();
    for (label, action) in [("Import…", "win.theme-import"), ("Edit…", "win.theme-editor")] {
        let button = gtk::Button::builder().label(label).action_name(action).valign(gtk::Align::Center).build();
        button.add_css_class("flat");
        actions.add_suffix(&button);
    }
    themes.add(&actions);
    let interface = group(&page, "Interface");
    combo(
        &interface,
        app,
        "Color scheme",
        "",
        &["System", "Light", "Dark"],
        |settings| match settings.color_scheme {
            ColorScheme::System => 0,
            ColorScheme::Light => 1,
            ColorScheme::Dark => 2,
        },
        |settings, index| {
            settings.color_scheme = match index {
                1 => ColorScheme::Light,
                2 => ColorScheme::Dark,
                _ => ColorScheme::System,
            };
        },
    );
    spin(
        &interface,
        app,
        "Contrast",
        "Percent",
        (50, 200, 5),
        |settings| settings.contrast,
        |settings, value| settings.contrast = value,
    );
    combo(
        &interface,
        app,
        "Diff colors",
        "",
        &["Red and green", "Blue and orange"],
        |settings| usize::from(settings.diff_colors == DiffColors::BlueOrange),
        |settings, index| settings.diff_colors = if index == 1 { DiffColors::BlueOrange } else { DiffColors::RedGreen },
    );
    combo(
        &interface,
        app,
        "Chat width",
        "",
        &["Normal", "Wide", "Full"],
        |settings| match settings.chat_width {
            ChatWidth::Normal => 0,
            ChatWidth::Wide => 1,
            ChatWidth::Full => 2,
        },
        |settings, index| {
            settings.chat_width = match index {
                1 => ChatWidth::Wide,
                2 => ChatWidth::Full,
                _ => ChatWidth::Normal,
            };
        },
    );
    spin(
        &interface,
        app,
        "Glass opacity",
        "Composer surface, percent",
        (0, 100, 5),
        |settings| settings.glass_opacity,
        |settings, value| {
            settings.glass_opacity = value;
        },
    );
    let snapshots = group(&page, "SnapShots");
    snapshots.set_description(Some("Ctrl+Alt+Shift+S captures this window into the composer."));
    switch(
        &snapshots,
        app,
        "Enable SnapShots",
        "",
        |settings| settings.snapshot_enabled,
        |settings, value| {
            settings.snapshot_enabled = value;
        },
    );
    switch(
        &snapshots,
        app,
        "Include conversation text",
        "",
        |settings| settings.snapshot_include_text,
        |settings, value| {
            settings.snapshot_include_text = value;
        },
    );
    switch(
        &snapshots,
        app,
        "Play a sound",
        "",
        |settings| settings.snapshot_play_sound,
        |settings, value| {
            settings.snapshot_play_sound = value;
        },
    );
    switch(
        &snapshots,
        app,
        "Flash the window",
        "",
        |settings| settings.snapshot_flash,
        |settings, value| {
            settings.snapshot_flash = value;
        },
    );
    let typography = group(&page, "Typography");
    entry(
        &typography,
        app,
        "Interface font",
        false,
        |settings| settings.interface_font.as_str(),
        |settings, value| {
            settings.interface_font = value;
        },
    );
    spin(
        &typography,
        app,
        "Interface font size",
        "",
        (9, 24, 1),
        |settings| settings.interface_font_size,
        |settings, value| {
            settings.interface_font_size = value;
        },
    );
    entry(
        &typography,
        app,
        "Prompt font",
        false,
        |settings| settings.prompt_font.as_str(),
        |settings, value| {
            settings.prompt_font = value;
        },
    );
    spin(
        &typography,
        app,
        "Prompt font size",
        "",
        (9, 24, 1),
        |settings| settings.prompt_font_size,
        |settings, value| {
            settings.prompt_font_size = value;
        },
    );
    entry(
        &typography,
        app,
        "Code font",
        false,
        |settings| settings.code_font.as_str(),
        |settings, value| {
            settings.code_font = value;
        },
    );
    spin(
        &typography,
        app,
        "Code font size",
        "",
        (9, 24, 1),
        |settings| settings.code_font_size,
        |settings, value| {
            settings.code_font_size = value;
        },
    );
    entry(
        &typography,
        app,
        "Terminal font",
        false,
        |settings| settings.terminal_font.as_str(),
        |settings, value| {
            settings.terminal_font = value;
        },
    );
    spin(
        &typography,
        app,
        "Terminal font size",
        "",
        (9, 24, 1),
        |settings| settings.terminal_font_size,
        |settings, value| {
            settings.terminal_font_size = value;
        },
    );
    switch(
        &typography,
        app,
        "Font smoothing",
        "",
        |settings| settings.font_smoothing,
        |settings, value| settings.font_smoothing = value,
    );
    switch(
        &typography,
        app,
        "Word wrap",
        "Wrap long lines in code and diffs",
        |settings| settings.word_wrap,
        |settings, value| {
            settings.word_wrap = value;
        },
    );
    let integrations = group(&page, "Integrations");
    combo(
        &integrations,
        app,
        "Open links in",
        "",
        &["System browser", "Local Studio"],
        |settings| usize::from(settings.open_links_in == LinkTarget::App),
        |settings, index| settings.open_links_in = if index == 1 { LinkTarget::App } else { LinkTarget::System },
    );
    page
}

fn source_control_page(app: &Weak<App>, state: &State) -> adw::PreferencesPage {
    let page = page("source-control", "Source Control", icons::PULL_REQUESTS);
    let sync = group(&page, "Sync");
    switch(
        &sync,
        app,
        "Automatically pull",
        "Fast-forward clean branches that are only behind",
        |settings| settings.auto_pull,
        |settings, value| {
            settings.auto_pull = value;
        },
    );
    spin(
        &sync,
        app,
        "Git fetch interval",
        "Seconds; 0 turns background fetch off",
        (0, 3600, 15),
        |settings| settings.git_fetch_interval_seconds,
        |settings, value| {
            settings.git_fetch_interval_seconds = value;
        },
    );
    combo(
        &sync,
        app,
        "Default merge method",
        "",
        &["Repository default", "Merge", "Squash", "Rebase"],
        |settings| match settings.merge_method {
            MergeMethod::RepositoryDefault => 0,
            MergeMethod::Merge => 1,
            MergeMethod::Squash => 2,
            MergeMethod::Rebase => 3,
        },
        |settings, index| {
            settings.merge_method = match index {
                1 => MergeMethod::Merge,
                2 => MergeMethod::Squash,
                3 => MergeMethod::Rebase,
                _ => MergeMethod::RepositoryDefault,
            };
        },
    );
    let writing = group(&page, "Writing");
    combo(
        &writing,
        app,
        "Writing style",
        "Commit messages and pull requests",
        &["Repository conventions", "Conventional commits", "Custom"],
        |settings| match settings.writing_style {
            WritingStyle::RepoConventions => 0,
            WritingStyle::ConventionalCommits => 1,
            WritingStyle::Custom => 2,
        },
        |settings, index| {
            settings.writing_style = match index {
                1 => WritingStyle::ConventionalCommits,
                2 => WritingStyle::Custom,
                _ => WritingStyle::RepoConventions,
            };
        },
    );
    entry(
        &writing,
        app,
        "Custom instructions",
        false,
        |settings| settings.writing_instructions.as_str(),
        |settings, value| {
            settings.writing_instructions = value;
        },
    );
    switch(
        &writing,
        app,
        "Follow pull request templates",
        "",
        |settings| settings.follow_pr_templates,
        |settings, value| {
            settings.follow_pr_templates = value;
        },
    );
    model_combo(
        &writing,
        app,
        "Source control writer model",
        "",
        &state.models,
        |settings| (settings.source_control_provider.as_deref(), settings.source_control_model.as_deref()),
        |settings, provider, model| {
            settings.source_control_provider = provider;
            settings.source_control_model = model;
        },
    );
    page
}

fn storage_page(app: &Weak<App>) -> adw::PreferencesPage {
    let page = page("storage", "Storage", icons::STORAGE);
    let cleanup = group(&page, "Worktree cleanup");
    combo(
        &cleanup,
        app,
        "Remove worktrees after",
        "",
        &["Never", "1 day", "3 days", "7 days", "14 days", "30 days"],
        |settings| CLEANUP_DAYS.iter().position(|days| *days == settings.worktree_cleanup_after_days).unwrap_or(0),
        |settings, index| settings.worktree_cleanup_after_days = CLEANUP_DAYS.get(index).copied().flatten(),
    );
    switch(
        &cleanup,
        app,
        "When the pull request merges",
        "",
        |settings| settings.worktree_cleanup_on_merge,
        |settings, value| {
            settings.worktree_cleanup_on_merge = value;
        },
    );
    switch(
        &cleanup,
        app,
        "When the thread is deleted",
        "",
        |settings| settings.worktree_cleanup_on_delete,
        |settings, value| {
            settings.worktree_cleanup_on_delete = value;
        },
    );
    switch(
        &cleanup,
        app,
        "When the worktree has no changes",
        "",
        |settings| settings.worktree_cleanup_unchanged,
        |settings, value| {
            settings.worktree_cleanup_unchanged = value;
        },
    );
    cleanup.set_description(Some(
        "Only worktrees Local Studio created, never ones with uncommitted changes or used by an active thread. Branches are kept.",
    ));
    let now = adw::ButtonRow::builder().title("Clean Up Now").start_icon_name(icons::DELETE).build();
    now.set_action_name(Some("win.cleanup-worktrees"));
    cleanup.add(&now);
    page
}

fn local_page(app: &Weak<App>, fleet: &crate::fleet::Fleet) -> adw::PreferencesPage {
    let page = page("local", "Local", icons::SERVER);
    let controller = group(&page, "Controller");
    controller.set_description(Some("The Local controller serves models on this machine and links your fleet."));
    let open = gtk::Button::with_label("Open Local");
    open.add_css_class("flat");
    let weak = Weak::clone(app);
    open.connect_clicked(move |button| {
        let Some(app) = weak.upgrade() else { return };
        if let Some(dialog) =
            button.ancestor(adw::PreferencesDialog::static_type()).and_downcast::<adw::PreferencesDialog>()
        {
            dialog.close();
        }
        app.open_page(Page::Local);
    });
    controller.set_header_suffix(Some(&open));
    entry(
        &controller,
        app,
        "Controller URL",
        false,
        |settings| settings.local_controller_url.as_str(),
        |settings, value| {
            settings.local_controller_url = value;
        },
    );
    entry(
        &controller,
        app,
        "Fleet key",
        true,
        |settings| settings.fleet_key.as_str(),
        |settings, value| settings.fleet_key = value,
    );
    switch(
        &controller,
        app,
        "Start the controller",
        "When nothing answers on a loopback URL",
        |settings| settings.start_controller,
        |settings, value| {
            settings.start_controller = value;
        },
    );
    let machines = adw::PreferencesGroup::new();
    machines.add(fleet.widget());
    page.add(&machines);
    page
}

fn model_row(app: &Weak<App>, state: &State, model: &ModelOption) -> adw::ActionRow {
    let key = |known: &&local_studio_core::ModelKey| known.provider == model.provider && known.model == model.id;
    let favorite = state.favorites.iter().any(|known| key(&known));
    let hidden = state.hidden.iter().any(|known| key(&known));
    let row = adw::ActionRow::builder()
        .title(format::escape(if model.name.is_empty() { &model.id } else { &model.name }))
        .subtitle(format::escape(&format!("{} · {} context", model.id, format::tokens(model.context_window))))
        .build();
    let star = gtk::ToggleButton::builder()
        .icon_name(if favorite { icons::STARRED } else { icons::STAR_ADD })
        .active(favorite)
        .build();
    icons::describe(&star, "Favorite");
    star.set_valign(gtk::Align::Center);
    star.add_css_class("flat");
    let weak = Weak::clone(app);
    let (provider, id) = (model.provider.clone(), model.id.clone());
    star.connect_toggled(move |star| {
        if let Some(app) = weak.upgrade() {
            let (provider, id, on) = (provider.clone(), id.clone(), star.is_active());
            app.core.run(|studio| studio.set_favorite_model(provider, id, on));
        }
    });
    let visible = gtk::Switch::builder()
        .active(!hidden)
        .valign(gtk::Align::Center)
        .tooltip_text("Show in the model picker")
        .build();
    let weak = Weak::clone(app);
    let (provider, id) = (model.provider.clone(), model.id.clone());
    visible.connect_active_notify(move |switch| {
        if let Some(app) = weak.upgrade() {
            let (provider, id, hidden) = (provider.clone(), id.clone(), !switch.is_active());
            app.core.run(|studio| studio.set_hidden_model(provider, id, hidden));
        }
    });
    row.add_suffix(&star);
    row.add_suffix(&visible);
    row
}

fn dim(text: &str) -> gtk::Label {
    let label = gtk::Label::new(Some(text));
    label.add_css_class("dim-label");
    label.set_valign(gtk::Align::Center);
    label
}
