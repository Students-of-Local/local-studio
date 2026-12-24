use std::collections::{HashMap, HashSet};
use std::io::Write as _;
use std::path::Path;
use std::time::{Duration, Instant, UNIX_EPOCH};

use anyhow::{ensure, Context};
use local_studio_core::{
    Delivery, ItemKind, StudioConfig, ThreadRow, ThreadSearchHit, ThreadStatus, TranscriptOp, Update, WorktreeChoice,
};
use serde::Serialize;

mod support;

use support::real_model;
use support::scratch::{arguments, Scratch};
use support::session::{prompt, Fold};

type Session = support::session::Session<View>;

const THREADS: usize = 5000;
const LISTED_AFTER_RESTART: usize = THREADS - 2 + 1;
const VOCABULARY: usize = 30_000;
const ZIPF_SCALE: u64 = 1 << 32;
const LIMIT: u32 = 50;
const LIST_BOUND: Duration = Duration::from_secs(10);
const SEARCH_BOUND: Duration = Duration::from_millis(16);
const HELD: Duration = Duration::from_millis(50);
const HARBOR: &str = "harbor-ops";
const PROJECTS: [&str; 4] = [HARBOR, "atlas-web", "ember-cli", "nimbus-data"];
const PLANTED_TITLE: &str = "Untangle the zeppelin cache invalidation";
const TITLE_TYPO: &str = "zepelin cahce";
const PLANTED_TEXT: &str = "the periwinkle semaphore deadlocks when two workers flush at once";
const TEXT_TYPO: &str = "periwinkel";
const RENAMED: &str = "Xylophone quarantine notes";
const TYPED: &str = "zeppelin";
const APPENDED: &str = "marzipanolith";
const SENT: &str = "quillobrant";
const DOOMED_TITLE: &str = "Retire the quokkaflux importer";
const DOOMED: &str = "quokkaflux";
const INNER_TEXT: &str = "Call refreshGlockenspielLedger before the 数据库连接池 is ready.";
const INNER: &str = "glockenspiel";
const INNER_CJK: &str = "连接";
const TYPOS: [(&str, &str); 4] = [
    ("a missing letter", "zepelin"),
    ("an extra letter", "zeppelinn"),
    ("a wrong letter", "zeppelim"),
    ("two swapped letters", "zepplein"),
];
const SYLLABLES: [&str; 50] = [
    "ba", "be", "ca", "co", "da", "de", "di", "do", "en", "er", "fa", "ga", "in", "ka", "la", "le", "li", "lo", "ma",
    "me", "mi", "mo", "na", "ne", "ni", "no", "on", "or", "pa", "pe", "po", "ra", "re", "ri", "ro", "sa", "se", "si",
    "so", "ta", "te", "ti", "to", "un", "ur", "va", "ve", "vi", "za", "zo",
];
const SUFFIXES: [&str; 4] = ["", "s", "ing", "ed"];
const WORDS: [&str; 96] = [
    "build",
    "cache",
    "daemon",
    "socket",
    "render",
    "sidebar",
    "thread",
    "branch",
    "commit",
    "merge",
    "rebase",
    "worker",
    "queue",
    "token",
    "parser",
    "lexer",
    "schema",
    "index",
    "cursor",
    "buffer",
    "stream",
    "channel",
    "timeout",
    "retry",
    "backoff",
    "config",
    "settings",
    "theme",
    "layout",
    "widget",
    "button",
    "dialog",
    "window",
    "terminal",
    "shell",
    "process",
    "signal",
    "kernel",
    "python",
    "rust",
    "swift",
    "linux",
    "macos",
    "release",
    "bundle",
    "archive",
    "upload",
    "download",
    "hash",
    "signature",
    "keychain",
    "provider",
    "model",
    "prompt",
    "reply",
    "transcript",
    "message",
    "snippet",
    "search",
    "filter",
    "order",
    "pinned",
    "snooze",
    "settle",
    "usage",
    "cost",
    "report",
    "chart",
    "metric",
    "engine",
    "gateway",
    "registry",
    "launch",
    "port",
    "network",
    "request",
    "response",
    "header",
    "payload",
    "json",
    "yaml",
    "toml",
    "markdown",
    "table",
    "column",
    "row",
    "migration",
    "database",
    "query",
    "planner",
    "latency",
    "memory",
    "leak",
    "crash",
    "panic",
    "trace",
];
const VERBS: [&str; 12] =
    ["Fix", "Refactor", "Speed up", "Debug", "Document", "Remove", "Add", "Rewrite", "Test", "Review", "Split", "Port"];

