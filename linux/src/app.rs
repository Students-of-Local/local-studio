use std::borrow::Cow;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::{Rc, Weak};

use adw::prelude::*;
use gtk::gio;
use local_studio_core::{
    ChatWidth, ComputerUse, Connection, Delivery, FollowUpBehavior, Item, ItemKind, NotificationKind, NotificationMode,
    PromptDraft, Shelf, ThreadSettings, TranscriptOp, Update,
};

use crate::branches::BranchBar;
use crate::composer::Composer;
use crate::core::Core;
use crate::dashboard::LocalPage;
use crate::drawer::Drawer;
use crate::editor::Editors;
use crate::format;
use crate::goto::GotoFile;
use crate::header::Header;
use crate::pages::UsagePage;
use crate::panels::Panel;
use crate::panels::Surface;
use crate::pulls::PullsPage;
use crate::search::ProjectSearch;
use crate::settings::SettingsDialog;
use crate::sidebar::Sidebar;
use crate::state::{Page, PendingSend, State};
use crate::theme;
use crate::timeline::Timeline;

const LOCAL_ITEM: u64 = 1 << 62;

pub type Hook = Rc<dyn Fn(&Rc<App>)>;
type SavedAccels = Vec<(gtk::glib::GString, Vec<gtk::glib::GString>)>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Target {
    Commands,
    Mentions,
    Branches,
    Files,
    Preview,
    PanelPulls,
    PanelPull,
    PagePulls,
    PagePull,
    Devices,
    ProjectSearch,
    DiffBases,
    GotoFile,
    HashPulls,
    Skills,
    MessageImage,
    CommitFiles,
    TerminalCopy,
    TerminalChat,
    Provider,
    Distill,
    Optimize,
    Phone,
    Tunnel,
}

#[derive(Default, Clone, Copy)]
#[expect(clippy::struct_excessive_bools, reason = "each flag marks one independent surface to redraw")]
pub struct Dirty {
    pub sidebar: bool,
    pub header: bool,
    pub composer: bool,
    pub local: bool,
    pub usage: bool,
    pub settings: bool,
    pub page: bool,
    pub computer: bool,
}

impl Dirty {
    pub fn all() -> Self {
        Self {
            sidebar: true,
            header: true,
            composer: true,
            local: true,
            usage: true,
            settings: true,
            page: true,
            computer: true,
        }
    }
}

pub struct App {
    pub core: Core,
    pub state: RefCell<State>,
    pub syncing: Cell<bool>,
    pub application: adw::Application,
    pub window: adw::ApplicationWindow,
    pub toasts: adw::ToastOverlay,
    pub split: adw::OverlaySplitView,
    pub stack: gtk::Stack,
    pub conversation: gtk::Stack,
    pub banner: adw::Banner,
    pub banners: crate::banners::Banners,
    pub sidebar: Sidebar,
    pub header: Header,
    pub timeline: Timeline,
    pub composer: Composer,
    pub panel: Panel,
    pub drawer: Drawer,
    pub columns: gtk::Paned,
    pub goto: GotoFile,
    pub editors: Editors,
    pub saved_accels: RefCell<Option<SavedAccels>>,
    pub history: RefCell<(Vec<String>, usize)>,
    pub navigating: Cell<bool>,
    pub interactive: Cell<bool>,
    pub force_steer: Cell<bool>,
    pub wizard_shown: Cell<bool>,
    pub local: LocalPage,
    pub usage: UsagePage,
    pub pulls: PullsPage,
    pub branches: BranchBar,
    pub search: ProjectSearch,
    pub hero: Hero,
    pub settings: RefCell<Option<SettingsDialog>>,
    pub on_tick: RefCell<Option<Hook>>,
    pub requests: RefCell<HashMap<String, Target>>,
    pub undo: RefCell<Option<Hook>>,
    pub keys: crate::keyboard::Keys,
}

pub struct Hero {
    pub root: gtk::Box,
    title: gtk::Label,
    subtitle: gtk::Label,
    actions: gtk::Box,
    pub project: crate::picker::Picker,
}

