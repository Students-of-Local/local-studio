use std::collections::HashMap;
use std::fmt::Write as _;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use anyhow::{bail, ensure, Context};
use eukhe_client::daemon_client::DaemonClient;
use eukhe_types::daemon::DaemonCommand;
use local_studio_core::{
    Connection, DaemonLaunch, Delivery, Project, PromptDraft, Studio, StudioConfig, ThreadRow, ThreadSearchHit,
    ThreadStatus, TranscriptOp, Update, UsagePeriod, UsageReport, Waker, WorktreeChoice,
};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

#[path = "support/real_model.rs"]
mod real_model;

const THREADS: usize = 5000;
const LISTED_AFTER_RESTART: usize = THREADS - 2 + 1;
const VOCABULARY: usize = 30_000;
const ZIPF_SCALE: u64 = 1 << 32;
const LIMIT: u32 = 50;
const STEP_TIMEOUT: Duration = Duration::from_secs(150);
const LIST_BOUND: Duration = Duration::from_secs(10);
const SEARCH_BOUND: Duration = Duration::from_millis(16);
const PROJECTS: [&str; 4] = ["harbor-ops", "atlas-web", "ember-cli", "nimbus-data"];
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
struct Signal {
    pending: Mutex<bool>,
    ready: Condvar,
}

impl Waker for Signal {
    fn wake(&self) {
        *self.pending.lock().unwrap_or_else(PoisonError::into_inner) = true;
        self.ready.notify_one();
    }
}

impl Signal {
    fn wait(&self, timeout: Duration) {
        let pending = self.pending.lock().unwrap_or_else(PoisonError::into_inner);
        let (mut pending, _) = self
            .ready
            .wait_timeout_while(pending, timeout, |pending| !*pending)
            .unwrap_or_else(PoisonError::into_inner);
        *pending = false;
    }
}

#[derive(Default)]
struct View {
    connection: Option<Connection>,
    projects: Vec<Project>,
    threads: Vec<ThreadRow>,
    started: HashMap<String, String>,
    opened: Vec<String>,
    answers: HashMap<String, Vec<ThreadSearchHit>>,
    newest: String,
    superseded: usize,
    settled: Vec<String>,
    usage: Option<UsageReport>,
}

impl View {
    fn row(&self, id: &str) -> Option<&ThreadRow> {
        self.threads.iter().find(|row| row.id == id)
    }
}

fn apply(view: &mut View, update: Update) {
    match update {
        Update::Connection { state } => view.connection = Some(state),
        Update::Projects { projects } => view.projects = projects,
        Update::Threads { threads } => view.threads = threads,
        Update::ThreadStarted { draft, thread } => {
            view.started.insert(draft, thread);
        }
        Update::Transcript { thread, op: TranscriptOp::Reset { .. } } => view.opened.push(thread),
        Update::ThreadSearch { request, hits } => {
            if request != view.newest {
                view.superseded += 1;
            }
            view.answers.insert(request, hits);
        }
        Update::RequestDone { request, .. } => view.settled.push(request),
        Update::Usage { report, .. } => view.usage = Some(report),
        Update::Notice { level, text } => println!("     notice {level:?}: {text}"),
        Update::Transcript { .. }
        | Update::Thread { .. }
        | Update::ArchivedThreads { .. }
        | Update::Queue { .. }
        | Update::Suggestion { .. }
        | Update::ComposerText { .. }
        | Update::Models { .. }
        | Update::DaemonDefault { .. }
        | Update::Commands { .. }
        | Update::Skills { .. }
        | Update::Subagents { .. }
        | Update::MessageImage { .. }
        | Update::Notification { .. }
        | Update::ComputerUse { .. }
        | Update::ComputerBar { .. }
        | Update::ComputerSwitch { .. }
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
        | Update::Kernel { .. }
        | Update::RequestFailed { .. } => {}
    }
}

struct Session {
    studio: Arc<Studio>,
    signal: Arc<Signal>,
    view: View,
    asked: u32,
}

