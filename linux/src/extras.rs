use std::borrow::Cow;
use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::{Rc, Weak};

use adw::prelude::*;
use gtk::{gdk, gio, glib};
use local_studio_core::{ImageAttachment, Item, PullRequest, SearchHit, SkillEntry, SlashCommand};

use crate::app::{App, Target};
use crate::format;
use crate::icons;

const MENU_LIMIT: usize = 8;
const LOADING_COMMANDS: &str = "Loading commands…";

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Command,
    Mention,
    Pull,
    Skill,
}

struct Trigger {
    kind: Kind,
    start: i32,
    query: String,
}

enum Accept {
    Insert(String),
    PickModel,
}

struct Suggestion {
    title: String,
    detail: String,
    badge: Cow<'static, str>,
    accept: Accept,
    file: Option<String>,
    context: Option<(String, String)>,
}

#[derive(Debug, Clone, Default)]
pub struct Attachments {
    pub images: Vec<ImageAttachment>,
    pub files: Vec<String>,
    pub contexts: Vec<(String, String)>,
}

impl Attachments {
    pub fn is_empty(&self) -> bool {
        self.images.is_empty() && self.files.is_empty() && self.contexts.is_empty()
    }
}

pub struct Extras {
    pub menu: gtk::ScrolledWindow,
    pub chips: gtk::ScrolledWindow,
    pub attach: gtk::Button,
    list: gtk::ListBox,
    chip_row: gtk::Box,
    items: RefCell<Vec<Suggestion>>,
    trigger: RefCell<Option<Trigger>>,
    commands: RefCell<Option<Vec<SlashCommand>>>,
    commands_key: RefCell<Option<String>>,
    skills: RefCell<Option<Vec<SkillEntry>>>,
    skills_key: RefCell<Option<String>>,
    pulls: RefCell<Vec<PullRequest>>,
    pulls_key: RefCell<Option<String>>,
    pending: RefCell<String>,
    images: RefCell<Vec<ImageAttachment>>,
    files: RefCell<Vec<String>>,
    contexts: RefCell<Vec<(String, String)>>,
    history: RefCell<Vec<String>>,
    history_index: Cell<Option<usize>>,
    app: Weak<App>,
}

impl Extras {
    pub fn new(app: Weak<App>) -> Self {
        let list = gtk::ListBox::new();
        list.add_css_class("navigation-sidebar");
        list.set_selection_mode(gtk::SelectionMode::Browse);
        let menu = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .propagate_natural_height(true)
            .max_content_height(280)
            .child(&list)
            .build();
        menu.add_css_class("ls-menu");
        menu.set_visible(false);
        let chip_row = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        let chips = gtk::ScrolledWindow::builder()
            .vscrollbar_policy(gtk::PolicyType::Never)
            .propagate_natural_height(true)
            .child(&chip_row)
            .build();
        chips.set_visible(false);
        let attach = icons::flat(icons::ATTACH, "Attach Files");
        crate::providers::clicked(&attach, &app, pick_files);
        let weak = Weak::clone(&app);
        list.connect_row_activated(move |_, row| {
            if let Some(app) = weak.upgrade() {
                app.composer.extras.accept(&app, usize::try_from(row.index()).unwrap_or(0));
            }
        });
        Self {
            menu,
            chips,
            attach,
            list,
            chip_row,
            items: RefCell::new(Vec::new()),
            trigger: RefCell::new(None),
            commands: RefCell::new(None),
            commands_key: RefCell::new(None),
            skills: RefCell::new(None),
            skills_key: RefCell::new(None),
            pulls: RefCell::new(Vec::new()),
            pulls_key: RefCell::new(None),
            pending: RefCell::new(String::new()),
            images: RefCell::new(Vec::new()),
            files: RefCell::new(Vec::new()),
            contexts: RefCell::new(Vec::new()),
            history: RefCell::new(Vec::new()),
            history_index: Cell::new(None),
            app,
        }
    }

    pub fn offered(&self, title: &str) -> usize {
        self.items.borrow().iter().filter(|item| item.title == title).count()
    }

