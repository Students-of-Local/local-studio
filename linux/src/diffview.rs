use std::borrow::Cow;
use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::rc::{Rc, Weak};

use adw::prelude::*;
use local_studio_core::{
    CodeSegment, DiffColors, DiffLayout, DiffLine, DiffLineKind, DiffScope, FileDiff, Settings, TurnDiffOutcome,
};

use crate::app::{App, Target};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Scope {
    WorkingTree,
    Branch,
    LatestTurn,
    SincePrompt,
}

const SCOPES: [(Scope, &str); 4] = [
    (Scope::WorkingTree, "Working tree"),
    (Scope::Branch, "Branch changes"),
    (Scope::LatestTurn, "Latest turn"),
    (Scope::SincePrompt, "Since last prompt"),
];

const TOP: &str = "top";

fn scope_at(index: u32) -> Scope {
    usize::try_from(index).ok().and_then(|index| SCOPES.get(index)).map_or(Scope::WorkingTree, |(scope, _)| *scope)
}

fn scope_index(wanted: Scope) -> u32 {
    (0..).zip(SCOPES).find(|(_, (scope, _))| *scope == wanted).map_or(0, |(index, _)| index)
}

#[derive(PartialEq, Eq)]
struct Source {
    dir: String,
    scope: DiffScope,
}

pub struct DiffView {
    pub root: gtk::Box,
    scope: gtk::DropDown,
    base: gtk::DropDown,
    bases: gtk::StringList,
    base_names: RefCell<Vec<String>>,
    split: gtk::ToggleButton,
    whitespace: gtk::ToggleButton,
    wrap: gtk::ToggleButton,
    collapse: gtk::ToggleButton,
    tree_toggle: gtk::ToggleButton,
    tree: gtk::ListBox,
    tree_box: gtk::ScrolledWindow,
    summary: gtk::Label,
    stack: gtk::Stack,
    stacked: gtk::TextView,
    left: gtk::TextView,
    right: gtk::TextView,
    files: RefCell<Vec<FileDiff>>,
    collapsed: RefCell<HashSet<String>>,
    headers: RefCell<Vec<(i32, String)>>,
    request: RefCell<Option<String>>,
    asked: RefCell<Option<Source>>,
    shown: RefCell<Option<Source>>,
    message: RefCell<Option<Cow<'static, str>>>,
    drawn: Cell<u64>,
    syncing: Cell<bool>,
    diff_colors: Cell<DiffColors>,
    app: Weak<App>,
}