impl App {
    #[expect(clippy::too_many_lines, reason = "one window layout built in place")]
    pub fn build(application: &adw::Application) -> Rc<Self> {
        theme::install();
        let app = Rc::new_cyclic(|weak: &Weak<App>| {
            let window = adw::ApplicationWindow::builder()
                .application(application)
                .title("Local Studio")
                .default_width(1280)
                .default_height(820)
                .build();
            let width = crate::prefs::get("sidebar-width").and_then(|value| value.parse::<f64>().ok()).unwrap_or(288.0);
            let split = adw::OverlaySplitView::builder()
                .min_sidebar_width(width)
                .max_sidebar_width(width)
                .sidebar_width_fraction(1.0)
                .build();
            let sidebar = Sidebar::new(Weak::clone(weak));
            let editors = Editors::detect();
            let header = Header::build(&editors.menu());
            let timeline = Timeline::new(Weak::clone(weak));
            let composer = Composer::new(Weak::clone(weak));
            let panel = Panel::new(Weak::clone(weak));
            let drawer = Drawer::new(Weak::clone(weak));
            let goto = GotoFile::new(Weak::clone(weak));
            let local = LocalPage::new(Weak::clone(weak));
            let usage = UsagePage::new(weak);
            let hero = Hero::new(Weak::clone(weak));
            let pulls = PullsPage::new(Weak::clone(weak));
            let branches = BranchBar::new(Weak::clone(weak));
            let search = ProjectSearch::new(Weak::clone(weak));
            let banner = adw::Banner::new("");
            let banners = crate::banners::Banners::new();
            let conversation = gtk::Stack::new();
            conversation.add_named(&hero.root, Some("hero"));
            conversation.add_named(&timeline.root, Some("timeline"));
            conversation.set_vexpand(true);
            let chat = gtk::Box::new(gtk::Orientation::Vertical, 0);
            chat.append(&banners.daemon);
            chat.append(&banners.kernel);
            chat.append(&conversation);
            chat.append(&composer.root);
            chat.append(&branches.root);
            let drop = crate::extras::drop_target(weak);
            let hint = gtk::Label::new(Some("Drop files to attach"));
            hint.add_css_class("ls-drop-hint");
            hint.set_can_target(false);
            hint.set_visible(false);
            let shown = hint.clone();
            drop.connect_current_drop_notify(move |target| shown.set_visible(target.current_drop().is_some()));
            chat.add_controller(drop);
            let chat_overlay = gtk::Overlay::new();
            chat_overlay.set_child(Some(&chat));
            chat_overlay.add_overlay(&hint);
            let column = gtk::Paned::new(gtk::Orientation::Vertical);
            column.set_start_child(Some(&chat_overlay));
            column.set_end_child(Some(&drawer.root));
            column.set_resize_end_child(false);
            column.set_shrink_end_child(false);
            column.set_shrink_start_child(false);
            column.set_position(520);
            column.connect_position_notify(|paned| {
                let height = paned.height();
                let minimum = height / 4;
                let maximum = height - 180;
                if maximum > minimum {
                    let position = paned.position().clamp(minimum, maximum);
                    if position != paned.position() {
                        paned.set_position(position);
                    }
                }
            });
            let columns = gtk::Paned::new(gtk::Orientation::Horizontal);
            columns.set_start_child(Some(&column));
            columns.set_end_child(Some(&panel.root));
            columns.set_resize_end_child(false);
            columns.set_shrink_end_child(false);
            columns.set_shrink_start_child(false);
            columns.set_position(760);
            let stack = gtk::Stack::new();
            stack.add_named(&columns, Some("thread"));
            stack.add_named(&local.root, Some("local"));
            stack.add_named(&usage.root, Some("usage"));
            stack.add_named(&pulls.root, Some("pulls"));
            let sidebar_view = adw::ToolbarView::new();
            sidebar_view.add_top_bar(&sidebar.header);
            sidebar_view.set_content(Some(&sidebar.root));
            sidebar_view.add_css_class("ls-sidebar");
            let sidebar_overlay = gtk::Overlay::new();
            sidebar_overlay.set_child(Some(&sidebar_view));
            sidebar_overlay.add_overlay(&sidebar_handle(&split));
            let content_view = adw::ToolbarView::new();
            content_view.add_top_bar(&header.bar);
            content_view.add_top_bar(&banner);
            content_view.add_top_bar(&banners.notice);
            content_view.add_top_bar(&banners.provider);
            content_view.add_top_bar(&banners.computer.root);
            content_view.set_content(Some(&stack));
            split.set_sidebar(Some(&sidebar_overlay));
            split.set_content(Some(&content_view));
            let toasts = adw::ToastOverlay::new();
            toasts.set_child(Some(&split));
            window.set_content(Some(&toasts));
            let breakpoint = adw::Breakpoint::new(adw::BreakpointCondition::new_length(
                adw::BreakpointConditionLengthType::MaxWidth,
                760.0,
                adw::LengthUnit::Sp,
            ));
            breakpoint.add_setter(&split, "collapsed", Some(&true.to_value()));
            window.add_breakpoint(breakpoint);
            App {
                core: Core::default(),
                state: RefCell::new(State::default()),
                syncing: Cell::new(false),
                application: application.clone(),
                window,
                toasts,
                split,
                stack,
                conversation,
                banner,
                banners,
                sidebar,
                header,
                timeline,
                composer,
                panel,
                drawer,
                columns,
                goto,
                editors,
                saved_accels: RefCell::new(None),
                history: RefCell::new((Vec::new(), 0)),
                navigating: Cell::new(false),
                interactive: Cell::new(false),
                force_steer: Cell::new(false),
                wizard_shown: Cell::new(false),
                local,
                usage,
                hero,
                settings: RefCell::new(None),
                on_tick: RefCell::new(None),
                requests: RefCell::new(HashMap::new()),
                undo: RefCell::new(None),
                keys: crate::keyboard::Keys::default(),
                pulls,
                branches,
                search,
            }
        });
        app.sidebar.bind_split(&app.split);
        app.header.bind_split(&app.split);
        crate::actions::install(&app);
        let weak = Rc::downgrade(&app);
        theme::on_colors(move |colors| {
            if let Some(app) = weak.upgrade() {
                app.drawer.set_colors(colors);
                crate::highlight::recolor(&colors.syntax);
                app.panel.diff.set_colors();
                app.timeline.recolor();
            }
        });
        app.render(Dirty::all());
        app
    }

    pub fn start_core(self: &Rc<Self>) {
        let started = self.core.start(upgrading(Rc::downgrade(self), Self::tick));
        if let Err(error) = started {
            self.show_banner(&error.to_string());
        }
    }

    pub fn tick(self: &Rc<Self>) {
        let updates = self.core.tick();
        if !updates.is_empty() {
            self.apply(updates);
        }
        let hook = self.on_tick.borrow().as_ref().map(Rc::clone);
        if let Some(hook) = hook {
            hook(self);
        }
    }