    pub fn has_attachments(&self) -> bool {
        !self.images.borrow().is_empty() || !self.files.borrow().is_empty() || !self.contexts.borrow().is_empty()
    }

    pub fn has_context(&self, needle: &str) -> bool {
        self.contexts.borrow().iter().any(|(_, text)| text.contains(needle))
    }

    pub fn add_context(&self, label: &str, text: &str) {
        self.contexts.borrow_mut().push((label.to_string(), text.to_string()));
        self.render_chips();
    }

    pub fn take(&self) -> Attachments {
        let taken =
            Attachments { images: self.images.take(), files: self.files.take(), contexts: self.contexts.take() };
        self.render_chips();
        taken
    }

    pub fn put(&self, attached: Attachments) {
        self.images.replace(attached.images);
        self.files.replace(attached.files);
        self.contexts.replace(attached.contexts);
        self.history_index.set(None);
        self.close();
        self.render_chips();
    }

    pub fn remember(&self, text: &str) {
        let mut history = self.history.borrow_mut();
        history.retain(|entry| entry != text);
        history.push(text.to_string());
        self.history_index.set(None);
    }

    pub fn changed(&self, app: &Rc<App>, view: &gtk::TextView) {
        let buffer = view.buffer();
        let cursor = buffer.cursor_position();
        let before = buffer.text(&buffer.start_iter(), &buffer.iter_at_offset(cursor), false);
        let Some(trigger) = trigger_at(&before) else {
            self.close();
            return;
        };
        let mut stored = self.trigger.borrow_mut();
        let trigger = stored.insert(trigger);
        let query = trigger.query.as_str();
        let (project, root) = {
            let state = app.state.borrow();
            (state.current_project().map(str::to_owned), state.workspace_dir().map(str::to_owned))
        };
        let key = project.as_deref().unwrap_or_default();
        match trigger.kind {
            Kind::Command => {
                if stale(&self.commands_key, key) {
                    self.commands.replace(None);
                    let request = app.ask_newest(Target::Commands);
                    app.core.run(|studio| studio.list_commands(request, project));
                }
                self.show_commands(query);
            }
            Kind::Skill => {
                if stale(&self.skills_key, key) {
                    self.skills.replace(None);
                    let request = app.ask_newest(Target::Skills);
                    app.core.run(|studio| studio.list_skills(request, project));
                }
                self.show_skills(query);
            }
            Kind::Pull => {
                let Some(root) = root else {
                    self.show(vec![], "Add a project to reference its pull requests.");
                    return;
                };
                if stale(&self.pulls_key, &root) {
                    let request = app.ask(Target::HashPulls);
                    app.core.run(|studio| studio.list_pull_requests(request, root));
                }
                self.show_pulls(query);
            }
            Kind::Mention => {
                let Some(root) = root else {
                    self.show(vec![], "Add a project to mention its files.");
                    return;
                };
                let request = app.ask(Target::Mentions);
                self.pending.replace(request.clone());
                let query = query.to_owned();
                if !app.core.is_live() {
                    return;
                }
                if self.items.borrow().is_empty() {
                    self.show(vec![], "Searching workspace files…");
                }
                app.core.run(|studio| studio.search_files(request, root, query, 20));
            }
        }
    }

    pub fn pulls_loaded(&self, pulls: Vec<PullRequest>) {
        self.pulls.replace(pulls);
        self.refresh(Kind::Pull, Self::show_pulls);
    }

    #[expect(clippy::disallowed_methods, reason = "folds case for a search match")]
    fn show_pulls(&self, query: &str) {
        let query = query.to_lowercase();
        let items: Vec<Suggestion> = self
            .pulls
            .borrow()
            .iter()
            .filter(|pull| pull.number.to_string().starts_with(&query) || pull.title.to_lowercase().contains(&query))
            .take(MENU_LIMIT)
            .map(|pull| Suggestion {
                title: format!("#{} {}", pull.number, pull.title),
                detail: format!("{} → {} · {}", pull.head, pull.base, pull.url),
                badge: Cow::Owned(crate::pulls::state_label(&pull.state)),
                accept: Accept::Insert(format!("#{} ", pull.number)),
                file: None,
                context: Some((
                    format!("PR #{}", pull.number),
                    format!("{}\n{}\n{} → {} ({})", pull.title, pull.url, pull.head, pull.base, pull.state),
                )),
            })
            .collect();
        self.show(items, "No matching pull requests.");
    }

