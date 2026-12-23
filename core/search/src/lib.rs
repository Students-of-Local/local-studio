use std::borrow::Cow;
use std::cmp::Reverse;
use std::collections::HashMap;
use std::sync::Arc;

use memchr::memmem;
use neo_frizbee::{CaseMatching, Config, Matcher};

const QUERY_TERMS: usize = 8;
const WORD_CHARS: usize = 64;
const SNIPPET_WORDS: usize = 16;
const SNIPPET_BEFORE: usize = 40;
const SNIPPET_AFTER: usize = 100;
const CHAR_SCORE: u16 = 16;
const TYPO_COST: u16 = 18;
const INSIDE_FROM: u16 = 2;
const TYPOS_FROM: u16 = 4;
const COMPACT_ABOVE: usize = 1024;
const MATCH_CACHE: usize = 64;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Field {
    Title = 1,
    Project = 2,
    Text = 4,
}

impl Field {
    const fn bit(self) -> u8 {
        self as u8
    }

    const fn weight(self) -> u32 {
        match self {
            Self::Title => 4,
            Self::Project => 2,
            Self::Text => 1,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Fit {
    Typo = 1,
    Inside = 2,
    Prefix = 3,
    Whole = 4,
}

impl Fit {
    const fn score(self) -> u32 {
        self as u32
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct Fields(u8);

impl Fields {
    fn with(self, field: Field) -> Self {
        Self(self.0 | field.bit())
    }

    fn weight(self) -> u32 {
        [Field::Title, Field::Project, Field::Text]
            .into_iter()
            .filter(|field| self.0 & field.bit() != 0)
            .map(Field::weight)
            .max()
            .unwrap_or(0)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Slot(u32);

impl Slot {
    fn at(self) -> usize {
        usize::try_from(self.0).unwrap_or(usize::MAX)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Word(u32);

impl Word {
    fn at(self) -> usize {
        usize::try_from(self.0).unwrap_or(usize::MAX)
    }
}

#[derive(Debug, Clone, Copy)]
struct Posting {
    slot: Slot,
    weight: u32,
}

pub struct Entry<'a> {
    pub thread: &'a str,
    pub title: &'a str,
    pub project: Option<(&'a str, &'a str)>,
    pub text: &'a Arc<str>,
    pub recency: i64,
}

pub struct Stale {
    thread: Arc<str>,
    title: Box<str>,
    project: Option<(Arc<str>, Arc<str>)>,
    text: Arc<str>,
    recency: i64,
}

pub struct Fresh {
    stale: Stale,
    words: String,
    ends: Vec<(u32, Fields)>,
}

struct Doc {
    thread: Arc<str>,
    title: Box<str>,
    project: Option<Arc<str>>,
    text: Arc<str>,
    recency: i64,
    words: Box<[(Word, Fields)]>,
    mark: u64,
}

struct Group {
    name: Arc<str>,
    words: Vec<Arc<str>>,
    slots: Vec<Slot>,
}

#[derive(Debug, Clone, Copy, Default)]
struct Tally {
    terms: u8,
    best: u32,
    total: u32,
}

pub struct Found<'a> {
    pub thread: &'a str,
    pub title: &'a str,
    pub project: Option<&'a str>,
    pub snippet: String,
}

#[derive(Default)]
pub struct Index {
    docs: Vec<Option<Doc>>,
    by_thread: HashMap<Arc<str>, Slot>,
    vocabulary: Vec<Arc<str>>,
    words: HashMap<Arc<str>, Word>,
    postings: Vec<Vec<Posting>>,
    groups: HashMap<Arc<str>, Group>,
    tallies: Vec<Tally>,
    mark: u64,
    matches: Vec<Matches>,
}

struct Matches {
    term: Box<str>,
    seen: usize,
    words: Vec<(Word, Fit)>,
}

impl Entry<'_> {
    #[must_use]
    pub fn stale(&self) -> Stale {
        Stale {
            thread: Arc::from(self.thread),
            title: Box::from(self.title),
            project: self.project.map(|(id, name)| (Arc::from(id), Arc::from(name))),
            text: Arc::clone(self.text),
            recency: self.recency,
        }
    }
}

impl Stale {
    #[must_use]
    pub fn text_len(&self) -> usize {
        self.text.len()
    }

    #[must_use]
    pub fn prepare(self) -> Fresh {
        let title = fold(&self.title);
        let text = fold(&self.text);
        let mut found: Vec<(&str, Field)> = Vec::new();
        found.extend(tokens(&title).map(|word| (word, Field::Title)));
        found.extend(tokens(&text).map(|word| (word, Field::Text)));
        found.sort_unstable_by(|left, right| left.0.cmp(right.0));
        let mut words = String::with_capacity(found.len() * 6);
        let mut ends: Vec<(u32, Fields)> = Vec::new();
        for group in found.chunk_by(|left, right| left.0 == right.0) {
            let Some(&(word, _)) = group.first() else { continue };
            words.push_str(word);
            let Ok(end) = u32::try_from(words.len()) else { break };
            ends.push((end, group.iter().fold(Fields::default(), |fields, &(_, field)| fields.with(field))));
        }
        Fresh { stale: self, words, ends }
    }
}

impl Index {
    pub fn begin(&mut self) {
        self.mark = self.mark.wrapping_add(1);
    }

    pub fn reserve(&mut self, docs: usize) {
        self.docs.reserve(docs);
        self.by_thread.reserve(docs);
        self.tallies.reserve(docs);
    }

    pub fn sync(&mut self, entry: &Entry<'_>) -> bool {
        let Some(&slot) = self.by_thread.get(entry.thread) else { return false };
        let Some(doc) = self.docs.get_mut(slot.at()).and_then(Option::as_mut) else { return false };
        doc.mark = self.mark;
        doc.recency = entry.recency;
        let current = *doc.title == *entry.title && (Arc::ptr_eq(&doc.text, entry.text) || *doc.text == **entry.text);
        let moved = doc.project.as_deref() != entry.project.map(|(id, _)| id);
        if moved {
            doc.project = entry.project.map(|(id, _)| Arc::from(id));
        }
        if let Some((id, name)) = entry.project {
            self.join(id, name, slot, moved);
        }
        current
    }

    fn join(&mut self, id: &str, name: &str, slot: Slot, moved: bool) {
        let Some(group) = self.groups.get_mut(id) else {
            let group =
                Group { name: Arc::from(name), words: tokens(&fold(name)).map(Arc::from).collect(), slots: vec![slot] };
            self.groups.insert(Arc::from(id), group);
            return;
        };
        if *group.name != *name {
            group.name = Arc::from(name);
            group.words = tokens(&fold(name)).map(Arc::from).collect();
        }
        if moved {
            group.slots.push(slot);
        }
    }

    pub fn insert(&mut self, fresh: Fresh) {
        let Fresh { stale, words, ends } = fresh;
        self.remove(&stale.thread);
        let Ok(slot) = u32::try_from(self.docs.len()).map(Slot) else { return };
        let mut start = 0;
        let mut ids = Vec::with_capacity(ends.len());
        for (end, fields) in ends {
            let end = usize::try_from(end).unwrap_or(usize::MAX);
            let Some(word) = words.get(start..end) else { break };
            start = end;
            let id = self.word(word);
            post(&mut self.postings, id, slot, fields);
            ids.push((id, fields));
        }
        if let Some((id, name)) = &stale.project {
            self.join(id, name, slot, true);
        }
        self.by_thread.insert(Arc::clone(&stale.thread), slot);
        self.docs.push(Some(Doc {
            thread: stale.thread,
            title: stale.title,
            project: stale.project.map(|(id, _)| id),
            text: stale.text,
            recency: stale.recency,
            words: {
                ids.sort_unstable_by_key(|&(word, _)| word.0);
                ids.into_boxed_slice()
            },
            mark: self.mark,
        }));
    }

    pub fn sweep(&mut self) {
        let mark = self.mark;
        let gone: Vec<Arc<str>> =
            self.docs.iter().flatten().filter(|doc| doc.mark != mark).map(|doc| Arc::clone(&doc.thread)).collect();
        for thread in gone {
            self.remove(&thread);
        }
    }

    pub fn remove(&mut self, thread: &str) {
        let Some(slot) = self.by_thread.remove(thread) else { return };
        drop(self.docs.get_mut(slot.at()).and_then(Option::take));
        if self.docs.len() > COMPACT_ABOVE && self.by_thread.len() * 2 < self.docs.len() {
            self.compact();
        }
    }

    fn word(&mut self, word: &str) -> Word {
        if let Some(&id) = self.words.get(word) {
            return id;
        }
        let id = Word(u32::try_from(self.vocabulary.len()).unwrap_or(u32::MAX));
        let shared: Arc<str> = Arc::from(word);
        self.vocabulary.push(Arc::clone(&shared));
        self.postings.push(Vec::new());
        self.words.insert(shared, id);
        id
    }

    fn compact(&mut self) {
        let docs = std::mem::take(&mut self.docs);
        self.docs = docs.into_iter().flatten().map(Some).collect();
        self.postings.iter_mut().for_each(Vec::clear);
        self.groups.values_mut().for_each(|group| group.slots.clear());
        self.by_thread.clear();
        self.tallies.clear();
        for (at, doc) in self.docs.iter().enumerate() {
            let (Some(doc), Ok(slot)) = (doc, u32::try_from(at).map(Slot)) else { continue };
            self.by_thread.insert(Arc::clone(&doc.thread), slot);
            for &(word, fields) in &doc.words {
                post(&mut self.postings, word, slot, fields);
            }
            if let Some(group) = doc.project.as_deref().and_then(|id| self.groups.get_mut(id)) {
                group.slots.push(slot);
            }
        }
    }

    pub fn search(&mut self, query: &str, limit: usize) -> Vec<Found<'_>> {
        let folded = fold(query);
        let mut terms: Vec<&str> = Vec::new();
        for word in tokens(&folded) {
            if terms.len() < QUERY_TERMS && !terms.contains(&word) {
                terms.push(word);
            }
        }
        if terms.is_empty() || limit == 0 {
            return Vec::new();
        }
        let matched: Vec<Matches> = terms.iter().map(|term| self.matching(term)).collect();
        let grouped: Vec<Vec<(Arc<str>, Fit)>> = terms.iter().map(|term| self.grouping(term)).collect();
        self.tallies.resize(self.docs.len(), Tally::default());
        let mut order: Vec<usize> = (0..terms.len()).collect();
        order.sort_by_cached_key(|&at| {
            matched.get(at).map_or(0, |found| {
                found.words.iter().map(|(word, _)| self.postings.get(word.at()).map_or(0, Vec::len)).sum::<usize>()
            })
        });
        let mut touched: Vec<Slot> = Vec::new();
        for (round, at) in order.into_iter().enumerate() {
            let Ok(round) = u8::try_from(round) else { break };
            let (Some(found), Some(groups)) = (matched.get(at), grouped.get(at)) else { continue };
            for &(word, fit) in &found.words {
                for posting in self.postings.get(word.at()).map_or(&[][..], Vec::as_slice) {
                    let weighted = fit.score() * posting.weight;
                    credit(&mut self.tallies, &mut touched, posting.slot, round, weighted);
                }
            }
            for (id, fit) in groups {
                let Some(group) = self.groups.get(id) else { continue };
                let weighted = fit.score() * Field::Project.weight();
                for &slot in &group.slots {
                    let member = self
                        .docs
                        .get(slot.at())
                        .and_then(Option::as_ref)
                        .and_then(|doc| doc.project.as_deref())
                        .is_some_and(|project| project == &**id);
                    if member {
                        credit(&mut self.tallies, &mut touched, slot, round, weighted);
                    }
                }
            }
            for slot in &touched {
                if let Some(tally) = self.tallies.get_mut(slot.at()).filter(|tally| tally.terms == round + 1) {
                    tally.total += std::mem::take(&mut tally.best);
                }
            }
        }
        let rounds = u8::try_from(terms.len()).unwrap_or(u8::MAX);
        let mut ranked: Vec<(u32, i64, Slot)> = Vec::with_capacity(touched.len());
        for slot in touched {
            let Some(tally) = self.tallies.get_mut(slot.at()) else { continue };
            let done = std::mem::take(tally);
            if let (true, Some(doc)) = (done.terms == rounds, self.docs.get(slot.at()).and_then(Option::as_ref)) {
                ranked.push((done.total, doc.recency, slot));
            }
        }
        let order = |left: &(u32, i64, Slot), right: &(u32, i64, Slot)| {
            (Reverse(left.0), Reverse(left.1), left.2 .0).cmp(&(Reverse(right.0), Reverse(right.1), right.2 .0))
        };
        if ranked.len() > limit {
            ranked.select_nth_unstable_by(limit, order);
            ranked.truncate(limit);
        }
        ranked.sort_unstable_by(order);
        self.keep(matched);
        let wanted: Vec<&[(Word, Fit)]> =
            self.matches.iter().take(terms.len()).map(|found| found.words.as_slice()).collect();
        ranked
            .into_iter()
            .filter_map(|(_, _, slot)| {
                let doc = self.docs.get(slot.at()).and_then(Option::as_ref)?;
                Some(Found {
                    thread: &doc.thread,
                    title: &doc.title,
                    project: doc.project.as_deref(),
                    snippet: snippet_for(doc, &self.vocabulary, &wanted),
                })
            })
            .collect()
    }

    fn matching(&mut self, term: &str) -> Matches {
        let known = self.vocabulary.len();
        let mut cached = match self.matches.iter().position(|cached| *cached.term == *term) {
            Some(at) => self.matches.remove(at),
            None => Matches { term: Box::from(term), seen: 0, words: Vec::new() },
        };
        if cached.seen < known {
            let base = u32::try_from(cached.seen).unwrap_or(u32::MAX);
            let added = self.vocabulary.get(cached.seen..).unwrap_or_default();
            cached.words.extend(fits(term, added).into_iter().map(|(at, fit)| (Word(base.saturating_add(at)), fit)));
            cached.words.sort_unstable_by_key(|&(word, fit)| (Reverse(fit), word.0));
            cached.seen = known;
        }
        cached
    }

    fn keep(&mut self, used: Vec<Matches>) {
        let older = std::mem::replace(&mut self.matches, used);
        self.matches.extend(older);
        self.matches.truncate(MATCH_CACHE);
    }

    fn grouping(&self, term: &str) -> Vec<(Arc<str>, Fit)> {
        self.groups
            .iter()
            .filter_map(|(id, group)| {
                let best = fits(term, &group.words).into_iter().map(|(_, fit)| fit).max()?;
                Some((Arc::clone(id), best))
            })
            .collect()
    }
}

fn post(postings: &mut [Vec<Posting>], word: Word, slot: Slot, fields: Fields) {
    if let Some(list) = postings.get_mut(word.at()) {
        list.push(Posting { slot, weight: fields.weight() });
    }
}

fn credit(tallies: &mut [Tally], touched: &mut Vec<Slot>, slot: Slot, round: u8, weighted: u32) {
    let Some(tally) = tallies.get_mut(slot.at()) else { return };
    if tally.terms == round {
        tally.terms = round + 1;
        tally.best = weighted;
        if round == 0 {
            touched.push(slot);
        }
    } else if tally.terms == round + 1 {
        tally.best = tally.best.max(weighted);
    }
}

fn fits(term: &str, words: &[Arc<str>]) -> Vec<(u32, Fit)> {
    let length = u16::try_from(term.chars().count()).unwrap_or(u16::MAX);
    let finder = memmem::Finder::new(term.as_bytes());
    let mut found: Vec<(u32, Fit)> = Vec::new();
    for (at, word) in (0..).zip(words) {
        let fit = match finder.find(word.as_bytes()) {
            Some(0) if word.len() == term.len() => Fit::Whole,
            Some(0) => Fit::Prefix,
            Some(_) if length >= INSIDE_FROM => Fit::Inside,
            Some(_) | None => continue,
        };
        found.push((at, fit));
    }
    if length < TYPOS_FROM {
        return found;
    }
    let typos = (length / 4).min(2);
    let least = length.saturating_mul(CHAR_SCORE).saturating_sub(typos.saturating_mul(TYPO_COST));
    let config = Config::default().max_typos(Some(typos)).casing(CaseMatching::Ignore);
    let typed: Vec<(u32, Fit)> = Matcher::new(term, &config)
        .match_list(words)
        .into_iter()
        .filter(|near| near.score >= least && found.binary_search_by_key(&near.index, |&(at, _)| at).is_err())
        .map(|near| (near.index, Fit::Typo))
        .collect();
    found.extend(typed);
    found
}

#[expect(clippy::disallowed_methods, reason = "folds case for the search key")]
fn fold(text: &str) -> Cow<'_, str> {
    if text.bytes().any(|byte| !byte.is_ascii() || byte.is_ascii_uppercase()) {
        return Cow::Owned(text.to_lowercase());
    }
    Cow::Borrowed(text)
}

fn tokens(folded: &str) -> impl Iterator<Item = &str> {
    let ascii = folded.is_ascii();
    folded.split(move |c: char| if ascii { !c.is_ascii_alphanumeric() } else { !c.is_alphanumeric() }).filter(
        move |word| !word.is_empty() && (word.len() <= WORD_CHARS || (!ascii && word.chars().count() <= WORD_CHARS)),
    )
}

#[must_use]
pub fn prepare_all(stale: Vec<Stale>) -> Vec<Fresh> {
    let workers = std::thread::available_parallelism().map_or(1, std::num::NonZeroUsize::get).min(stale.len());
    if workers <= 1 {
        return stale.into_iter().map(Stale::prepare).collect();
    }
    let size = stale.len().div_ceil(workers);
    let mut rest = stale.into_iter();
    let chunks: Vec<Vec<Stale>> = (0..workers).map(|_| rest.by_ref().take(size).collect()).collect();
    #[expect(clippy::needless_collect, reason = "every worker starts before the first join")]
    std::thread::scope(|scope| {
        let handles: Vec<_> = chunks
            .into_iter()
            .map(|chunk| scope.spawn(move || chunk.into_iter().map(Stale::prepare).collect::<Vec<Fresh>>()))
            .collect();
        handles.into_iter().filter_map(|handle| handle.join().ok()).flatten().collect()
    })
}

fn snippet_for(doc: &Doc, vocabulary: &[Arc<str>], wanted: &[&[(Word, Fit)]]) -> String {
    let text = &doc.text;
    let holds = |word: Word| {
        doc.words
            .binary_search_by_key(&word.0, |&(id, _)| id.0)
            .ok()
            .and_then(|at| doc.words.get(at))
            .is_some_and(|&(_, fields)| fields.0 & Field::Text.bit() != 0)
    };
    let found = wanted.iter().find_map(|words| {
        words
            .iter()
            .filter(|&&(word, _)| holds(word))
            .take(SNIPPET_WORDS)
            .filter_map(|(word, _)| vocabulary.get(word.at()))
            .filter_map(|word| find_word(text, word).map(|at| (at, word.len())))
            .min_by_key(|&(at, _)| at)
    });
    let (at, length) = found.unwrap_or((0, 0));
    snippet(text, at, length)
}

#[must_use]
pub fn locate<'a>(parts: impl IntoIterator<Item = (usize, &'a str)>, snippet: &str, query: &str) -> Option<usize> {
    let mut whole = String::new();
    let mut starts = Vec::new();
    for (index, part) in parts {
        starts.push((whole.len(), index));
        for word in part.split_whitespace() {
            whole.push_str(word);
            whole.push(' ');
        }
    }
    let shown = snippet.trim_matches(['…', ' ']);
    let guess = || snippet.starts_with('…').then(|| shown.floor_char_boundary(SNIPPET_BEFORE));
    let inside = tokens(&fold(query)).filter_map(|word| find_word(shown, word)).min().or_else(guess)?;
    let at = whole.find(shown).map(|at| at + inside).or_else(|| {
        let words: Vec<&str> = shown.get(inside..)?.split(' ').collect();
        [16, 8, 4, 2].into_iter().find_map(|count| whole.find(&words.get(..count)?.join(" ")))
    })?;
    let after = starts.partition_point(|&(start, _)| start <= at);
    starts.get(after.checked_sub(1)?).map(|&(_, index)| index)
}

fn find_word(text: &str, word: &str) -> Option<usize> {
    if !word.is_ascii() {
        return text
            .char_indices()
            .filter(|&(at, _)| {
                text.get(..at).and_then(|before| before.chars().next_back()).is_none_or(|c| !c.is_alphanumeric())
            })
            .find(|&(at, _)| {
                text.get(at..).is_some_and(|rest| {
                    let mut folded = rest.chars().flat_map(char::to_lowercase);
                    word.chars().all(|want| folded.next() == Some(want))
                })
            })
            .map(|(at, _)| at);
    }
    let bytes = text.as_bytes();
    let needle = word.as_bytes();
    let (&first, _) = needle.split_first()?;
    memchr::memchr2_iter(first, first.to_ascii_uppercase(), bytes).find(|&at| {
        let starts_word =
            at.checked_sub(1).and_then(|before| bytes.get(before)).is_none_or(|c| !c.is_ascii_alphanumeric());
        starts_word && bytes.get(at..at + needle.len()).is_some_and(|window| window.eq_ignore_ascii_case(needle))
    })
}

fn snippet(text: &str, at: usize, length: usize) -> String {
    let start = text.floor_char_boundary(at.saturating_sub(SNIPPET_BEFORE));
    let end = text.floor_char_boundary(at.saturating_add(length).saturating_add(SNIPPET_AFTER));
    let mut out = String::with_capacity(end.saturating_sub(start) + 8);
    if start > 0 {
        out.push('…');
    }
    for (index, word) in text.get(start..end).unwrap_or_default().split_whitespace().enumerate() {
        if index > 0 {
            out.push(' ');
        }
        out.push_str(word);
    }
    if end < text.len() {
        out.push('…');
    }
    out
}
