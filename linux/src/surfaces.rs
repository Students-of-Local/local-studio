use std::borrow::Cow;
use std::cell::RefCell;
use std::fmt::Write as _;
use std::rc::{Rc, Weak};

use adw::prelude::*;
use gtk::{gdk, glib};
use local_studio_core::{Device, DevicePlatform, FileContent, FileEntry, PullRequest, PullRequestDetail};
use webkit::prelude::*;

use crate::app::{App, Target};
use crate::format;
use crate::icons;
use crate::pulls::{pull_row, PullDetail};

fn header(back: &gtk::Button, title: &gtk::Label) -> gtk::Box {
    let bar = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    bar.set_margin_start(8);
    bar.set_margin_end(8);
    bar.set_margin_bottom(4);
    bar.append(back);
    title.set_xalign(0.0);
    title.set_hexpand(true);
    title.set_ellipsize(gtk::pango::EllipsizeMode::Start);
    title.add_css_class("ls-meta");
    bar.append(title);
    bar
}

fn back_button() -> gtk::Button {
    icons::flat(icons::BACK, "Back")
}

fn message(text: &str) -> gtk::Label {
    let label = gtk::Label::new(Some(text));
    label.add_css_class("dim-label");
    label.set_wrap(true);
    label.set_margin_top(24);
    label.set_margin_start(16);
    label.set_margin_end(16);
    label
}

pub struct FilesSurface {
    pub root: gtk::Stack,
    path: gtk::Label,
    list: gtk::ListBox,
    status: gtk::Label,
    file_title: gtk::Label,
    preview: adw::Bin,
    entries: RefCell<Vec<FileEntry>>,
    dir: RefCell<Option<String>>,
}

impl FilesSurface {
    pub fn new(app: &Weak<App>) -> Self {
        let up = icons::flat(icons::UP, "Parent Folder");
        let path = gtk::Label::new(Some("/"));
        let list = gtk::ListBox::new();
        list.add_css_class("navigation-sidebar");
        let status = message("");
        status.set_visible(false);
        let column = gtk::Box::new(gtk::Orientation::Vertical, 0);
        column.append(&status);
        column.append(&list);
        let scroller = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .vexpand(true)
            .child(&column)
            .build();
        let tree = gtk::Box::new(gtk::Orientation::Vertical, 0);
        tree.append(&header(&up, &path));
        tree.append(&scroller);
        let back = back_button();
        let file_title = gtk::Label::new(None);
        let preview = adw::Bin::new();
        preview.set_vexpand(true);
        let file = gtk::Box::new(gtk::Orientation::Vertical, 0);
        file.append(&header(&back, &file_title));
        file.append(&preview);
        let root = gtk::Stack::new();
        root.add_named(&tree, Some("tree"));
        root.add_named(&file, Some("file"));
        crate::providers::clicked(&up, app, |app| {
            let parent = app
                .panel
                .files
                .dir
                .borrow()
                .as_deref()
                .and_then(|dir| dir.rsplit_once('/'))
                .map_or(String::new(), |(parent, _)| parent.to_owned());
            app.panel.files.navigate(app, &parent);
        });
        let stack = root.clone();
        back.connect_clicked(move |_| stack.set_visible_child_name("tree"));
        let weak = Weak::clone(app);
        list.connect_row_activated(move |_, row| {
            let Some(app) = weak.upgrade() else { return };
            let entries = app.panel.files.entries.borrow();
            let Some(entry) = usize::try_from(row.index()).ok().and_then(|index| entries.get(index)) else { return };
            if entry.directory {
                app.panel.files.navigate(&app, &entry.relative);
            } else {
                app.panel.files.open_file(&app, &entry.relative);
            }
        });
        Self {
            root,
            path,
            list,
            status,
            file_title,
            preview,
            entries: RefCell::new(Vec::new()),
            dir: RefCell::new(None),
        }
    }

    pub fn current_path(&self) -> Option<String> {
        if self.root.visible_child_name().is_some_and(|name| name == "file") {
            return Some(self.file_title.text().to_string());
        }
        self.dir.borrow().clone()
    }

    pub fn has_entry(&self, name: &str) -> bool {
        self.entries.borrow().iter().any(|entry| entry.name == name)
    }

    pub fn open(&self, app: &Rc<App>, force: bool) {
        if self.dir.borrow().is_some() && !force {
            return;
        }
        let dir = self.dir.borrow().clone().unwrap_or_default();
        self.navigate(app, &dir);
    }

