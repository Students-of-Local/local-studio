use std::borrow::Cow;
use std::cell::RefCell;
use std::fmt::Write as _;
use std::rc::{Rc, Weak};

use adw::prelude::*;
use local_studio_core::{
    browser_use_reason, lss_use_reason, BrowserUse, ChatWidth, ColorScheme, DiffColors, DiffLayout, FollowUpBehavior,
    KernelState, Keybinding, LssUse, MergeMethod, ModelOption, NewThreadWorkspace, NotificationMode, ResponseStreaming,
    SendShortcut, Settings, ThreadRow, TimeFormat, WritingStyle,
};

use crate::app::App;
use crate::format;
use crate::icons;
use crate::state::{same_model, Page, State};

const LSS_SUBTITLE: &str = "Lets agents search the web, papers and archives and read pages with Local Studio Search. The first time, it downloads a build checked against its hash. Searches go to public services. A thread gets it when it opens with this on.";
const BROWSER_SUBTITLE: &str = "Lets agents open and read web pages in a headless Chromium with a fresh profile. A thread gets the browser when it opens with this on.";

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
    keys_shown: RefCell<Option<Vec<Keybinding>>>,
    archive_page: adw::PreferencesPage,
    archive: RefCell<Vec<adw::PreferencesGroup>>,
    archive_shown: RefCell<Option<(Vec<ThreadRow>, Vec<String>)>>,
    fleet: crate::fleet::Fleet,
    phone: crate::remote::Phone,
    kernel: adw::ActionRow,
    kernel_button: gtk::Button,
    computer: adw::SwitchRow,
    browser: adw::SwitchRow,
    lss: adw::SwitchRow,
    version: adw::ActionRow,
    version_button: gtk::Button,
}