    pub fn apply(self: &Rc<Self>, updates: Vec<Update>) {
        let mut dirty = Dirty::default();
        for update in updates {
            self.apply_one(update, &mut dirty);
        }
        self.render(dirty);
    }

    #[expect(clippy::too_many_lines, reason = "one arm per core update")]
    fn apply_one(self: &Rc<Self>, update: Update, dirty: &mut Dirty) {
        match update {
            Update::Connection { state } => {
                match &state {
                    Connection::Ready => {
                        self.banner.set_revealed(false);
                        self.core.run(local_studio_core::Studio::load_providers);
                    }
                    Connection::Lost { reason } => {
                        self.show_banner(&format!("Disconnected from the Eukhe daemon: {reason}"));
                    }
                    Connection::Connecting => {}
                }
                self.state.borrow_mut().connection = Some(state);
                dirty.composer = true;
            }
            Update::Projects { projects } => {
                let mut state = self.state.borrow_mut();
                state.filter =
                    state.filter.take().filter(|filter| projects.iter().any(|project| &project.id == filter));
                state.projects = projects;
                for project in state.projects.iter().filter(|project| !state.scripts.contains_key(&project.id)) {
                    self.core.run(|studio| studio.load_project_settings(project.id.clone()));
                }
                drop(state);
                dirty.sidebar = true;
                dirty.header = true;
                dirty.page = true;
            }
            Update::Threads { threads } => {
                self.state.borrow_mut().threads = threads;
                dirty.sidebar = true;
                dirty.header = true;
                dirty.page = true;
            }
            Update::ArchivedThreads { request: _, threads } => {
                self.state.borrow_mut().archived = threads;
                dirty.settings = true;
            }
            Update::ThreadStarted { draft, thread } => {
                let mut state = self.state.borrow_mut();
                if state.draft.as_deref() == Some(draft.as_str()) || draft.starts_with("fork:") {
                    state.draft = None;
                    drop(state);
                    self.select_thread(Some(thread));
                }
            }
            Update::Thread { thread, info } => {
                let mut state = self.state.borrow_mut();
                if state.selected.as_deref() == Some(thread.as_str()) {
                    let info = crate::state::continued(info, state.info.as_ref());
                    let start = |info: Option<&local_studio_core::ThreadInfo>| {
                        info.filter(|info| info.busy).and_then(|info| info.run_started_at)
                    };
                    dirty.sidebar |= start(state.info.as_ref()) != start(Some(&info));
                    state.info = Some(info);
                    dirty.header = true;
                    dirty.composer = true;
                }
            }
            Update::Transcript { thread, op } => {
                let focused = self.state.borrow().selected.as_deref() == Some(thread.as_str());
                if focused {
                    dirty.page |= matches!(op, TranscriptOp::Reset { .. });
                    self.timeline.apply(op);
                    self.timeline.refresh_minimap();
                    dirty.composer |= self.render_pending();
                }
            }
            Update::Subagents { thread, agents } => {
                let focused = self.state.borrow().selected.as_deref() == Some(thread.as_str());
                let running = agents.iter().filter(|agent| agent.running).count();
                self.state.borrow_mut().subagents.insert(thread, agents);
                if focused {
                    self.header.set_agents(running);
                    self.refresh_showing(Surface::Agents);
                }
            }
            Update::Skills { request, skills } => {
                if self.take_request(&request) == Some(Target::Skills) {
                    self.composer.extras.skills_loaded(skills);
                }
            }
            Update::MessageImage { request, mime_type: _, data } => {
                if self.take_request(&request) == Some(Target::MessageImage) {
                    crate::images::show(self, &data);
                }
            }
            Update::Queue { thread, queued } => {
                let mut state = self.state.borrow_mut();
                if state.selected.as_deref() == Some(thread.as_str()) {
                    state.queue = queued;
                    dirty.composer = true;
                    drop(state);
                    self.render_pending();
                }
            }
            Update::Sent { .. } => {}
            Update::ComposerText { thread, text } => {
                if self.state.borrow().selected.as_deref() == Some(thread.as_str()) {
                    self.composer.set_text(&text);
                }
            }
            Update::Suggestion { composer, suggestion } => self.composer.suggested(self, &composer, suggestion),
            Update::Models { models, favorites, hidden } => {
                let mut state = self.state.borrow_mut();
                state.models = models;
                state.favorites = favorites;
                state.hidden = hidden;
                dirty.composer = true;
                dirty.settings = true;
            }
            Update::DaemonDefault { model, thinking_level } => {
                let mut state = self.state.borrow_mut();
                state.daemon_model = model;
                state.daemon_thinking = thinking_level;
                dirty.composer = true;
                dirty.settings = true;
            }
            Update::Commands { request, commands } => {
                if self.take_request(&request) == Some(Target::Commands) {
                    self.composer.extras.commands_loaded(commands);
                }
            }
            Update::Branches { request, branches, total } => match self.take_request(&request) {
                Some(Target::Branches) => self.branches.loaded(&branches, total),
                Some(Target::DiffBases) => {
                    self.panel.diff.bases_loaded(branches.into_iter().map(|branch| branch.name).collect());
                }
                _ => {}
            },
            Update::Files { request, entries } => {
                if self.take_request(&request) == Some(Target::Files) {
                    self.panel.files.loaded(entries);
                }
            }
            Update::FileContent { request, path, content } => {
                if self.take_request(&request) == Some(Target::Preview) {
                    self.panel.files.preview(&path, &content);
                }
            }
            Update::SearchResults { request, results } => match self.take_request(&request) {
                Some(Target::Mentions) => self.composer.extras.mentions_loaded(&request, &results),
                Some(Target::ProjectSearch) => self.search.loaded(&request, results),
                Some(Target::GotoFile) => self.goto.loaded(&request, results),
                _ => {}
            },
            Update::PullRequests { request, pulls } => match self.take_request(&request) {
                Some(Target::PanelPulls) => self.panel.pulls.loaded(&pulls),
                Some(Target::PagePulls) => self.pulls.loaded(pulls),
                Some(Target::HashPulls) => self.composer.extras.pulls_loaded(pulls),
                _ => {}
            },
            Update::PullRequestDetail { request, detail } => match self.take_request(&request) {
                Some(Target::PanelPull) => self.panel.pulls.detail(&detail),
                Some(Target::PagePull) => self.pulls.detail(&detail),
                _ => {}
            },
            Update::Devices { request, devices } => {
                if self.take_request(&request) == Some(Target::Devices) {
                    self.panel.devices.loaded(&devices);
                }
            }
            Update::ThreadSearch { hits, .. } => {
                self.sidebar.search_loaded(hits);
                dirty.sidebar = true;
            }
            Update::Notification { thread, kind, title, body } => self.notify(&thread, kind, &title, &body),
            Update::ComputerUse { thread, state } => {
                let mut current = self.state.borrow_mut();
                match state {
                    ComputerUse::Idle => {
                        current.computer.remove(&thread);
                        drop(current);
                        self.application.withdraw_notification(&format!("computer:{thread}"));
                    }
                    ComputerUse::Driving { .. } => {
                        current.computer.insert(thread, state);
                    }
                }
                dirty.sidebar = true;
                dirty.computer = true;
            }
            Update::ComputerBar { thread } => {
                self.state.borrow_mut().computer_bar = thread;
                dirty.computer = true;
            }
            Update::ComputerSwitch { on } => {
                self.state.borrow_mut().computer_switch = Some(on);
                dirty.settings = true;
            }
            Update::BrowserUse { state } => {
                self.state.borrow_mut().browser_use = Some(state);
                dirty.settings = true;
            }
            Update::Remote { state } => {
                self.state.borrow_mut().remote = Some(state);
                dirty.settings = true;
            }
            Update::RemotePairing { request, pairing } => {
                self.take_request(&request);
                if let Some(settings) = self.settings.borrow().as_ref() {
                    settings.phone().show_code(self, &pairing);
                }
            }
            Update::GitStatus { project, status } => {
                self.state.borrow_mut().git.insert(project, status);
                dirty.header = true;
            }
            Update::Diff { request, files } => {
                if self.take_request(&request) == Some(Target::CommitFiles) {
                    crate::commit::files_loaded(&files);
                } else {
                    self.panel.diff.loaded(&request, files);
                }
            }
            Update::TurnUndone { request: _, thread: _, outcome } => {
                crate::flows::turn_undone(self, &outcome);
                self.refresh_showing(Surface::Diff);
            }
            Update::TurnDiff { request, thread: _, outcome } => self.panel.diff.turn_loaded(&request, outcome),
            Update::TerminalOpened { request, terminal } => {
                self.drawer.opened(&request, &terminal);
            }
            Update::TerminalFrame { terminal, frame } => self.drawer.frame(&terminal, frame),
            Update::TerminalText { request, terminal: _, text } => {
                if let Some(target @ (Target::TerminalCopy | Target::TerminalChat)) = self.take_request(&request) {
                    Drawer::text_arrived(self, target, &text);
                }
            }
            Update::TerminalExited { terminal, code } => self.drawer.exited(&terminal, code),
            Update::Usage { request: _, report } => {
                self.state.borrow_mut().usage = Some(report);
                dirty.usage = true;
            }
            Update::Local { request, snapshot } => {
                self.local.settled(&request, None);
                self.state.borrow_mut().local = Some(snapshot);
                dirty.local = true;
            }
            Update::Distills { distills } => {
                self.state.borrow_mut().distills = distills;
                dirty.settings = true;
            }
            Update::Optimizer { bundled } => {
                self.state.borrow_mut().optimizer_bundled = bundled;
                dirty.local = true;
            }
            Update::Optimization { thread, outcome } => {
                let mut state = self.state.borrow_mut();
                if let Some(run) = state.optimizer_runs.iter_mut().rev().find(|run| run.thread == thread) {
                    run.outcome = Some(outcome);
                }
                dirty.local = true;
            }
            Update::LocalDashboard { dashboard } => {
                self.state.borrow_mut().dashboard = Some(dashboard);
                dirty.local = true;
            }
            Update::Providers { providers, engines, errors } => {
                let mut state = self.state.borrow_mut();
                state.providers = providers;
                state.engines = engines;
                state.provider_errors = errors;
                state.providers_loaded = true;
                drop(state);
                dirty.settings = true;
                dirty.header = true;
            }
            Update::Settings { settings } => {
                self.apply_settings(&settings);
                let onboard =
                    self.interactive.get() && !settings.onboarding_completed && !self.wizard_shown.replace(true);
                self.state.borrow_mut().settings = settings;
                if onboard {
                    gtk::glib::idle_add_local_once(upgrading(Rc::downgrade(self), crate::wizard::present));
                }
                dirty.composer = true;
                dirty.sidebar = true;
                dirty.settings = true;
            }
            Update::Keybindings { bindings } => {
                self.state.borrow_mut().keybindings = bindings;
                crate::bindings::apply(self);
                dirty.settings = true;
            }
            Update::ProjectScripts { project, scripts } => {
                for script in scripts.iter().filter(|script| !script.id.contains('\'')) {
                    let accel = script.keybinding.as_deref().map(crate::format::accelerator);
                    self.application.set_accels_for_action(
                        &format!("win.run-script('{}')", script.id),
                        accel.as_deref().as_slice(),
                    );
                }
                self.state.borrow_mut().scripts.insert(project, scripts);
                dirty.header = true;
                crate::project::refresh(self);
            }
            Update::ProjectSettings { project, settings, effective } => {
                let mut state = self.state.borrow_mut();
                state.project_settings.insert(project.clone(), settings);
                state.effective.insert(project, effective);
                drop(state);
                crate::project::refresh(self);
                dirty.composer = true;
            }
            Update::WorktreeSetup { thread, stages, done, error } => {
                self.state.borrow_mut().setup.insert(thread, crate::state::Setup { stages, done, error });
                dirty.composer = true;
            }
            Update::Daemon { socket, version, pid, mismatch } => {
                self.banners.render_daemon(mismatch.as_ref());
                self.state.borrow_mut().daemon = Some(crate::state::DaemonInfo { socket, version, pid, mismatch });
                dirty.settings = true;
            }
            Update::Kernel { state } => {
                let fresh = self.state.borrow().kernel.as_ref().map(std::mem::discriminant)
                    != Some(std::mem::discriminant(&state));
                self.banners.render_kernel(Some(&state), fresh);
                self.state.borrow_mut().kernel = Some(state);
                dirty.settings = true;
            }
            Update::ProviderModels { request, base_url, models } => {
                if self.take_request(&request) == Some(Target::Provider) {
                    crate::providers::discovered(&request, &base_url, models);
                }
            }
            Update::RequestDone { request, message } => match self.take_request(&request) {
                Some(Target::Provider) => crate::providers::done(self, &request, &message),
                Some(Target::Distill | Target::Phone) => {}
                Some(Target::Tunnel) => {
                    if let Some(settings) = self.settings.borrow().as_ref() {
                        settings.phone().tunnel_saved(self.state.borrow().remote.as_ref());
                    }
                }
                Some(Target::Optimize) => {
                    let mut state = self.state.borrow_mut();
                    if let Some((controller, port)) = state.optimize_pending.remove(&request) {
                        state.optimizer_runs.push(crate::skills::OptimizerRun {
                            thread: message,
                            controller,
                            port,
                            outcome: None,
                        });
                    }
                    dirty.local = true;
                }
                _ => self.toast(&message),
            },
            Update::RequestFailed { request, message } => {
                if self.send_failed(&request, &message) {
                    return;
                }
                self.local.settled(&request, Some(&message));
                dirty.local = true;
                if self.usage.failed(&request, &message) {
                    dirty.usage = true;
                    return;
                }
                match self.take_request(&request) {
                    Some(Target::Mentions | Target::Commands) => {}
                    Some(Target::PanelPulls | Target::PanelPull) => self.panel.pulls.failed(&message),
                    Some(Target::PagePulls | Target::PagePull) => self.pulls.failed(&message),
                    Some(Target::Files | Target::Preview) => self.panel.files.failed(&message),
                    Some(Target::Devices) => self.panel.devices.failed(&message),
                    Some(Target::Provider) => crate::providers::failed(self, &request, &message),
                    Some(Target::Phone) => {
                        if let Some(settings) = self.settings.borrow().as_ref() {
                            settings.phone().toast(&message);
                        }
                    }
                    Some(Target::Tunnel) => {
                        if let Some(settings) = self.settings.borrow().as_ref() {
                            settings.phone().tunnel_failed(&message);
                        }
                    }
                    Some(Target::Distill) => self.show_notice(&format!("The distill could not start: {message}")),
                    Some(Target::Optimize) => {
                        self.state.borrow_mut().optimize_pending.remove(&request);
                        self.show_notice(&format!("The optimizer could not start: {message}"));
                    }
                    _ => self.toast(&message),
                }
            }
            Update::Notice { level, text } => match level {
                local_studio_core::NoticeLevel::Error | local_studio_core::NoticeLevel::Warning => {
                    self.show_notice(&text);
                }
                local_studio_core::NoticeLevel::Info => self.toast(&text),
            },
        }
    }

