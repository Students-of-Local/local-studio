use std::borrow::Cow;
use std::cmp::Reverse;
use std::collections::HashMap;
use std::sync::{mpsc, Arc, Condvar, Mutex, MutexGuard, PoisonError};

use neo_frizbee::{CaseMatching, Config, Matcher};

use crate::model::{ThreadSearchHit, Update};
use crate::studio::Mailbox;

const QUERY_TERMS: usize = 8;
const WORD_BYTES: usize = 40;
const SNIPPET_WORDS: usize = 16;
const SNIPPET_BEFORE: usize = 40;
const SNIPPET_AFTER: usize = 100;
const CHAR_SCORE: u16 = 16;
const TYPO_COST: u16 = 18;
const PREFIX_SCORE: u16 = 12;
const PREFIX_ONLY_BELOW: u16 = 3;
const COMPACT_ABOVE: usize = 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Field {
    Title,
    Project,
    Text,
}

impl Field {
    const fn bit(self) -> u8 {
        match self {
            Self::Title => 1,
            Self::Project => 2,
            Self::Text => 4,
        }
    }

    const fn weight(self) -> u32 {
        match self {
            Self::Title => 4,
            Self::Project => 2,
            Self::Text => 1,
        }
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

pub(crate) struct Entry<'a> {
    pub(crate) thread: &'a str,
    pub(crate) title: &'a str,
    pub(crate) project: Option<(&'a str, &'a str)>,
    pub(crate) text: &'a Arc<str>,
    pub(crate) recency: i64,
}

pub(crate) struct Stale {
    thread: Arc<str>,
    title: Box<str>,
    project: Option<(Arc<str>, Arc<str>)>,
    text: Arc<str>,
    recency: i64,
}

pub(crate) struct Fresh {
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
    words: Vec<String>,
    slots: Vec<Slot>,
}

#[derive(Debug, Clone, Copy, Default)]
struct Tally {
    terms: u8,
    best: u32,
    total: u32,
}

pub(crate) struct Found<'a> {
    pub(crate) thread: &'a str,
    pub(crate) title: &'a str,
    pub(crate) project: Option<&'a str>,
    pub(crate) snippet: String,
}

#[derive(Default)]
pub(crate) struct Index {
    docs: Vec<Option<Doc>>,
    live: usize,
    by_thread: HashMap<Arc<str>, Slot>,
    vocabulary: Vec<Arc<str>>,
    words: HashMap<Arc<str>, Word>,
    postings: Vec<Vec<Posting>>,
    groups: HashMap<Arc<str>, Group>,
    tallies: Vec<Tally>,
    mark: u64,
}

impl Entry<'_> {
    pub(crate) fn stale(&self) -> Stale {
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
    pub(crate) fn text_len(&self) -> usize {
        self.text.len()
    }

    pub(crate) fn prepare(self) -> Fresh {
        let title = fold(&self.title);
        let text = fold(&self.text);
        let mut found: Vec<(&str, Field)> = Vec::new();
        found.extend(tokens(&title).map(|word| (word, Field::Title)));
        found.extend(tokens(&text).map(|word| (word, Field::Text)));
        found.sort_unstable_by(|left, right| left.0.cmp(right.0));
        let mut words = String::with_capacity(found.len() * 6);
        let mut ends: Vec<(u32, Fields)> = Vec::new();
        let mut last: Option<&str> = None;
        for (word, field) in found {
            if last == Some(word) {
                if let Some((_, fields)) = ends.last_mut() {
                    *fields = fields.with(field);
                }
                continue;
            }
            last = Some(word);
            words.push_str(word);
            let Ok(end) = u32::try_from(words.len()) else { break };
            ends.push((end, Fields::default().with(field)));
        }
        Fresh { stale: self, words, ends }
    }
}

impl Index {
    pub(crate) fn begin(&mut self) {
        self.mark = self.mark.wrapping_add(1);
    }