impl SettingsDialog {
    pub fn new(app: &Rc<App>) -> Self {
        let dialog = adw::PreferencesDialog::builder().content_width(900).content_height(720).build();
        dialog.set_search_enabled(true);
        let state = app.state.borrow();
        let version_button = gtk::Button::builder().valign(gtk::Align::Center).visible(false).build();
        let version = adw::ActionRow::builder().title("Version").subtitle_selectable(true).build();
        version.add_suffix(&version_button);
        let (general, computer, browser, lss) = general_page(app, &state, &version);
        let diagnostics = group(&general, "Diagnostics");
        let kernel_button =
            gtk::Button::builder().action_name("win.install-kernel").valign(gtk::Align::Center).visible(false).build();
        let kernel = adw::ActionRow::builder().title("Python kernel").subtitle_selectable(true).build();
        kernel.add_suffix(&kernel_button);
        diagnostics.add(&kernel);
        dialog.add(&general);
        dialog.add(&appearance_page(app));
        let keys_page = page("keybindings", "Keybindings", icons::KEYBOARD);
        dialog.add(&keys_page);
        let providers_page = page("providers", "Providers", icons::PROVIDERS);
        dialog.add(&providers_page);
        dialog.add(&source_control_page(app, &state));
        dialog.add(&storage_page(app));
        let fleet = crate::fleet::Fleet::new(app);
        fleet.render(&state);
        dialog.add(&local_page(app, &fleet));
        let phone = crate::remote::Phone::new(&Rc::downgrade(app), &dialog);
        dialog.add(phone.page());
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
                keys_shown: RefCell::new(None),
                archive_page,
                archive: RefCell::new(Vec::new()),
                archive_shown: RefCell::new(None),
                fleet,
                phone,
                kernel,
                kernel_button,
                computer,
                browser,
                lss,
                version,
                version_button,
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

    pub fn widget(&self) -> gtk::Widget {
        self.inner.dialog.clone().upcast()
    }

    pub fn phone(&self) -> &crate::remote::Phone {
        &self.inner.phone
    }

    pub fn close(&self) {
        self.inner.dialog.close();
    }

    pub fn settled(&self, request: &str) {
        self.inner.fleet.settled(request);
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
        self.refresh_version(&state);
        self.inner.phone.refresh(&weak, state.remote.as_ref());
    }

    fn refresh_computer(&self, state: &State) {
        self.inner.computer.set_sensitive(state.computer_switch.is_some());
        self.inner.computer.set_active(state.computer_switch == Some(true));
        let browser = state.browser_use;
        self.inner.browser.set_sensitive(matches!(browser, Some(BrowserUse::On | BrowserUse::Off)));
        self.inner.browser.set_active(browser == Some(BrowserUse::On));
        let reason = browser.and_then(browser_use_reason);
        self.inner.browser.set_subtitle(reason.as_deref().unwrap_or(BROWSER_SUBTITLE));
        let lss = state.lss_use;
        self.inner.lss.set_sensitive(matches!(lss, Some(LssUse::On | LssUse::Off)));
        self.inner.lss.set_active(lss_wanted(lss));
        let reason = lss.and_then(lss_use_reason);
        self.inner.lss.set_subtitle(reason.as_deref().unwrap_or(LSS_SUBTITLE));
    }

    fn refresh_version(&self, state: &State) {
        let running = local_studio_core::VERSION;
        let update = state.app_update.as_ref();
        self.inner.version_button.set_visible(update.is_some());
        let Some(update) = update else { return self.inner.version.set_subtitle(running) };
        crate::updates::render(&self.inner.version_button, update);
        self.inner.version.set_subtitle(&format::escape(&format!("{running} · {}", crate::updates::status(update))));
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
            "{:?}{:?}{:?}{:?}{:?}{:?}{:?}{:?}{:?}{}",
            state.providers,
            state.engines,
            state.provider_errors,
            state.provider_error,
            state.provider_pending,
            state.models,
            state.favorites,
            state.hidden,
            state.distills,
            state.daemon.as_ref().map(|daemon| daemon.socket.as_str()).unwrap_or_default()
        );
        if *self.inner.providers_shown.borrow() == shown {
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
        crate::providers::clicked(&refresh, app, |app| app.core.run(local_studio_core::Studio::load_providers));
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
            row.add_prefix(&crate::providers::dot(true));
            group.add(&row);
        }
        let usable = state.providers.iter().filter(|provider| provider.configured && provider.model_count > 0);
        let empty = if state.providers_loaded { "No provider is configured yet." } else { "Loading providers…" };
        crate::providers::add_rows(&group, usable, empty, |provider| {
            let hidden = state.hidden.iter().filter(|key| key.provider == provider.id).count();
            let count = crate::providers::models_text(provider.model_count);
            let subtitle = if hidden > 0 { format!("{count} · {hidden} hidden") } else { count };
            let row = adw::ExpanderRow::builder().title(format::escape(&provider.name)).subtitle(subtitle).build();
            let mut models = state.models.iter().filter(|model| model.provider == provider.id).peekable();
            if models.peek().is_none() {
                row.add_row(&adw::ActionRow::builder().title("No models in the catalog.").build());
            }
            for model in models {
                row.add_row(&model_row(app, state, model));
            }
            row
        });
        groups.push(group);
        groups.push(crate::skills::distills_group(app, state));
        groups.push(crate::providers::signin_group());
        for group in &groups {
            self.inner.providers_page.add(group);
        }
        self.inner.providers.replace(groups);
    }

    fn refresh_keys(&self, app: &Weak<App>, state: &State) {
        if self.inner.keys_shown.borrow().as_ref() == Some(&state.keybindings) {
            return;
        }
        self.inner.keys_shown.replace(Some(state.keybindings.clone()));
        for group in self.inner.keys.take() {
            self.inner.keys_page.remove(&group);
        }
        let group = adw::PreferencesGroup::builder()
            .title("Keyboard shortcuts")
            .description("Shortcuts use Ctrl where the macOS app uses ⌘.")
            .build();
        crate::providers::add_rows(&group, state.keybindings.iter(), "Keybindings load with the core", |binding| {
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
            let (command, title) = (binding.command.clone(), binding.title.clone());
            crate::providers::clicked(&record, app, move |app| {
                crate::commands::record_shortcut(app, command.clone(), &title);
            });
            row.add_suffix(&record);
            let (icon, tooltip, next) = if customized {
                (icons::RESET, format!("Reset {} to Default", binding.title), binding.default_shortcut.clone())
            } else {
                (icons::CLOSE, format!("Remove Shortcut for {}", binding.title), None)
            };
            let button = icons::flat(icon, &tooltip);
            button.set_valign(gtk::Align::Center);
            button.set_sensitive(customized || binding.shortcut.is_some());
            let command = binding.command.clone();
            crate::providers::clicked(&button, app, move |app| {
                let (command, next) = (command.clone(), next.clone());
                app.core.run(|studio| studio.set_keybinding(command, next));
            });
            row.add_suffix(&button);
            row
        });
        self.inner.keys_page.add(&group);
        self.inner.keys.replace(vec![group]);
    }