impl Session {
    fn open(config: StudioConfig) -> anyhow::Result<(Self, Duration)> {
        let begun = Instant::now();
        let signal = Arc::new(Signal::default());
        let studio = Studio::new(config, Arc::clone(&signal) as Arc<dyn Waker>)?;
        let mut session = Self { studio, signal, view: View::default(), asked: 0 };
        session.pump("daemon connected", |view| matches!(view.connection, Some(Connection::Ready)))?;
        Ok((session, begun.elapsed()))
    }

    fn pump(&mut self, step: &str, done: impl Fn(&View) -> bool) -> anyhow::Result<Duration> {
        let begun = Instant::now();
        let deadline = begun + STEP_TIMEOUT;
        loop {
            self.drain();
            if done(&self.view) {
                let took = begun.elapsed();
                println!("ok   {step} ({} ms)", took.as_millis());
                return Ok(took);
            }
            let Some(left) = deadline.checked_duration_since(Instant::now()) else {
                bail!("timed out waiting for: {step}");
            };
            self.signal.wait(left.min(Duration::from_millis(100)));
        }
    }

    fn ask(&mut self, query: &str) -> String {
        self.asked += 1;
        let request = format!("search-{}", self.asked);
        self.studio.search_threads(request.clone(), query.to_string(), LIMIT);
        self.view.newest.clone_from(&request);
        request
    }

    fn drain(&mut self) {
        for update in self.studio.tick() {
            apply(&mut self.view, update);
        }
    }

    fn search(&mut self, query: &str) -> anyhow::Result<(Vec<ThreadSearchHit>, Duration)> {
        let request = self.ask(query);
        let begun = Instant::now();
        let deadline = begun + STEP_TIMEOUT;
        loop {
            self.drain();
            if let Some(hits) = self.view.answers.remove(&request) {
                return Ok((hits, begun.elapsed()));
            }
            ensure!(Instant::now() < deadline, "no answer to the search {query:?}");
            self.signal.wait(Duration::from_millis(50));
        }
    }

    fn close(self) {
        self.studio.shutdown();
    }
}

struct Planted {
    title: String,
    text: String,
    typed: String,
    doomed: String,
    inner: String,
}

fn stop_daemon(socket: &Path) -> anyhow::Result<()> {
    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build()?;
    runtime.block_on(async {
        let (client, _events) = DaemonClient::connect(socket).await?;
        client
            .request_ok(DaemonCommand::Shutdown { id: None, force: Some(true), if_idle: None, rest: Map::default() })
            .await?;
        println!("ok   daemon stopped");
        anyhow::Ok(())
    })
}

struct Dice(u64);

impl Dice {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn below(&mut self, bound: usize) -> usize {
        usize::try_from(self.next() % u64::try_from(bound).unwrap_or(1)).unwrap_or(0)
    }
}

struct Vocabulary {
    words: Vec<String>,
    reach: Vec<u64>,
    seen: Vec<bool>,
}

impl Vocabulary {
    fn new() -> Self {
        let mut words: Vec<String> = Vec::with_capacity(VOCABULARY);
        words.extend(WORDS.iter().map(|word| (*word).to_owned()));
        for coined in 0..VOCABULARY - WORDS.len() {
            let mut word = String::with_capacity(12);
            word.push_str(SYLLABLES[coined % SYLLABLES.len()]);
            word.push_str(SYLLABLES[coined / SYLLABLES.len() % SYLLABLES.len()]);
            if coined >= SYLLABLES.len() * SYLLABLES.len() {
                word.push_str(SYLLABLES[coined / (SYLLABLES.len() * SYLLABLES.len()) % SYLLABLES.len()]);
                word.push_str(SUFFIXES[coined % SUFFIXES.len()]);
            }
            words.push(word);
        }
        let mut total = 0;
        let reach = (1..)
            .take(VOCABULARY)
            .map(|rank: u64| {
                total += ZIPF_SCALE / rank;
                total
            })
            .collect();
        Self { words, reach, seen: vec![false; VOCABULARY] }
    }