    #[expect(clippy::disallowed_methods, reason = "folds case for a search match")]
    fn show_skills(&self, query: &str) {
        let query = query.to_lowercase();
        let skills = self.skills.borrow();
        let items: Vec<Suggestion> = skills
            .iter()
            .flatten()
            .filter(|skill| skill.name.to_lowercase().contains(&query))
            .take(MENU_LIMIT)
            .map(|skill| Suggestion {
                title: format!("${}", skill.name),
                detail: skill.description.clone(),
                badge: Cow::Borrowed(skill_source(skill.source)),
                accept: Accept::Insert(format!("${} ", skill.name)),
                file: None,
                context: None,
            })
            .collect();
        self.show(items, if skills.is_some() { "No matching skill." } else { "Loading skills…" });
    }

    pub fn skills_loaded(&self, skills: Vec<SkillEntry>) {
        self.skills.replace(Some(skills));
        self.refresh(Kind::Skill, Self::show_skills);
    }

    pub fn skills_failed(&self) {
        self.skills_key.replace(None);
    }

    pub fn commands_loaded(&self, commands: Vec<SlashCommand>) {
        self.commands.replace(Some(commands));
        self.refresh(Kind::Command, Self::show_commands);
    }

    pub fn commands_failed(&self) {
        self.commands_key.replace(None);
    }

    fn refresh(&self, kind: Kind, show: impl FnOnce(&Self, &str)) {
        if let Some(trigger) = self.trigger.borrow().as_ref().filter(|trigger| trigger.kind == kind) {
            show(self, &trigger.query);
        }
    }

    pub fn mentions_loaded(&self, request: &str, hits: &[SearchHit]) {
        if *self.pending.borrow() == request {
            self.refresh(Kind::Mention, |extras, _| extras.show_mentions(hits));
        }
    }

    fn show_mentions(&self, hits: &[SearchHit]) {
        let items = hits
            .iter()
            .take(MENU_LIMIT)
            .map(|hit| Suggestion {
                title: format!("@{}", hit.relative),
                detail: hit.preview.clone(),
                badge: Cow::Borrowed(""),
                accept: Accept::Insert(format!("@{} ", hit.relative)),
                file: Some(hit.relative.clone()),
                context: None,
            })
            .collect();
        self.show(items, "No matching files or folders.");
    }

    #[expect(clippy::disallowed_methods, reason = "folds case for a search match")]
    fn show_commands(&self, query: &str) {
        let query = query.to_lowercase();
        let model = "model".contains(&query).then(|| Suggestion {
            title: "/model".to_owned(),
            detail: "Switch response model for this thread".to_owned(),
            badge: Cow::Borrowed("App"),
            accept: Accept::PickModel,
            file: None,
            context: None,
        });
        let commands = self.commands.borrow();
        let matching =
            commands.iter().flatten().filter(|command| command.name.to_lowercase().contains(&query)).map(|command| {
                Suggestion {
                    title: format!("/{}", command.name),
                    detail: command.description.clone(),
                    badge: match command.kind {
                        local_studio_core::CommandKind::Template => Cow::Borrowed("Template"),
                        local_studio_core::CommandKind::Skill => Cow::Borrowed("Skill"),
                        local_studio_core::CommandKind::Command => Cow::Owned(command.source.clone()),
                    },
                    accept: Accept::Insert(format!("/{} ", command.name)),
                    file: None,
                    context: None,
                }
            });
        let items: Vec<Suggestion> = model.into_iter().chain(matching).take(MENU_LIMIT).collect();
        let waiting = commands.is_none() && !items.is_empty();
        self.show(items, if commands.is_some() { "No matching command." } else { LOADING_COMMANDS });
        if waiting {
            self.list.append(&note(LOADING_COMMANDS));
        }
    }

