use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::rc::{Rc, Weak};

use adw::prelude::*;
use local_studio_core::{
    DiffColors, DiffLayout, DiffLine, DiffLineKind, DiffScope, FileDiff, Settings, TurnDiffOutcome,
};

use crate::app::{App, Target};

const SCOPES: [&str; 4] = ["Working tree", "Branch changes", "Latest turn", "Since last prompt"];
const SINCE_PROMPT: u32 = 3;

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
    message: RefCell<Option<String>>,
    syncing: Cell<bool>,
    diff_colors: Cell<DiffColors>,
    app: Weak<App>,
}

impl DiffView {
    #[allow(clippy::too_many_lines)]
    pub fn new(app: &Weak<App>) -> Self {
        let scope = gtk::DropDown::from_strings(&SCOPES);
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
            message: RefCell::new(None),
            syncing: Cell::new(false),
            diff_colors: Cell::new(DiffColors::RedGreen),
            app: app.clone(),
        };
        diff.install_tags(DiffColors::RedGreen);
        for view in [&diff.stacked, &diff.left, &diff.right] {
            crate::highlight::ensure_tags(&view.buffer());
        }
        diff.connect(app);
        diff
    }

    fn connect(&self, app: &Weak<App>) {
        let weak = app.clone();
        self.scope.connect_selected_notify(move |scope| {
            let Some(app) = weak.upgrade() else { return };
            app.panel.diff.base.set_visible(scope.selected() == 1);
            if scope.selected() == 1 {
                DiffView::load_bases(&app);
            }
            app.panel.diff.refresh(&app);
        });
        let weak = app.clone();
        self.base.connect_selected_notify(move |_| {
            if let Some(app) = weak.upgrade() {
                if !app.panel.diff.syncing.get() {
                    app.panel.diff.refresh(&app);
                }
            }
        });
        let weak = app.clone();
        self.split.connect_toggled(move |button| {
            let Some(app) = weak.upgrade() else { return };
            if app.panel.diff.syncing.get() {
                return;
            }
            let layout = if button.is_active() { DiffLayout::Split } else { DiffLayout::Stacked };
            update_setting(&app, |settings| settings.diff_layout = layout);
            app.panel.diff.render();
        });
        let weak = app.clone();
        self.whitespace.connect_toggled(move |button| {
            let Some(app) = weak.upgrade() else { return };
            if app.panel.diff.syncing.get() {
                return;
            }
            let hide = button.is_active();
            update_setting(&app, |settings| settings.hide_whitespace = hide);
            app.panel.diff.refresh(&app);
        });
        let weak = app.clone();
        self.wrap.connect_toggled(move |button| {
            let Some(app) = weak.upgrade() else { return };
            let mode = if button.is_active() { gtk::WrapMode::WordChar } else { gtk::WrapMode::None };
            for view in [&app.panel.diff.stacked, &app.panel.diff.left, &app.panel.diff.right] {
                view.set_wrap_mode(mode);
            }
        });
        let weak = app.clone();
        self.collapse.connect_toggled(move |button| {
            let Some(app) = weak.upgrade() else { return };
            if app.panel.diff.syncing.get() {
                return;
            }
            let diff = &app.panel.diff;
            let all: HashSet<String> = if button.is_active() {
                diff.files.borrow().iter().map(|file| file.path.clone()).collect()
            } else {
                HashSet::new()
            };
            diff.collapsed.replace(all);
            diff.render();
        });
        let shown = self.tree_box.clone();
        self.tree_toggle.connect_toggled(move |button| shown.set_visible(button.is_active()));
        let weak = app.clone();
        self.tree.connect_row_activated(move |_, row| {
            let Some(app) = weak.upgrade() else { return };
            let index = usize::try_from(row.index()).unwrap_or(0);
            let path = app.panel.diff.files.borrow().get(index).map(|file| file.path.clone());
            if let Some(path) = path {
                app.panel.diff.reveal(&path);
            }
        });
        self.connect_clicks(app);
    }

    fn connect_clicks(&self, app: &Weak<App>) {
        for view in [&self.stacked, &self.left, &self.right] {
            let click = gtk::GestureClick::new();
            let weak = app.clone();
            let clicked = view.downgrade();
            click.connect_released(move |_, _, x, y| {
                let (Some(app), Some(view)) = (weak.upgrade(), clicked.upgrade()) else { return };
                #[allow(clippy::cast_possible_truncation)]
                let (bx, by) = view.window_to_buffer_coords(gtk::TextWindowType::Widget, x as i32, y as i32);
                let Some(iter) = view.iter_at_location(bx, by) else { return };
                let line = iter.line();
                let headers = app.panel.diff.headers.borrow().clone();
                if let Some((_, path)) = headers.iter().find(|(header, _)| *header == line) {
                    {
                        let mut collapsed = app.panel.diff.collapsed.borrow_mut();
                        if !collapsed.remove(path) {
                            collapsed.insert(path.clone());
                        }
                    }
                    app.panel.diff.render();
                    return;
                }
                let Some((_, path)) = headers.iter().rev().find(|(header, _)| *header < line) else { return };
                let buffer = view.buffer();
                let Some(start) = buffer.iter_at_line(line) else { return };
                let mut end = start;
                end.forward_to_line_end();
                let text = buffer.text(&start, &end, false).to_string();
                if text.trim().is_empty() || text.starts_with("@@") {
                    return;
                }
                comment_popover(&app, &view, path, &text, (x, y));
            });
            view.add_controller(click);
        }
    }

    fn reveal(&self, path: &str) {
        let line = self.headers.borrow().iter().find(|(_, known)| known == path).map(|(line, _)| *line);
        let Some(line) = line else { return };
        let view = if self.split.is_active() { &self.left } else { &self.stacked };
        if let Some(mut iter) = view.buffer().iter_at_line(line) {
            view.scroll_to_iter(&mut iter, 0.0, true, 0.0, 0.0);
        }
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
            }
        }
    }

    pub fn apply_settings(&self, settings: &Settings) {
        self.syncing.set(true);
        self.split.set_active(settings.diff_layout == DiffLayout::Split);
        self.whitespace.set_active(settings.hide_whitespace);
        self.wrap.set_active(settings.word_wrap);
        self.syncing.set(false);
        self.install_tags(settings.diff_colors);
        self.render();
    }

    fn load_bases(app: &Rc<App>) {
        let Some(dir) = app.state.borrow().workspace_dir() else { return };
        let request = app.ask(Target::DiffBases);
        app.core.run(|studio| studio.list_branches(request, dir, String::new(), 100));
    }

    pub fn bases_loaded(&self, names: Vec<String>) {
        self.syncing.set(true);
        let mut labels = vec!["Default branch".to_string()];
        labels.extend(names.iter().cloned());
        let refs: Vec<&str> = labels.iter().map(String::as_str).collect();
        self.bases.splice(0, self.bases.n_items(), &refs);
        self.base.set_selected(0);
        self.base_names.replace(names);
        self.syncing.set(false);
    }

    pub fn refresh(&self, app: &Rc<App>) {
        let (dir, thread) = {
            let state = app.state.borrow();
            (state.workspace_dir(), state.selected.clone())
        };
        let Some(dir) = dir else {
            self.message("Open a project thread to see its changes.");
            return;
        };
        let scope = match (self.scope.selected(), thread) {
            (1, _) => {
                let base = usize::try_from(self.base.selected())
                    .ok()
                    .and_then(|index| index.checked_sub(1))
                    .and_then(|index| self.base_names.borrow().get(index).cloned());
                DiffScope::Branch { base }
            }
            (2, Some(thread)) => DiffScope::LatestTurn { thread },
            (SINCE_PROMPT, Some(thread)) => {
                let request = app.core.request();
                self.request.replace(Some(request.clone()));
                if app.core.is_live() {
                    self.summary.set_label("Loading…");
                    app.core.run(|studio| studio.turn_diff(request, thread));
                }
                return;
            }
            (2 | SINCE_PROMPT, None) => {
                self.message("No completed turns yet.");
                return;
            }
            _ => DiffScope::WorkingTree,
        };
        let request = app.core.request();
        self.request.replace(Some(request.clone()));
        if !app.core.is_live() {
            return;
        }
        self.summary.set_label("Loading…");
        app.core.run(|studio| studio.load_diff(request, dir, scope));
    }

    pub fn select_turn(&self) {
        self.scope.set_selected(SINCE_PROMPT);
    }

    pub fn turn_loaded(&self, request: &str, outcome: &TurnDiffOutcome) {
        if self.request.borrow().as_deref() != Some(request) {
            return;
        }
        match outcome {
            TurnDiffOutcome::Changes { files, skipped } => {
                self.show(files);
                if !skipped.is_empty() {
                    self.summary.set_label(&format!("{} · {} not compared", self.summary.label(), skipped.len()));
                    self.summary.set_tooltip_text(Some(&format!("Not compared: {}", skipped.join(", "))));
                }
            }
            TurnDiffOutcome::NothingToDiff => self.message("No prompt to compare with yet."),
        }
    }

    pub fn loaded(&self, request: &str, files: &[FileDiff]) {
        if self.request.borrow().as_deref() != Some(request) {
            return;
        }
        self.show(files);
    }

    pub fn show(&self, files: &[FileDiff]) {
        self.summary.set_tooltip_text(None);
        let collapse_default = self.app.upgrade().is_some_and(|app| app.state.borrow().settings.diff_files_collapsed);
        self.collapsed.replace(if collapse_default && files.len() > 3 {
            files.iter().map(|file| file.path.clone()).collect()
        } else {
            HashSet::new()
        });
        self.syncing.set(true);
        self.collapse.set_active(!self.collapsed.borrow().is_empty());
        self.syncing.set(false);
        self.files.replace(files.to_vec());
        self.message.replace(if files.is_empty() {
            Some("No net changes in this selection.".to_string())
        } else {
            None
        });
        self.render();
    }

    pub fn message(&self, text: &str) {
        self.files.borrow_mut().clear();
        self.message.replace(Some(text.to_string()));
        self.render();
    }

    fn render(&self) {
        let split = self.split.is_active();
        self.stack.set_visible_child_name(if split { "split" } else { "stacked" });
        for view in [&self.stacked, &self.left, &self.right] {
            view.buffer().set_text("");
        }
        self.headers.borrow_mut().clear();
        if let Some(message) = self.message.borrow().as_ref() {
            self.summary.set_label("");
            let buffer = self.stacked.buffer();
            buffer.insert_with_tags_by_name(&mut buffer.end_iter(), message, &["empty"]);
            self.stack.set_visible_child_name("stacked");
            return;
        }
        let files = self.files.borrow();
        self.render_tree(&files);
        let additions: u32 = files.iter().map(|file| file.additions).sum();
        let deletions: u32 = files.iter().map(|file| file.deletions).sum();
        self.summary.set_label(&format!(
            "{} file{} · +{additions} −{deletions}",
            files.len(),
            if files.len() == 1 { "" } else { "s" }
        ));
        let collapsed = self.collapsed.borrow();
        for file in files.iter() {
            let open = !collapsed.contains(&file.path);
            let name = match &file.old_path {
                Some(old) if old != &file.path => format!("{old} → {}", file.path),
                _ => file.path.clone(),
            };
            let header = format!(
                "{} {name}   +{} −{}  {}\n",
                if open { "▾" } else { "▸" },
                file.additions,
                file.deletions,
                file.status
            );
            if split {
                let line = self.left.buffer().line_count() - 1;
                self.headers.borrow_mut().push((line, file.path.clone()));
                push(&self.left, &header, Some("file"));
                push(&self.right, &header, Some("file"));
            } else {
                let line = self.stacked.buffer().line_count() - 1;
                self.headers.borrow_mut().push((line, file.path.clone()));
                push(&self.stacked, &header, Some("file"));
            }
            if !open {
                continue;
            }
            if file.binary {
                push(if split { &self.left } else { &self.stacked }, "Binary file\n", Some("empty"));
                if split {
                    push(&self.right, "\n", None);
                }
                continue;
            }
            let mut sides = self.sides(file);
            for hunk in &file.hunks {
                if split {
                    push(&self.left, &format!("{}\n", hunk.header), Some("hunk"));
                    push(&self.right, &format!("{}\n", hunk.header), Some("hunk"));
                    self.split_lines(&hunk.lines, &mut sides);
                } else {
                    push(&self.stacked, &format!("{}\n", hunk.header), Some("hunk"));
                    for line in &hunk.lines {
                        let (prefix, tag, segments) = match line.kind {
                            DiffLineKind::Added => ("+", Some("add"), sides.next_new()),
                            DiffLineKind::Removed => ("-", Some("del"), sides.next_old()),
                            DiffLineKind::Context => {
                                sides.next_old();
                                (" ", None, sides.next_new())
                            }
                        };
                        push_code(&self.stacked, prefix, &line.text, segments.as_deref(), tag);
                    }
                }
            }
        }
    }

    fn sides(&self, file: &FileDiff) -> Sides {
        let lines = |keep: DiffLineKind| -> Vec<String> {
            file.hunks
                .iter()
                .flat_map(|hunk| hunk.lines.iter())
                .filter(|line| line.kind == DiffLineKind::Context || line.kind == keep)
                .map(|line| line.text.clone())
                .collect()
        };
        let refresh = || {
            let weak = self.app.clone();
            move |_: crate::highlight::Lines| {
                if let Some(app) = weak.upgrade() {
                    app.panel.diff.render();
                }
            }
        };
        let path = Some(file.path.as_str());
        Sides {
            old: crate::highlight::lines(&lines(DiffLineKind::Removed), None, path, refresh()),
            new: crate::highlight::lines(&lines(DiffLineKind::Added), None, path, refresh()),
            old_index: 0,
            new_index: 0,
        }
    }

    fn split_lines(&self, lines: &[DiffLine], sides: &mut Sides) {
        let mut index = 0;
        while index < lines.len() {
            if lines[index].kind == DiffLineKind::Context {
                let old = sides.next_old();
                let new = sides.next_new();
                push_code(&self.left, " ", &lines[index].text, old.as_deref(), None);
                push_code(&self.right, " ", &lines[index].text, new.as_deref(), None);
                index += 1;
                continue;
            }
            let removed: Vec<&DiffLine> =
                lines[index..].iter().take_while(|line| line.kind == DiffLineKind::Removed).collect();
            index += removed.len();
            let added: Vec<&DiffLine> =
                lines[index..].iter().take_while(|line| line.kind == DiffLineKind::Added).collect();
            index += added.len();
            for row in 0..removed.len().max(added.len()) {
                match removed.get(row) {
                    Some(line) => {
                        let segments = sides.next_old();
                        push_code(&self.left, "-", &line.text, segments.as_deref(), Some("del"));
                    }
                    None => push(&self.left, "\n", Some("blank")),
                }
                match added.get(row) {
                    Some(line) => {
                        let segments = sides.next_new();
                        push_code(&self.right, "+", &line.text, segments.as_deref(), Some("add"));
                    }
                    None => push(&self.right, "\n", Some("blank")),
                }
            }
        }
    }

    pub fn set_fixture(&self, files: &[FileDiff], split: bool) {
        self.syncing.set(true);
        self.split.set_active(split);
        self.tree_toggle.set_active(true);
        self.syncing.set(false);
        self.request.replace(Some("fixture".to_string()));
        self.show(files);
    }
}