#[derive(Default)]
struct View {
    threads: Vec<ThreadRow>,
    asked: u32,
    opened: Vec<String>,
    compacted: HashSet<String>,
    answers: HashMap<String, Vec<ThreadSearchHit>>,
    newest: String,
    superseded: usize,
}

impl View {
    fn row(&self, id: &str) -> Option<&ThreadRow> {
        self.threads.iter().find(|row| row.id == id)
    }

    fn settled(&self, id: &str) -> bool {
        self.row(id).is_some_and(|row| matches!(row.status, ThreadStatus::Done | ThreadStatus::Idle))
    }

    fn working(&self, id: &str) -> bool {
        self.row(id).is_some_and(|row| matches!(row.status, ThreadStatus::Working))
    }

    fn transcript(&mut self, thread: String, op: &TranscriptOp) {
        let items = match op {
            TranscriptOp::Reset { items } => {
                self.opened.push(thread.clone());
                items.as_slice()
            }
            TranscriptOp::Insert { item, .. } | TranscriptOp::Update { item, .. } => std::slice::from_ref(item),
        };
        if items.iter().any(|item| matches!(item.kind, ItemKind::Compaction { .. })) {
            self.compacted.insert(thread);
        }
    }
}

impl Fold for View {
    const STEP: Duration = Duration::from_secs(150);

    fn apply(&mut self, update: Update) -> anyhow::Result<()> {
        match update {
            Update::Threads { threads } => self.threads = threads,
            Update::Transcript { thread, op } => self.transcript(thread, &op),
            Update::ThreadSearch { request, hits } => {
                self.superseded += usize::from(request != self.newest);
                self.answers.insert(request, hits);
            }
            Update::ThreadStarted { .. }
            | Update::Connection { .. }
            | Update::Projects { .. }
            | Update::Usage { .. }
            | Update::Notice { .. }
            | Update::Thread { .. }
            | Update::ArchivedThreads { .. }
            | Update::Queue { .. }
            | Update::ComposerText { .. }
            | Update::Suggestion { .. }
            | Update::Models { .. }
            | Update::DaemonDefault { .. }
            | Update::Commands { .. }
            | Update::Skills { .. }
            | Update::Subagents { .. }
            | Update::Swarms { .. }
            | Update::MessageImage { .. }
            | Update::Notification { .. }
            | Update::ComputerUse { .. }
            | Update::ComputerBar { .. }
            | Update::ComputerSwitch { .. }
            | Update::BrowserUse { .. }
            | Update::LssUse { .. }
            | Update::GitStatus { .. }
            | Update::Branches { .. }
            | Update::Diff { .. }
            | Update::TurnUndone { .. }
            | Update::TurnDiff { .. }
            | Update::Files { .. }
            | Update::FileContent { .. }
            | Update::SearchResults { .. }
            | Update::PullRequests { .. }
            | Update::PullRequestDetail { .. }
            | Update::Devices { .. }
            | Update::TerminalOpened { .. }
            | Update::TerminalFrame { .. }
            | Update::TerminalText { .. }
            | Update::TerminalExited { .. }
            | Update::Local { .. }
            | Update::LocalDashboard { .. }
            | Update::Providers { .. }
            | Update::ProviderModels { .. }
            | Update::Settings { .. }
            | Update::Keybindings { .. }
            | Update::ProjectScripts { .. }
            | Update::ProjectSettings { .. }
            | Update::WorktreeSetup { .. }
            | Update::Daemon { .. }
            | Update::Sent { .. }
            | Update::Remote { .. }
            | Update::Release { .. }
            | Update::RemotePairing { .. }
            | Update::Kernel { .. }
            | Update::Distills { .. }
            | Update::Optimizer { .. }
            | Update::Optimization { .. }
            | Update::RequestDone { .. }
            | Update::RequestFailed { .. } => {}
        }
        Ok(())
    }
}