    fn show(&self, items: Vec<Suggestion>, empty: &str) {
        self.list.remove_all();
        if items.is_empty() {
            self.list.append(&note(empty));
        }
        for item in &items {
            let row = adw::ActionRow::builder()
                .title(format::escape(&item.title))
                .subtitle(format::escape(&item.detail))
                .subtitle_lines(1)
                .activatable(true)
                .build();
            if !item.badge.is_empty() {
                let badge = gtk::Label::new(Some(&item.badge));
                badge.add_css_class("ls-pill");
                badge.set_valign(gtk::Align::Center);
                row.add_suffix(&badge);
            }
            self.list.append(&row);
        }
        self.select(0);
        self.items.replace(items);
        self.menu.set_visible(true);
    }

    fn select(&self, index: i32) {
        if let Some(row) = self.list.row_at_index(index) {
            self.list.select_row(Some(&row));
        }
    }

    fn close(&self) {
        self.trigger.replace(None);
        self.items.borrow_mut().clear();
        self.menu.set_visible(false);
    }

    pub fn key(&self, app: &Rc<App>, view: &gtk::TextView, key: gdk::Key) -> glib::Propagation {
        if self.menu.is_visible() {
            let current = self.list.selected_row().map_or(0, |row| row.index());
            match key {
                gdk::Key::Down => self.select(current + 1),
                gdk::Key::Up => self.select((current - 1).max(0)),
                gdk::Key::Tab | gdk::Key::Return | gdk::Key::KP_Enter if !self.items.borrow().is_empty() => {
                    self.accept(app, usize::try_from(current).unwrap_or(0));
                }
                gdk::Key::Escape => self.close(),
                _ => return glib::Propagation::Proceed,
            }
            return glib::Propagation::Stop;
        }
        if !matches!(key, gdk::Key::Up | gdk::Key::Down) {
            return glib::Propagation::Proceed;
        }
        let buffer = view.buffer();
        let text = buffer.text(&buffer.start_iter(), &buffer.end_iter(), false);
        let items = app.timeline.items();
        let own = self.history.borrow();
        let history = history(&items, &own);
        let current = self
            .history_index
            .get()
            .filter(|index| history.get(*index).is_some_and(|recalled| *recalled == text.as_str()));
        self.history_index.set(current);
        if history.is_empty() || (current.is_none() && (!text.is_empty() || key == gdk::Key::Down)) {
            return glib::Propagation::Proceed;
        }
        let next = if key == gdk::Key::Up {
            Some(current.unwrap_or(history.len()).saturating_sub(1))
        } else {
            current.map(|index| index + 1).filter(|index| *index < history.len())
        };
        self.history_index.set(next);
        buffer.set_text(next.and_then(|index| history.get(index)).copied().unwrap_or_default());
        glib::Propagation::Stop
    }

    fn accept(&self, app: &Rc<App>, index: usize) {
        let Some(start) = self.trigger.borrow().as_ref().map(|trigger| trigger.start) else { return };
        let Some(item) = self.items.take().into_iter().nth(index) else { return };
        let view = app.composer.view();
        let buffer = view.buffer();
        let mut start = buffer.iter_at_offset(start);
        let mut end = buffer.iter_at_offset(buffer.cursor_position());
        buffer.delete(&mut start, &mut end);
        if let Accept::Insert(text) = &item.accept {
            buffer.insert(&mut start, text);
        }
        self.contexts.borrow_mut().extend(item.context);
        if let Some(file) = item.file {
            self.add_file(file);
        }
        self.close();
        self.render_chips();
        view.grab_focus();
        if let Accept::PickModel = item.accept {
            app.composer.open_model();
        }
    }

    fn add_file(&self, file: String) {
        let mut files = self.files.borrow_mut();
        if !files.contains(&file) {
            files.push(file);
        }
    }