impl DiffView {
    #[expect(clippy::too_many_lines, reason = "one diff panel layout built in place")]
    pub fn new(app: &Weak<App>) -> Self {
        let scope = gtk::DropDown::from_strings(&SCOPES.map(|(_, label)| label));
        scope.add_css_class("flat");
        let bases = gtk::StringList::new(&["Default branch"]);
        let base = gtk::DropDown::new(Some(bases.clone()), None::<gtk::Expression>);
        base.add_css_class("flat");
        base.set_tooltip_text(Some("Base ref"));
        base.set_visible(false);
        let summary = gtk::Label::new(None);
        summary.add_css_class("ls-meta");
        summary.set_hexpand(true);
        summary.set_xalign(1.0);
        let top = gtk::Box::new(gtk::Orientation::Horizontal, 4);
        top.append(&scope);
        top.append(&base);
        top.append(&summary);
        let toggle = |label: &str, tooltip: &str| {
            let button = gtk::ToggleButton::builder().label(label).tooltip_text(tooltip).build();
            button.add_css_class("flat");
            button.add_css_class("ls-small-toggle");
            button
        };
        let split = toggle("Split", "Side-by-side layout");
        let whitespace = toggle("Hide whitespace", "Ignore whitespace-only changes");
        let wrap = toggle("Wrap", "Wrap long lines");
        let collapse = toggle("Collapse all", "Collapse every file");
        let tree_toggle = toggle("Files", "Show the changed files");
        let tools = gtk::Box::new(gtk::Orientation::Horizontal, 2);
        for button in [&tree_toggle, &split, &whitespace, &wrap, &collapse] {
            tools.append(button);
        }
        let bar = gtk::Box::new(gtk::Orientation::Vertical, 2);
        bar.set_margin_start(8);
        bar.set_margin_end(10);
        bar.append(&top);
        bar.append(&tools);
        let view = || {
            let view = gtk::TextView::builder()
                .editable(false)
                .cursor_visible(false)
                .monospace(true)
                .wrap_mode(gtk::WrapMode::None)
                .left_margin(10)
                .right_margin(10)
                .top_margin(6)
                .bottom_margin(10)
                .build();
            view.add_css_class("ls-diff");
            view
        };
        let stacked = view();
        let left = view();
        let right = view();
        left.set_hexpand(true);
        right.set_hexpand(true);
        let pair = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        pair.append(&left);
        pair.append(&gtk::Separator::new(gtk::Orientation::Vertical));
        pair.append(&right);
        let stack = gtk::Stack::new();
        stack.set_hexpand(true);
        stack.add_named(&gtk::ScrolledWindow::builder().vexpand(true).child(&stacked).build(), Some("stacked"));
        stack.add_named(&gtk::ScrolledWindow::builder().vexpand(true).child(&pair).build(), Some("split"));
        let tree = gtk::ListBox::new();
        tree.add_css_class("navigation-sidebar");
        tree.set_selection_mode(gtk::SelectionMode::None);
        let tree_box = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .width_request(200)
            .child(&tree)
            .visible(false)
            .build();
        tree_box.add_css_class("ls-diff-tree");
        let body = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        body.append(&tree_box);
        body.append(&stack);
        let root = gtk::Box::new(gtk::Orientation::Vertical, 4);
        root.append(&bar);
        root.append(&body);
        let diff = Self {
            root,
            scope,
            base,
            bases,
            base_names: RefCell::new(Vec::new()),
            split,
            whitespace,
            wrap,
            collapse,
            tree_toggle,
            tree,
            tree_box,
            summary,
            stack,
            stacked,
            left,
            right,
            files: RefCell::new(Vec::new()),
            collapsed: RefCell::new(HashSet::new()),
            headers: RefCell::new(Vec::new()),
            request: RefCell::new(None),
            asked: RefCell::new(None),
            shown: RefCell::new(None),
            message: RefCell::new(None),
            drawn: Cell::new(0),
            syncing: Cell::new(false),
            diff_colors: Cell::new(DiffColors::RedGreen),
            app: Weak::clone(app),
        };
        diff.install_tags(DiffColors::RedGreen);
        for view in [&diff.stacked, &diff.left, &diff.right] {
            let buffer = view.buffer();
            crate::highlight::ensure_tags(&buffer);
            buffer.create_mark(Some(TOP), &buffer.start_iter(), true);
        }
        diff.connect(app);
        diff
    }