    pub fn render(self: &Rc<Self>, dirty: Dirty) {
        self.syncing.set(true);
        {
            let state = self.state.borrow();
            if dirty.sidebar {
                self.sidebar.render(&state);
            }
            if dirty.computer || dirty.page {
                self.banners.computer.render(&state);
            }
            if dirty.header || dirty.page {
                self.header.render(&state);
                self.banners.render(&state);
            }
            if dirty.composer || dirty.page || dirty.header {
                self.composer.render(&state);
                self.branches.render(&state);
            }
            if dirty.page {
                self.render_page(&state);
            }
            if dirty.local {
                self.local.render(&state);
                if let Some(dialog) = self.settings.borrow().as_ref() {
                    dialog.render_local(&state);
                }
            }
            if dirty.usage {
                self.usage.render(&state);
            }
        }
        self.syncing.set(false);
        if dirty.settings {
            let dialog = self.settings.borrow().clone();
            if let Some(dialog) = dialog {
                dialog.refresh(self);
            }
        }
    }

    fn render_page(&self, state: &State) {
        let page = match state.page {
            Page::Thread => "thread",
            Page::Local => "local",
            Page::Usage => "usage",
            Page::PullRequests => "pulls",
        };
        self.stack.set_visible_child_name(page);
        let actions = ["toggle-panel", "toggle-terminal", "toggle-diff"]
            .into_iter()
            .filter_map(|name| self.window.lookup_action(name).and_downcast::<gio::SimpleAction>());
        for action in actions {
            action.set_enabled(state.page == Page::Thread);
        }
        if state.selected.is_none() {
            self.conversation.set_visible_child_name("hero");
            self.hero.render(state);
        } else {
            self.conversation.set_visible_child_name("timeline");
        }
    }

