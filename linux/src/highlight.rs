use std::cell::RefCell;
use std::collections::hash_map::DefaultHasher;
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::rc::Rc;

use gtk::prelude::*;
use gtk::{gio, glib};
use local_studio_core::{CodeSegment, SyntaxKind};

use crate::colors::Syntax;

const ASYNC_BYTES: usize = 2 * 1024;
const CACHE_LIMIT: usize = 256;

pub type Segments = Rc<[CodeSegment]>;
pub type Lines = Rc<[Vec<CodeSegment>]>;

const KINDS: [SyntaxKind; 14] = [
    SyntaxKind::Plain,
    SyntaxKind::Comment,
    SyntaxKind::Keyword,
    SyntaxKind::Operator,
    SyntaxKind::String,
    SyntaxKind::Function,
    SyntaxKind::Type,
    SyntaxKind::Property,
    SyntaxKind::Constant,
    SyntaxKind::Number,
    SyntaxKind::Parameter,
    SyntaxKind::Builtin,
    SyntaxKind::Punctuation,
    SyntaxKind::Variable,
];

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct Key(u64);

type Ready<T> = Box<dyn FnOnce(Rc<[T]>)>;

struct Results<T> {
    done: HashMap<Key, Rc<[T]>>,
    waiting: HashMap<Key, Vec<Ready<T>>>,
}

impl<T> Default for Results<T> {
    fn default() -> Self {
        Self { done: HashMap::new(), waiting: HashMap::new() }
    }
}

#[derive(Default)]
struct Store {
    segments: Results<CodeSegment>,
    lines: Results<Vec<CodeSegment>>,
    buffers: Vec<glib::WeakRef<gtk::TextBuffer>>,
}

thread_local! {
    static STORE: RefCell<Store> = RefCell::new(Store::default());
}

fn key(text: &impl Hash, language: Option<&str>, path: Option<&str>) -> Key {
    let mut hasher = DefaultHasher::new();
    text.hash(&mut hasher);
    language.hash(&mut hasher);
    path.hash(&mut hasher);
    Key(hasher.finish())
}

pub fn color(kind: SyntaxKind, syntax: &Syntax) -> &'static str {
    match kind {
        SyntaxKind::Plain | SyntaxKind::Variable => syntax.default,
        SyntaxKind::Comment => syntax.comment,
        SyntaxKind::Keyword => syntax.keyword,
        SyntaxKind::Operator => syntax.operator,
        SyntaxKind::String => syntax.string,
        SyntaxKind::Function => syntax.function,
        SyntaxKind::Type => syntax.types,
        SyntaxKind::Property => syntax.property,
        SyntaxKind::Constant => syntax.constant,
        SyntaxKind::Number => syntax.number,
        SyntaxKind::Parameter => syntax.parameter,
        SyntaxKind::Builtin => syntax.builtin,
        SyntaxKind::Punctuation => syntax.punctuation,
    }
}

fn tag_name(kind: SyntaxKind) -> &'static str {
    match kind {
        SyntaxKind::Plain => "syntax-Plain",
        SyntaxKind::Comment => "syntax-Comment",
        SyntaxKind::Keyword => "syntax-Keyword",
        SyntaxKind::Operator => "syntax-Operator",
        SyntaxKind::String => "syntax-String",
        SyntaxKind::Function => "syntax-Function",
        SyntaxKind::Type => "syntax-Type",
        SyntaxKind::Property => "syntax-Property",
        SyntaxKind::Constant => "syntax-Constant",
        SyntaxKind::Number => "syntax-Number",
        SyntaxKind::Parameter => "syntax-Parameter",
        SyntaxKind::Builtin => "syntax-Builtin",
        SyntaxKind::Punctuation => "syntax-Punctuation",
        SyntaxKind::Variable => "syntax-Variable",
    }
}

type Slot<T> = fn(&mut Store) -> &mut Results<T>;

pub fn segments(
    code: &str,
    language: Option<&str>,
    path: Option<&str>,
    ready: impl FnOnce(Segments) + 'static,
) -> Option<Segments> {
    cached(code, code.len(), language, path, |store| &mut store.segments, local_studio_core::highlight, ready)
}

pub fn lines(lines: &[String], path: Option<&str>, ready: impl FnOnce(Lines) + 'static) -> Option<Lines> {
    let bytes: usize = lines.iter().map(String::len).sum();
    cached(lines, bytes, None, path, |store| &mut store.lines, local_studio_core::highlight_lines, ready)
}