struct Sides {
    old: Option<crate::highlight::Lines>,
    new: Option<crate::highlight::Lines>,
    old_index: usize,
    new_index: usize,
}

impl Sides {
    fn next_old(&mut self) -> Option<Vec<local_studio_core::CodeSegment>> {
        let found = self.old.as_ref().and_then(|lines| lines.get(self.old_index).cloned());
        self.old_index += 1;
        found
    }

    fn next_new(&mut self) -> Option<Vec<local_studio_core::CodeSegment>> {
        let found = self.new.as_ref().and_then(|lines| lines.get(self.new_index).cloned());
        self.new_index += 1;
        found
    }
}

fn push_code(
    view: &gtk::TextView,
    prefix: &str,
    text: &str,
    segments: Option<&[local_studio_core::CodeSegment]>,
    tag: Option<&str>,
) {
    push(view, prefix, tag);
    match segments {
        Some(segments) => crate::highlight::insert(&view.buffer(), segments, tag),
        None => push(view, text, tag),
    }
    push(view, "\n", tag);
}

fn push(view: &gtk::TextView, text: &str, tag: Option<&str>) {
    let buffer = view.buffer();
    let mut end = buffer.end_iter();
    match tag {
        Some(tag) => buffer.insert_with_tags_by_name(&mut end, text, &[tag]),
        None => buffer.insert(&mut end, text),
    }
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
    #[allow(clippy::cast_possible_truncation)]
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

pub fn update_setting(app: &Rc<App>, change: impl FnOnce(&mut Settings)) {
    let settings = {
        let mut state = app.state.borrow_mut();
        change(&mut state.settings);
        state.settings.clone()
    };
    app.core.run(|studio| studio.update_settings(settings));
}