    pub fn navigate(self: &Rc<Self>, delta: isize) {
        let thread = {
            let mut history = self.history.borrow_mut();
            let Some(next) = history.1.checked_add_signed(delta) else { return };
            let Some(thread) = history.0.get(next).cloned() else { return };
            history.1 = next;
            thread
        };
        self.navigating.set(true);
        self.select_thread(Some(thread));
        self.navigating.set(false);
    }

    pub fn select_thread(self: &Rc<Self>, thread: Option<String>) {
        self.keys.visited(thread.as_deref());
        if let (Some(id), false) = (&thread, self.navigating.get()) {
            let mut history = self.history.borrow_mut();
            let keep = (history.1 + 1).min(history.0.len());
            history.0.truncate(keep);
            if history.0.last() != Some(id) {
                history.0.push(id.clone());
            }
            history.1 = history.0.len() - 1;
        }
        {
            let mut state = self.state.borrow_mut();
            if state.selected == thread && state.page == Page::Thread {
                return;
            }
            if let Some(thread) = &thread {
                state.draft_project = state.row(thread).and_then(|row| row.project.clone());
            }
            state.selected.clone_from(&thread);
            state.page = Page::Thread;
            state.info = None;
            state.queue.clear();
        }
        self.timeline.clear();
        self.render_pending();
        self.composer.reset();
        self.core.run(|studio| studio.select_thread(thread.clone()));
        let running = thread.as_deref().map_or(0, |id| {
            self.state
                .borrow()
                .subagents
                .get(id)
                .map_or(0, |agents| agents.iter().filter(|agent| agent.running).count())
        });
        self.header.set_agents(running);
        self.render(Dirty::all());
        let unread = thread.as_deref().and_then(|id| self.state.borrow().row(id).map(|row| row.unread));
        if let (Some(thread), Some(true)) = (thread, unread) {
            self.core.run(|studio| studio.mark_unread(thread, false));
        }
    }