    pub fn forget(&self, app: &App) {
        app.forget(Target::Files);
        app.forget(Target::Preview);
        self.dir.replace(None);
        self.entries.borrow_mut().clear();
        self.path.set_label("/");
        self.root.set_visible_child_name("tree");
        self.failed("Loading…");
    }

    pub fn navigate(&self, app: &Rc<App>, relative: &str) {
        let root = app.state.borrow().workspace_dir().map(str::to_owned);
        let Some(root) = root else {
            self.failed("Open a project thread to browse its files.");
            return;
        };
        self.dir.replace(Some(relative.to_string()));
        self.path.set_label(&format!("/{relative}"));
        self.root.set_visible_child_name("tree");
        let request = app.ask_newest(Target::Files);
        let relative = relative.to_string();
        app.core.run(|studio| studio.list_directory(request, root, relative));
    }

    pub fn loaded(&self, entries: Vec<FileEntry>) {
        self.list.remove_all();
        self.status.set_visible(entries.is_empty());
        self.status.set_label("This folder is empty.");
        for entry in &entries {
            let row = adw::ActionRow::builder().title(format::escape(&entry.name)).activatable(true).build();
            if entry.directory {
                row.add_prefix(&icons::image(icons::FOLDER));
            } else {
                row.add_prefix(&icons::image(icons::FILE));
                let size = gtk::Label::new(Some(&size(entry.size)));
                size.add_css_class("ls-meta");
                row.add_suffix(&size);
            }
            self.list.append(&row);
        }
        self.entries.replace(entries);
    }

    pub fn open_file(&self, app: &Rc<App>, relative: &str) {
        let root = app.state.borrow().workspace_dir().map(str::to_owned);
        let Some(root) = root else { return };
        self.file_title.set_label(relative);
        self.preview.set_child(Some(&message("Loading…")));
        self.root.set_visible_child_name("file");
        let request = app.ask_newest(Target::Preview);
        let relative = relative.to_string();
        app.core.run(|studio| studio.read_file(request, root, relative));
    }

    pub fn preview(&self, path: &str, content: &FileContent) {
        self.file_title.set_label(path);
        let widget: gtk::Widget = match content {
            FileContent::Text { text, language } => {
                let view = gtk::TextView::builder()
                    .editable(false)
                    .monospace(true)
                    .left_margin(10)
                    .right_margin(10)
                    .top_margin(6)
                    .bottom_margin(10)
                    .build();
                view.add_css_class("ls-diff");
                let buffer = view.buffer();
                buffer.set_text(text);
                let weak = buffer.downgrade();
                let ready = move |segments: crate::highlight::Segments| {
                    if let Some(buffer) = weak.upgrade() {
                        crate::highlight::fill(&buffer, &segments);
                    }
                };
                if let Some(segments) = crate::highlight::segments(text, language.as_deref(), Some(path), ready) {
                    crate::highlight::fill(&buffer, &segments);
                }
                view.set_tooltip_text(language.as_deref());
                gtk::ScrolledWindow::builder().vexpand(true).child(&view).build().upcast()
            }
            FileContent::Image { data, .. } => {
                let picture = gtk::Picture::new();
                picture.set_paintable(gdk::Texture::from_bytes(&glib::Bytes::from(data)).ok().as_ref());
                picture.set_content_fit(gtk::ContentFit::Contain);
                picture.upcast()
            }
            FileContent::Binary { size: bytes } => message(&format!("Binary file · {}", size(*bytes))).upcast(),
            FileContent::TooLarge { size: bytes } => {
                message(&format!("Too large to preview · {}", size(*bytes))).upcast()
            }
        };
        self.preview.set_child(Some(&widget));
        self.root.set_visible_child_name("file");
    }

    pub fn failed(&self, text: &str) {
        self.list.remove_all();
        self.status.set_label(text);
        self.status.set_visible(true);
        self.preview.set_child(Some(&message(text)));
    }
}

#[expect(clippy::cast_precision_loss, reason = "a file size shown rounded")]
fn size(bytes: u64) -> String {
    match bytes {
        0..1_024 => format!("{bytes} B"),
        1_024..1_048_576 => format!("{:.1} KB", bytes as f64 / 1_024.0),
        _ => format!("{:.1} MB", bytes as f64 / 1_048_576.0),
    }
}

