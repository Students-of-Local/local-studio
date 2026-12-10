use std::borrow::Cow;
use std::cell::RefCell;
use std::fmt::Write as _;
use std::rc::{Rc, Weak};

use adw::prelude::*;
use gtk::gio;
use local_studio_core::{PullRequest, PullRequestDetail};

use crate::app::{App, Target};
use crate::format;
use crate::icons;
use crate::timeline::diff_stat;

pub struct PullDetail {
    pub root: gtk::ScrolledWindow,
    content: adw::Bin,
}

impl PullDetail {
    pub fn new() -> Self {
        let content = adw::Bin::new();
        let clamp = adw::Clamp::builder().maximum_size(760).child(&content).build();
        clamp.set_margin_start(16);
        clamp.set_margin_end(16);
        clamp.set_margin_top(16);
        clamp.set_margin_bottom(24);
        let root = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .vexpand(true)
            .child(&clamp)
            .build();
        let detail = Self { root, content };
        detail.message("Select a pull request.");
        detail
    }

    pub fn message(&self, text: &str) {
        let label = gtk::Label::new(Some(text));
        label.add_css_class("dim-label");
        label.set_wrap(true);
        label.set_margin_top(32);
        self.content.set_child(Some(&label));
    }

    #[expect(clippy::too_many_lines, reason = "one pull request detail built in place")]
    pub fn show(&self, detail: &PullRequestDetail) {
        let pull = &detail.pull;
        let column = gtk::Box::new(gtk::Orientation::Vertical, 18);
        let title = gtk::Label::new(Some(&format!("{} #{}", pull.title, pull.number)));
        title.add_css_class("title-3");
        title.set_wrap(true);
        title.set_xalign(0.0);
        column.append(&title);
        let meta = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        meta.append(&state_pill(&pull.state));
        let mut facts = format!("{} → {}", pull.head, pull.base);
        if let Some(author) = &detail.author {
            write!(facts, " · {author}").ok();
        }
        if let Some(created) = detail.created_at {
            write!(facts, " · opened {} ago", format::relative(created, format::now_ms())).ok();
        }
        let facts = gtk::Label::new(Some(&facts));
        facts.add_css_class("ls-meta");
        facts.set_hexpand(true);
        facts.set_xalign(0.0);
        facts.set_ellipsize(gtk::pango::EllipsizeMode::End);
        meta.append(&facts);
        let open = gtk::Button::with_label("Open");
        open.add_css_class("flat");
        let url = pull.url.clone();
        open.connect_clicked(move |button| {
            let window = button.root().and_downcast::<gtk::Window>();
            gtk::UriLauncher::new(&url).launch(window.as_ref(), None::<&gio::Cancellable>, |_| {});
        });
        meta.append(&open);
        let number = pull.number.to_string();
        let checkout = gtk::Button::builder().label("Check Out").tooltip_text("Check out into a new worktree").build();
        checkout.add_css_class("flat");
        checkout.set_action_name(Some("win.pr-checkout"));
        checkout.set_action_target_value(Some(&number.to_variant()));
        meta.append(&checkout);
        if PullState::of(&pull.state) == PullState::Open {
            let merge = gtk::Button::with_label("Merge…");
            merge.add_css_class("suggested-action");
            merge.set_action_name(Some("win.pr-merge"));
            merge.set_action_target_value(Some(&number.to_variant()));
            meta.append(&merge);
        }
        column.append(&meta);
        if !detail.checks.is_empty() {
            let group = adw::PreferencesGroup::builder().title("Checks").build();
            for check in &detail.checks {
                let row = adw::ActionRow::builder().title(format::escape(&check.name)).build();
                let known = |names: &[&str]| names.iter().any(|name| check.state.eq_ignore_ascii_case(name));
                let (icon, class) = if known(&["success", "passing", "pass", "completed"]) {
                    (icons::DONE, "status-done")
                } else if known(&["failure", "failing", "fail", "error"]) {
                    (icons::ERROR, "status-failed")
                } else {
                    (icons::WORKING, "status-working")
                };
                row.add_prefix(&icons::styled(icon, class));
                row.add_suffix(&meta_label(&check.state));
                group.add(&row);
            }
            column.append(&group);
        }
        let body = gtk::Box::new(gtk::Orientation::Vertical, 8);
        body.add_css_class("ls-assistant");
        if detail.body.trim().is_empty() {
            let empty = gtk::Label::new(Some("No description provided."));
            empty.add_css_class("dim-label");
            empty.set_xalign(0.0);
            body.append(&empty);
        } else {
            body.append(&crate::markdown::view(&detail.body));
        }
        column.append(&body);
        if !detail.files.is_empty() {
            let additions: u32 = detail.files.iter().map(|file| file.additions).sum();
            let deletions: u32 = detail.files.iter().map(|file| file.deletions).sum();
            let group = adw::PreferencesGroup::builder().title(format!("{} files changed", detail.files.len())).build();
            group.set_header_suffix(Some(&diff_stat(additions, deletions)));
            for file in &detail.files {
                let row = adw::ActionRow::builder()
                    .title(format::escape(&file.path))
                    .subtitle(format::escape(&file.status))
                    .build();
                row.add_suffix(&diff_stat(file.additions, file.deletions));
                group.add(&row);
            }
            column.append(&group);
        }
        if !detail.comments.is_empty() {
            let group = adw::PreferencesGroup::builder().title("Comments").build();
            for comment in &detail.comments {
                let heading = match &comment.path {
                    Some(path) => {
                        let mut heading = format!("{} on {path}", comment.author);
                        if let Some(line) = comment.line {
                            write!(heading, ":{line}").ok();
                        }
                        Cow::Owned(heading)
                    }
                    None => Cow::Borrowed(comment.author.as_str()),
                };
                let row = adw::ActionRow::builder()
                    .title(format::escape(&heading))
                    .subtitle(format::escape(comment.body.trim()))
                    .build();
                if let Some(created) = comment.created_at {
                    row.add_suffix(&meta_label(&format::relative(created, format::now_ms())));
                }
                group.add(&row);
            }
            column.append(&group);
        }
        if !detail.timeline.is_empty() {
            let group = adw::PreferencesGroup::builder().title("Timeline").build();
            for event in &detail.timeline {
                let title = match &event.actor {
                    Some(actor) => Cow::Owned(format!("{actor} · {}", event.kind)),
                    None => Cow::Borrowed(event.kind.as_str()),
                };
                let row = adw::ActionRow::builder()
                    .title(format::escape(&title))
                    .subtitle(format::escape(&event.text))
                    .build();
                if let Some(created) = event.created_at {
                    row.add_suffix(&meta_label(&format::relative(created, format::now_ms())));
                }
                group.add(&row);
            }
            column.append(&group);
        }
        self.content.set_child(Some(&column));
        self.root.vadjustment().set_value(0.0);
    }
}

