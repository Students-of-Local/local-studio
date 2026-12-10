use std::collections::{BTreeMap, HashMap};
use std::ops::Bound;
use std::path::{Path, PathBuf};
use std::sync::{mpsc, Arc};

use serde::{Deserialize, Serialize};
use tokio::sync::watch;

use crate::model::{NoticeLevel, Suggestion};
use crate::studio::Mailbox;
use crate::workspace::model::Settings;
use crate::workspace::settings::save_json;

const FILE: &str = "autocomplete.json";
const VERSION: u32 = 1;
const ENTRIES: usize = 20_000;
const SEEN: u32 = 2;
const FOLLOWED: u32 = 3;
const PREFIX: usize = 2;
const LONGEST: usize = 24;
const PROMPT_CHARS: usize = 4_000;
const PROMPT_LINES: usize = 40;
const START: &str = "^";

pub(crate) enum Ask {
    Suggest { composer: String, before: String, after: String },
    Accept { composer: String },
    Learn { prompt: String },
}

#[derive(Deserialize)]
struct Stamp {
    #[serde(default)]
    version: u32,
}

enum Unreadable {
    Broken(String),
    Newer(u32),
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct Counts {
    version: u32,
    words: BTreeMap<String, u32>,
    pairs: BTreeMap<String, BTreeMap<String, u32>>,
    triples: BTreeMap<String, BTreeMap<String, u32>>,
    refused: BTreeMap<String, u32>,
}

struct Shown {
    before: String,
    typed: String,
    words: Vec<String>,
}

struct Engine {
    path: PathBuf,
    counts: Counts,
    shown: HashMap<String, Shown>,
    dirty: bool,
}

enum Token {
    Word(String),
    Start,
    Gap,
}

struct Scan {
    tokens: Vec<Token>,
    in_code: bool,
}

pub(crate) fn spawn(data_dir: &Path, mailbox: Arc<Mailbox>, settings: watch::Receiver<Settings>) -> mpsc::Sender<Ask> {
    let (asks, receiver) = mpsc::channel();
    let path = data_dir.join(FILE);
    let notices = Arc::clone(&mailbox);
    if let Err(error) = std::thread::Builder::new()
        .name("local-studio-autocomplete".to_owned())
        .spawn(move || run(&path, &mailbox, &settings, &receiver))
    {
        notices.notice(NoticeLevel::Warning, format!("Autocomplete did not start: {error}"));
    }
    asks
}

fn load(path: &Path) -> Result<Counts, Unreadable> {
    let bytes = match std::fs::read(path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Counts::default()),
        Err(error) => return Err(Unreadable::Broken(format!("could not read {}: {error}", path.display()))),
    };
    let invalid = |error: serde_json::Error| {
        Unreadable::Broken(format!("{} is invalid and was ignored: {error}", path.display()))
    };
    let Stamp { version } = serde_json::from_slice(&bytes).map_err(invalid)?;
    if version > VERSION {
        return Err(Unreadable::Newer(version));
    }
    serde_json::from_slice(&bytes).map_err(invalid)
}