    fn connect(&self, app: &Weak<App>) {
        let weak = Weak::clone(app);
        self.scope.connect_selected_notify(move |scope| {
            let Some(app) = weak.upgrade() else { return };
            let branch = scope_at(scope.selected()) == Scope::Branch;
            app.panel.diff.base.set_visible(branch);
            if branch {
                DiffView::load_bases(&app);
            }
            app.panel.diff.refresh(&app);
        });
        self.base.connect_selected_notify(unless_syncing(app, |app, _: &gtk::DropDown| app.panel.diff.refresh(app)));
        self.split.connect_toggled(unless_syncing(app, |app, button: &gtk::ToggleButton| {
            let layout = if button.is_active() { DiffLayout::Split } else { DiffLayout::Stacked };
            update_setting(app, |settings| settings.diff_layout = layout);
            app.panel.diff.render();
        }));
        self.whitespace.connect_toggled(unless_syncing(app, |app, button: &gtk::ToggleButton| {
            let hide = button.is_active();
            update_setting(app, |settings| settings.hide_whitespace = hide);
            app.panel.diff.refresh(app);
        }));
        let weak = Weak::clone(app);
        self.wrap.connect_toggled(move |button| {
            let Some(app) = weak.upgrade() else { return };
            let mode = if button.is_active() { gtk::WrapMode::WordChar } else { gtk::WrapMode::None };
            for view in [&app.panel.diff.stacked, &app.panel.diff.left, &app.panel.diff.right] {
                view.set_wrap_mode(mode);
            }
        });
        self.collapse.connect_toggled(unless_syncing(app, |app, button: &gtk::ToggleButton| {
            let diff = &app.panel.diff;
            let all = paths_if(button.is_active(), &diff.files.borrow());
            diff.collapsed.replace(all);
            diff.render();
        }));
        let shown = self.tree_box.clone();
        self.tree_toggle.connect_toggled(move |button| shown.set_visible(button.is_active()));
        let weak = Weak::clone(app);
        self.tree.connect_row_activated(move |_, row| {
            let Some(app) = weak.upgrade() else { return };
            let index = usize::try_from(row.index()).unwrap_or(0);
            let files = app.panel.diff.files.borrow();
            if let Some(file) = files.get(index) {
                app.panel.diff.reveal(&file.path);
            }
        });
        self.connect_clicks(app);
    }

    fn connect_clicks(&self, app: &Weak<App>) {
        for view in [&self.stacked, &self.left, &self.right] {
            let click = gtk::GestureClick::new();
            let weak = Weak::clone(app);
            let clicked = view.downgrade();
            click.connect_released(move |_, _, x, y| {
                let (Some(app), Some(view)) = (weak.upgrade(), clicked.upgrade()) else { return };
                #[expect(clippy::cast_possible_truncation, reason = "a pointer position fits a buffer coordinate")]
                let (bx, by) = view.window_to_buffer_coords(gtk::TextWindowType::Widget, x as i32, y as i32);
                let Some(iter) = view.iter_at_location(bx, by) else { return };
                let line = iter.line();
                let headers = app.panel.diff.headers.borrow();
                if let Some((_, path)) = headers.iter().find(|(header, _)| *header == line) {
                    {
                        let mut collapsed = app.panel.diff.collapsed.borrow_mut();
                        if !collapsed.remove(path) {
                            collapsed.insert(path.clone());
                        }
                    }
                    drop(headers);
                    app.panel.diff.render();
                    return;
                }
                let Some((_, path)) = headers.iter().rev().find(|(header, _)| *header < line) else { return };
                let buffer = view.buffer();
                let Some(start) = buffer.iter_at_line(line) else { return };
                let mut end = start;
                end.forward_to_line_end();
                let text = buffer.text(&start, &end, false);
                if text.trim().is_empty() || text.starts_with("@@") {
                    return;
                }
                comment_popover(&app, &view, path, &text, (x, y));
            });
            view.add_controller(click);
        }
    }

    fn layout(&self) -> (&gtk::TextView, &'static str) {
        if self.split.is_active() {
            (&self.left, "split")
        } else {
            (&self.stacked, "stacked")
        }
    }

    fn reveal(&self, path: &str) {
        let line = self.headers.borrow().iter().find(|(_, known)| known == path).map(|(line, _)| *line);
        let Some(line) = line else { return };
        let (view, _) = self.layout();
        let Some(mut iter) = view.buffer().iter_at_line(line) else { return };
        view.scroll_to_iter(&mut iter, 0.0, true, 0.0, 0.0);
    }

