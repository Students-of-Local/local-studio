use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};
use std::fmt::Write as _;
use std::rc::{Rc, Weak};

use gtk::prelude::*;
use gtk::{gdk, gio, pango};

use crate::colors::Colors;
use crate::format::{self, Markdown, Span};

const CACHE: usize = 96;
const MARKER_STOP: i32 = 16;
const TEXT_STOP: i32 = 24;
const DEPTH_STEP: i32 = 20;
const QUOTE_MARGIN: i32 = 14;
const CODE_INSET: i32 = 12;
const CELL_GAP: i32 = 28;
const HIDDEN: char = '\u{200B}';
const HIDDEN_TEXT: &str = "\u{200B}";
const HEADINGS: [&str; 4] = ["h1", "h2", "h3", "h4"];

enum Kind {
    Text { prefix: String, skip: i32 },
    Cell,
    Silent,
}

struct Line {
    group: usize,
    kind: Kind,
}

#[derive(Clone, Copy)]
struct Mark {
    line: usize,
    link: usize,
    group: usize,
    tables: usize,
    generation: u64,
}

#[derive(Default)]
struct Doc {
    blocks: Vec<Markdown>,
    marks: Vec<Mark>,
    starts: Vec<Start>,
    lines: Vec<Line>,
    links: Vec<(gtk::TextTag, String)>,
    generation: u64,
}

struct Entry {
    text: String,
    style: (&'static Colors, String),
    view: gtk::TextView,
    doc: Rc<RefCell<Doc>>,
}

#[derive(Default)]
pub struct Views {
    entries: HashMap<(u64, usize), Entry>,
    order: VecDeque<(u64, usize)>,
}

impl Views {
    pub fn view(&mut self, key: (u64, usize), text: &str) -> gtk::TextView {
        let style = (crate::colors::current(), crate::theme::code_font());
        if let Some(entry) = self.entries.get_mut(&key).filter(|entry| entry.style == style) {
            if let Some(column) = entry.view.parent().and_downcast::<gtk::Box>() {
                column.remove(&entry.view);
            }
            if entry.text != text {
                fill(&entry.view, &entry.doc, text);
                entry.text.clear();
                entry.text.push_str(text);
            }
            return entry.view.clone();
        }
        let (view, doc) = create();
        fill(&view, &doc, text);
        let entry = Entry { text: text.to_string(), style, view: view.clone(), doc };
        if self.entries.insert(key, entry).is_none() {
            self.order.push_back(key);
        }
        let excess = self.order.len().saturating_sub(CACHE);
        for old in self.order.drain(..excess) {
            self.entries.remove(&old);
        }
        view
    }

    pub fn clear(&mut self) {
        self.entries.clear();
        self.order.clear();
    }
}

pub fn view(text: &str) -> gtk::TextView {
    let (view, doc) = create();
    fill(&view, &doc, text);
    view
}

fn create() -> (gtk::TextView, Rc<RefCell<Doc>>) {
    let view = gtk::TextView::builder()
        .editable(false)
        .cursor_visible(false)
        .accepts_tab(false)
        .wrap_mode(gtk::WrapMode::WordChar)
        .hexpand(true)
        .build();
    view.add_css_class("ls-markdown");
    let buffer = view.buffer();
    styles(&buffer, crate::colors::current());
    crate::highlight::ensure_tags(&buffer);
    let doc = Rc::new(RefCell::new(Doc::default()));
    let copied = Rc::clone(&doc);
    view.connect_copy_clipboard(move |view| {
        if let Some(text) = copy_text(&view.buffer(), &copied.borrow()) {
            view.clipboard().set_text(&text);
        }
        view.stop_signal_emission_by_name("copy-clipboard");
    });
    let click = gtk::GestureClick::new();
    click.set_button(gdk::BUTTON_PRIMARY);
    let clicked = Rc::clone(&doc);
    click.connect_released(move |gesture, presses, x, y| {
        let Some(view) = gesture.widget().and_downcast::<gtk::TextView>() else { return };
        if presses != 1 || view.buffer().has_selection() {
            return;
        }
        let doc = clicked.borrow();
        let Some(url) = link_at(&view, &doc, x, y) else { return };
        let window = view.root().and_downcast::<gtk::Window>();
        gtk::UriLauncher::new(url).launch(window.as_ref(), None::<&gio::Cancellable>, |_| {});
    });
    view.add_controller(click);
    let motion = gtk::EventControllerMotion::new();
    let hovered = Rc::clone(&doc);
    motion.connect_motion(move |motion, x, y| {
        let Some(view) = motion.widget().and_downcast::<gtk::TextView>() else { return };
        let over = !hovered.borrow().links.is_empty() && link_at(&view, &hovered.borrow(), x, y).is_some();
        view.set_cursor_from_name(Some(if over { "pointer" } else { "text" }));
    });
    view.add_controller(motion);
    (view, doc)
}

fn link_at<'a>(view: &gtk::TextView, doc: &'a Doc, x: f64, y: f64) -> Option<&'a str> {
    #[expect(clippy::cast_possible_truncation, reason = "a pointer position fits a buffer coordinate")]
    let (bx, by) = view.window_to_buffer_coords(gtk::TextWindowType::Widget, x as i32, y as i32);
    let iter = view.iter_at_location(bx, by)?;
    doc.links.iter().find(|(tag, _)| iter.has_tag(tag)).map(|(_, url)| url.as_str())
}