pub fn pull_row(pull: &PullRequest) -> adw::ActionRow {
    let row = adw::ActionRow::builder()
        .title(format::escape(&pull.title))
        .subtitle(format::escape(&format!("#{} · {} → {} · checks {}", pull.number, pull.head, pull.base, pull.checks)))
        .subtitle_lines(1)
        .activatable(true)
        .build();
    row.add_suffix(&state_pill(&pull.state));
    row
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum PullState {
    Open,
    Merged,
    Closed,
    Draft,
    Other,
}

impl PullState {
    pub fn of(state: &str) -> Self {
        [("open", Self::Open), ("merged", Self::Merged), ("closed", Self::Closed), ("draft", Self::Draft)]
            .into_iter()
            .find(|(name, _)| state.eq_ignore_ascii_case(name))
            .map_or(Self::Other, |(_, known)| known)
    }
}

#[derive(Clone, Copy)]
enum Filter {
    Only(PullState),
    All,
}

const FILTERS: [(&str, &str, Filter); 4] = [
    ("open", "Open", Filter::Only(PullState::Open)),
    ("merged", "Merged", Filter::Only(PullState::Merged)),
    ("closed", "Closed", Filter::Only(PullState::Closed)),
    ("all", "All", Filter::All),
];

#[expect(clippy::disallowed_methods, reason = "a pull request state is shown in sentence case")]
pub fn state_label(state: &str) -> String {
    format::capitalize(&state.to_lowercase())
}

fn state_pill(state: &str) -> gtk::Label {
    let label = gtk::Label::new(Some(&state_label(state)));
    label.add_css_class("ls-pill");
    label.add_css_class(match PullState::of(state) {
        PullState::Open => "status-done",
        PullState::Merged => "status-woke",
        PullState::Closed | PullState::Draft | PullState::Other => "status-failed",
    });
    label.set_valign(gtk::Align::Center);
    label
}

fn meta_label(text: &str) -> gtk::Label {
    let label = gtk::Label::new(Some(text));
    label.add_css_class("ls-meta");
    label.set_valign(gtk::Align::Center);
    label
}

pub struct PullsPage {
    pub root: gtk::Paned,
    filter: adw::ToggleGroup,
    list: gtk::ListBox,
    status: gtk::Label,
    detail: PullDetail,
    pulls: RefCell<Vec<PullRequest>>,
    shown: RefCell<Vec<u64>>,
    project: RefCell<Option<String>>,
}

impl PullsPage {
    pub fn new(app: Weak<App>) -> Self {
        let filter = adw::ToggleGroup::new();
        for (name, label, _) in FILTERS {
            filter.add(adw::Toggle::builder().name(name).label(label).build());
        }
        filter.set_active_name(Some("open"));
        filter.set_margin_start(12);
        filter.set_margin_end(12);
        filter.set_margin_top(12);
        let status = gtk::Label::new(Some("Loading pull requests…"));
        status.add_css_class("dim-label");
        status.set_margin_top(18);
        status.set_wrap(true);
        let list = gtk::ListBox::new();
        list.add_css_class("navigation-sidebar");
        let column = gtk::Box::new(gtk::Orientation::Vertical, 8);
        column.append(&filter);
        column.append(&status);
        column.append(&list);
        let scroller = gtk::ScrolledWindow::builder().hscrollbar_policy(gtk::PolicyType::Never).child(&column).build();
        scroller.set_size_request(360, -1);
        let detail = PullDetail::new();
        detail.root.set_size_request(320, -1);
        let root = gtk::Paned::new(gtk::Orientation::Horizontal);
        root.set_start_child(Some(&scroller));
        root.set_end_child(Some(&detail.root));
        root.set_position(400);
        root.set_shrink_start_child(false);
        root.set_shrink_end_child(false);
        let weak = Weak::clone(&app);
        filter.connect_active_name_notify(move |_| {
            if let Some(app) = weak.upgrade() {
                app.pulls.render();
            }
        });
        let weak = app;
        list.connect_row_activated(move |_, row| {
            let Some(app) = weak.upgrade() else { return };
            let number =
                usize::try_from(row.index()).ok().and_then(|index| app.pulls.shown.borrow().get(index).copied());
            let project = app.pulls.project.borrow().clone();
            if let (Some(number), Some(project)) = (number, project) {
                app.pulls.detail.message(&format!("Loading #{number}…"));
                let request = app.ask(Target::PagePull);
                app.core.run(|studio| studio.load_pull_request(request, project, number));
            }
        });
        Self {
            root,
            filter,
            list,
            status,
            detail,
            pulls: RefCell::new(Vec::new()),
            shown: RefCell::new(Vec::new()),
            project: RefCell::new(None),
        }
    }

    pub fn refresh(&self, app: &Rc<App>) {
        let project = app.state.borrow().current_project().map(str::to_owned);
        self.project.replace(project.clone());
        let Some(project) = project else {
            self.status.set_label("Add a project to see its pull requests.");
            return;
        };
        self.status.set_label("Loading pull requests…");
        self.status.set_visible(true);
        let request = app.ask(Target::PagePulls);
        app.core.run(|studio| studio.list_pull_requests(request, project));
    }

    pub fn loaded(&self, pulls: Vec<PullRequest>) {
        self.pulls.replace(pulls);
        self.render();
    }

    pub fn detail(&self, detail: &PullRequestDetail) {
        self.detail.show(detail);
    }

    pub fn failed(&self, message: &str) {
        self.status.set_label(message);
        self.status.set_visible(true);
        self.detail.message(message);
    }

    fn render(&self) {
        let active = self.filter.active_name();
        let filter = FILTERS.iter().find(|(name, ..)| active.as_deref() == Some(*name)).map(|(.., filter)| *filter);
        self.list.remove_all();
        let pulls = self.pulls.borrow();
        let mut shown = Vec::new();
        for pull in pulls.iter().filter(|pull| match filter {
            Some(Filter::All) => true,
            Some(Filter::Only(state)) => PullState::of(&pull.state) == state,
            None => false,
        }) {
            self.list.append(&pull_row(pull));
            shown.push(pull.number);
        }
        drop(pulls);
        self.status.set_visible(shown.is_empty());
        self.status.set_label("No pull requests in this view.");
        self.shown.replace(shown);
    }

    pub fn set_fixture(&self, pulls: Vec<PullRequest>, detail: &PullRequestDetail) {
        self.project.replace(Some("fixture".to_string()));
        self.loaded(pulls);
        self.detail.show(detail);
    }
}
