use std::borrow::Cow;
use std::fmt::Write as _;
use std::rc::Weak;

use adw::prelude::*;

use local_studio_core::{ComputerAccess, ProjectScript};

use crate::actions;
use crate::app::App;
use crate::icons;
use crate::state::{Page, State};

pub struct Header {
    pub bar: adw::HeaderBar,
    toggle: gtk::ToggleButton,
    back: gtk::Button,
    crumb: gtk::MenuButton,
    project: gtk::Label,
    slash: gtk::Label,
    title: gtk::Label,
    chevron: gtk::Image,
    titles: gtk::Box,
    page_title: gtk::Label,
    branch: gtk::Label,
    panel: gtk::Overlay,
    badge: gtk::Label,
    terminal: gtk::Button,
    git: adw::SplitButton,
    open: adw::SplitButton,
    scripts: gtk::MenuButton,
    computer: gtk::Image,
}

impl Header {
    pub fn build(app: &Weak<App>, editors: &gtk::gio::Menu) -> Self {
        let bar = adw::HeaderBar::new();
        let toggle = gtk::ToggleButton::builder().icon_name(icons::SIDEBAR).build();
        icons::describe(&toggle, "Toggle Sidebar (Ctrl+B)");
        bar.pack_start(&toggle);
        let back = icons::button(icons::BACK, "Back to Threads");
        back.set_action_name(Some("win.back-to-thread"));
        back.set_visible(false);
        bar.pack_start(&back);
        let project = gtk::Label::new(None);
        project.add_css_class("ls-crumb-project");
        let slash = gtk::Label::new(Some("/"));
        slash.add_css_class("dim-label");
        let title = gtk::Label::new(None);
        title.add_css_class("ls-crumb-title");
        title.set_ellipsize(gtk::pango::EllipsizeMode::End);
        title.set_max_width_chars(48);
        let chevron = icons::image(icons::EXPANDED);
        let crumb_box = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        crumb_box.append(&project);
        crumb_box.append(&slash);
        crumb_box.append(&title);
        crumb_box.append(&chevron);
        let crumb = gtk::MenuButton::builder().child(&crumb_box).build();
        crumb.add_css_class("flat");
        menu_on_open(app, &crumb, title_menu);
        let page_title = gtk::Label::new(None);
        page_title.add_css_class("ls-crumb-title");
        let titles = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        titles.append(&crumb);
        titles.append(&page_title);
        bar.set_title_widget(Some(&titles));
        bar.set_centering_policy(adw::CenteringPolicy::Loose);
        let terminal = icons::button(icons::TERMINAL, "Terminal (Ctrl+J)");
        terminal.set_action_name(Some("win.toggle-terminal"));
        let panel_button = icons::button(icons::PANEL, "Right Panel (Ctrl+Alt+B)");
        panel_button.set_action_name(Some("win.toggle-panel"));
        let badge = gtk::Label::new(None);
        badge.add_css_class("ls-badge");
        badge.set_halign(gtk::Align::End);
        badge.set_valign(gtk::Align::Start);
        badge.set_can_target(false);
        badge.set_visible(false);
        let panel = gtk::Overlay::new();
        panel.set_child(Some(&panel_button));
        panel.add_overlay(&badge);
        let open = adw::SplitButton::builder()
            .label("Open")
            .tooltip_text("Open in Editor (Ctrl+O)")
            .action_name("win.open-editor")
            .menu_model(editors)
            .build();
        let branch = gtk::Label::new(None);
        branch.add_css_class("ls-pill");
        branch.add_css_class("ls-mono");
        let menu = gtk::gio::Menu::new();
        menu.append(Some("Commit"), Some("win.git-commit"));
        menu.append(Some("Pull"), Some("win.git-pull"));
        menu.append(Some("Push"), Some("win.git-push"));
        menu.append(Some("Create Pull Request…"), Some("win.git-pr"));
        menu.append(Some("View Pull Request"), Some("win.git-view-pr"));
        menu.append(Some("Publish Repository…"), Some("win.git-publish"));
        let git = adw::SplitButton::builder().label("Commit").menu_model(&menu).build();
        git.set_visible(false);
        bar.pack_end(&panel);
        bar.pack_end(&terminal);
        bar.pack_end(&git);
        let scripts = gtk::MenuButton::builder().icon_name(icons::RUN).visible(false).build();
        icons::describe(&scripts, "Run Project Script");
        menu_on_open(app, &scripts, script_menu);
        bar.pack_end(&scripts);
        bar.pack_end(&open);
        bar.pack_end(&branch);
        let computer = icons::image(icons::COMPUTER);
        computer.set_visible(false);
        bar.pack_end(&computer);
        Self {
            bar,
            toggle,
            back,
            crumb,
            project,
            slash,
            title,
            chevron,
            titles,
            page_title,
            branch,
            panel,
            badge,
            terminal,
            git,
            open,
            scripts,
            computer,
        }
    }

    pub fn render_agents(&self, state: &State) {
        let agents = state.selected.as_ref().and_then(|thread| state.subagents.get(thread));
        let running = agents.map_or(0, |agents| agents.iter().filter(|agent| agent.running).count());
        self.badge.set_visible(running > 0);
        self.badge.set_label(&running.to_string());
    }

    pub fn bind_split(&self, split: &adw::OverlaySplitView) {
        split.bind_property("show-sidebar", &self.toggle, "active").bidirectional().sync_create().build();
        split.bind_property("show-sidebar", &self.toggle, "visible").invert_boolean().sync_create().build();
        let title = self.titles.clone();
        let gap = move |split: &adw::OverlaySplitView| {
            title.set_margin_start(if split.shows_sidebar() { 0 } else { 22 });
        };
        gap(split);
        split.connect_show_sidebar_notify(gap);
    }