    fn render_tree(&self, files: &[FileDiff]) {
        self.tree.remove_all();
        for file in files {
            let row = gtk::Box::new(gtk::Orientation::Horizontal, 6);
            row.set_margin_start(4);
            row.set_margin_end(4);
            let (directory, name) = file.path.rsplit_once('/').unwrap_or(("", file.path.as_str()));
            let labels = gtk::Box::new(gtk::Orientation::Vertical, 0);
            labels.set_hexpand(true);
            let title = gtk::Label::new(Some(name));
            title.set_xalign(0.0);
            title.set_ellipsize(gtk::pango::EllipsizeMode::Middle);
            labels.append(&title);
            if !directory.is_empty() {
                let parent = gtk::Label::new(Some(directory));
                parent.add_css_class("ls-meta");
                parent.set_xalign(0.0);
                parent.set_ellipsize(gtk::pango::EllipsizeMode::Start);
                labels.append(&parent);
            }
            row.append(&labels);
            let add = gtk::Label::new(Some(&format!("+{}", file.additions)));
            add.add_css_class("ls-add");
            let del = gtk::Label::new(Some(&format!("−{}", file.deletions)));
            del.add_css_class("ls-del");
            row.append(&add);
            row.append(&del);
            row.set_tooltip_text(Some(&file.path));
            self.tree.append(&row);
        }
    }

    pub fn set_colors(&self) {
        self.install_tags(self.diff_colors.get());
    }

    fn install_tags(&self, colors: DiffColors) {
        self.diff_colors.set(colors);
        let palette = crate::colors::current();
        let (add, del, add_bg, del_bg) = match colors {
            DiffColors::RedGreen => (palette.added, palette.removed, palette.added_bg, palette.removed_bg),
            DiffColors::BlueOrange => ("#58a6ff", "#f0883e", "rgba(88,166,255,0.12)", "rgba(240,136,62,0.12)"),
        };
        let muted = palette.muted;
        for view in [&self.stacked, &self.left, &self.right] {
            let table = view.buffer().tag_table();
            for (name, foreground, background, weight) in [
                ("file", None, Some("rgba(128,128,128,0.10)"), 700),
                ("hunk", Some(muted), Some("rgba(128,128,128,0.06)"), 400),
                ("add", Some(add), Some(add_bg), 400),
                ("del", Some(del), Some(del_bg), 400),
                ("blank", None, Some("rgba(128,128,128,0.05)"), 400),
                ("empty", Some(muted), None, 400),
            ] {
                let tag = table.lookup(name).unwrap_or_else(|| {
                    let tag = gtk::TextTag::new(Some(name));
                    table.add(&tag);
                    tag
                });
                tag.set_foreground(foreground);
                tag.set_paragraph_background(background);
                tag.set_weight(weight);
                tag.set_insert_hyphens(false);
            }
        }
    }

    pub fn apply_settings(&self, settings: &Settings) {
        let split = settings.diff_layout == DiffLayout::Split;
        let turned = self.split.is_active() != split;
        self.syncing.set(true);
        self.split.set_active(split);
        self.whitespace.set_active(settings.hide_whitespace);
        self.wrap.set_active(settings.word_wrap);
        self.syncing.set(false);
        self.install_tags(settings.diff_colors);
        if turned {
            self.render();
        }
    }

    fn load_bases(app: &Rc<App>) {
        let Some(dir) = app.state.borrow().workspace_dir().map(str::to_owned) else { return };
        let request = app.ask_newest(Target::DiffBases);
        app.core.run(|studio| studio.list_branches(request, dir, String::new(), 100));
    }

    pub fn forget_bases(&self, app: &Rc<App>) {
        self.bases_loaded(Vec::new());
        if scope_at(self.scope.selected()) == Scope::Branch {
            Self::load_bases(app);
        }
    }

    pub fn bases_loaded(&self, names: Vec<String>) {
        self.syncing.set(true);
        let labels: Vec<&str> = std::iter::once("Default branch").chain(names.iter().map(String::as_str)).collect();
        self.bases.splice(0, self.bases.n_items(), &labels);
        self.base.set_selected(0);
        self.base_names.replace(names);
        self.syncing.set(false);
    }