fn cached<S, T>(
    source: &S,
    bytes: usize,
    language: Option<&str>,
    path: Option<&str>,
    slot: Slot<T>,
    run: fn(&S, Option<String>, Option<String>) -> Vec<T>,
    ready: impl FnOnce(Rc<[T]>) + 'static,
) -> Option<Rc<[T]>>
where
    S: Hash + ToOwned + ?Sized + 'static,
    S::Owned: Send + 'static,
    T: Send + 'static,
{
    let key = key(&source, language, path);
    if let Some(found) = STORE.with(|store| slot(&mut store.borrow_mut()).done.get(&key).cloned()) {
        return Some(found);
    }
    let (language, path) = (language.map(str::to_owned), path.map(str::to_owned));
    if bytes <= ASYNC_BYTES {
        let found: Rc<[T]> = run(source, language, path).into();
        remember(key, slot, &found);
        return Some(found);
    }
    let running = STORE.with(|store| {
        let mut store = store.borrow_mut();
        let waiting = slot(&mut store).waiting.entry(key).or_default();
        waiting.push(Box::new(ready));
        waiting.len() > 1
    });
    if running {
        return None;
    }
    let owned = source.to_owned();
    let handle = gio::spawn_blocking(move || run(std::borrow::Borrow::borrow(&owned), language, path));
    glib::MainContext::default().spawn_local(async move {
        let result = handle.await;
        let waiting = STORE.with(|store| slot(&mut store.borrow_mut()).waiting.remove(&key));
        if let Ok(found) = result {
            let found: Rc<[T]> = found.into();
            remember(key, slot, &found);
            for ready in waiting.into_iter().flatten() {
                ready(Rc::clone(&found));
            }
        }
    });
    None
}

fn remember<T>(key: Key, slot: Slot<T>, found: &Rc<[T]>) {
    STORE.with(|store| {
        let mut store = store.borrow_mut();
        let map = &mut slot(&mut store).done;
        if map.len() >= CACHE_LIMIT {
            map.clear();
        }
        map.insert(key, Rc::clone(found));
    });
}

pub fn ensure_tags(buffer: &gtk::TextBuffer) {
    let table = buffer.tag_table();
    for kind in KINDS {
        let tag = gtk::TextTag::new(Some(tag_name(kind)));
        tag.set_insert_hyphens(false);
        if kind == SyntaxKind::Comment {
            tag.set_style(gtk::pango::Style::Italic);
        }
        table.add(&tag);
    }
    STORE.with(|store| {
        let mut store = store.borrow_mut();
        store.buffers.retain(|weak| weak.upgrade().is_some());
        store.buffers.push(buffer.downgrade());
    });
    paint(buffer, &crate::colors::current().syntax);
}

fn paint(buffer: &gtk::TextBuffer, syntax: &Syntax) {
    let table = buffer.tag_table();
    for kind in KINDS {
        if let Some(tag) = table.lookup(tag_name(kind)) {
            tag.set_foreground(Some(color(kind, syntax)));
        }
    }
}

pub fn recolor(syntax: &Syntax) {
    STORE.with(|store| {
        for buffer in store.borrow().buffers.iter().filter_map(glib::WeakRef::upgrade) {
            paint(&buffer, syntax);
        }
    });
}

pub fn insert(buffer: &gtk::TextBuffer, segments: &[CodeSegment]) {
    for segment in segments {
        buffer.insert_with_tags_by_name(&mut buffer.end_iter(), &segment.text, &[tag_name(segment.kind)]);
    }
}

pub fn fill(buffer: &gtk::TextBuffer, segments: &[CodeSegment]) {
    ensure_tags(buffer);
    buffer.set_text("");
    insert(buffer, segments);
}

pub fn paint_plain(buffer: &gtk::TextBuffer, start: i32, end: i32) {
    buffer.apply_tag_by_name(tag_name(SyntaxKind::Plain), &buffer.iter_at_offset(start), &buffer.iter_at_offset(end));
}

pub fn paint_segments(buffer: &gtk::TextBuffer, start: i32, segments: &[CodeSegment]) {
    let mut offset = start;
    for segment in segments {
        let end = offset + i32::try_from(segment.text.chars().count()).unwrap_or(0);
        if segment.kind != SyntaxKind::Plain {
            let name = tag_name(segment.kind);
            buffer.apply_tag_by_name(name, &buffer.iter_at_offset(offset), &buffer.iter_at_offset(end));
        }
        offset = end;
    }
}