    pub fn new_thread(self: &Rc<Self>, project: Option<String>) {
        {
            let mut state = self.state.borrow_mut();
            let project = project.or_else(|| state.current_project().map(str::to_owned));
            state.selected = None;
            state.info = None;
            state.queue.clear();
            state.draft_project = project;
            state.page = Page::Thread;
        }
        self.timeline.clear();
        self.branches.reset();
        self.core.run(|studio| studio.select_thread(None));
        self.render(Dirty::all());
        self.composer.focus();
    }

    pub fn open_page(self: &Rc<Self>, page: Page) {
        self.state.borrow_mut().page = page;
        match page {
            Page::Thread => {}
            Page::Local => self.local.refresh(self),
            Page::Usage => self.usage.refresh(self),
            Page::PullRequests => self.pulls.refresh(self),
        }
        self.render(Dirty { page: true, header: true, sidebar: true, ..Dirty::default() });
    }

    pub fn ask(&self, target: Target) -> String {
        let request = self.core.request();
        self.requests.borrow_mut().insert(request.clone(), target);
        request
    }

    fn take_request(&self, request: &str) -> Option<Target> {
        self.requests.borrow_mut().remove(request)
    }

    fn refresh_showing(&self, kind: Surface) {
        if self.panel.showing(kind) {
            self.panel.refresh(kind, false);
        }
    }

    pub fn send(self: &Rc<Self>, prompt: PromptDraft, draft: String) {
        let mut state = self.state.borrow_mut();
        if let Some(thread) = state.selected.clone() {
            let busy = state.info.as_ref().is_some_and(|info| info.busy);
            let forced = self.force_steer.take();
            let steer = busy && (forced || state.settings.follow_up_behavior == FollowUpBehavior::Steer);
            let request = self.core.request();
            let text = prompt.text.trim().to_string();
            let queue_baseline = state.queue.iter().filter(|queued| queued.text.trim() == text).count();
            state.pending.push(PendingSend {
                request: request.clone(),
                thread: thread.clone(),
                baseline: self.timeline.user_count(&text),
                text,
                draft,
                images: u32::try_from(prompt.images.len()).unwrap_or(u32::MAX),
                queued: busy,
                queue_baseline,
            });
            drop(state);
            self.core.run(|studio| {
                studio.send(request, thread, prompt, if steer { Delivery::Steer } else { Delivery::Queue });
            });
            self.render_pending();
            self.render(Dirty { composer: true, ..Dirty::default() });
            return;
        }
        state.drafts += 1;
        let draft = format!("gtk-draft-{}", state.drafts);
        state.draft = Some(draft.clone());
        let project = state.draft_project.clone().or_else(|| state.current_project().map(str::to_owned));
        let model = state.active_model().map(Cow::into_owned);
        let worktree = self.branches.choice(&state, &draft);
        let settings = ThreadSettings {
            provider: model.as_ref().map(|model| model.provider.clone()),
            model: model.as_ref().map(|model| model.model.clone()),
            thinking_level: state.active_thinking().map(str::to_owned),
            worktree,
        };
        let compare = std::mem::take(&mut state.draft_settings.compare);
        let models: Vec<local_studio_core::ModelKey> = model.into_iter().chain(compare).collect();
        drop(state);
        if models.len() > 1 {
            self.core.run(|studio| studio.start_threads(draft, project, prompt, settings, models));
        } else {
            self.core.run(|studio| studio.start_thread(draft, project, prompt, settings));
        }
    }