    pub fn refresh(&self, app: &Rc<App>) {
        let (dir, thread) = {
            let state = app.state.borrow();
            (state.workspace_dir().map(str::to_owned), state.selected.clone())
        };
        let Some(dir) = dir else {
            self.message("Open a project thread to see its changes.");
            return;
        };
        let scope = match (scope_at(self.scope.selected()), thread) {
            (Scope::Branch, _) => {
                let base = usize::try_from(self.base.selected())
                    .ok()
                    .and_then(|index| index.checked_sub(1))
                    .and_then(|index| self.base_names.borrow().get(index).cloned());
                DiffScope::Branch { base }
            }
            (Scope::LatestTurn, Some(thread)) => DiffScope::LatestTurn { thread },
            (Scope::SincePrompt, Some(thread)) => {
                self.load(app, None, |studio, request| studio.turn_diff(request, thread));
                return;
            }
            (Scope::LatestTurn | Scope::SincePrompt, None) => {
                self.message("No completed turns yet.");
                return;
            }
            (Scope::WorkingTree, _) => DiffScope::WorkingTree,
        };
        let source = Source { dir: dir.clone(), scope: scope.clone() };
        self.load(app, Some(source), |studio, request| studio.load_diff(request, dir, scope));
    }

    pub fn reload(&self, app: &Rc<App>) {
        let follows = |source: &Source| matches!(source.scope, DiffScope::WorkingTree | DiffScope::Branch { .. });
        if self.shown.borrow().as_ref().is_some_and(follows) {
            self.refresh(app);
        }
    }

    fn load(&self, app: &App, source: Option<Source>, run: impl FnOnce(&local_studio_core::Studio, String)) {
        let request = app.core.request();
        self.request.replace(Some(request.clone()));
        if source != *self.shown.borrow() {
            self.shown.replace(None);
        }
        self.asked.replace(source);
        if app.core.is_live() {
            self.summary.set_label("Loading…");
            app.core.run(|studio| run(studio, request));
        }
    }

    pub fn forget(&self) {
        self.request.replace(None);
        self.message("Loading…");
    }

    pub fn failed(&self, request: &str, text: &str) -> bool {
        let shown = self.request.borrow().as_deref() == Some(request);
        if shown {
            self.message(text.to_owned());
        }
        shown
    }

    pub fn select_turn(&self) {
        self.scope.set_selected(scope_index(Scope::SincePrompt));
    }

    pub fn turn_loaded(&self, request: &str, outcome: TurnDiffOutcome) {
        if self.request.borrow().as_deref() != Some(request) {
            return;
        }
        match outcome {
            TurnDiffOutcome::Changes { files, skipped } => {
                let source = self.asked.take();
                let again = source.is_some() && source == *self.shown.borrow();
                self.shown.replace(source);
                self.show(files, again);
                if !skipped.is_empty() {
                    self.summary.set_label(&format!("{} · {} not compared", self.summary.label(), skipped.len()));
                    self.summary.set_tooltip_text(Some(&format!("Not compared: {}", skipped.join(", "))));
                }
            }
            TurnDiffOutcome::NothingToDiff => self.message("No prompt to compare with yet."),
        }
    }

    pub fn loaded(&self, request: &str, files: Vec<FileDiff>) {
        self.turn_loaded(request, TurnDiffOutcome::Changes { files, skipped: Vec::new() });
    }