    pub(crate) fn sync(&mut self, entry: &Entry<'_>) -> bool {
        let Some(&slot) = self.by_thread.get(entry.thread) else { return false };
        let Some(doc) = self.docs.get_mut(slot.at()).and_then(Option::as_mut) else { return false };
        doc.mark = self.mark;
        doc.recency = entry.recency;
        let current = *doc.title == *entry.title && (Arc::ptr_eq(&doc.text, entry.text) || *doc.text == **entry.text);
        let moved = match (doc.project.as_deref(), entry.project) {
            (Some(id), Some((new_id, _))) => id != new_id,
            (None, None) => false,
            (Some(_), None) | (None, Some(_)) => true,
        };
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
            let group = Group {
                name: Arc::from(name),
                words: tokens(&fold(name)).map(str::to_owned).collect(),
                slots: vec![slot],
            };
            self.groups.insert(Arc::from(id), group);
            return;
        };
        if *group.name != *name {
            group.name = Arc::from(name);
            group.words = tokens(&fold(name)).map(str::to_owned).collect();
        }
        if moved {
            group.slots.push(slot);
        }
    }

    pub(crate) fn insert(&mut self, fresh: Fresh) {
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
            if let Some(list) = self.postings.get_mut(id.at()) {
                list.push(Posting { slot, weight: fields.weight() });
            }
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
            words: ids.into_boxed_slice(),
            mark: self.mark,
        }));
        self.live += 1;
    }

    pub(crate) fn sweep(&mut self) {
        let mark = self.mark;
        let gone: Vec<Arc<str>> =
            self.docs.iter().flatten().filter(|doc| doc.mark != mark).map(|doc| Arc::clone(&doc.thread)).collect();
        for thread in gone {
            self.remove(&thread);
        }
    }

    pub(crate) fn remove(&mut self, thread: &str) {
        let Some(slot) = self.by_thread.remove(thread) else { return };
        if self.docs.get_mut(slot.at()).and_then(Option::take).is_some() {
            self.live -= 1;
        }
        if self.docs.len() > COMPACT_ABOVE && self.live * 2 < self.docs.len() {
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
                if let Some(list) = self.postings.get_mut(word.at()) {
                    list.push(Posting { slot, weight: fields.weight() });
                }
            }
            if let Some(group) = doc.project.as_deref().and_then(|id| self.groups.get_mut(id)) {
                group.slots.push(slot);
            }
        }
    }

    pub(crate) fn search(&mut self, query: &str, limit: usize) -> Vec<Found<'_>> {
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
        let matched: Vec<Vec<(Word, u16)>> = terms.iter().map(|term| self.matching(term)).collect();
        let grouped: Vec<Vec<(Arc<str>, u16)>> = terms.iter().map(|term| self.grouping(term)).collect();
        self.tallies.resize(self.docs.len(), Tally::default());
        let mut touched: Vec<Slot> = Vec::new();
        for (round, (words, groups)) in matched.iter().zip(&grouped).enumerate() {
            let Ok(round) = u8::try_from(round) else { break };
            for &(word, score) in words {
                for posting in self.postings.get(word.at()).map_or(&[][..], Vec::as_slice) {
                    let weighted = u32::from(score) * posting.weight;
                    credit(&mut self.tallies, &mut touched, posting.slot, round, weighted);
                }
            }
            for (id, score) in groups {
                let Some(group) = self.groups.get(id) else { continue };
                let weighted = u32::from(*score) * Field::Project.weight();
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
                if let Some(tally) = self.tallies.get_mut(slot.at()) {
                    if tally.terms == round + 1 {
                        tally.total += std::mem::take(&mut tally.best);
                    }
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
        let wanted: Vec<Vec<&str>> = matched
            .iter()
            .map(|words| {
                words
                    .iter()
                    .take(SNIPPET_WORDS)
                    .filter_map(|(word, _)| self.vocabulary.get(word.at()).map(AsRef::as_ref))
                    .collect()
            })
            .collect();
        ranked
            .into_iter()
            .filter_map(|(_, _, slot)| self.docs.get(slot.at()).and_then(Option::as_ref))
            .map(|doc| Found {
                thread: &doc.thread,
                title: &doc.title,
                project: doc.project.as_deref(),
                snippet: snippet_for(&doc.text, &wanted),
            })
            .collect()
    }

    fn matching(&self, term: &str) -> Vec<(Word, u16)> {
        let mut words: Vec<(Word, u16)> =
            scored(term, &self.vocabulary).into_iter().map(|(at, score)| (Word(at), score)).collect();
        words.sort_unstable_by_key(|&(word, score)| (Reverse(score), word.0));
        words
    }

    fn grouping(&self, term: &str) -> Vec<(Arc<str>, u16)> {
        self.groups
            .iter()
            .filter_map(|(id, group)| {
                let best = scored(term, &group.words).into_iter().map(|(_, score)| score).max()?;
                Some((Arc::clone(id), best))
            })
            .collect()
    }
}

pub(crate) struct Ask {
    pub(crate) request: String,
    pub(crate) query: String,
    pub(crate) limit: u32,
}

#[derive(Default)]
pub(crate) struct Catalog {
    pub(crate) index: Index,
    pub(crate) building: bool,
}

#[derive(Default)]
pub(crate) struct Shared {
    catalog: Mutex<Catalog>,
    built: Condvar,
}

impl Shared {
    pub(crate) fn lock(&self) -> MutexGuard<'_, Catalog> {
        self.catalog.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) fn finish(&self, batch: Vec<Fresh>) {
        let mut catalog = self.lock();
        for doc in batch {
            catalog.index.insert(doc);
        }
        catalog.building = false;
        drop(catalog);
        self.built.notify_all();
    }

    fn answer(&self, ask: &Ask) -> Vec<ThreadSearchHit> {
        let catalog = self.catalog.lock().unwrap_or_else(PoisonError::into_inner);
        let mut catalog =
            self.built.wait_while(catalog, |catalog| catalog.building).unwrap_or_else(PoisonError::into_inner);
        let limit = usize::try_from(ask.limit).unwrap_or(usize::MAX);
        catalog
            .index
            .search(&ask.query, limit)
            .into_iter()
            .map(|found| ThreadSearchHit {
                thread: found.thread.to_owned(),
                title: found.title.to_owned(),
                snippet: found.snippet,
                project: found.project.map(str::to_owned),
            })
            .collect()
    }
}