    pub fn render_pending(&self) -> bool {
        let removed;
        let bubbles: Vec<Item> = {
            let mut state = self.state.borrow_mut();
            let State { selected, queue, pending, .. } = &mut *state;
            let before = pending.len();
            pending.retain(|pending| {
                Some(&pending.thread) != selected.as_ref()
                    || (self.timeline.user_count(&pending.text) <= pending.baseline
                        && queue.iter().filter(|queued| queued.text.trim() == pending.text).count()
                            <= pending.queue_baseline)
            });
            removed = pending.len() != before;
            pending
                .iter()
                .filter(|pending| Some(&pending.thread) == selected.as_ref() && !pending.queued)
                .enumerate()
                .map(|(index, pending)| Item {
                    id: LOCAL_ITEM + index as u64,
                    turn: u64::MAX,
                    created_at: None,
                    kind: ItemKind::User {
                        text: pending.text.clone(),
                        images: pending.images,
                        entry: None,
                        thumbnails: Vec::new(),
                    },
                })
                .collect()
        };
        self.timeline.set_local(bubbles);
        removed
    }

    fn send_failed(self: &Rc<Self>, request: &str, message: &str) -> bool {
        let pending = {
            let mut state = self.state.borrow_mut();
            let Some(index) = state.pending.iter().position(|pending| pending.request == request) else { return false };
            state.pending.remove(index)
        };
        self.render_pending();
        self.toast(&format!("Could not send the message: {message}"));
        if self.state.borrow().selected.as_deref() == Some(pending.thread.as_str())
            && self.composer.text().trim().is_empty()
        {
            self.composer.set_text(&pending.draft);
        }
        self.render(Dirty { composer: true, ..Dirty::default() });
        true
    }

    pub fn add_project(self: &Rc<Self>) {
        let dialog = gtk::FileDialog::builder().title("Add Project").modal(true).build();
        {
            let state = self.state.borrow();
            let base = &state.settings.add_project_base_directory;
            if !base.is_empty() {
                dialog.set_initial_folder(Some(&gio::File::for_path(base)));
            }
        }
        let weak = Rc::downgrade(self);
        dialog.select_folder(Some(&self.window), None::<&gio::Cancellable>, move |result| {
            let Some(app) = weak.upgrade() else { return };
            if let Some(path) = result.ok().and_then(|folder| folder.path()) {
                app.core.run(|studio| studio.add_project(path.to_string_lossy().into_owned()));
            }
        });
    }

    pub fn open_settings(self: &Rc<Self>, page: Option<&str>) {
        let dialog = SettingsDialog::new(self);
        if let Some(page) = page {
            dialog.show_page(page);
        }
        dialog.present(self);
        self.settings.replace(Some(dialog));
        self.core.run(|studio| {
            studio.load_providers();
        });
        let request = self.core.request();
        self.core.run(|studio| studio.list_archived(request));
    }

    pub fn apply_settings(&self, settings: &local_studio_core::Settings) {
        theme::color_scheme(settings.color_scheme);
        theme::apply(settings);
        let width = match settings.chat_width {
            ChatWidth::Normal => 820,
            ChatWidth::Wide => 1150,
            ChatWidth::Full => 4000,
        };
        self.timeline.set_width(width);
        self.composer.root.set_maximum_size(width);
        self.branches.root.set_maximum_size(width);
        self.panel.diff.apply_settings(settings);
        self.drawer.set_font(&settings.terminal_font, settings.terminal_font_size);
        self.drawer.set_blink(settings.terminal_cursor_blink);
    }

    pub fn open_surface(self: &Rc<Self>, kind: Surface) {
        if kind == Surface::Terminal {
            self.drawer.show(self);
        } else {
            self.panel.show(kind);
        }
    }

    pub fn set_panel_maximized(&self, maximized: bool) {
        if let Some(start) = self.columns.start_child() {
            start.set_visible(!maximized);
        }
        self.panel.set_maximized(maximized);
    }

    pub fn terminal_focus(&self, focused: bool) {
        if !focused {
            for (action, accels) in self.saved_accels.take().into_iter().flatten() {
                let accels: Vec<&str> = accels.iter().map(gtk::glib::GString::as_str).collect();
                self.application.set_accels_for_action(&action, &accels);
            }
            return;
        }
        if self.saved_accels.borrow().is_some() {
            return;
        }
        let saved: SavedAccels = self
            .application
            .list_action_descriptions()
            .into_iter()
            .map(|action| {
                let accels = self.application.accels_for_action(&action);
                (action, accels)
            })
            .filter(|(action, accels)| {
                !accels.is_empty() && !crate::keyboard::TERMINAL_ACCELS.contains(&action.as_str())
            })
            .collect();
        for (action, _) in &saved {
            self.application.set_accels_for_action(action, &[]);
        }
        self.saved_accels.replace(Some(saved));
    }

    pub fn toast(&self, text: &str) {
        let toast = adw::Toast::new(&format::escape(text));
        toast.set_timeout(4);
        self.toasts.add_toast(toast);
    }

    pub fn show_notice(&self, text: &str) {
        self.banners.show_notice(text);
    }