    fn render_computer(&self, state: &State, on_thread: bool) {
        let access = state.info.as_ref().map(|info| info.computer);
        let shown = match access {
            Some(ComputerAccess::Offered) => Some(("This thread can use the computer", 1.0)),
            Some(ComputerAccess::Unknown) => Some(("Unknown whether this thread can use the computer", 0.5)),
            Some(ComputerAccess::NotOffered) | None => None,
        };
        self.computer.set_visible(on_thread && shown.is_some());
        if let Some((note, opacity)) = shown {
            icons::describe(&self.computer, note);
            self.computer.set_tooltip_text(Some(note));
            self.computer.set_opacity(opacity);
        }
    }

    pub fn render(&self, state: &State) {
        let on_thread = state.page == Page::Thread;
        self.crumb.set_visible(on_thread);
        self.page_title.set_visible(!on_thread);
        self.back.set_visible(!on_thread);
        let workspace = on_thread && state.workspace_dir().is_some();
        self.panel.set_visible(on_thread);
        self.terminal.set_visible(workspace);
        self.open.set_visible(workspace);
        self.page_title.set_label(match state.page {
            Page::Thread => "",
            Page::Local => "Local",
            Page::Usage => "Usage",
            Page::PullRequests => "Pull Requests",
        });
        let project = state.thread_project();
        let project_name = state.project_name(project);
        self.project.set_label(project_name.as_deref().unwrap_or_default());
        self.slash.set_visible(project_name.is_some());
        self.scripts.set_visible(workspace && !scripts_of(state, project).is_empty());
        self.project.set_visible(project_name.is_some());
        let title = state.selected.as_deref().map_or("New thread", |thread| {
            state
                .info
                .as_ref()
                .map(|info| info.title.as_str())
                .or_else(|| state.row(thread).map(|row| row.title.as_str()))
                .unwrap_or("Thread")
        });
        self.title.set_label(title);
        self.render_computer(state, on_thread);
        let has_menu = state.selected.is_some() || !state.projects.is_empty();
        self.chevron.set_visible(has_menu);
        self.crumb.set_sensitive(has_menu);
        let status = state.git_status();
        let branch = status.and_then(|status| {
            let mut line = status.branch.clone()?;
            let counts =
                [(" ↑", status.ahead, ""), (" ↓", status.behind, ""), (" · ", status.changed_files, " changed")];
            for (before, count, after) in counts.into_iter().filter(|&(_, count, _)| count > 0) {
                write!(line, "{before}{count}{after}").ok();
            }
            Some(Cow::Owned(line))
        });
        let branch = branch.or_else(|| {
            state
                .selected
                .as_deref()
                .and_then(|thread| state.row(thread))
                .and_then(|row| row.branch.as_deref())
                .map(Cow::Borrowed)
        });
        self.branch.set_visible(on_thread && branch.is_some());
        self.branch.set_label(branch.as_deref().unwrap_or_default());
        let primary = status.filter(|status| status.is_repo).and_then(|status| {
            let rules = [
                (
                    status.dirty,
                    ("Commit", "win.git-commit", "Commit every change (message generated from the changed paths)"),
                ),
                (status.behind > 0, ("Pull", "win.git-pull", "Fast-forward this branch from its upstream")),
                (!status.has_remote, ("Publish", "win.git-publish", "Create a GitHub repository for this project")),
                (
                    status.ahead > 0 || (status.upstream.is_none() && status.branch.is_some()),
                    ("Push", "win.git-push", "Push this branch"),
                ),
                (status.pull_request.is_some(), ("View PR", "win.git-view-pr", "Open the pull request")),
                (
                    status.branch.is_some() && status.branch != status.default_branch,
                    ("Create PR", "win.git-pr", "Create a pull request for this branch"),
                ),
            ];
            rules.into_iter().find_map(|(due, button)| due.then_some(button))
        });
        self.git.set_visible(on_thread && primary.is_some());
        if let Some((label, action, tooltip)) = primary {
            self.git.set_label(label);
            self.git.set_action_name(Some(action));
            self.git.set_tooltip_text(Some(tooltip));
        }
    }
}

fn scripts_of<'a>(state: &'a State, project: Option<&str>) -> &'a [ProjectScript] {
    project.and_then(|project| state.scripts.get(project)).map(Vec::as_slice).unwrap_or_default()
}

fn menu_on_open(app: &Weak<App>, button: &gtk::MenuButton, menu: fn(&State) -> gtk::gio::Menu) {
    let app = Weak::clone(app);
    button.set_create_popup_func(move |button| {
        if let Some(app) = app.upgrade() {
            button.set_menu_model(Some(&menu(&app.state.borrow())));
        }
    });
}

fn title_menu(state: &State) -> gtk::gio::Menu {
    state.selected.as_deref().map_or_else(|| actions::draft_menu(state), |thread| actions::thread_menu(state, thread))
}

fn script_menu(state: &State) -> gtk::gio::Menu {
    let menu = gtk::gio::Menu::new();
    for script in scripts_of(state, state.thread_project()) {
        let item = gtk::gio::MenuItem::new(Some(&script.name), None);
        item.set_action_and_target_value(Some("win.run-script"), Some(&script.id.to_variant()));
        menu.append_item(&item);
    }
    menu
}