impl Session {
    fn ask(&mut self, query: &str) -> String {
        self.view.asked += 1;
        let request = format!("search-{}", self.view.asked);
        self.studio.search_threads(request.clone(), query.to_owned(), LIMIT);
        self.view.newest.clone_from(&request);
        request
    }

    fn search(&mut self, query: &str) -> anyhow::Result<(Vec<ThreadSearchHit>, Duration)> {
        let request = self.ask(query);
        let begun = Instant::now();
        self.take(&format!("search {query:?} answered"), View::STEP, |session| {
            session.view.answers.remove(&request).map(|hits| (hits, begun.elapsed()))
        })
    }
}

struct Planted {
    title: String,
    text: String,
    typed: String,
    doomed: String,
    inner: String,
}

struct Dice(u64);

impl Dice {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn below(&mut self, bound: usize) -> anyhow::Result<usize> {
        Ok(usize::try_from(self.next() % u64::try_from(bound)?)?)
    }
}

struct Vocabulary {
    words: Vec<(String, bool)>,
    reach: Vec<u64>,
    total: u64,
}

impl Vocabulary {
    fn new() -> Self {
        let mut words: Vec<(String, bool)> = Vec::with_capacity(VOCABULARY);
        words.extend(WORDS.iter().map(|word| ((*word).to_owned(), false)));
        for coined in 0..VOCABULARY - WORDS.len() {
            let mut word = String::with_capacity(12);
            word.push_str(cycled(&SYLLABLES, coined));
            word.push_str(cycled(&SYLLABLES, coined / SYLLABLES.len()));
            if coined >= SYLLABLES.len() * SYLLABLES.len() {
                word.push_str(cycled(&SYLLABLES, coined / (SYLLABLES.len() * SYLLABLES.len())));
                word.push_str(cycled(&SUFFIXES, coined));
            }
            words.push((word, false));
        }
        let mut total = 0;
        let reach = (1..)
            .take(VOCABULARY)
            .map(|rank: u64| {
                total += ZIPF_SCALE / rank;
                total
            })
            .collect();
        Self { words, reach, total }
    }

    fn word(&mut self, dice: &mut Dice) -> anyhow::Result<&str> {
        let at = dice.next() % self.total;
        let rank = self.reach.partition_point(|&reach| reach <= at);
        let (word, seen) = self.words.get_mut(rank).context("a rank past the vocabulary")?;
        *seen = true;
        Ok(word.as_str())
    }

    fn distinct(&self) -> usize {
        self.words.iter().filter(|(_, seen)| *seen).count()
    }

    fn sentence(&mut self, dice: &mut Dice, out: &mut String, words: usize) -> anyhow::Result<()> {
        let mut separator = "";
        for _ in 0..words {
            out.push_str(separator);
            separator = " ";
            out.push_str(self.word(dice)?);
        }
        out.push_str(". ");
        Ok(())
    }
}

fn cycled(list: &[&'static str], index: usize) -> &'static str {
    list.get(index % list.len()).copied().unwrap_or_default()
}

fn iso(ms: i64) -> String {
    let secs = ms.div_euclid(1000);
    let days = secs.div_euclid(86_400);
    let rest = secs.rem_euclid(86_400);
    let (year, month, day) = local_studio_core::civil_from_days(days);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}.{:03}Z",
        rest / 3600,
        rest % 3600 / 60,
        rest % 60,
        ms.rem_euclid(1000)
    )
}

#[derive(Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum Line<'a> {
    Session {
        version: u8,
        id: &'a str,
        timestamp: &'a str,
        cwd: &'a str,
    },
    SessionInfo {
        #[serde(flatten)]
        link: Link<'a>,
        name: &'a str,
    },
    Message {
        #[serde(flatten)]
        link: Link<'a>,
        message: Message<'a>,
    },
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Link<'a> {
    id: String,
    parent_id: Option<String>,
    timestamp: &'a str,
}