fn run(path: &Path, mailbox: &Mailbox, settings: &watch::Receiver<Settings>, receiver: &mpsc::Receiver<Ask>) {
    let counts = match load(path) {
        Ok(counts) => Some(counts),
        Err(Unreadable::Broken(problem)) => {
            mailbox.notice(NoticeLevel::Warning, format!("Autocomplete starts over: {problem}"));
            Some(Counts::default())
        }
        Err(Unreadable::Newer(version)) => {
            mailbox.notice(
                NoticeLevel::Warning,
                format!(
                    "Autocomplete is off: {} was written by a newer Local Studio (version {version}) and was left as it is",
                    path.display()
                ),
            );
            None
        }
    };
    let mut engine =
        counts.map(|counts| Engine { path: path.to_path_buf(), counts, shown: HashMap::new(), dirty: false });
    if let Some(engine) = engine.as_mut() {
        engine.bound();
    }
    while let Ok(first) = receiver.recv() {
        let mut batch = vec![first];
        batch.extend(receiver.try_iter());
        let newest: HashMap<&str, usize> = batch
            .iter()
            .enumerate()
            .filter_map(|(index, ask)| match ask {
                Ask::Suggest { composer, .. } => Some((composer.as_str(), index)),
                Ask::Accept { .. } | Ask::Learn { .. } => None,
            })
            .collect();
        let on = settings.borrow().autocomplete;
        let mut answers = Vec::new();
        for (index, ask) in batch.iter().enumerate() {
            match ask {
                Ask::Suggest { composer, before, after } if newest.get(composer.as_str()) == Some(&index) => {
                    let suggestion =
                        engine.as_mut().filter(|_| on).and_then(|engine| engine.suggest(composer, before, after));
                    answers.push((composer.clone(), suggestion));
                }
                Ask::Accept { composer } => {
                    if let Some(engine) = engine.as_mut().filter(|_| on) {
                        engine.accept(composer);
                    }
                }
                Ask::Learn { prompt } => {
                    if let Some(engine) = engine.as_mut() {
                        engine.learn(prompt);
                    }
                }
                Ask::Suggest { .. } => {}
            }
        }
        if let Some(engine) = engine.as_mut() {
            engine.save(mailbox);
        }
        for (composer, suggestion) in answers {
            mailbox.push_suggestion(composer, suggestion);
        }
    }
}

fn word_char(character: char) -> bool {
    character.is_alphabetic() || character == '\''
}

fn prose(piece: &str) -> bool {
    let core = piece
        .trim_start_matches(['(', '[', '"', '\''])
        .trim_end_matches(['.', ',', ';', ':', '!', '?', ')', ']', '"', '\'']);
    if core.contains("://") || core.starts_with("www.") || core.chars().count() > 32 {
        return false;
    }
    let mut lower = false;
    for character in core.chars() {
        if !(word_char(character) || character == '-') || (lower && character.is_uppercase()) {
            return false;
        }
        lower = character.is_lowercase();
    }
    true
}

fn scan(text: &str) -> Scan {
    let mut tokens = vec![Token::Start];
    let mut fence = false;
    let mut code = false;
    for line in text.split('\n') {
        let trimmed = line.trim_start();
        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            fence = !fence;
            tokens.push(Token::Start);
            continue;
        }
        if fence {
            continue;
        }
        code = false;
        for piece in line.split_whitespace() {
            let ticks = piece.matches('`').count();
            if code || ticks > 0 {
                code ^= ticks % 2 == 1;
                tokens.push(Token::Gap);
                continue;
            }
            if !prose(piece) {
                tokens.push(Token::Gap);
                continue;
            }
            for word in piece.split(|character: char| !word_char(character)) {
                let word = word.trim_matches('\'');
                if word.is_empty() {
                    continue;
                }
                tokens.push(if word.chars().count() > LONGEST { Token::Gap } else { Token::Word(fold(word)) });
            }
            if piece.ends_with(['.', '!', '?', ':', ';']) {
                tokens.push(Token::Start);
            }
        }
        tokens.push(Token::Start);
    }
    tokens.pop();
    Scan { tokens, in_code: fence || code }
}

fn context(tokens: &[Token]) -> Vec<&str> {
    let mut context = Vec::with_capacity(3);
    for token in tokens {
        match token {
            Token::Start => {
                context.clear();
                context.push(START);
            }
            Token::Gap => context.clear(),
            Token::Word(word) => shift(&mut context, word),
        }
    }
    context
}

fn shift<'a>(context: &mut Vec<&'a str>, word: &'a str) {
    context.push(word);
    if context.len() > 2 {
        context.remove(0);
    }
}

fn triple_key(context: &[&str]) -> Option<String> {
    match context {
        [first, second] => {
            let mut key = String::with_capacity(first.len() + 1 + second.len());
            key.push_str(first);
            key.push(' ');
            key.push_str(second);
            Some(key)
        }
        _ => None,
    }
}