    fn show(&self, files: Vec<FileDiff>, again: bool) {
        if again && files == *self.files.borrow() {
            self.summarize();
            return;
        }
        self.summary.set_tooltip_text(None);
        let collapse =
            files.len() > 3 && self.app.upgrade().is_some_and(|app| app.state.borrow().settings.diff_files_collapsed);
        let collapsed = {
            let (known, closed) = (self.files.borrow(), self.collapsed.borrow());
            let listed = |path: &String| again && known.iter().any(|file| file.path == *path);
            let paths = files.iter().map(|file| &file.path);
            paths.filter(|path| if listed(path) { closed.contains(*path) } else { collapse }).cloned().collect()
        };
        self.collapsed.replace(collapsed);
        self.syncing.set(true);
        self.collapse.set_active(!self.collapsed.borrow().is_empty());
        self.syncing.set(false);
        self.message.replace(files.is_empty().then_some(Cow::Borrowed("No net changes in this selection.")));
        self.files.replace(files);
        if !again {
            self.headers.borrow_mut().clear();
        }
        self.render();
    }

    fn summarize(&self) {
        let files = self.files.borrow();
        if files.is_empty() {
            self.summary.set_label("");
            return;
        }
        let additions: u32 = files.iter().map(|file| file.additions).sum();
        let deletions: u32 = files.iter().map(|file| file.deletions).sum();
        self.summary.set_label(&format!(
            "{} file{} · +{additions} −{deletions}",
            files.len(),
            crate::numbers::plural_suffix(u64::try_from(files.len()).unwrap_or(u64::MAX))
        ));
    }

    fn message(&self, text: impl Into<Cow<'static, str>>) {
        self.shown.replace(None);
        self.files.borrow_mut().clear();
        self.message.replace(Some(text.into()));
        self.render();
    }

    fn top(&self) -> Option<(String, i32)> {
        let (view, _) = self.layout();
        let (first, _) = view.line_at_y(view.visible_rect().y());
        let headers = self.headers.borrow();
        let (header, path) = headers.iter().rev().find(|(header, _)| *header <= first.line())?;
        Some((path.clone(), first.line() - header))
    }

    fn scroll_to(&self, path: &str, below: i32) {
        let headers = self.headers.borrow();
        let mut rest = headers.iter().skip_while(|(_, known)| known != path);
        let Some((header, _)) = rest.next() else { return };
        let (view, _) = self.layout();
        let buffer = view.buffer();
        let end = rest.next().map_or(buffer.line_count() - 1, |(next, _)| *next);
        let line = (header + below).min(end - 1);
        if let (Some(iter), Some(mark)) = (buffer.iter_at_line(line).filter(|_| line > 0), buffer.mark(TOP)) {
            buffer.move_mark(&mark, &iter);
            view.scroll_to_mark(&mark, 0.0, true, 0.0, 0.0);
        }
    }

    fn render(&self) {
        self.drawn.set(self.drawn.get() + 1);
        let top = self.top();
        let split = self.split.is_active();
        let (main, page) = self.layout();
        self.stack.set_visible_child_name(page);
        for view in [&self.stacked, &self.left, &self.right] {
            view.buffer().set_text("");
        }
        self.headers.borrow_mut().clear();
        self.summarize();
        if let Some(message) = self.message.borrow().as_deref() {
            let buffer = self.stacked.buffer();
            buffer.insert_with_tags_by_name(&mut buffer.end_iter(), message, &["empty"]);
            self.stack.set_visible_child_name("stacked");
            return;
        }
        let files = self.files.borrow();
        self.render_tree(&files);
        let collapsed = self.collapsed.borrow();
        for file in files.iter() {
            let open = !collapsed.contains(&file.path);
            let name = match &file.old_path {
                Some(old) => Cow::Owned(format!("{old} → {}", file.path)),
                None => Cow::Borrowed(file.path.as_str()),
            };
            let header = format!(
                "{} {name}   +{} −{}  {}\n",
                if open { "▾" } else { "▸" },
                file.additions,
                file.deletions,
                file.status
            );
            let line = main.buffer().line_count() - 1;
            self.headers.borrow_mut().push((line, file.path.clone()));
            push(main, &header, Some("file"));
            if split {
                push(&self.right, &header, Some("file"));
            }
            if !open {
                continue;
            }
            if file.binary {
                push(main, "Binary file\n", Some("empty"));
                if split {
                    push(&self.right, "\n", None);
                }
                continue;
            }
            let (mut old, mut new) = (Side::default(), Side::default());
            for hunk in &file.hunks {
                if split {
                    push_line(&self.left, &hunk.header, Some("hunk"));
                    push_line(&self.right, &hunk.header, Some("hunk"));
                    self.split_lines(&hunk.lines, &mut old, &mut new);
                } else {
                    push_line(&self.stacked, &hunk.header, Some("hunk"));
                    for line in &hunk.lines {
                        match line.kind {
                            DiffLineKind::Added => new.push(&self.stacked, "+", &line.text, Some("add")),
                            DiffLineKind::Removed => old.push(&self.stacked, "-", &line.text, Some("del")),
                            DiffLineKind::Context => {
                                old.skip(&line.text);
                                new.push(&self.stacked, " ", &line.text, None);
                            }
                        }
                    }
                }
            }
            self.colour(main, &file.path, old);
            self.colour(if split { &self.right } else { main }, &file.path, new);
        }
        if let Some((path, below)) = top {
            self.scroll_to(&path, below);
        }
    }