#[derive(Serialize)]
#[serde(tag = "role", rename_all = "lowercase")]
enum Message<'a> {
    User {
        content: &'a str,
        timestamp: i64,
    },
    Assistant {
        content: [Text<'a>; 1],
        api: &'static str,
        provider: &'static str,
        model: &'static str,
        usage: Usage,
        #[serde(rename = "stopReason")]
        stop_reason: &'static str,
        timestamp: i64,
    },
}

#[derive(Serialize)]
#[serde(tag = "type", rename = "text")]
struct Text<'a> {
    text: &'a str,
}

#[derive(Serialize, Default)]
#[serde(rename_all = "camelCase")]
struct Usage {
    input: u64,
    output: u64,
    cache_read: u64,
    cache_write: u64,
    total_tokens: u64,
    cost: Cost,
}

#[derive(Serialize, Default)]
#[serde(rename_all = "camelCase")]
struct Cost {
    input: u64,
    output: u64,
    cache_read: u64,
    cache_write: u64,
    total: u64,
}

impl<'a> Message<'a> {
    fn assistant(text: &'a str, timestamp: i64) -> Self {
        Self::Assistant {
            content: [Text { text }],
            api: "anthropic-messages",
            provider: real_model::PROVIDER,
            model: real_model::MODEL,
            usage: Usage::default(),
            stop_reason: "stop",
            timestamp,
        }
    }
}

fn write_session(
    dir: &Path,
    number: usize,
    cwd: &Path,
    title: &str,
    named: bool,
    text: &str,
    at: i64,
) -> anyhow::Result<()> {
    let id = session_id(number);
    let stamp = iso(at);
    let cwd = cwd.to_string_lossy();
    let mut lines = vec![Line::Session { version: 3, id: &id, timestamp: &stamp, cwd: &cwd }];
    let mut written = 0;
    let mut link = || {
        written += 1;
        Link {
            id: format!("{written:08x}"),
            parent_id: (written > 1).then(|| format!("{:08x}", written - 1)),
            timestamp: &stamp,
        }
    };
    if named {
        lines.push(Line::SessionInfo { link: link(), name: title });
    }
    lines.push(Line::Message { link: link(), message: Message::User { content: title, timestamp: at } });
    let mut last = at;
    for (turn, chunk) in text.split("\n\n").enumerate() {
        last += 30_000;
        let message = if turn % 2 == 0 {
            Message::assistant(chunk, last)
        } else {
            Message::User { content: chunk, timestamp: last }
        };
        lines.push(Line::Message { link: link(), message });
    }
    let mut body = Vec::with_capacity(text.len() * 2 + 1024);
    for line in &lines {
        serde_json::to_writer(&mut body, line)?;
        body.push(b'\n');
    }
    let mut file = std::fs::File::create(dir.join(format!("{id}.jsonl")))?;
    file.write_all(&body)?;
    let modified = UNIX_EPOCH + Duration::from_millis(u64::try_from(last)?);
    file.set_modified(modified)?;
    Ok(())
}

fn session_id(number: usize) -> String {
    format!("01900000-0000-7000-8000-{number:012x}")
}

const PLANTED_TITLES: [(usize, &str); 2] = [(THREADS / 3, PLANTED_TITLE), (THREADS / 5, DOOMED_TITLE)];
const PLANTED_LINES: [(usize, &[&str]); 3] = [
    (THREADS / 2, &["We found that ", PLANTED_TEXT]),
    (THREADS / 6, &[INNER_TEXT]),
    (THREADS / 4, &["The ", TYPED, " rollout is blocked on review."]),
];