fn typed_like(prompt: &str) -> bool {
    let trimmed = prompt.trim_start();
    !trimmed.starts_with('/') && prompt.chars().count() <= PROMPT_CHARS && prompt.split('\n').count() <= PROMPT_LINES
}

fn weight(triple: u32, pair: u32, word: u32, refused: u32) -> u64 {
    let raw = 64 * u64::from(triple) + 8 * u64::from(pair) + u64::from(word);
    raw >> refused.min(8)
}

fn bump(map: &mut BTreeMap<String, u32>, key: &str) {
    let count = map.entry(key.to_owned()).or_default();
    *count = count.saturating_add(1);
}

fn count(map: Option<&BTreeMap<String, u32>>, key: &str) -> u32 {
    map.and_then(|map| map.get(key)).copied().unwrap_or(0)
}

impl Counts {
    fn entries(&self) -> usize {
        self.words.len()
            + self.pairs.values().map(BTreeMap::len).sum::<usize>()
            + self.triples.values().map(BTreeMap::len).sum::<usize>()
    }

    fn age(&mut self) {
        let halve = |map: &mut BTreeMap<String, u32>| {
            for count in map.values_mut() {
                *count >>= 1;
            }
            map.retain(|_, count| *count > 0);
        };
        halve(&mut self.words);
        for nested in [&mut self.pairs, &mut self.triples] {
            nested.values_mut().for_each(halve);
            nested.retain(|_, map| !map.is_empty());
        }
        let words = &self.words;
        self.refused.retain(|word, _| words.contains_key(word));
    }

    fn weight(&self, context: &[&str], triple: Option<&str>, word: &str, with_word: bool) -> u64 {
        let pair = context.last().map_or(0, |last| count(self.pairs.get(*last), word));
        let triple = triple.map_or(0, |key| count(self.triples.get(key), word));
        let alone = if with_word { count(Some(&self.words), word) } else { 0 };
        weight(triple, pair, alone, count(Some(&self.refused), word))
    }

    fn complete(&self, context: &[&str], key: &str) -> Option<&str> {
        let triple = triple_key(context);
        let mut best: Option<(&str, u64)> = None;
        let mut total = 0u64;
        let from = (Bound::Included(key), Bound::Unbounded);
        for (word, &seen) in self.words.range::<str, _>(from).take_while(|(word, _)| word.starts_with(key)) {
            let weight = self.weight(context, triple.as_deref(), word, true);
            total += weight;
            if word.len() > key.len() && seen >= SEEN && best.is_none_or(|(_, top)| weight > top) {
                best = Some((word, weight));
            }
        }
        let (word, weight) = best?;
        (weight > total / 2).then_some(word)
    }

    fn follow(&self, context: &[&str]) -> Option<&str> {
        let last = context.last()?;
        let triple = triple_key(context);
        let mut best: Option<(&str, u64)> = None;
        let mut total = 0u64;
        for (word, &pair) in self.pairs.get(*last)? {
            let weight = self.weight(context, triple.as_deref(), word, false);
            total += weight;
            if pair >= FOLLOWED && best.is_none_or(|(_, top)| weight > top) {
                best = Some((word, weight));
            }
        }
        let (word, weight) = best?;
        (weight > total / 2).then_some(word)
    }
}

impl Engine {
    fn learn(&mut self, prompt: &str) {
        if !typed_like(prompt) {
            return;
        }
        let scan = scan(prompt);
        let mut context: Vec<&str> = Vec::with_capacity(3);
        for token in &scan.tokens {
            match token {
                Token::Start => {
                    context.clear();
                    context.push(START);
                }
                Token::Gap => context.clear(),
                Token::Word(word) => {
                    bump(&mut self.counts.words, word);
                    if let Some(last) = context.last() {
                        bump(self.counts.pairs.entry((*last).to_owned()).or_default(), word);
                    }
                    if let Some(key) = triple_key(&context) {
                        bump(self.counts.triples.entry(key).or_default(), word);
                    }
                    shift(&mut context, word);
                }
            }
        }
        self.bound();
        self.dirty = true;
    }