    fn colour(&self, view: &gtk::TextView, path: &str, side: Side) {
        let buffer = view.buffer();
        let spots: Rc<[Option<i32>]> = side.spots.into();
        let ready = {
            let (weak, buffer, spots) = (Weak::clone(&self.app), buffer.clone(), Rc::clone(&spots));
            let drawn = self.drawn.get();
            move |lines: crate::highlight::Lines| {
                if weak.upgrade().is_some_and(|app| app.panel.diff.drawn.get() == drawn) {
                    paint(&buffer, &spots, &lines);
                }
            }
        };
        if let Some(lines) = crate::highlight::lines(&side.lines, Some(path), ready) {
            paint(&buffer, &spots, &lines);
        }
    }

    fn split_lines(&self, lines: &[DiffLine], old: &mut Side, new: &mut Side) {
        let mut rest = lines;
        while let Some((first, tail)) = rest.split_first() {
            if first.kind == DiffLineKind::Context {
                old.push(&self.left, " ", &first.text, None);
                new.push(&self.right, " ", &first.text, None);
                rest = tail;
                continue;
            }
            let (removed, after) =
                rest.split_at(rest.iter().take_while(|line| line.kind == DiffLineKind::Removed).count());
            let (added, after) =
                after.split_at(after.iter().take_while(|line| line.kind == DiffLineKind::Added).count());
            rest = after;
            for row in 0..removed.len().max(added.len()) {
                push_row(&self.left, "-", removed.get(row), old, "del");
                push_row(&self.right, "+", added.get(row), new, "add");
            }
        }
    }

    pub fn set_fixture(&self, files: Vec<FileDiff>, split: bool) {
        self.syncing.set(true);
        self.split.set_active(split);
        self.tree_toggle.set_active(true);
        self.syncing.set(false);
        self.request.replace(Some("fixture".to_string()));
        self.show(files, false);
    }
}

#[derive(Default)]
struct Side {
    lines: Vec<String>,
    spots: Vec<Option<i32>>,
}

impl Side {
    fn skip(&mut self, text: &str) {
        self.lines.push(text.to_owned());
        self.spots.push(None);
    }

    fn push(&mut self, view: &gtk::TextView, prefix: &str, text: &str, tag: Option<&str>) {
        push(view, prefix, tag);
        self.lines.push(text.to_owned());
        self.spots.push(Some(view.buffer().char_count()));
        push_line(view, text, tag);
    }
}