    fn show_banner(&self, text: &str) {
        self.banner.set_title(&format::escape(text));
        self.banner.set_revealed(true);
    }

    fn notify(&self, thread: &str, kind: NotificationKind, title: &str, body: &str) {
        let (mode, in_app, selected) = {
            let state = self.state.borrow();
            (
                state.settings.notifications,
                state.settings.in_app_notifications,
                state.selected.as_deref() == Some(thread),
            )
        };
        let focused = self.window.is_active() && selected;
        if focused {
            return;
        }
        if in_app {
            self.toast(&format!("{title}: {body}"));
        }
        let (priority, sound) = match kind {
            NotificationKind::TurnDone => (gio::NotificationPriority::Normal, crate::sound::Sound::Completion),
            NotificationKind::Failed | NotificationKind::ComputerInUse => {
                (gio::NotificationPriority::High, crate::sound::Sound::Input)
            }
        };
        if matches!(mode, NotificationMode::Notifications | NotificationMode::NotificationsAndSound) {
            let notification = gio::Notification::new(title);
            notification.set_body(Some(body));
            notification.set_priority(priority);
            notification.set_default_action_and_target_value("app.open-thread", Some(&thread.to_variant()));
            let id = if matches!(kind, NotificationKind::ComputerInUse) {
                notification.add_button_with_target_value("Stop", "app.thread-stop", Some(&thread.to_variant()));
                format!("computer:{thread}")
            } else {
                thread.to_string()
            };
            self.application.send_notification(Some(&id), &notification);
        }
        if matches!(mode, NotificationMode::Sound | NotificationMode::NotificationsAndSound) {
            crate::sound::play(sound);
        }
    }

    pub fn shelf_of(&self, thread: &str) -> Option<Shelf> {
        self.state.borrow().row(thread).map(|row| row.shelf)
    }
}

fn upgrading(weak: Weak<App>, action: impl Fn(&Rc<App>)) -> impl Fn() {
    move || {
        if let Some(app) = weak.upgrade() {
            action(&app);
        }
    }
}

fn sidebar_handle(split: &adw::OverlaySplitView) -> gtk::Box {
    let handle = gtk::Box::new(gtk::Orientation::Vertical, 0);
    handle.set_halign(gtk::Align::End);
    handle.set_width_request(6);
    handle.add_css_class("ls-sidebar-handle");
    handle.set_cursor_from_name(Some("col-resize"));
    let drag = gtk::GestureDrag::new();
    let start = Rc::new(Cell::new(0.0));
    let (begin, moving) = (Rc::clone(&start), split.clone());
    drag.connect_drag_begin(move |_, _, _| begin.set(moving.max_sidebar_width()));
    let resizing = split.clone();
    drag.connect_drag_update(move |_, dx, _| {
        let width = (start.get() + dx).clamp(220.0, 480.0).round();
        resizing.set_min_sidebar_width(width);
        resizing.set_max_sidebar_width(width);
    });
    let saving = split.clone();
    drag.connect_drag_end(move |_, _, _| crate::prefs::set("sidebar-width", &saving.max_sidebar_width().to_string()));
    handle.add_controller(drag);
    let reset = gtk::GestureClick::new();
    let resetting = split.clone();
    reset.connect_pressed(move |_, presses, _, _| {
        if presses == 2 {
            resetting.set_min_sidebar_width(288.0);
            resetting.set_max_sidebar_width(288.0);
            crate::prefs::set("sidebar-width", "288");
        }
    });
    handle.add_controller(reset);
    handle
}

impl Hero {
    fn new(app: Weak<App>) -> Self {
        let root = gtk::Box::new(gtk::Orientation::Vertical, 10);
        root.set_valign(gtk::Align::Center);
        root.set_halign(gtk::Align::Center);
        root.set_vexpand(true);
        let title = gtk::Label::new(None);
        title.add_css_class("ls-hero");
        let subtitle = gtk::Label::new(None);
        subtitle.add_css_class("dim-label");
        let actions = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        actions.set_halign(gtk::Align::Center);
        actions.set_margin_top(8);
        let add = gtk::Button::with_label("Add project");
        add.add_css_class("pill");
        add.add_css_class("suggested-action");
        let add_project = upgrading(Weak::clone(&app), App::add_project);
        add.connect_clicked(move |_| add_project());
        let project = crate::picker::projects(&app);
        project.button.set_halign(gtk::Align::Center);
        let without = gtk::Button::with_label("Start without a project");
        without.add_css_class("pill");
        let start_without = upgrading(app, |app| {
            app.state.borrow_mut().draft_project = None;
            app.composer.focus();
        });
        without.connect_clicked(move |_| start_without());
        actions.append(&add);
        actions.append(&without);
        root.append(&title);
        root.append(&subtitle);
        root.append(&project.button);
        root.append(&actions);
        Self { root, title, subtitle, actions, project }
    }

    fn render(&self, state: &State) {
        let empty = state.projects.is_empty();
        let title = state
            .project_name(state.draft_project.as_deref())
            .filter(|_| !empty)
            .map_or(Cow::Borrowed("What should we work on?"), |name| {
                Cow::Owned(format!("What should we build in {name}?"))
            });
        self.title.set_label(&title);
        self.subtitle.set_visible(empty);
        self.actions.set_visible(empty);
        self.project.button.set_visible(!empty);
        if empty {
            self.subtitle.set_label("Add a project, or start without one.");
        } else {
            crate::picker::render_projects(&self.project, state);
        }
    }
}