pub struct PullsSurface {
    pub root: gtk::Stack,
    list: gtk::ListBox,
    status: gtk::Label,
    detail: PullDetail,
    pulls: RefCell<Vec<u64>>,
    loaded_for: RefCell<Option<String>>,
}

impl PullsSurface {
    pub fn new(app: &Weak<App>) -> Self {
        let list = gtk::ListBox::new();
        list.add_css_class("navigation-sidebar");
        let status = message("Loading pull requests…");
        let column = gtk::Box::new(gtk::Orientation::Vertical, 0);
        column.append(&status);
        column.append(&list);
        let scroller = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .vexpand(true)
            .child(&column)
            .build();
        let back = back_button();
        let title = gtk::Label::new(Some("Pull request"));
        let detail = PullDetail::new();
        let page = gtk::Box::new(gtk::Orientation::Vertical, 0);
        page.append(&header(&back, &title));
        page.append(&detail.root);
        let root = gtk::Stack::new();
        root.add_named(&scroller, Some("list"));
        root.add_named(&page, Some("detail"));
        let stack = root.clone();
        back.connect_clicked(move |_| stack.set_visible_child_name("list"));
        let weak = Weak::clone(app);
        list.connect_row_activated(move |_, row| {
            let Some(app) = weak.upgrade() else { return };
            let number =
                usize::try_from(row.index()).ok().and_then(|index| app.panel.pulls.pulls.borrow().get(index).copied());
            let project = app.panel.pulls.loaded_for.borrow().clone();
            if let (Some(number), Some(project)) = (number, project) {
                app.panel.pulls.detail.message(&format!("Loading #{number}…"));
                app.panel.pulls.root.set_visible_child_name("detail");
                let request = app.ask(Target::PanelPull);
                app.core.run(|studio| studio.load_pull_request(request, project, number));
            }
        });
        Self { root, list, status, detail, pulls: RefCell::new(Vec::new()), loaded_for: RefCell::new(None) }
    }

    pub fn open(&self, app: &Rc<App>, force: bool) {
        let project = app.state.borrow().workspace_dir().map(str::to_owned);
        let Some(project) = project else {
            self.failed("Open a project thread to see its pull requests.");
            return;
        };
        if !force && self.loaded_for.borrow().as_deref() == Some(project.as_str()) {
            return;
        }
        if self.loaded_for.replace(Some(project.clone())).is_some_and(|known| known != project) {
            self.list.remove_all();
        }
        self.status.set_label("Loading pull requests…");
        self.status.set_visible(true);
        self.root.set_visible_child_name("list");
        let request = app.ask_newest(Target::PanelPulls);
        app.core.run(|studio| studio.list_pull_requests(request, project));
    }

    pub fn loaded(&self, pulls: &[PullRequest]) {
        self.list.remove_all();
        for pull in pulls {
            self.list.append(&pull_row(pull));
        }
        self.status.set_visible(pulls.is_empty());
        self.status.set_label("No pull requests for this repository.");
        self.pulls.replace(pulls.iter().map(|pull| pull.number).collect());
    }

    pub fn detail(&self, detail: &PullRequestDetail) {
        self.detail.show(detail);
        self.root.set_visible_child_name("detail");
    }

    pub fn failed(&self, text: &str) {
        self.status.set_label(text);
        self.status.set_visible(true);
        self.detail.message(text);
    }
}

fn status_list(text: &str) -> (gtk::ScrolledWindow, gtk::ListBox, gtk::Label) {
    let list = gtk::ListBox::new();
    list.add_css_class("boxed-list");
    list.set_selection_mode(gtk::SelectionMode::None);
    list.set_margin_start(10);
    list.set_margin_end(10);
    let status = message(text);
    let column = gtk::Box::new(gtk::Orientation::Vertical, 8);
    column.append(&status);
    column.append(&list);
    let root =
        gtk::ScrolledWindow::builder().hscrollbar_policy(gtk::PolicyType::Never).vexpand(true).child(&column).build();
    (root, list, status)
}

pub struct AgentsSurface {
    pub root: gtk::ScrolledWindow,
    list: gtk::ListBox,
    status: gtk::Label,
    swarms: crate::swarm::Swarms,
}