fn rgba(color: &str, alpha: f32) -> Option<gdk::RGBA> {
    gdk::RGBA::parse(color).ok().map(|color| color.with_alpha(color.alpha() * alpha))
}

fn styles(buffer: &gtk::TextBuffer, colors: &Colors) {
    let table = buffer.tag_table();
    let add = |name: &str| {
        let tag = gtk::TextTag::new(Some(name));
        table.add(&tag);
        tag
    };
    let muted = rgba(colors.muted, 1.0);
    let code_bg = rgba(colors.code_bg, 1.0);
    add("bold").set_weight(700);
    add("italic").set_style(pango::Style::Italic);
    add("mono").set_family(Some(&crate::theme::code_family()));
    add("muted").set_foreground_rgba(muted.as_ref());
    let link = add("link");
    link.set_foreground_rgba(rgba(colors.accent, 1.0).as_ref());
    link.set_underline(pango::Underline::Single);
    for (name, scale) in [("h1", 1.4), ("h2", 1.25), ("h3", 1.1), ("h4", 1.0)] {
        let heading = add(name);
        heading.set_weight(700);
        heading.set_scale(scale);
    }
    add("quote").set_left_margin(QUOTE_MARGIN);
    add("tight").set_pixels_above_lines(4);
    for (name, pixels) in [("gap", 7), ("gap-wide", 13)] {
        let gap = add(name);
        gap.set_font(Some("Sans 1px"));
        gap.set_pixels_above_lines(pixels);
    }
    let code = add("code");
    code.set_font(Some(&crate::theme::code_font()));
    code.set_paragraph_background_rgba(code_bg.as_ref());
    code.set_wrap_mode(gtk::WrapMode::Char);
    code.set_indent(CODE_INSET);
    add("code-top").set_pixels_above_lines(8);
    add("code-bottom").set_pixels_below_lines(8);
    let head = add("code-head");
    head.set_paragraph_background_rgba(code_bg.as_ref());
    head.set_foreground_rgba(muted.as_ref());
    head.set_scale(0.85);
    head.set_indent(CODE_INSET);
    head.set_pixels_above_lines(8);
    head.set_pixels_below_lines(2);
    let row = add("row");
    row.set_pixels_above_lines(3);
    row.set_pixels_below_lines(3);
    let header = add("row-head");
    header.set_weight(700);
    header.set_paragraph_background_rgba(code_bg.as_ref());
    let rule = add("rule");
    rule.set_font(Some("Sans 1px"));
    rule.set_pixels_below_lines(1);
    rule.set_paragraph_background_rgba(rgba(colors.muted, 0.45).as_ref());
}

struct Job<'a> {
    block: usize,
    start: i32,
    end: i32,
    code: &'a str,
    language: Option<&'a str>,
}

struct Start {
    offset: i32,
    tags: Vec<&'static str>,
    table: Option<gtk::TextTag>,
}

struct Builder<'a> {
    view: &'a gtk::TextView,
    buffer: gtk::TextBuffer,
    doc: Doc,
    jobs: Vec<Job<'a>>,
    group: usize,
    tables: usize,
}