    fn bound(&mut self) {
        while self.counts.entries() > ENTRIES {
            self.counts.age();
            self.dirty = true;
        }
    }

    fn suggest(&mut self, composer: &str, before: &str, after: &str) -> Option<Suggestion> {
        self.judge(composer, before);
        let suggestion = self.complete(before, after);
        if let Some((suggestion, typed, words)) = suggestion {
            self.shown.insert(composer.to_owned(), Shown { before: before.to_owned(), typed, words });
            return Some(suggestion);
        }
        None
    }

    fn complete(&self, before: &str, after: &str) -> Option<(Suggestion, String, Vec<String>)> {
        if !after.is_empty() {
            return None;
        }
        let start = before
            .char_indices()
            .rev()
            .find(|(_, character)| !word_char(*character))
            .map_or(0, |(at, c)| at + c.len_utf8());
        let (head, typed) = before.split_at(start);
        if typed.chars().count() < PREFIX || typed.chars().count() > LONGEST {
            return None;
        }
        let token = head
            .char_indices()
            .rev()
            .find(|(_, character)| character.is_whitespace())
            .map_or(0, |(at, c)| at + c.len_utf8());
        if !head.split_at(token).1.chars().all(|character| matches!(character, '(' | '[' | '"' | '-')) {
            return None;
        }
        let scan = scan(head);
        if scan.in_code {
            return None;
        }
        let mut context = context(&scan.tokens);
        let key = fold(typed);
        let word = self.counts.complete(&context, &key)?;
        shift(&mut context, word);
        let mut words = vec![word.to_owned()];
        let mut text = word.strip_prefix(key.as_str()).unwrap_or_default().to_owned();
        if let Some(next) = self.counts.follow(&context) {
            text.push(' ');
            text.push_str(next);
            words.push(next.to_owned());
        }
        if typed.chars().all(char::is_uppercase) {
            text = shout(&text);
        }
        Some((Suggestion { before: before.to_owned(), text }, key, words))
    }

    fn judge(&mut self, composer: &str, before: &str) {
        let Some(shown) = self.shown.remove(composer) else { return };
        let Some(typed) = before.strip_prefix(shown.before.as_str()) else { return };
        let end = typed.char_indices().find(|(_, character)| !word_char(*character)).map_or(typed.len(), |(at, _)| at);
        let letters = typed.split_at(end).0;
        let mut current = shown.typed;
        current.push_str(&fold(letters));
        let Some(word) = shown.words.first() else { return };
        let finished = end < typed.len();
        let refused = if finished { current != *word } else { !word.starts_with(&current) };
        if refused {
            bump(&mut self.counts.refused, word);
            self.dirty = true;
        }
    }

    fn accept(&mut self, composer: &str) {
        let Some(shown) = self.shown.get(composer) else { return };
        for word in &shown.words {
            self.dirty |= self.counts.refused.remove(word).is_some();
        }
    }

    fn save(&mut self, mailbox: &Mailbox) {
        if !self.dirty {
            return;
        }
        self.counts.version = VERSION;
        match save_json(&self.path, &self.counts) {
            Ok(()) => self.dirty = false,
            Err(error) => {
                mailbox.notice(NoticeLevel::Warning, format!("Autocomplete could not save what it learned: {error}"));
            }
        }
    }
}

#[cfg_attr(feature = "ffi", uniffi::export)]
#[must_use]
pub fn ghost_text(suggestion: &Suggestion, before: &str, after: &str) -> Option<String> {
    if !after.is_empty() {
        return None;
    }
    let typed = before.strip_prefix(suggestion.before.as_str())?;
    let rest = suggestion.text.strip_prefix(typed)?;
    (!rest.is_empty()).then(|| rest.to_owned())
}

#[expect(clippy::disallowed_methods, reason = "folds case for a lookup key")]
fn fold(text: &str) -> String {
    text.to_lowercase()
}

#[expect(clippy::disallowed_methods, reason = "shouts a suggestion for text typed in capitals")]
fn shout(text: &str) -> String {
    text.to_uppercase()
}