    fn word(&mut self, dice: &mut Dice) -> &str {
        let total = self.reach.last().copied().unwrap_or(1);
        let at = dice.next() % total;
        let rank = self.reach.partition_point(|&reach| reach <= at);
        if let Some(seen) = self.seen.get_mut(rank) {
            *seen = true;
        }
        self.words.get(rank).map_or("", String::as_str)
    }

    fn distinct(&self) -> usize {
        self.seen.iter().filter(|&&seen| seen).count()
    }

    fn sentence(&mut self, dice: &mut Dice, out: &mut String, words: usize) {
        for at in 0..words {
            if at > 0 {
                out.push(' ');
            }
            out.push_str(self.word(dice));
        }
        out.push_str(". ");
    }
}

fn iso(ms: i64) -> String {
    let secs = ms.div_euclid(1000);
    let days = secs.div_euclid(86_400);
    let rest = secs.rem_euclid(86_400);
    let (year, month, day) = civil(days);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}.{:03}Z",
        rest / 3600,
        rest % 3600 / 60,
        rest % 60,
        ms.rem_euclid(1000)
    )
}

fn civil(days: i64) -> (i64, i64, i64) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    (year, month, day)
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
    id: &'a str,
    parent_id: Option<&'a str>,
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
) -> anyhow::Result<String> {
    let id = format!("01900000-0000-7000-8000-{number:012x}");
    let stamp = iso(at);
    let cwd = cwd.to_string_lossy();
    let mut body = String::with_capacity(text.len() * 2 + 1024);
    let header = Line::Session { version: 3, id: &id, timestamp: &stamp, cwd: &cwd };
    writeln!(body, "{}", serde_json::to_string(&header)?)?;
    let chunks: Vec<&str> = text.split("\n\n").collect();
    let count = usize::from(named) + 1 + chunks.len();
    let ids: Vec<String> = (1..=count).map(|index| format!("{index:08x}")).collect();
    let link = |at: usize| Link {
        id: ids.get(at).map_or("", String::as_str),
        parent_id: at.checked_sub(1).and_then(|before| ids.get(before)).map(String::as_str),
        timestamp: &stamp,
    };
    let mut lines: Vec<Line<'_>> = Vec::with_capacity(count);
    if named {
        lines.push(Line::SessionInfo { link: link(lines.len()), name: title });
    }
    lines.push(Line::Message { link: link(lines.len()), message: Message::User { content: title, timestamp: at } });
    let mut last = at;
    for (turn, chunk) in chunks.into_iter().enumerate() {
        last += 30_000;
        let message = if turn % 2 == 0 {
            Message::assistant(chunk, last)
        } else {
            Message::User { content: chunk, timestamp: last }
        };
        lines.push(Line::Message { link: link(lines.len()), message });
    }
    for line in &lines {
        writeln!(body, "{}", serde_json::to_string(line)?)?;
    }
    let path = dir.join(format!("{id}.jsonl"));
    std::fs::File::create(&path)?.write_all(body.as_bytes())?;
    let modified = UNIX_EPOCH + Duration::from_millis(u64::try_from(last).unwrap_or(0));
    std::fs::File::options().write(true).open(&path)?.set_modified(modified)?;
    Ok(id)
}