fn paint(buffer: &gtk::TextBuffer, spots: &[Option<i32>], lines: &[Vec<CodeSegment>]) {
    for (spot, segments) in spots.iter().zip(lines) {
        let Some(start) = *spot else { continue };
        let length: usize = segments.iter().map(|segment| segment.text.chars().count()).sum();
        crate::highlight::paint_plain(buffer, start, start + i32::try_from(length).unwrap_or(0));
        crate::highlight::paint_segments(buffer, start, segments);
    }
}

fn push_row(view: &gtk::TextView, prefix: &str, line: Option<&DiffLine>, side: &mut Side, tag: &str) {
    match line {
        Some(line) => side.push(view, prefix, &line.text, Some(tag)),
        None => push(view, "\n", Some("blank")),
    }
}

fn paths_if(on: bool, files: &[FileDiff]) -> HashSet<String> {
    if on {
        files.iter().map(|file| file.path.clone()).collect()
    } else {
        HashSet::new()
    }
}

fn push_line(view: &gtk::TextView, text: &str, tag: Option<&str>) {
    push(view, text, tag);
    push(view, "\n", tag);
}

fn push(view: &gtk::TextView, text: &str, tag: Option<&str>) {
    let buffer = view.buffer();
    buffer.insert_with_tags_by_name(&mut buffer.end_iter(), text, tag.as_slice());
}

fn comment_popover(app: &Rc<App>, view: &gtk::TextView, path: &str, line: &str, at: (f64, f64)) {
    let entry = gtk::Entry::builder().placeholder_text("Comment on this line").width_chars(36).build();
    let quoted = gtk::Label::new(Some(line.trim()));
    quoted.add_css_class("ls-mono");
    quoted.add_css_class("ls-meta");
    quoted.set_xalign(0.0);
    quoted.set_ellipsize(gtk::pango::EllipsizeMode::End);
    quoted.set_max_width_chars(44);
    let hint = gtk::Label::new(Some("Enter adds it to the composer as review context."));
    hint.add_css_class("ls-meta");
    hint.set_xalign(0.0);
    let column = gtk::Box::new(gtk::Orientation::Vertical, 6);
    column.set_margin_top(6);
    column.set_margin_bottom(6);
    column.set_margin_start(6);
    column.set_margin_end(6);
    column.append(&quoted);
    column.append(&entry);
    column.append(&hint);
    let popover = gtk::Popover::builder().child(&column).build();
    popover.set_parent(view);
    #[expect(clippy::cast_possible_truncation, reason = "a pointer position fits a pixel rectangle")]
    popover.set_pointing_to(Some(&gtk::gdk::Rectangle::new(at.0 as i32, at.1 as i32, 1, 1)));
    let (weak, path, line, closing) = (Rc::downgrade(app), path.to_string(), line.to_string(), popover.clone());
    entry.connect_activate(move |entry| {
        let Some(app) = weak.upgrade() else { return };
        let comment = entry.text().trim().to_string();
        if comment.is_empty() {
            return;
        }
        app.composer.extras.add_context(&format!("Review comment on {path}"), &format!("{line}\n\n{comment}"));
        app.toast("Review comment added to the composer");
        closing.popdown();
    });
    popover.connect_closed(|popover| {
        let popover = popover.clone();
        gtk::glib::idle_add_local_once(move || popover.unparent());
    });
    popover.popup();
    entry.grab_focus();
}

fn unless_syncing<W: 'static>(app: &Weak<App>, run: impl Fn(&Rc<App>, &W) + 'static) -> impl Fn(&W) + 'static {
    let weak = Weak::clone(app);
    move |widget| {
        let Some(app) = weak.upgrade() else { return };
        if !app.panel.diff.syncing.get() {
            run(&app, widget);
        }
    }
}

pub fn update_setting(app: &Rc<App>, change: impl FnOnce(&mut Settings)) {
    let settings = {
        let mut state = app.state.borrow_mut();
        change(&mut state.settings);
        state.settings.clone()
    };
    app.core.run(|studio| studio.update_settings(settings));
}