    fn refresh_archive(&self, state: &State) {
        let mut projects: Vec<Option<&str>> = Vec::new();
        for row in &state.archived {
            if !projects.contains(&row.project.as_deref()) {
                projects.push(row.project.as_deref());
            }
        }
        let titles: Vec<String> = projects
            .iter()
            .map(|project| state.project_name(*project).map_or("No project".into(), Cow::into_owned))
            .collect();
        if let Some((archived, shown)) = &*self.inner.archive_shown.borrow() {
            if *archived == state.archived && *shown == titles {
                return;
            }
        }
        for group in self.inner.archive.take() {
            self.inner.archive_page.remove(&group);
        }
        let mut stored: Vec<adw::PreferencesGroup> = Vec::new();
        for (project, title) in projects.into_iter().zip(&titles) {
            let group = adw::PreferencesGroup::builder().title(format::escape(title)).build();
            for thread in state.archived.iter().filter(|row| row.project.as_deref() == project) {
                let row = adw::ActionRow::builder()
                    .title(format::escape(&thread.title))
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
        self.inner.archive_shown.replace(Some((state.archived.clone(), titles)));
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

pub fn live(app: &Weak<App>) -> Option<Rc<App>> {
    app.upgrade().filter(|app| !app.syncing.get())
}

fn update(app: &Weak<App>, edit: impl FnOnce(&mut Settings)) {
    let Some(app) = live(app) else { return };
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

fn read<R>(app: &App, get: impl FnOnce(&Settings) -> R) -> R {
    get(&app.state.borrow().settings)
}

fn switch(
    group: &adw::PreferencesGroup,
    app: &Rc<App>,
    title: &str,
    subtitle: &str,
    get: fn(&Settings) -> bool,
    set: fn(&mut Settings, bool),
) {
    let row = adw::SwitchRow::builder().title(title).subtitle(subtitle).active(read(app, get)).build();
    let weak = Rc::downgrade(app);
    row.connect_active_notify(move |row| {
        let active = row.is_active();
        update(&weak, |settings| set(settings, active));
    });
    group.add(&row);
}

fn combo(
    group: &adw::PreferencesGroup,
    app: &Rc<App>,
    title: &str,
    subtitle: &str,
    options: &[&str],
    get: impl Fn(&Settings) -> usize,
    set: impl Fn(&mut Settings, usize) + 'static,
) {
    let row = adw::ComboRow::builder().title(title).subtitle(subtitle).model(&gtk::StringList::new(options)).build();
    row.set_selected(u32::try_from(read(app, &get)).unwrap_or(0));
    let weak = Rc::downgrade(app);
    row.connect_selected_notify(move |row| {
        let index = usize::try_from(row.selected()).unwrap_or(0);
        update(&weak, |settings| set(settings, index));
    });
    group.add(&row);
}

fn choice<T: Copy + PartialEq + Default + 'static>(
    group: &adw::PreferencesGroup,
    app: &Rc<App>,
    title: &str,
    subtitle: &str,
    options: &'static [(&'static str, T)],
    get: fn(&Settings) -> T,
    set: fn(&mut Settings, T),
) {
    let labels: Vec<&str> = options.iter().map(|(label, _)| *label).collect();
    combo(
        group,
        app,
        title,
        subtitle,
        &labels,
        move |settings| {
            let current = get(settings);
            options.iter().position(|(_, value)| *value == current).unwrap_or(0)
        },
        move |settings, index| set(settings, options.get(index).map_or_else(T::default, |(_, value)| *value)),
    );
}

fn spin(
    group: &adw::PreferencesGroup,
    app: &Rc<App>,
    title: &str,
    subtitle: &str,
    range: (u32, u32, u32),
    get: fn(&Settings) -> u32,
    set: fn(&mut Settings, u32),
) {
    let row = adw::SpinRow::with_range(f64::from(range.0), f64::from(range.1), f64::from(range.2));
    row.set_title(title);
    row.set_subtitle(subtitle);
    row.set_value(f64::from(read(app, get)));
    let weak = Rc::downgrade(app);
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
    app: &Rc<App>,
    row: &adw::EntryRow,
    get: fn(&Settings) -> &str,
    set: fn(&mut Settings, String),
) {
    read(app, |settings| row.set_text(get(settings)));
    row.set_show_apply_button(true);
    let weak = Rc::downgrade(app);
    row.connect_apply(move |row| {
        let text = row.text().to_string();
        update(&weak, |settings| set(settings, text));
    });
    group.add(row);
}

const fn lss_wanted(state: Option<LssUse>) -> bool {
    matches!(state, Some(LssUse::On | LssUse::Installing))
}

struct ModelRow {
    title: &'static str,
    subtitle: &'static str,
    unset: &'static str,
}

fn model_combo(
    group: &adw::PreferencesGroup,
    app: &Rc<App>,
    row: &ModelRow,
    models: &[ModelOption],
    get: fn(&Settings) -> (Option<&str>, Option<&str>),
    set: fn(&mut Settings, Option<String>, Option<String>),
) {
    let keys: Rc<[(String, String)]> = models.iter().map(|model| (model.provider.clone(), model.id.clone())).collect();
    let names: Vec<String> = models.iter().map(|model| format!("{} · {}", model_name(model), model.provider)).collect();
    let mut refs = Vec::with_capacity(names.len() + 1);
    refs.push(row.unset);
    refs.extend(names.iter().map(String::as_str));
    let lookup = Rc::clone(&keys);
    combo(
        group,
        app,
        row.title,
        row.subtitle,
        &refs,
        move |settings| {
            let (provider, model) = get(settings);
            lookup
                .iter()
                .position(|key| provider == Some(key.0.as_str()) && model == Some(key.1.as_str()))
                .map_or(0, |index| index + 1)
        },
        move |settings, index| {
            let (provider, model) = index.checked_sub(1).and_then(|index| keys.get(index)).cloned().unzip();
            set(settings, provider, model);
        },
    );
}

#[expect(clippy::too_many_lines, reason = "one general page built in place")]
fn general_page(
    app: &Rc<App>,
    state: &State,
    version: &adw::ActionRow,
) -> (adw::PreferencesPage, adw::SwitchRow, adw::SwitchRow, adw::SwitchRow) {
    let page = page("general", "General", icons::SETTINGS);
    let defaults = group(&page, "Project defaults");
    model_combo(
        &defaults,
        app,
        &ModelRow { title: "Default model", subtitle: "Used for new threads", unset: "Automatic" },
        &state.models,
        |settings| (settings.default_provider.as_deref(), settings.default_model.as_deref()),
        |settings, provider, model| {
            settings.default_provider = provider;
            settings.default_model = model;
        },
    );
    choice(
        &defaults,
        app,
        "New threads",
        "Where new threads work",
        &[("Local checkout", NewThreadWorkspace::Local), ("New worktree", NewThreadWorkspace::Worktree)],
        |settings| settings.new_thread_workspace,
        |settings, value| settings.new_thread_workspace = value,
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
    let weak = Rc::downgrade(app);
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

    let browser = group(&page, "Browser use");
    let browser_row = adw::SwitchRow::builder()
        .title("Browser use for new threads")
        .subtitle(BROWSER_SUBTITLE)
        .sensitive(false)
        .build();
    let weak = Rc::downgrade(app);
    browser_row.connect_active_notify(move |row| {
        let Some(app) = weak.upgrade() else { return };
        let on = row.is_active();
        if (app.state.borrow().browser_use == Some(BrowserUse::On)) == on {
            return;
        }
        let request = app.core.request();
        app.core.run(|studio| studio.set_browser_use(request, on));
    });
    browser.add(&browser_row);

    let search = group(&page, "Local Studio Search");
    let lss_row =
        adw::SwitchRow::builder().title("Search for new threads").subtitle(LSS_SUBTITLE).sensitive(false).build();
    let weak = Rc::downgrade(app);
    lss_row.connect_active_notify(move |row| {
        let Some(app) = weak.upgrade() else { return };
        let on = row.is_active();
        if lss_wanted(app.state.borrow().lss_use) == on {
            return;
        }
        let request = app.core.request();
        app.core.run(|studio| studio.set_lss_use(request, on));
    });
    search.add(&lss_row);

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
    choice(
        &behavior,
        app,
        "Thread notifications",
        "When a turn finishes or fails",
        &[
            ("Off", NotificationMode::Off),
            ("Notifications", NotificationMode::Notifications),
            ("Sound", NotificationMode::Sound),
            ("Notifications and sound", NotificationMode::NotificationsAndSound),
        ],
        |settings| settings.notifications,
        |settings, value| settings.notifications = value,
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
    choice(
        &behavior,
        app,
        "Time format",
        "",
        &[("System", TimeFormat::Locale), ("12-hour", TimeFormat::TwelveHour), ("24-hour", TimeFormat::TwentyFourHour)],
        |settings| settings.time_format,
        |settings, value| settings.time_format = value,
    );
    choice(
        &behavior,
        app,
        "Response streaming",
        "How replies appear while they stream",
        &[
            ("Whole turn", ResponseStreaming::Turn),
            ("By paragraph", ResponseStreaming::Paragraph),
            ("By token", ResponseStreaming::Token),
        ],
        |settings| settings.response_streaming,
        |settings, value| settings.response_streaming = value,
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
    choice(
        &behavior,
        app,
        "Diff layout",
        "",
        &[("Stacked", DiffLayout::Stacked), ("Split", DiffLayout::Split)],
        |settings| settings.diff_layout,
        |settings, value| settings.diff_layout = value,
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
    choice(
        &behavior,
        app,
        "Send shortcut",
        "",
        &[
            ("Enter (Shift+Enter for a new line)", SendShortcut::Enter),
            ("Ctrl+Enter, Enter for a new line", SendShortcut::ModEnterMultiline),
            ("Ctrl+Enter only", SendShortcut::ModEnter),
        ],
        |settings| settings.send_shortcut,
        |settings, value| settings.send_shortcut = value,
    );
    choice(
        &behavior,
        app,
        "Follow-up behavior",
        "What sending does while a turn runs",
        &[("Queue", FollowUpBehavior::Queue), ("Steer", FollowUpBehavior::Steer)],
        |settings| settings.follow_up_behavior,
        |settings, value| settings.follow_up_behavior = value,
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
        &adw::EntryRow::builder().title("Add project starts in").build(),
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

    let generation = group(&page, "Text generation");
    model_combo(
        &generation,
        app,
        &ModelRow {
            title: "Text generation model",
            subtitle: "Titles, commit messages and pull requests",
            unset: "Automatic",
        },
        &state.models,
        |settings| (settings.text_generation_provider.as_deref(), settings.text_generation_model.as_deref()),
        |settings, provider, model| {
            settings.text_generation_provider = provider;
            settings.text_generation_model = model;
        },
    );
    let swarms = group(&page, "Swarms");
    model_combo(
        &swarms,
        app,
        &ModelRow {
            title: "Worker model",
            subtitle: "Runs the parts of a /swarm request. The thread's own model leads and checks them.",
            unset: "None",
        },
        &state.models,
        |settings| (settings.swarm_worker_provider.as_deref(), settings.swarm_worker_model.as_deref()),
        |settings, provider, model| {
            settings.swarm_worker_provider = provider;
            settings.swarm_worker_model = model;
        },
    );
    group(&page, "About").add(version);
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
    (page, computer_row, browser_row, lss_row)
}

#[expect(clippy::too_many_lines, reason = "one appearance page built in place")]
fn appearance_page(app: &Rc<App>) -> adw::PreferencesPage {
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
    choice(
        &interface,
        app,
        "Color scheme",
        "",
        &[("System", ColorScheme::System), ("Light", ColorScheme::Light), ("Dark", ColorScheme::Dark)],
        |settings| settings.color_scheme,
        |settings, value| settings.color_scheme = value,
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
    choice(
        &interface,
        app,
        "Diff colors",
        "",
        &[("Red and green", DiffColors::RedGreen), ("Blue and orange", DiffColors::BlueOrange)],
        |settings| settings.diff_colors,
        |settings, value| settings.diff_colors = value,
    );
    choice(
        &interface,
        app,
        "Chat width",
        "",
        &[("Normal", ChatWidth::Normal), ("Wide", ChatWidth::Wide), ("Full", ChatWidth::Full)],
        |settings| settings.chat_width,
        |settings, value| settings.chat_width = value,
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
        &adw::EntryRow::builder().title("Interface font").build(),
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
        &adw::EntryRow::builder().title("Prompt font").build(),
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
        &adw::EntryRow::builder().title("Code font").build(),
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
        &adw::EntryRow::builder().title("Terminal font").build(),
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
    page
}

fn source_control_page(app: &Rc<App>, state: &State) -> adw::PreferencesPage {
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
    choice(
        &sync,
        app,
        "Default merge method",
        "",
        &[
            ("Repository default", MergeMethod::RepositoryDefault),
            ("Merge", MergeMethod::Merge),
            ("Squash", MergeMethod::Squash),
            ("Rebase", MergeMethod::Rebase),
        ],
        |settings| settings.merge_method,
        |settings, value| settings.merge_method = value,
    );
    let writing = group(&page, "Writing");
    choice(
        &writing,
        app,
        "Writing style",
        "Commit messages and pull requests",
        &[
            ("Repository conventions", WritingStyle::RepoConventions),
            ("Conventional commits", WritingStyle::ConventionalCommits),
            ("Custom", WritingStyle::Custom),
        ],
        |settings| settings.writing_style,
        |settings, value| settings.writing_style = value,
    );
    entry(
        &writing,
        app,
        &adw::EntryRow::builder().title("Custom instructions").build(),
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
        &ModelRow { title: "Source control writer model", subtitle: "", unset: "Automatic" },
        &state.models,
        |settings| (settings.source_control_provider.as_deref(), settings.source_control_model.as_deref()),
        |settings, provider, model| {
            settings.source_control_provider = provider;
            settings.source_control_model = model;
        },
    );
    page
}

fn storage_page(app: &Rc<App>) -> adw::PreferencesPage {
    let page = page("storage", "Storage", icons::STORAGE);
    let cleanup = group(&page, "Worktree cleanup");
    choice(
        &cleanup,
        app,
        "Remove worktrees after",
        "",
        &[
            ("Never", None),
            ("1 day", Some(1)),
            ("3 days", Some(3)),
            ("7 days", Some(7)),
            ("14 days", Some(14)),
            ("30 days", Some(30)),
        ],
        |settings| settings.worktree_cleanup_after_days,
        |settings, value| settings.worktree_cleanup_after_days = value,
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
        "Only worktrees Local Studio created, never ones with uncommitted changes or used by an active thread. Branches are kept; the jj history in the folder is not.",
    ));
    let now = adw::ButtonRow::builder().title("Clean Up Now").start_icon_name(icons::DELETE).build();
    now.set_action_name(Some("win.cleanup-worktrees"));
    cleanup.add(&now);
    page
}

fn local_page(app: &Rc<App>, fleet: &crate::fleet::Fleet) -> adw::PreferencesPage {
    let page = page("local", "Local", icons::SERVER);
    let controller = group(&page, "Controller");
    controller.set_description(Some("The Local controller serves models on this machine and links your fleet."));
    let open = gtk::Button::with_label("Open Local");
    open.add_css_class("flat");
    let weak = Rc::downgrade(app);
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
        &adw::EntryRow::builder().title("Controller URL").build(),
        |settings| settings.local_controller_url.as_str(),
        |settings, value| {
            settings.local_controller_url = value;
        },
    );
    entry(
        &controller,
        app,
        adw::PasswordEntryRow::builder().title("Fleet key").build().upcast_ref(),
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

pub fn model_name(model: &ModelOption) -> &str {
    if model.name.is_empty() {
        &model.id
    } else {
        &model.name
    }
}

fn model_row(app: &Weak<App>, state: &State, model: &ModelOption) -> adw::ActionRow {
    let favorite = state.favorites.iter().any(|known| same_model(known, model));
    let hidden = state.hidden.iter().any(|known| same_model(known, model));
    let row = adw::ActionRow::builder()
        .title(format::escape(model_name(model)))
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
    row.add_suffix(&crate::skills::distill_button(app, model));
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