pub(crate) fn serve(shared: &Shared, mailbox: &Mailbox, asks: &mpsc::Receiver<Ask>) {
    while let Ok(mut ask) = asks.recv() {
        while let Ok(newer) = asks.try_recv() {
            ask = newer;
        }
        if !mailbox.newest_search(&ask.request) {
            continue;
        }
        let hits = shared.answer(&ask);
        mailbox.push(Update::ThreadSearch { request: ask.request, hits });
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

fn scored<S: AsRef<str>>(term: &str, words: &[S]) -> Vec<(u32, u16)> {
    let length = u16::try_from(term.chars().count()).unwrap_or(u16::MAX);
    let typos = (length / 4).min(2);
    let least = if length < PREFIX_ONLY_BELOW {
        length.saturating_mul(CHAR_SCORE).saturating_add(PREFIX_SCORE)
    } else {
        length.saturating_mul(CHAR_SCORE).saturating_sub(typos.saturating_mul(TYPO_COST))
    };
    let config = Config::default().max_typos(Some(typos)).casing(CaseMatching::Ignore);
    Matcher::new(term, &config)
        .match_list(words)
        .into_iter()
        .filter(|found| found.score >= least)
        .map(|found| (found.index, found.score))
        .collect()
}

fn fold(text: &str) -> Cow<'_, str> {
    if !text.is_ascii() {
        return Cow::Owned(text.to_lowercase());
    }
    if text.bytes().any(|byte| byte.is_ascii_uppercase()) {
        return Cow::Owned(text.to_ascii_lowercase());
    }
    Cow::Borrowed(text)
}

fn tokens(folded: &str) -> impl Iterator<Item = &str> {
    folded.split(|c: char| !c.is_alphanumeric()).filter(|word| !word.is_empty() && word.len() <= WORD_BYTES)
}

fn snippet_for(text: &str, wanted: &[Vec<&str>]) -> String {
    let found = wanted.iter().find_map(|words| {
        words.iter().filter_map(|word| find_word(text, word).map(|at| (at, word.len()))).min_by_key(|&(at, _)| at)
    });
    let (at, length) = found.unwrap_or((0, 0));
    snippet(text, at, length)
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