    pub fn attach_paths(&self, app: &Rc<App>, paths: Vec<PathBuf>) {
        let root = app.state.borrow().workspace_dir().map(PathBuf::from);
        let mut outside = 0;
        for path in paths {
            if let Some(mime) = image_mime(&path) {
                match std::fs::read(&path) {
                    Ok(data) => self.images.borrow_mut().push(ImageAttachment { mime_type: mime.to_string(), data }),
                    Err(error) => app.toast(&format!("Could not read {}: {error}", path.display())),
                }
                continue;
            }
            let relative = root.as_ref().and_then(|root| {
                let canonical = path.canonicalize().ok()?;
                let root = root.canonicalize().ok()?;
                canonical.strip_prefix(&root).ok().map(|relative| relative.to_string_lossy().into_owned())
            });
            if let Some(relative) = relative.filter(|relative| !relative.is_empty()) {
                self.add_file(relative);
            } else {
                outside += 1;
            }
        }
        if outside > 0 {
            app.toast("Only images and files inside the project can be attached.");
        }
        self.render_chips();
    }

    pub fn attach_texture(&self, texture: &gdk::Texture) {
        let data = texture.save_to_png_bytes().to_vec();
        self.images.borrow_mut().push(ImageAttachment { mime_type: "image/png".to_string(), data });
        self.render_chips();
    }

    pub fn render_chips(&self) {
        crate::picker::clear(&self.chip_row);
        for (index, image) in self.images.borrow().iter().enumerate() {
            let chip = gtk::Overlay::new();
            let picture = gtk::Picture::new();
            picture.set_paintable(gdk::Texture::from_bytes(&glib::Bytes::from(&image.data)).ok().as_ref());
            picture.set_content_fit(gtk::ContentFit::Cover);
            picture.set_size_request(56, 56);
            picture.add_css_class("ls-thumb");
            chip.set_child(Some(&picture));
            chip.add_overlay(&self.remove_button(|extras| &extras.images, index));
            self.chip_row.append(&chip);
        }
        for (index, file) in self.files.borrow().iter().enumerate() {
            let chip = gtk::Box::new(gtk::Orientation::Horizontal, 4);
            chip.add_css_class("ls-chip");
            chip.set_valign(gtk::Align::Center);
            chip.append(&icons::image(icons::FILE));
            let label = gtk::Label::new(Some(file));
            label.set_ellipsize(gtk::pango::EllipsizeMode::Start);
            label.set_max_width_chars(36);
            chip.append(&label);
            chip.append(&self.remove_button(|extras| &extras.files, index));
            self.chip_row.append(&chip);
        }
        for (index, (label, text)) in self.contexts.borrow().iter().enumerate() {
            let chip = gtk::Box::new(gtk::Orientation::Horizontal, 4);
            chip.add_css_class("ls-chip");
            chip.set_valign(gtk::Align::Center);
            chip.set_tooltip_text(Some(text));
            chip.append(&icons::image(icons::TERMINAL));
            chip.append(&gtk::Label::new(Some(&format!("{label} · {} lines", text.lines().count()))));
            chip.append(&self.remove_button(|extras| &extras.contexts, index));
            self.chip_row.append(&chip);
        }
        self.chips.set_visible(self.has_attachments());
    }

    fn remove_button<T: 'static>(&self, list: fn(&Self) -> &RefCell<Vec<T>>, index: usize) -> gtk::Button {
        let button = icons::flat(icons::CLOSE, "Remove");
        button.add_css_class("circular");
        button.add_css_class("ls-chip-remove");
        button.set_halign(gtk::Align::End);
        button.set_valign(gtk::Align::Start);
        crate::providers::clicked(&button, &self.app, move |app| {
            let extras = &app.composer.extras;
            remove_at(&mut list(extras).borrow_mut(), index);
            extras.render_chips();
        });
        button
    }

    pub fn set_fixture(&self, files: Vec<String>, images: Vec<ImageAttachment>) {
        self.files.replace(files);
        self.images.replace(images);
        self.render_chips();
    }

    pub fn show_fixture_mentions(&self, hits: &[SearchHit]) {
        self.pending.replace("fixture".to_string());
        self.trigger.replace(Some(Trigger { kind: Kind::Mention, start: 0, query: String::new() }));
        self.mentions_loaded("fixture", hits);
    }

    pub fn show_fixture_commands(&self, commands: Vec<SlashCommand>, query: &str) {
        self.commands.replace(Some(commands));
        self.trigger.replace(Some(Trigger { kind: Kind::Command, start: 0, query: query.to_string() }));
        self.show_commands(query);
    }
}