impl<'a> Builder<'a> {
    fn begin(&mut self, kind: Kind, tags: &[&'static str]) {
        self.begin_with(kind, tags, None);
    }

    fn begin_with(&mut self, kind: Kind, tags: &[&'static str], table: Option<gtk::TextTag>) {
        if !self.doc.starts.is_empty() {
            self.buffer.insert(&mut self.buffer.end_iter(), "\n");
        }
        self.doc.starts.push(Start { offset: self.buffer.char_count(), tags: tags.to_vec(), table });
        self.doc.lines.push(Line { group: self.group, kind });
    }

    fn insert(&self, text: &str, tags: &[&str]) {
        self.buffer.insert_with_tags_by_name(&mut self.buffer.end_iter(), text, tags);
    }

    fn spans(&mut self, spans: &[Span]) {
        for span in spans {
            let tags: Vec<&str> = [
                (span.style.bold, "bold"),
                (span.style.italic, "italic"),
                (span.style.code, "mono"),
                (span.link.is_some(), "link"),
            ]
            .into_iter()
            .filter_map(|(on, tag)| on.then_some(tag))
            .collect();
            let start = self.buffer.char_count();
            self.insert(&span.text, &tags);
            if let Some(url) = &span.link {
                let tag = gtk::TextTag::new(None);
                self.buffer.tag_table().add(&tag);
                self.buffer.apply_tag(&tag, &self.buffer.iter_at_offset(start), &self.buffer.end_iter());
                self.doc.links.push((tag, url.clone()));
            }
        }
    }

    fn block(&mut self, block: &'a Markdown, joined: bool) {
        self.doc.marks.push(Mark {
            line: self.doc.lines.len(),
            link: self.doc.links.len(),
            group: self.group,
            tables: self.tables,
            generation: self.doc.generation,
        });
        if !joined {
            if !self.doc.starts.is_empty() {
                self.begin(Kind::Silent, &[if matches!(block, Markdown::Heading(..)) { "gap-wide" } else { "gap" }]);
            }
            self.group += 1;
        }
        match block {
            Markdown::Paragraph(spans) => {
                self.begin(Kind::Text { prefix: String::new(), skip: 0 }, &[]);
                self.spans(spans);
            }
            Markdown::Heading(level, spans) => {
                let index = usize::from((*level).clamp(1, 4) - 1);
                let name = HEADINGS.get(index).copied().unwrap_or("h4");
                self.begin(Kind::Text { prefix: String::new(), skip: 0 }, &[name]);
                self.spans(spans);
            }
            Markdown::Bullet(depth, marker, spans) => {
                let name = self.item_tag(*depth);
                let leader = format!("\t{marker}\t");
                let skip = i32::try_from(leader.chars().count()).unwrap_or(0);
                let tags: &[&'static str] = if joined { &[name, "tight"] } else { &[name] };
                let mut prefix = "\t".repeat(*depth);
                write!(prefix, "{marker} ").ok();
                self.begin(Kind::Text { prefix, skip }, tags);
                self.insert(&leader, &["muted"]);
                self.spans(spans);
            }
            Markdown::Quote(spans) => {
                self.begin(Kind::Text { prefix: String::new(), skip: 0 }, &["quote", "muted"]);
                self.spans(spans);
            }
            Markdown::Code(language, code) => self.code(language.as_deref(), code),
            Markdown::Table(rows) => self.table(rows),
            Markdown::Rule => {
                self.begin(Kind::Silent, &["rule"]);
                self.insert(HIDDEN_TEXT, &[]);
            }
        }
    }

    fn item_tag(&self, depth: usize) -> &'static str {
        const ITEMS: [&str; 4] = ["item-0", "item-1", "item-2", "item-3"];
        let name = ITEMS.get(depth).copied().unwrap_or("item-3");
        let table = self.buffer.tag_table();
        if table.lookup(name).is_none() {
            let tag = gtk::TextTag::new(Some(name));
            let base = i32::try_from(depth).unwrap_or(0) * DEPTH_STEP;
            let mut tabs = pango::TabArray::new(2, true);
            tabs.set_tab(0, pango::TabAlign::Right, MARKER_STOP);
            tabs.set_tab(1, pango::TabAlign::Left, TEXT_STOP);
            tag.set_left_margin(base);
            tag.set_indent(-TEXT_STOP);
            tag.set_tabs(Some(&tabs));
            table.add(&tag);
        }
        name
    }

    fn code(&mut self, language: Option<&'a str>, code: &'a str) {
        if let Some(language) = language {
            self.begin(Kind::Silent, &["code-head"]);
            self.insert(language, &[]);
        }
        let count = code.split('\n').count();
        let first = self.doc.starts.len();
        for (index, line) in code.split('\n').enumerate() {
            let edges = [(index == 0 && language.is_none(), "code-top"), (index + 1 == count, "code-bottom")];
            let tags: Vec<&'static str> =
                std::iter::once("code").chain(edges.into_iter().filter_map(|(on, tag)| on.then_some(tag))).collect();
            self.begin(Kind::Text { prefix: String::new(), skip: 0 }, &tags);
            self.insert(line, &[]);
        }
        let start = self.doc.starts.get(first).map_or(0, |line| line.offset);
        let end = self.buffer.char_count();
        self.jobs.push(Job { block: self.doc.marks.len() - 1, start, end, code, language });
    }

    fn table(&mut self, rows: &[Vec<Vec<Span>>]) {
        let columns = rows.iter().map(Vec::len).max().unwrap_or(0);
        let mut widths = vec![0; columns];
        for (index, row) in rows.iter().enumerate() {
            for (width, cell) in widths.iter_mut().zip(row) {
                let text: String = cell.iter().map(|span| span.text.as_str()).collect();
                let layout = self.view.create_pango_layout(None);
                if index == 0 {
                    layout.set_markup(&format!("<b>{}</b>", format::escape(&text)));
                } else {
                    layout.set_text(&text);
                }
                *width = (*width).max(layout.pixel_size().0);
            }
        }
        let name = format!("table-{}", self.tables);
        self.tables += 1;
        let table = self.buffer.tag_table();
        let tag = table.lookup(&name).unwrap_or_else(|| {
            let tag = gtk::TextTag::new(Some(&name));
            table.add(&tag);
            tag
        });
        let mut tabs = pango::TabArray::new(i32::try_from(columns.saturating_sub(1)).unwrap_or(0), true);
        let mut position = 0;
        for (index, width) in widths.iter().take(columns.saturating_sub(1)).enumerate() {
            position += width + CELL_GAP;
            tabs.set_tab(i32::try_from(index).unwrap_or(0), pango::TabAlign::Left, position);
        }
        tag.set_tabs(Some(&tabs));
        for (index, row) in rows.iter().enumerate() {
            let header = index == 0;
            let paragraph: &[&'static str] = if header { &["row", "row-head"] } else { &["row"] };
            self.begin_with(Kind::Cell, paragraph, Some(tag.clone()));
            for (column, cell) in row.iter().enumerate() {
                if column > 0 {
                    self.insert("\t", &[]);
                }
                self.spans(cell);
            }
        }
    }

    fn finish(self, owner: &Rc<RefCell<Doc>>, kept: usize) -> Doc {
        let buffer = &self.buffer;
        let starts = &self.doc.starts;
        if starts.last().is_some_and(|start| start.offset == buffer.char_count()) {
            buffer.insert(&mut buffer.end_iter(), HIDDEN_TEXT);
        }
        let total = buffer.char_count();
        for (index, start) in starts.iter().enumerate().skip(kept.saturating_sub(1)) {
            let end = starts.get(index + 1).map_or(total, |next| next.offset);
            let (from, to) = (buffer.iter_at_offset(start.offset), buffer.iter_at_offset(end));
            if let Some(table) = &start.table {
                buffer.apply_tag(table, &from, &to);
            }
            for tag in &start.tags {
                buffer.apply_tag_by_name(tag, &from, &to);
            }
        }
        let generation = self.doc.generation;
        for job in self.jobs {
            crate::highlight::paint_plain(buffer, job.start, job.end);
            let (weak, block, start) = (buffer.downgrade(), job.block, job.start);
            let owner: Weak<RefCell<Doc>> = Rc::downgrade(owner);
            let ready = move |segments: crate::highlight::Segments| {
                let current = owner
                    .upgrade()
                    .is_some_and(|doc| doc.borrow().marks.get(block).is_some_and(|mark| mark.generation == generation));
                if let Some(buffer) = weak.upgrade().filter(|_| current) {
                    crate::highlight::paint_segments(&buffer, start, &segments);
                }
            };
            if let Some(segments) = crate::highlight::segments(job.code, job.language, None, ready) {
                crate::highlight::paint_segments(buffer, job.start, &segments);
            }
        }
        self.doc
    }
}

fn cut(buffer: &gtk::TextBuffer, doc: &mut Doc, blocks: &[Markdown]) -> (usize, usize) {
    let same = doc.blocks.iter().zip(blocks).take_while(|(old, new)| old == new).count();
    let kept = same.min(doc.blocks.len().saturating_sub(1));
    let Some(mark) = doc.marks.get(kept).copied() else { return (0, 0) };
    let from = doc.starts.get(mark.line).map_or(0, |start| start.offset - 1);
    buffer.delete(&mut buffer.iter_at_offset(from.max(0)), &mut buffer.end_iter());
    let table = buffer.tag_table();
    for (tag, _) in doc.links.drain(mark.link..) {
        table.remove(&tag);
    }
    doc.marks.truncate(kept);
    doc.starts.truncate(mark.line);
    doc.lines.truncate(mark.line);
    (mark.group, mark.tables)
}

fn fill(view: &gtk::TextView, owner: &Rc<RefCell<Doc>>, text: &str) {
    let buffer = view.buffer();
    let blocks = format::markdown(text);
    let mut doc = owner.take();
    doc.generation += 1;
    let (group, tables) = cut(&buffer, &mut doc, &blocks);
    let (from, kept) = (doc.marks.len(), doc.starts.len());
    let mut builder = Builder { view, buffer, doc, jobs: Vec::new(), group, tables };
    let mut previous = from.checked_sub(1).and_then(|last| blocks.get(last));
    for block in blocks.iter().skip(from) {
        let joined = matches!(
            (previous, block),
            (Some(Markdown::Bullet(..)), Markdown::Bullet(..)) | (Some(Markdown::Quote(_)), Markdown::Quote(_))
        );
        builder.block(block, joined);
        previous = Some(block);
    }
    let mut doc = builder.finish(owner, kept);
    doc.blocks = blocks;
    owner.replace(doc);
}

fn separate(result: &mut String, previous: &mut Option<usize>, group: usize) {
    if let Some(previous) = *previous {
        result.push_str(if previous == group { "\n" } else { "\n\n" });
    }
    *previous = Some(group);
}

fn copy_text(buffer: &gtk::TextBuffer, doc: &Doc) -> Option<String> {
    let (start, end) = buffer.selection_bounds()?;
    let (from, to) = (start.offset(), end.offset());
    let first = start.line();
    let last = if end.starts_line() && end.line() > first { end.line() - 1 } else { end.line() };
    let mut result = String::new();
    let mut previous = None;
    for number in first..=last {
        let Some(info) = usize::try_from(number).ok().and_then(|index| doc.lines.get(index)) else { continue };
        let Some(begin) = buffer.iter_at_line(number) else { continue };
        let mut finish = begin;
        if !finish.ends_line() {
            finish.forward_to_line_end();
        }
        let (line_start, line_end) = (begin.offset(), finish.offset());
        let slice = |offset: i32| {
            let (low, high) = (offset.max(from), line_end.min(to));
            if high <= low {
                return String::new();
            }
            buffer.text(&buffer.iter_at_offset(low), &buffer.iter_at_offset(high), false).replace(HIDDEN, "")
        };
        match &info.kind {
            Kind::Silent => {}
            Kind::Cell => {
                separate(&mut result, &mut previous, info.group);
                let text = slice(line_start);
                let mut cells = text.split('\t').map(str::trim);
                result.extend(cells.next());
                for cell in cells {
                    result.push('\t');
                    result.push_str(cell);
                }
            }
            Kind::Text { prefix, skip } => {
                let content = line_start + skip;
                separate(&mut result, &mut previous, info.group);
                if from < content {
                    result.push_str(prefix);
                }
                result.push_str(&slice(content));
            }
        }
    }
    Some(result)
}