fn plant(sessions: &Path, work: &Path) -> anyhow::Result<Planted> {
    std::fs::create_dir_all(sessions)?;
    let now = i64::try_from(SystemTime::now().duration_since(UNIX_EPOCH)?.as_millis())?;
    let mut dice = Dice(0x9e37_79b9_7f4a_7c15);
    let mut vocabulary = Vocabulary::new();
    let mut ids = Vec::with_capacity(THREADS);
    let begun = Instant::now();
    let mut bytes = 0;
    for number in 0..THREADS {
        let project = work.join(PROJECTS[number % PROJECTS.len()]);
        let verb = VERBS[dice.below(VERBS.len())];
        let mut title = format!("{verb} the {} ", vocabulary.word(&mut dice));
        title.push_str(vocabulary.word(&mut dice));
        title.push_str(" in the ");
        title.push_str(vocabulary.word(&mut dice));
        let mut text = String::new();
        let turns = 2 + dice.below(10);
        for turn in 0..turns {
            if turn > 0 {
                text.push_str("\n\n");
            }
            let sentences = 2 + dice.below(if turn % 2 == 0 { 24 } else { 6 });
            for _ in 0..sentences {
                let words = 6 + dice.below(12);
                vocabulary.sentence(&mut dice, &mut text, words);
            }
        }
        if number == THREADS / 3 {
            PLANTED_TITLE.clone_into(&mut title);
        }
        if number == THREADS / 2 {
            text.push_str("\n\nWe found that ");
            text.push_str(PLANTED_TEXT);
        }
        if number == THREADS / 5 {
            DOOMED_TITLE.clone_into(&mut title);
        }
        if number == THREADS / 6 {
            text.push_str("\n\n");
            text.push_str(INNER_TEXT);
        }
        if number == THREADS / 4 {
            text.push_str("\n\nThe ");
            text.push_str(TYPED);
            text.push_str(" rollout is blocked on review.");
        }
        let at = now - i64::try_from(THREADS - number)? * 600_000;
        bytes += text.len();
        ids.push(write_session(sessions, number, &project, &title, number % 2 == 0, &text, at)?);
    }
    let mut take = |at: usize| ids.get_mut(at).map(std::mem::take).context("planted session");
    let planted = Planted {
        title: take(THREADS / 3)?,
        text: take(THREADS / 2)?,
        typed: take(THREADS / 4)?,
        doomed: take(THREADS / 5)?,
        inner: take(THREADS / 6)?,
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
    for end in 1..=word.len() {
        last = session.ask(&word[..end]);
        session.drain();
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

fn ranking(session: &mut Session, planted: &Planted) -> anyhow::Result<()> {
    let hits = timed(session, "title", "zeppelin")?;
    first(&hits, &planted.title, "zeppelin")?;
    ensure!(
        hits.iter().any(|hit| hit.thread == planted.typed),
        "\"zeppelin\" did not find the thread that says it in a message"
    );
    let hits = timed(session, "title with typos", TITLE_TYPO)?;
    first(&hits, &planted.title, TITLE_TYPO)?;
    for (label, query) in TYPOS {
        let hits = timed(session, &format!("title with {label}"), query)?;
        first(&hits, &planted.title, query)?;
    }
    for query in [INNER, INNER_CJK] {
        let hits = timed(session, "inside a word", query)?;
        first(&hits, &planted.inner, query)?;
    }
    let hits = timed(session, "message text", "periwinkle semaphore")?;
    first(&hits, &planted.text, "periwinkle semaphore")?;
    let hits = timed(session, "message text with a typo", TEXT_TYPO)?;
    ensure!(hits.iter().any(|hit| hit.thread == planted.text), "{TEXT_TYPO:?} did not find the periwinkle thread");
    let harbor =
        session.view.projects.iter().find(|project| project.name == PROJECTS[0]).map(|project| project.id.clone());
    let hits = timed(session, "project", "harbor")?;
    ensure!(
        hits.len() == LIMIT as usize && hits.iter().all(|hit| hit.project == harbor),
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
    let (mut session, connected) = Session::open(config)?;
    println!("     core connected after {} ms", connected.as_millis());
    let outcome = (|| {
        let listed =
            session.pump(&format!("thread list holds all {THREADS} threads"), |view| view.threads.len() >= THREADS)?;
        session.studio.delete_thread(planted.doomed.clone());
        let (hits, searchable) = session.search(TYPED)?;
        ensure!(hits.iter().any(|hit| hit.thread == planted.typed), "the first search did not find {TYPED:?}");
        ensure!(
            session.view.row(&planted.doomed).is_none(),
            "precondition: the thread deleted right after the list was shown was still listed when the first search \
             was answered, so the delete did not land while the index was being built"
        );
        let ready = connected + listed + searchable;
        println!("ok   thread list shown and searchable {} ms after the core started", ready.as_millis());
        ensure!(ready <= LIST_BOUND, "the thread list took {} ms to be searchable", ready.as_millis());
        let hits = timed(&mut session, "deleted while the index was built", DOOMED)?;
        ensure!(
            hits.iter().all(|hit| hit.thread != planted.doomed),
            "a thread deleted while the index was being built is still found"
        );
        for name in PROJECTS {
            session.studio.add_project(work.join(name).to_string_lossy().into_owned());
        }
        session.pump("projects added", |view| view.projects.len() == PROJECTS.len())?;
        timed(&mut session, "after projects were added", TYPED)?;
        ranking(&mut session, planted)?;
        session.studio.select_thread(Some(planted.title.clone()));
        let id = planted.title.clone();
        session.pump("planted thread opened", move |view| view.opened.contains(&id))?;
        session.studio.select_thread(Some(planted.text.clone()));
        let id = planted.text.clone();
        session.pump("thread to rename opened", move |view| view.opened.contains(&id))?;
        session.studio.rename_thread(planted.text.clone(), RENAMED.to_string());
        let id = planted.text.clone();
        session.pump("planted thread renamed", move |view| view.row(&id).is_some_and(|row| row.title == RENAMED))?;
        session.studio.select_thread(None);
        let hits = timed(&mut session, "after a rename", "xylophone")?;
        first(&hits, &planted.text, "xylophone")?;
        session.studio.delete_thread(planted.title.clone());
        let id = planted.title.clone();
        session.pump("planted thread deleted", move |view| view.row(&id).is_none())?;
        let hits = timed(&mut session, "after a delete", "zeppelin")?;
        ensure!(hits.iter().all(|hit| hit.thread != planted.title), "a deleted thread is still found");
        ensure!(
            hits.iter().any(|hit| hit.thread == planted.typed),
            "\"zeppelin\" lost the thread that says it in a message"
        );
        let project = session.view.projects[0].id.clone();
        let prompt = format!("Reply with only the word ok. Ignore this tag: {APPENDED}");
        session.studio.start_thread(
            "draft-appended".to_string(),
            Some(project),
            PromptDraft { text: prompt, images: Vec::new(), files: Vec::new() },
            real_model::thread_settings(WorktreeChoice::Local),
        );
        session.pump("real thread started", |view| view.started.contains_key("draft-appended"))?;
        let fresh = session.view.started["draft-appended"].clone();
        let id = fresh.clone();
        session.pump("real thread answered", move |view| {
            view.row(&id).is_some_and(|row| matches!(row.status, ThreadStatus::Done | ThreadStatus::Idle))
        })?;
        let hits = timed(&mut session, "a message just sent", APPENDED)?;
        first(&hits, &fresh, APPENDED)?;
        let prompt =
            format!("Run the bash command `sleep 5`, then reply with only the word ok. Ignore this tag: {SENT}");
        session.studio.send(
            "send-while-running".to_string(),
            fresh.clone(),
            PromptDraft { text: prompt, images: Vec::new(), files: Vec::new() },
            Delivery::Default,
        );
        let id = fresh.clone();
        session.pump("second prompt running", move |view| {
            view.row(&id).is_some_and(|row| matches!(row.status, ThreadStatus::Working))
        })?;
        let hits = timed(&mut session, "a message sent while its run is going", SENT)?;
        first(&hits, &fresh, SENT)?;
        ensure!(
            session.view.row(&fresh).is_some_and(|row| matches!(row.status, ThreadStatus::Working)),
            "precondition: the run of the second prompt ended before its search was answered"
        );
        let id = fresh.clone();
        session.pump("second prompt answered", move |view| {
            view.row(&id).is_some_and(|row| matches!(row.status, ThreadStatus::Done | ThreadStatus::Idle))
        })?;
        Ok(fresh)
    })();
    session.close();
    outcome
}

fn second_run(config: StudioConfig, planted: &Planted, fresh: &str) -> anyhow::Result<()> {
    let (mut session, connected) = Session::open(config)?;
    let outcome = (|| {
        let listed = session.pump("thread list after a restart", |view| view.threads.len() >= LISTED_AFTER_RESTART)?;
        let (hits, searchable) = session.search(TYPED)?;
        ensure!(hits.iter().any(|hit| hit.thread == planted.typed), "the first search did not find {TYPED:?}");
        let ready = connected + listed + searchable;
        println!("ok   thread list shown and searchable {} ms after a restart", ready.as_millis());
        ensure!(ready <= LIST_BOUND, "the thread list took {} ms to be searchable after a restart", ready.as_millis());
        let hits = timed(&mut session, "renamed, after a restart", "xylophone")?;
        first(&hits, &planted.text, "xylophone")?;
        let hits = timed(&mut session, "sent, after a restart", APPENDED)?;
        first(&hits, fresh, APPENDED)?;
        let hits = timed(&mut session, "sent while running, after a restart", SENT)?;
        first(&hits, fresh, SENT)?;
        session.studio.load_usage("usage-1".to_string(), UsagePeriod::Day);
        session.pump("usage report loaded", |view| view.usage.is_some())?;
        real_model::check_usage(session.view.usage.as_ref().context("usage")?)
    })();
    session.close();
    outcome
}

#[derive(Serialize)]
#[serde(rename_all = "lowercase")]
enum Archive {
    Off,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct AgentSettings<Kept> {
    #[serde(flatten)]
    rest: Map<String, Value>,
    #[serde(default)]
    session_archive_max_age_days: Kept,
    #[serde(default)]
    session_archive_max_sessions: Kept,
}

fn keep_every_session(agent_dir: &Path) -> anyhow::Result<()> {
    let path = agent_dir.join("settings.json");
    let read: AgentSettings<Option<Value>> = serde_json::from_slice(&std::fs::read(&path)?)?;
    let settings = AgentSettings {
        rest: read.rest,
        session_archive_max_age_days: Archive::Off,
        session_archive_max_sessions: Archive::Off,
    };
    std::fs::write(&path, serde_json::to_vec_pretty(&settings)?)?;
    Ok(())
}

fn main() -> anyhow::Result<()> {
    let usage = "usage: search_smoke <eukhe> <scratch dir>";
    let mut args = std::env::args_os().skip(1);
    let daemon = PathBuf::from(args.next().context(usage)?);
    let root = std::path::absolute(PathBuf::from(args.next().context(usage)?))?;
    let agent_dir = root.join("agent");
    let work = root.join("work");
    for name in PROJECTS {
        let project = work.join(name);
        std::fs::create_dir_all(&project)?;
        let status =
            std::process::Command::new("git").args(["init", "-q", "-b", "main"]).current_dir(&project).status()?;
        ensure!(status.success(), "git init {}", project.display());
    }
    let _credentials = real_model::install(&agent_dir)?;
    keep_every_session(&agent_dir)?;
    let sessions = agent_dir.join("sessions");
    let planted = plant(&sessions, &work)?;
    std::env::set_var("LOCAL_STUDIO_DATA_DIR", root.join("data"));
    std::env::set_var("EUKHE_CODING_AGENT_DIR", &agent_dir);
    let temp = root.join("tmp");
    std::fs::create_dir_all(&temp)?;
    std::env::set_var("TMPDIR", &temp);
    let socket = root.join("d.sock");
    let config = || StudioConfig {
        socket_path: Some(socket.to_string_lossy().into_owned()),
        session_dir: Some(sessions.to_string_lossy().into_owned()),
        data_dir: None,
        controller_main: None,
        launch: Some(DaemonLaunch { program: daemon.to_string_lossy().into_owned() }),
    };
    let outcome = first_run(config(), &work, &planted).and_then(|fresh| second_run(config(), &planted, &fresh));
    let stopped = stop_daemon(&socket);
    outcome?;
    stopped?;
    println!("PASS search smoke");
    Ok(())
}