impl AgentsSurface {
    pub fn new() -> Self {
        let (root, list, status) =
            status_list("No subagents in this thread yet. Type /swarm and a request to start some.");
        let swarms = crate::swarm::Swarms::new();
        if let Some(column) = list.parent().and_downcast::<gtk::Box>() {
            column.prepend(&swarms.root);
        }
        Self { root, list, status, swarms }
    }

    pub fn render(&self, app: &std::rc::Rc<App>) {
        self.list.remove_all();
        let state = app.state.borrow();
        let thread = state.selected.as_ref();
        let agents = thread.and_then(|thread| state.subagents.get(thread)).map_or(&[][..], Vec::as_slice);
        let runs = thread.and_then(|thread| state.swarms.get(thread)).map_or(&[][..], Vec::as_slice);
        self.swarms.render(app, thread, runs, agents);
        let now = format::now_ms();
        let alone: Vec<_> = agents.iter().filter(|agent| !crate::swarm::holds(runs, &agent.id)).collect();
        for agent in &alone {
            let (label, class) = if agent.running {
                ("Working", "status-working")
            } else {
                match agent.status.as_str() {
                    "failed" | "error" => ("Failed", "status-failed"),
                    "cancelled" | "canceled" | "aborted" => ("Stopped", "dim-label"),
                    _ => ("Done", "status-done"),
                }
            };
            let elapsed = agent
                .duration_ms
                .or_else(|| agent.started_at.map(|start| u64::try_from(now - start).unwrap_or(0)))
                .map(format::duration);
            let tokens = (agent.tokens > 0).then(|| format::tokens(agent.tokens));
            let parts = [
                agent.model.as_ref().map(|model| ("", model, "")),
                elapsed.as_ref().map(|elapsed| ("", elapsed, "")),
                tokens.as_ref().map(|tokens| ("", tokens, " tokens")),
                agent.current_tool.as_ref().filter(|_| agent.running).map(|tool| ("running ", tool, "")),
            ];
            let mut subtitle = String::new();
            for (before, text, after) in parts.into_iter().flatten() {
                if !subtitle.is_empty() {
                    subtitle.push_str(" · ");
                }
                write!(subtitle, "{before}{text}{after}").ok();
            }
            let row = adw::ExpanderRow::builder()
                .title(format::escape(if agent.title.is_empty() { &agent.id } else { &agent.title }))
                .subtitle(format::escape(&subtitle))
                .build();
            row.add_prefix(&icons::image(icons::AGENT));
            let pill = gtk::Label::new(Some(label));
            pill.add_css_class("ls-pill");
            pill.add_css_class(class);
            pill.set_valign(gtk::Align::Center);
            row.add_suffix(&pill);
            if agent.running {
                let cancel = icons::flat(icons::STOP, "Cancel Subagent");
                cancel.set_valign(gtk::Align::Center);
                let (weak, thread, child) = (std::rc::Rc::downgrade(app), thread.cloned(), agent.id.clone());
                cancel.connect_clicked(move |_| {
                    let (Some(app), Some(thread)) = (weak.upgrade(), thread.clone()) else { return };
                    let child = child.clone();
                    app.core.run(|studio| studio.cancel_subagent(thread, child));
                });
                row.add_suffix(&cancel);
            }
            let body = agent.answer.as_deref().or(agent.note.as_deref()).unwrap_or("No output yet.");
            let text = gtk::Label::new(Some(body.trim()));
            text.add_css_class("ls-mono");
            text.set_wrap(true);
            text.set_wrap_mode(gtk::pango::WrapMode::WordChar);
            text.set_selectable(true);
            text.set_xalign(0.0);
            text.set_margin_start(12);
            text.set_margin_end(12);
            text.set_margin_top(8);
            text.set_margin_bottom(8);
            row.add_row(&text);
            self.list.append(&row);
        }
        self.list.set_visible(!alone.is_empty());
        self.status.set_visible(alone.is_empty() && runs.is_empty());
    }
}

pub struct DevicesSurface {
    pub root: gtk::ScrolledWindow,
    list: gtk::ListBox,
    status: gtk::Label,
    app: Weak<App>,
}

impl DevicesSurface {
    pub fn new(app: &Weak<App>) -> Self {
        let (root, list, status) = status_list("Looking for simulators and emulators…");
        Self { root, list, status, app: Weak::clone(app) }
    }

    pub fn refresh(&self, app: &Rc<App>) {
        self.status.set_label("Looking for simulators and emulators…");
        self.status.set_visible(true);
        let request = app.ask(Target::Devices);
        app.core.run(|studio| studio.list_devices(request));
    }