fn note(text: &str) -> adw::ActionRow {
    let row = adw::ActionRow::builder().title(text).activatable(false).build();
    row.add_css_class("dim-label");
    row
}

fn stale(seen: &RefCell<Option<String>>, key: &str) -> bool {
    seen.replace(Some(key.to_owned())).as_deref() != Some(key)
}

pub fn remove_at<T>(items: &mut Vec<T>, index: usize) -> Option<T> {
    (index < items.len()).then(|| items.remove(index))
}

fn skill_source(source: local_studio_core::SkillSource) -> &'static str {
    match source {
        local_studio_core::SkillSource::App => "App",
        local_studio_core::SkillSource::Repo => "Repo",
        local_studio_core::SkillSource::Project => "Project",
        local_studio_core::SkillSource::Personal => "Personal",
        local_studio_core::SkillSource::System => "System",
    }
}

fn history<'a>(items: &'a [Item], own: &'a [String]) -> Vec<&'a str> {
    let mut history: Vec<&str> = items.iter().filter_map(|item| item.kind.user_text()).collect();
    for text in own {
        if !history.contains(&text.as_str()) {
            history.push(text);
        }
    }
    history
}

const PREFIXES: [(char, Kind); 4] = [('/', Kind::Command), ('#', Kind::Pull), ('$', Kind::Skill), ('@', Kind::Mention)];

fn trigger_at(before: &str) -> Option<Trigger> {
    let head = before.trim_end_matches(|ch: char| !ch.is_whitespace());
    let token = before.strip_prefix(head)?;
    let start = i32::try_from(head.chars().count()).ok()?;
    let line_start = head.is_empty() || head.ends_with('\n');
    PREFIXES.into_iter().filter(|(_, kind)| *kind != Kind::Command || line_start).find_map(|(prefix, kind)| {
        token.strip_prefix(prefix).map(|query| Trigger { kind, start, query: query.to_string() })
    })
}

fn image_mime(path: &Path) -> Option<&'static str> {
    let extension = path.extension()?.to_str()?;
    [("png", "image/png"), ("jpg", "image/jpeg"), ("jpeg", "image/jpeg"), ("gif", "image/gif"), ("webp", "image/webp")]
        .into_iter()
        .find(|(known, _)| extension.eq_ignore_ascii_case(known))
        .map(|(_, mime)| mime)
}

fn pick_files(app: &Rc<App>) {
    let dialog = gtk::FileDialog::builder().title("Attach Files").modal(true).build();
    if let Some(root) = app.state.borrow().workspace_dir() {
        dialog.set_initial_folder(Some(&gio::File::for_path(root)));
    }
    let weak = Rc::downgrade(app);
    let finish = app.begin_file_dialog();
    dialog.open_multiple(Some(&app.window), None::<&gio::Cancellable>, move |result| {
        finish();
        let (Some(app), Ok(files)) = (weak.upgrade(), result) else { return };
        let paths: Vec<PathBuf> = (0..files.n_items())
            .filter_map(|index| files.item(index).and_downcast::<gio::File>().and_then(|file| file.path()))
            .collect();
        app.composer.extras.attach_paths(&app, paths);
    });
}

pub fn drop_target(app: &Weak<App>) -> gtk::DropTarget {
    let target = gtk::DropTarget::new(gdk::FileList::static_type(), gdk::DragAction::COPY);
    let weak = Weak::clone(app);
    target.connect_drop(move |_, value, _, _| {
        let (Some(app), Ok(list)) = (weak.upgrade(), value.get::<gdk::FileList>()) else { return false };
        let paths: Vec<PathBuf> = list.files().iter().filter_map(gio::File::path).collect();
        app.composer.extras.attach_paths(&app, paths);
        true
    });
    target
}