fn plant(sessions: &Path, work: &Path) -> anyhow::Result<Planted> {
    std::fs::create_dir_all(sessions)?;
    let now = local_studio_core::now_ms();
    let mut dice = Dice(0x9e37_79b9_7f4a_7c15);
    let mut vocabulary = Vocabulary::new();
    let begun = Instant::now();
    let mut bytes = 0;
    for (number, name) in (0..THREADS).zip(PROJECTS.iter().cycle()) {
        let project = work.join(name);
        let verb = cycled(&VERBS, dice.below(VERBS.len())?);
        let mut title = format!("{verb} the {} ", vocabulary.word(&mut dice)?);
        title.push_str(vocabulary.word(&mut dice)?);
        title.push_str(" in the ");
        title.push_str(vocabulary.word(&mut dice)?);
        let mut text = String::new();
        let turns = 2 + dice.below(10)?;
        let mut separator = "";
        for turn in 0..turns {
            text.push_str(separator);
            separator = "\n\n";
            let sentences = 2 + dice.below(if turn % 2 == 0 { 24 } else { 6 })?;
            for _ in 0..sentences {
                let words = 6 + dice.below(12)?;
                vocabulary.sentence(&mut dice, &mut text, words)?;
            }
        }
        let title =
            PLANTED_TITLES.iter().find(|(at, _)| *at == number).map_or(title, |&(_, planted)| planted.to_owned());
        for (_, lines) in PLANTED_LINES.iter().filter(|(at, _)| *at == number) {
            text.push_str("\n\n");
            for line in *lines {
                text.push_str(line);
            }
        }
        let at = now - i64::try_from(THREADS - number)? * 600_000;
        bytes += text.len();
        write_session(sessions, number, &project, &title, number % 2 == 0, &text, at)?;
    }
    let planted = Planted {
        title: session_id(THREADS / 3),
        text: session_id(THREADS / 2),
        typed: session_id(THREADS / 4),
        doomed: session_id(THREADS / 5),
        inner: session_id(THREADS / 6),
    };
    println!(
        "ok   {THREADS} saved sessions written ({} MB of message text, {} distinct words, {} ms)",
        bytes / 1_000_000,
        vocabulary.distinct(),
        begun.elapsed().as_millis()
    );
    Ok(planted)
}

fn timed(session: &mut Session, label: &str, query: &str) -> anyhow::Result<Vec<ThreadSearchHit>> {
    let (hits, took) = session.search(query)?;
    println!("     search {label} {query:?}: {} hits in {:.2} ms", hits.len(), took.as_secs_f64() * 1000.0);
    ensure!(
        took <= SEARCH_BOUND,
        "the search {query:?} took {} ms over {THREADS} threads, bound {} ms",
        took.as_millis(),
        SEARCH_BOUND.as_millis()
    );
    Ok(hits)
}

fn first(hits: &[ThreadSearchHit], id: &str, query: &str) -> anyhow::Result<()> {
    let found = hits.first().map(|hit| hit.thread.as_str());
    ensure!(
        found == Some(id),
        "{query:?} did not rank {id} first: {:?}",
        hits.iter().take(3).map(|hit| &hit.title).collect::<Vec<_>>()
    );
    Ok(())
}

fn typing(session: &mut Session, word: &str, pause: Duration) -> anyhow::Result<()> {
    let mut last = String::new();
    let mut typed = String::with_capacity(word.len());
    for letter in word.chars() {
        typed.push(letter);
        last = session.ask(&typed);
        session.drain()?;
        std::thread::sleep(pause);
    }
    session.pump(
        &format!("the newest of {} queries answered, typed {} ms apart", word.len(), pause.as_millis()),
        |view| view.answers.contains_key(&last),
    )?;
    ensure!(
        session.view.superseded == 0,
        "{} answers delivered for superseded queries, typed {} ms apart",
        session.view.superseded,
        pause.as_millis()
    );
    Ok(())
}

fn open(session: &mut Session, label: &str, id: &str) -> anyhow::Result<()> {
    session.view.opened.clear();
    session.studio.select_thread(Some(id.to_owned()));
    session.pump(label, |view| view.opened.iter().any(|opened| opened == id))
}

fn ranked_first(session: &mut Session, label: &str, query: &str, id: &str) -> anyhow::Result<()> {
    first(&timed(session, label, query)?, id, query)
}