    pub fn loaded(&self, devices: &[Device]) {
        self.list.remove_all();
        self.status.set_visible(devices.is_empty());
        self.status.set_label("No iOS simulators or Android emulators found on this machine.");
        self.list.set_visible(!devices.is_empty());
        for device in devices {
            let platform = match device.platform {
                DevicePlatform::IosSimulator => "iOS Simulator",
                DevicePlatform::AndroidEmulator => "Android Emulator",
                DevicePlatform::AndroidDevice => "Android device",
            };
            let subtitle = device
                .runtime
                .as_ref()
                .map_or(Cow::Borrowed(platform), |runtime| Cow::Owned(format!("{platform} · {runtime}")));
            let row = adw::ActionRow::builder()
                .title(format::escape(&device.name))
                .subtitle(format::escape(&subtitle))
                .build();
            row.add_prefix(&icons::image(icons::DEVICE));
            let running =
                ["booted", "running", "device", "online"].iter().any(|known| device.state.eq_ignore_ascii_case(known));
            let pill = gtk::Label::new(Some(&format::capitalize(&device.state)));
            pill.add_css_class("ls-pill");
            if running {
                pill.add_css_class("status-done");
            }
            pill.set_valign(gtk::Align::Center);
            row.add_suffix(&pill);
            if device.platform != DevicePlatform::AndroidDevice {
                let (label, action): (&str, fn(&local_studio_core::Studio, String, String)) = if running {
                    ("Shut Down", local_studio_core::Studio::shutdown_device)
                } else {
                    ("Boot", local_studio_core::Studio::boot_device)
                };
                let button = gtk::Button::with_label(label);
                button.add_css_class("flat");
                button.set_valign(gtk::Align::Center);
                let id = device.id.clone();
                let weak = Weak::clone(&self.app);
                button.connect_clicked(move |button| {
                    button.set_sensitive(false);
                    let Some(app) = weak.upgrade() else { return };
                    let request = app.ask(Target::Devices);
                    let id = id.clone();
                    app.core.run(|studio| action(studio, request, id));
                });
                row.add_suffix(&button);
            }
            self.list.append(&row);
        }
    }

    pub fn failed(&self, text: &str) {
        self.status.set_label(text);
        self.status.set_visible(true);
    }
}

pub struct BrowserSurface {
    pub root: gtk::Box,
    pub view: webkit::WebView,
    address: gtk::Entry,
}

impl BrowserSurface {
    pub fn new() -> Self {
        let view = webkit::WebView::new();
        view.set_vexpand(true);
        let address = gtk::Entry::builder().placeholder_text("Enter a URL, e.g. localhost:3000").hexpand(true).build();
        let back = icons::flat(icons::BACK, "Back");
        let forward = icons::flat(icons::FORWARD, "Forward");
        let reload = icons::flat(icons::REFRESH, "Reload");
        let bar = gtk::Box::new(gtk::Orientation::Horizontal, 4);
        bar.set_margin_start(8);
        bar.set_margin_end(8);
        bar.set_margin_bottom(6);
        for button in [&back, &forward, &reload] {
            bar.append(button);
        }
        bar.append(&address);
        let root = gtk::Box::new(gtk::Orientation::Vertical, 0);
        root.append(&bar);
        root.append(&view);
        let web = view.clone();
        back.connect_clicked(move |_| web.go_back());
        let web = view.clone();
        forward.connect_clicked(move |_| web.go_forward());
        let web = view.clone();
        reload.connect_clicked(move |_| web.reload());
        let web = view.clone();
        address.connect_activate(move |entry| {
            let text = entry.text();
            let text = text.trim();
            if text.is_empty() {
                return;
            }
            let url = if text.contains("://") { Cow::Borrowed(text) } else { Cow::Owned(format!("http://{text}")) };
            web.load_uri(&url);
        });
        let field = address.clone();
        view.connect_uri_notify(move |view| {
            if let Some(uri) = view.uri() {
                field.set_text(&uri);
            }
        });
        Self { root, view, address }
    }

    pub fn load_html(&self, html: &str) {
        self.view.load_html(html, Some("http://localhost:5173/"));
        self.address.set_text("http://localhost:5173/");
    }

    pub fn focus(&self) {
        self.address.grab_focus();
    }
}