fn ranking(session: &mut Session, planted: &Planted) -> anyhow::Result<()> {
    let hits = timed(session, "title", "zeppelin")?;
    first(&hits, &planted.title, "zeppelin")?;
    ensure!(
        hits.iter().any(|hit| hit.thread == planted.typed),
        "\"zeppelin\" did not find the thread that says it in a message"
    );
    ranked_first(session, "title with typos", TITLE_TYPO, &planted.title)?;
    for (label, query) in TYPOS {
        ranked_first(session, &format!("title with {label}"), query, &planted.title)?;
    }
    for query in [INNER, INNER_CJK] {
        ranked_first(session, "inside a word", query, &planted.inner)?;
    }
    ranked_first(session, "message text", "periwinkle semaphore", &planted.text)?;
    let hits = timed(session, "message text with a typo", TEXT_TYPO)?;
    ensure!(hits.iter().any(|hit| hit.thread == planted.text), "{TEXT_TYPO:?} did not find the periwinkle thread");
    let hits = timed(session, "project", "harbor")?;
    let harbor = session.projects.iter().find(|project| project.name == HARBOR).map(|project| &project.id);
    ensure!(
        hits.len() == LIMIT as usize && hits.iter().all(|hit| hit.project.as_ref() == harbor),
        "\"harbor\" did not list {LIMIT} threads of the harbor-ops project"
    );
    let hits = timed(session, "common words", "cache daemon")?;
    ensure!(hits.len() == LIMIT as usize, "\"cache daemon\" found {} threads", hits.len());
    for query in ["d", "de", "dae", "daem", "daemo", "daemon", "daemon s", "daemon so", "daemon soc"] {
        timed(session, "keystroke", query)?;
    }
    typing(session, "daemon socket", Duration::ZERO)?;
    typing(session, "periwinkle", Duration::from_millis(2))?;
    typing(session, "semaphore", Duration::from_millis(40))?;
    Ok(())
}

fn first_run(config: StudioConfig, work: &Path, planted: &Planted) -> anyhow::Result<String> {
    let begun = Instant::now();
    Session::run(config, View::default(), |session| {
        println!("     core connected after {} ms", begun.elapsed().as_millis());
        session.pump(&format!("thread list holds all {THREADS} threads"), |view| view.threads.len() >= THREADS)?;
        session.studio.delete_thread(planted.doomed.clone());
        session.ask(DOOMED);
        std::thread::sleep(HELD);
        let (hits, _) = session.search(TYPED)?;
        let ready = begun.elapsed();
        ensure!(hits.iter().any(|hit| hit.thread == planted.typed), "the first search did not find {TYPED:?}");
        ensure!(
            session.view.row(&planted.doomed).is_none(),
            "precondition: the thread deleted right after the list was shown was still listed when the first search \
             was answered, so the delete did not land while the index was being built"
        );
        ensure!(
            session.view.superseded == 0,
            "{} answers delivered for superseded queries, asked while the index was being built",
            session.view.superseded
        );
        println!("ok   thread list shown and searchable {} ms after the core started", ready.as_millis());
        ensure!(ready <= LIST_BOUND, "the thread list took {} ms to be searchable", ready.as_millis());
        let hits = timed(session, "deleted while the index was built", DOOMED)?;
        ensure!(
            hits.iter().all(|hit| hit.thread != planted.doomed),
            "a thread deleted while the index was being built is still found"
        );
        for name in PROJECTS {
            session.add_project(&work.join(name))?;
        }
        timed(session, "after projects were added", TYPED)?;
        ranking(session, planted)?;
        open(session, "planted thread opened", &planted.title)?;
        open(session, "thread to rename opened", &planted.text)?;
        session.studio.rename_thread(planted.text.clone(), RENAMED.to_owned());
        session
            .pump("planted thread renamed", |view| view.row(&planted.text).is_some_and(|row| row.title == RENAMED))?;
        session.studio.select_thread(None);
        ranked_first(session, "after a rename", "xylophone", &planted.text)?;
        session.studio.delete_thread(planted.title.clone());
        session.pump("planted thread deleted", |view| view.row(&planted.title).is_none())?;
        let hits = timed(session, "after a delete", "zeppelin")?;
        ensure!(hits.iter().all(|hit| hit.thread != planted.title), "a deleted thread is still found");
        ensure!(
            hits.iter().any(|hit| hit.thread == planted.typed),
            "\"zeppelin\" lost the thread that says it in a message"
        );
        let project = session.projects.first().context("project")?.id.clone();
        let text = format!("Reply with only the word ok. Ignore this tag: {APPENDED}");
        let fresh =
            session.start("draft-appended", &project, text, real_model::thread_settings(WorktreeChoice::Local))?;
        session.pump("real thread answered", |view| view.settled(&fresh))?;
        ranked_first(session, "a message just sent", APPENDED, &fresh)?;
        let text = format!("Run the bash command `sleep 5`, then reply with only the word ok. Ignore this tag: {SENT}");
        session.studio.send("send-while-running".to_string(), fresh.clone(), prompt(text), Delivery::Default);
        session.pump("second prompt running", |view| view.working(&fresh))?;
        ranked_first(session, "a message sent while its run is going", SENT, &fresh)?;
        ensure!(
            session.view.working(&fresh),
            "precondition: the run of the second prompt ended before its search was answered"
        );
        session.pump("second prompt answered", |view| view.settled(&fresh))?;
        compacted(session, &fresh)?;
        Ok(fresh)
    })
}

fn compacted(session: &mut Session, thread: &str) -> anyhow::Result<()> {
    session.studio.select_thread(Some(thread.to_owned()));
    session.studio.compact(thread.to_owned());
    session.pump("thread compacted", |view| view.compacted.contains(thread))?;
    let text = prompt("Reply with only the word ok.");
    session.studio.send("send-after-compaction".to_owned(), thread.to_owned(), text, Delivery::Default);
    session.pump("prompt after the compaction running", |view| view.working(thread))?;
    session.pump("prompt after the compaction answered", |view| view.settled(thread))?;
    ranked_first(session, "a message from before the compaction", APPENDED, thread)?;
    session.studio.select_thread(None);
    Ok(())
}

fn second_run(config: StudioConfig, planted: &Planted, fresh: &str) -> anyhow::Result<()> {
    let begun = Instant::now();
    Session::run(config, View::default(), |session| {
        session.pump("thread list after a restart", |view| view.threads.len() >= LISTED_AFTER_RESTART)?;
        let (hits, _) = session.search(TYPED)?;
        let ready = begun.elapsed();
        ensure!(hits.iter().any(|hit| hit.thread == planted.typed), "the first search did not find {TYPED:?}");
        println!("ok   thread list shown and searchable {} ms after a restart", ready.as_millis());
        ensure!(ready <= LIST_BOUND, "the thread list took {} ms to be searchable after a restart", ready.as_millis());
        open(session, "a saved thread opened after a restart", &planted.typed)?;
        open(session, "a second saved thread opened after a restart", &planted.inner)?;
        session.studio.select_thread(None);
        ranked_first(session, "renamed, after a restart", "xylophone", &planted.text)?;
        ranked_first(session, "sent, after a restart", APPENDED, fresh)?;
        ranked_first(session, "sent while running, after a restart", SENT, fresh)?;
        real_model::check_usage(&session.usage()?)
    })
}

#[derive(Serialize)]
#[serde(rename_all = "lowercase")]
enum Archive {
    Off,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct AgentSettings {
    session_archive_max_age_days: Archive,
    session_archive_max_sessions: Archive,
    compaction: Compaction,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Compaction {
    keep_recent_tokens: u32,
}

fn main() -> anyhow::Result<()> {
    let [daemon, root] = arguments("usage: search_smoke <eukhe> <scratch dir>")?;
    let root = std::path::absolute(root)?;
    let scratch = Scratch::open(&daemon, &root)?;
    for name in PROJECTS {
        let project = scratch.work.join(name);
        std::fs::create_dir_all(&project)?;
        let status =
            std::process::Command::new("git").args(["init", "-q", "-b", "main"]).current_dir(&project).status()?;
        ensure!(status.success(), "git init {}", project.display());
    }
    let _credentials = real_model::install(&scratch.agent)?;
    scratch.settings(AgentSettings {
        session_archive_max_age_days: Archive::Off,
        session_archive_max_sessions: Archive::Off,
        compaction: Compaction { keep_recent_tokens: 10 },
    })?;
    let planted = plant(&scratch.agent.join("sessions"), &scratch.work)?;
    let temp = root.join("tmp");
    std::fs::create_dir_all(&temp)?;
    std::env::set_var("TMPDIR", &temp);
    let outcome = first_run(scratch.config(), &scratch.work, &planted)
        .and_then(|fresh| second_run(scratch.config(), &planted, &fresh));
    scratch.finish(outcome)?;
    println!("PASS search smoke");
    Ok(())
}
