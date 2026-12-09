use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::time::{Duration, Instant};

use anyhow::{bail, ensure, Context};
use eukhe_client::daemon_client::DaemonClient;
use eukhe_types::daemon::DaemonCommand;
use local_studio_core::{
    highlight, highlight_lines, Block, CodeSegment, CommandKind, Connection, DaemonLaunch, Delivery, DiffLineKind,
    FollowUpBehavior, ImageAttachment, Item, ItemKind, ModelKey, ModelOption, NotificationKind, Project, PromptDraft,
    ResponseStreaming, Settings, Shelf, SkillEntry, SkillSource, SlashCommand, Studio, StudioConfig, Suggestion,
    SyntaxKind, ThreadRow, ThreadSearchHit, ThreadSettings, ThreadStatus, ToolState, TranscriptOp, TurnDiffOutcome,
    UndoOutcome, Update, UsagePeriod, UsageReport, Waker, WorktreeChoice,
};
use serde_json::Map;

#[path = "support/real_model.rs"]
mod real_model;

const STEP_TIMEOUT: Duration = Duration::from_secs(150);
const MARK: &str = "smoke-ok";
const RENAMED: &str = "Renamed smoke";
const STEER: &str = "Also include the word steered in your final reply.";
const UNDONE: &str = "undo-me";
const KEPT: &str = "kept";
const MINE: &str = "mine";
const COMPOSER: &str = "smoke-composer";
const TYPED: &str = "Then reply with only the wo";
const ASTRAY: &str = "Then reply with only the zq";
const AUTOCOMPLETE_FILE: &str = "autocomplete.json";
const TOKENS: &str = "Ignore these: digitword9 camelNotes https://example.com/urlpath. Reply with only the word ok.";
const SEEDED: [(&str, u64); 3] = [("alphaone", 32), ("alphatwo", 14), ("alphazed", 4)];
const FILLERS: usize = 30_000;

fn bash_prompt(command: &str) -> String {
    format!("Use the bash tool to run exactly this command once: `{command}`. Then reply with only the word done.")
}

fn first_prompt() -> String {
    bash_prompt("echo smoke-ok > smoke.txt && cat smoke.txt")
}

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
    thread_updates: u32,
    started: HashMap<String, String>,
    transcripts: HashMap<String, Vec<Item>>,
    resets: HashMap<String, u32>,
    done_by_thread: HashMap<String, u32>,
    notices: Vec<String>,
    settings: Option<Settings>,
    commands: Option<Vec<SlashCommand>>,
    skills: Option<Vec<SkillEntry>>,
    steered: HashSet<String>,
    image: Option<Vec<u8>>,
    partial_text: bool,
    composer: Vec<(String, String)>,
    suggestions: Vec<(String, Option<Suggestion>)>,
    models: Option<Vec<ModelOption>>,
    hidden: Vec<ModelKey>,
    search: Option<Vec<ThreadSearchHit>>,
    archived: Option<Vec<ThreadRow>>,
    statuses: HashMap<String, Vec<ThreadStatus>>,
    notifications: Vec<String>,
    usage: Option<UsageReport>,
    undone: HashMap<String, UndoOutcome>,
    turn_diffs: HashMap<String, TurnDiffOutcome>,
}

impl View {
    fn row(&self, thread: &str) -> Option<&ThreadRow> {
        self.threads.iter().find(|row| row.id == thread)
    }

    fn items(&self, thread: &str) -> &[Item] {
        self.transcripts.get(thread).map_or(&[], Vec::as_slice)
    }

    fn thread(&self, draft: &str) -> Option<String> {
        self.started.get(draft).cloned()
    }
}

struct Harness {
    studio: Arc<Studio>,
    signal: Arc<Signal>,
    view: View,
}

impl Harness {
    fn new(config: StudioConfig) -> anyhow::Result<Self> {
        let signal = Arc::new(Signal::default());
        let studio = Studio::new(config, Arc::clone(&signal) as Arc<dyn Waker>)?;
        Ok(Self { studio, signal, view: View::default() })
    }

    fn pump_until(&mut self, step: &str, done: impl Fn(&View) -> bool) -> anyhow::Result<()> {
        let deadline = Instant::now() + STEP_TIMEOUT;
        loop {
            for update in self.studio.tick() {
                self.apply(update)?;
            }
            if done(&self.view) {
                println!("ok   {step}");
                return Ok(());
            }
            let Some(left) = deadline.checked_duration_since(Instant::now()) else {
                bail!("timed out waiting for: {step}");
            };
            self.signal.wait(left.min(Duration::from_millis(500)));
        }
    }

    fn apply(&mut self, update: Update) -> anyhow::Result<()> {
        match update {
            Update::Connection { state } => {
                println!("     connection {state:?}");
                self.view.connection = Some(state);
            }
            Update::Projects { projects } => self.view.projects = projects,
            Update::Threads { threads } => {
                self.view.thread_updates += 1;
                for row in &threads {
                    let history = self.view.statuses.entry(row.id.clone()).or_default();
                    if history.last() != Some(&row.status) {
                        history.push(row.status);
                    }
                }
                self.view.threads = threads;
            }
            Update::ArchivedThreads { threads, .. } => self.view.archived = Some(threads),
            Update::ThreadSearch { hits, .. } => self.view.search = Some(hits),
            Update::ThreadStarted { draft, thread } => {
                println!("     started {draft} -> {thread}");
                self.view.started.insert(draft, thread);
            }
            Update::Transcript { thread, op } => self.transcript(&thread, op)?,
            Update::ComposerText { thread, text } => self.view.composer.push((thread, text)),
            Update::Suggestion { composer, suggestion } => self.view.suggestions.push((composer, suggestion)),
            Update::Models { models, hidden, .. } => {
                self.view.models = Some(models);
                self.view.hidden = hidden;
            }
            Update::Notification { thread, kind, title, body } => {
                println!("     notification {kind:?} {title}: {body}");
                self.view.notifications.push(format!("{kind:?}"));
                if kind == NotificationKind::TurnDone {
                    *self.view.done_by_thread.entry(thread).or_default() += 1;
                }
            }
            Update::Notice { level, text } => {
                println!("     notice {level:?}: {text}");
                self.view.notices.push(text);
            }
            Update::RequestFailed { request, message } => println!("     request {request} failed: {message}"),
            Update::Settings { settings } => self.view.settings = Some(settings),
            Update::Commands { commands, .. } => self.view.commands = Some(commands),
            Update::Skills { skills, .. } => self.view.skills = Some(skills),
            Update::Queue { thread, queued } => {
                if queued.iter().any(|message| message.steering) {
                    self.view.steered.insert(thread);
                }
            }
            Update::MessageImage { data, .. } => self.view.image = Some(data),
            Update::Usage { report, .. } => self.view.usage = Some(report),
            Update::TurnUndone { request, outcome, .. } => {
                println!("     undo {request}: {outcome:?}");
                self.view.undone.insert(request, outcome);
            }
            Update::TurnDiff { request, outcome, .. } => {
                self.view.turn_diffs.insert(request, outcome);
            }
            Update::Thread { .. }
            | Update::ComputerUse { .. }
            | Update::ComputerBar { .. }
            | Update::ComputerSwitch { .. }
            | Update::Subagents { .. }
            | Update::GitStatus { .. }
            | Update::Branches { .. }
            | Update::Diff { .. }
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
            | Update::DaemonDefault { .. }
            | Update::LocalDashboard { .. }
            | Update::Providers { .. }
            | Update::ProviderModels { .. }
            | Update::Keybindings { .. }
            | Update::RequestDone { .. }
            | Update::ProjectScripts { .. }
            | Update::ProjectSettings { .. }
            | Update::WorktreeSetup { .. }
            | Update::Kernel { .. }
            | Update::Daemon { .. } => {}
        }
        Ok(())
    }

    fn transcript(&mut self, thread: &str, op: TranscriptOp) -> anyhow::Result<()> {
        let items = self.view.transcripts.entry(thread.to_string()).or_default();
        let partial = match &op {
            TranscriptOp::Insert { item, .. } | TranscriptOp::Update { item, .. } => {
                matches!(&item.kind, ItemKind::Assistant { streaming: true, blocks, .. } if blocks.iter().any(|block| matches!(block, Block::Text { .. })))
            }
            TranscriptOp::Reset { .. } => false,
        };
        if partial {
            self.view.partial_text = true;
        }
        match op {
            TranscriptOp::Reset { items: fresh } => {
                *self.view.resets.entry(thread.to_string()).or_default() += 1;
                *items = fresh;
            }
            TranscriptOp::Insert { index, item } => {
                let index = usize::try_from(index)?;
                if index > items.len() {
                    bail!("insert at {index} past {} items", items.len());
                }
                items.insert(index, item);
            }
            TranscriptOp::Update { index, item } => {
                let index = usize::try_from(index)?;
                let Some(slot) = items.get_mut(index) else {
                    bail!("update at {index} past {} items", items.len());
                };
                if slot.id != item.id {
                    bail!("update at {index} changed item id {} to {}", slot.id, item.id);
                }
                *slot = item;
            }
        }
        Ok(())
    }
}

fn shape(items: &[Item]) -> Vec<(u64, Option<i64>, ItemKind)> {
    items.iter().map(|item| (item.turn, item.created_at, item.kind.clone())).collect()
}

fn answer_text(items: &[Item]) -> String {
    items
        .iter()
        .filter_map(|item| match &item.kind {
            ItemKind::Assistant { blocks, .. } => Some(blocks),
            ItemKind::User { .. }
            | ItemKind::Tool { .. }
            | ItemKind::TurnSummary { .. }
            | ItemKind::Notice { .. }
            | ItemKind::Compaction { .. }
            | ItemKind::RunReport { .. } => None,
        })
        .flatten()
        .filter_map(|block| match block {
            Block::Text { text } => Some(text.as_str()),
            Block::Thinking { .. } => None,
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn reply_to(items: &[Item], prompt: &str) -> String {
    let Some(start) =
        items.iter().rposition(|item| matches!(&item.kind, ItemKind::User { text, .. } if text.contains(prompt)))
    else {
        return String::new();
    };
    answer_text(&items[start + 1..])
}

fn finished_tool(items: &[Item]) -> bool {
    items.iter().any(|item| {
        matches!(&item.kind, ItemKind::Tool { state: ToolState::Succeeded, output, .. } if output.contains(MARK))
    })
}

fn turn_summary_before_answer(items: &[Item]) -> bool {
    let Some(summary) =
        items.iter().position(|item| matches!(item.kind, ItemKind::TurnSummary { tool_count, .. } if tool_count >= 1))
    else {
        return false;
    };
    items.get(summary + 1).is_some_and(
        |item| matches!(&item.kind, ItemKind::Assistant { blocks, .. } if blocks.iter().any(|block| matches!(block, Block::Text { text } if !text.trim().is_empty()))),
    )
}

fn turn_done(view: &View, thread: &str) -> bool {
    let items = view.items(thread);
    finished_tool(items) && turn_summary_before_answer(items)
}

fn file_holds(dir: &Path, name: &str, text: &str) -> anyhow::Result<()> {
    let path = dir.join(name);
    let content = std::fs::read_to_string(&path).with_context(|| format!("the tool call did not write {name}"))?;
    ensure!(content.trim() == text, "{} holds {content:?}, expected {text:?}", path.display());
    Ok(())
}

fn check_summary_covers_tools(items: &[Item]) -> anyhow::Result<()> {
    for item in items {
        let ItemKind::TurnSummary { turn, duration_ms, .. } = item.kind else { continue };
        for tool in items.iter().filter(|tool| tool.turn == turn) {
            if let ItemKind::Tool { started_at: Some(start), ended_at: Some(end), name, .. } = &tool.kind {
                let span = u64::try_from(end - start).unwrap_or(0);
                if duration_ms < span {
                    bail!("turn {turn} summary lasts {duration_ms} ms, shorter than its {name} tool ({span} ms)");
                }
            }
        }
    }
    Ok(())
}

fn idle(view: &View, thread: &str) -> bool {
    view.row(thread).is_some_and(|row| !matches!(row.status, ThreadStatus::Working))
}

fn prompt(text: &str) -> PromptDraft {
    PromptDraft { text: text.to_string(), images: Vec::new(), files: Vec::new() }
}

fn settings() -> ThreadSettings {
    real_model::thread_settings(WorktreeChoice::Local)
}

fn main() -> anyhow::Result<()> {
    let usage = "usage: smoke <eukhe> <scratch dir> | smoke --stop <socket>";
    let mut args = std::env::args_os().skip(1);
    let first = PathBuf::from(args.next().context(usage)?);
    if first.as_os_str() == "--stop" {
        return stop_daemon(&PathBuf::from(args.next().context(usage)?));
    }
    check_highlight()?;
    let daemon = first;
    let root = PathBuf::from(args.next().context(usage)?);
    let agent_dir = root.join("agent");
    let work = root.join("work");
    let data = root.join("data");
    std::fs::create_dir_all(&work)?;
    std::fs::create_dir_all(agent_dir.join("skills").join("smoke-skill"))?;
    let _credentials = real_model::install(&agent_dir)?;
    std::fs::create_dir_all(agent_dir.join("prompts"))?;
    std::fs::write(
        agent_dir.join("skills").join("smoke-skill").join("SKILL.md"),
        "---\nname: smoke-skill\ndescription: Answers the smoke check\n---\nSay smoke-skill-body.",
    )?;
    std::fs::write(
        agent_dir.join("prompts").join("smoke-template.md"),
        "---\ndescription: A smoke template\n---\nTemplate says $1",
    )?;
    git(&work, &["init", "-q", "-b", "main"])?;
    git(
        &work,
        &["-c", "user.name=Smoke", "-c", "user.email=smoke@example.com", "commit", "-q", "--allow-empty", "-m", "init"],
    )?;
    std::env::set_var("LOCAL_STUDIO_DATA_DIR", &data);
    std::fs::create_dir_all(&data)?;
    std::env::set_var("EUKHE_CODING_AGENT_DIR", &agent_dir);
    let temp = std::path::absolute(root.join("tmp"))?;
    std::fs::create_dir_all(&temp)?;
    std::env::set_var("TMPDIR", &temp);
    let socket = root.join("d.sock");
    let config = StudioConfig {
        socket_path: Some(socket.to_string_lossy().into_owned()),
        session_dir: Some(agent_dir.join("sessions").to_string_lossy().into_owned()),
        data_dir: None,
        controller_main: None,
        launch: Some(DaemonLaunch { program: daemon.to_string_lossy().into_owned() }),
    };
    let outcome = drive(&config, &work);
    let stopped = stop_daemon(&socket);
    outcome?;
    stopped?;
    println!("PASS core smoke");
    Ok(())
}

fn kind_of(segments: &[CodeSegment], text: &str) -> Option<SyntaxKind> {
    segments.iter().find(|segment| segment.text == text).map(|segment| segment.kind)
}

fn expect_kinds(label: &str, segments: &[CodeSegment], expected: &[(&str, SyntaxKind)]) -> anyhow::Result<()> {
    for (text, kind) in expected {
        let found = kind_of(segments, text);
        if found != Some(*kind) {
            bail!("{label}: {text:?} highlighted as {found:?}, expected {kind:?}");
        }
    }
    Ok(())
}

fn check_highlight() -> anyhow::Result<()> {
    let rust = "use std::fmt;\n// note\npub fn add(left: i32, name: &str) -> Option<String> {\n    let total = 42;\n    println!(\"sum {}\", total);\n    self.count += 1;\n    None\n}\n";
    let segments = highlight(rust.to_string(), Some("rs".to_string()), None);
    if segments.iter().map(|segment| segment.text.as_str()).collect::<String>() != rust {
        bail!("rust highlight does not cover the input");
    }
    expect_kinds(
        "rust",
        &segments,
        &[
            ("use", SyntaxKind::Keyword),
            ("// note\n", SyntaxKind::Comment),
            ("fn", SyntaxKind::Keyword),
            ("add", SyntaxKind::Function),
            ("left", SyntaxKind::Parameter),
            ("i32", SyntaxKind::Type),
            ("Option", SyntaxKind::Type),
            ("42", SyntaxKind::Number),
            ("println!", SyntaxKind::Function),
            ("\"sum ", SyntaxKind::String),
            ("self", SyntaxKind::Builtin),
            ("+=", SyntaxKind::Operator),
            ("{", SyntaxKind::Punctuation),
        ],
    )?;
    let typescript = "// greet\nexport interface User { name: string; age: number }\nconst greet = (user: User): string => `hi ${user.name}`;\nconsole.log(greet({ name: \"a\", age: 3 }), true);\n";
    let segments = highlight(typescript.to_string(), Some("ts".to_string()), None);
    expect_kinds(
        "typescript",
        &segments,
        &[
            ("// greet", SyntaxKind::Comment),
            ("export", SyntaxKind::Keyword),
            ("interface", SyntaxKind::Keyword),
            ("User", SyntaxKind::Type),
            ("name", SyntaxKind::Property),
            ("string", SyntaxKind::Type),
            ("greet", SyntaxKind::Function),
            ("user", SyntaxKind::Parameter),
            ("=>", SyntaxKind::Operator),
            ("\"a\"", SyntaxKind::String),
            ("3", SyntaxKind::Number),
            ("true", SyntaxKind::Constant),
        ],
    )?;
    let unknown = "frobnicate the widgets\n";
    let segments = highlight(unknown.to_string(), Some("zzz-unknown".to_string()), None);
    if segments != [CodeSegment { text: unknown.to_string(), kind: SyntaxKind::Plain }] {
        bail!("unknown language was not plain: {segments:?}");
    }
    let lines = highlight_lines(
        vec!["/* open".to_string(), "still */ let x = 1;".to_string()],
        None,
        Some("web/app.js".to_string()),
    );
    let continued = lines.get(1).and_then(|line| line.first()).map(|segment| (segment.text.as_str(), segment.kind));
    if continued != Some(("still */", SyntaxKind::Comment)) {
        bail!("highlight_lines lost the comment state: {lines:?}");
    }
    println!("ok   highlight: rust and typescript kinds, unknown language plain, line state carried");
    Ok(())
}

struct Ids {
    first: String,
    second: String,
    project: String,
    hidden: ModelKey,
    title: String,
}

const REWIND: &str = "Reply with only the word rewound.";
const IMAGE: &str = "What color fills this image? Reply with one word.";
const GUIDED: &str = "Reply with only the word guided.";
const FAN: &str = "Reply with only the word fan.";

fn drive(config: &StudioConfig, work: &Path) -> anyhow::Result<()> {
    newer_model(config)?;
    std::fs::write(model_path()?, "{ broken")?;
    let mut harness = Harness::new(config.clone())?;
    let outcome = first_run(&mut harness, work).and_then(|mut ids| curate(&mut harness, &mut ids).map(|()| ids));
    harness.studio.shutdown();
    let ids = outcome?;
    learned_only_typed_prose()?;
    seed_model()?;
    let mut restarted = Harness::new(config.clone())?;
    let outcome = second_run(&mut restarted, &ids);
    restarted.studio.shutdown();
    outcome
}

fn newer_model(config: &StudioConfig) -> anyhow::Result<()> {
    let path = model_path()?;
    let mut file = serde_json::json!({ "version": 2, "words": {} });
    let words = file["words"].as_object_mut().context("no words")?;
    for index in 0..=20_000 {
        words.insert(format!("filler{index}"), 1.into());
    }
    let written = serde_json::to_vec(&file)?;
    std::fs::write(&path, &written)?;
    let mut harness = Harness::new(config.clone())?;
    let outcome = newer_model_off(&mut harness);
    harness.studio.shutdown();
    outcome?;
    ensure!(std::fs::read(&path)? == written, "a model file of a newer version was rewritten");
    println!("ok   a model file of a newer version is reported once, left as it is, and autocomplete stays off");
    Ok(())
}

fn newer_model_off(harness: &mut Harness) -> anyhow::Result<()> {
    harness.pump_until("a newer autocomplete.json was reported", |view| {
        view.notices.iter().any(|notice| notice.contains("Autocomplete is off"))
    })?;
    ensure!(suggestion(harness, "fill")?.is_none(), "autocomplete suggested from a model file of a newer version");
    let told = harness.view.notices.iter().filter(|notice| notice.contains("Autocomplete")).count();
    ensure!(told == 1, "a newer autocomplete.json was reported {told} times, not once: {:?}", harness.view.notices);
    Ok(())
}

fn first_run(harness: &mut Harness, work: &Path) -> anyhow::Result<Ids> {
    let studio = Arc::clone(&harness.studio);
    harness.pump_until("daemon launched and connected", |view| matches!(view.connection, Some(Connection::Ready)))?;
    studio.add_project(work.to_string_lossy().into_owned());
    harness.pump_until("project added", |view| view.projects.len() == 1)?;
    let project = harness.view.projects[0].id.clone();
    harness.pump_until("a broken autocomplete.json was reported and set aside", |view| {
        view.notices.iter().any(|notice| notice.contains("Autocomplete starts over"))
    })?;
    ensure!(suggestion(harness, TYPED)?.is_none(), "autocomplete suggested before it learned anything");
    println!("ok   autocomplete suggests nothing before any prompt was sent");
    studio.start_thread("draft-1".to_string(), Some(project.clone()), prompt(&first_prompt()), settings());
    harness.pump_until("first thread started", |view| view.thread("draft-1").is_some())?;
    let first = harness.view.thread("draft-1").context("no first thread")?;
    studio.select_thread(Some(first.clone()));
    studio.start_thread(
        "draft-2".to_string(),
        Some(project.clone()),
        prompt(&bash_prompt("echo smoke-ok > again.txt && cat again.txt")),
        settings(),
    );
    harness.pump_until("second thread started while the first runs", |view| {
        view.thread("draft-2").is_some()
            && view
                .statuses
                .get(&first)
                .is_some_and(|history| history.iter().any(|status| matches!(status, ThreadStatus::Working)))
    })?;
    let second = harness.view.thread("draft-2").context("no second thread")?;
    harness.pump_until("focused turn streamed a real tool card, a turn summary and the reply", |view| {
        turn_done(view, &first) && idle(view, &first)
    })?;
    harness.pump_until("background thread finished as Done", |view| {
        view.row(&second).is_some_and(|row| row.status == ThreadStatus::Done && row.unread)
    })?;
    for item in harness.view.items(&first) {
        println!("     item {:?}", item.kind);
    }
    file_holds(work, "smoke.txt", MARK)?;
    file_holds(work, "again.txt", MARK)?;
    println!("ok   both real bash calls ran unasked and wrote their files");
    check_summary_covers_tools(harness.view.items(&first))?;
    println!("ok   turn summary covers every tool span of its turn");
    let rows = harness.view.threads.clone();
    for id in [&first, &second] {
        let row = rows.iter().find(|row| &row.id == id).context("thread row missing")?;
        println!(
            "     row {} {:?} {:?} project={:?} title={:?} history={:?}",
            row.id,
            row.shelf,
            row.status,
            row.project,
            row.title,
            harness.view.statuses.get(id)
        );
        if row.project.as_deref() != Some(project.as_str()) || row.shelf != Shelf::Active {
            bail!("thread {id} is not an Active row of the project: {row:?}");
        }
    }
    let first_history = harness.view.statuses.get(&first).cloned().unwrap_or_default();
    if !first_history.contains(&ThreadStatus::Working) {
        bail!("the first thread never showed Working: {first_history:?}");
    }
    println!("ok   inbox rows carry project, shelf and Working -> Done/Idle transitions");
    learned(harness, "after the prompts were sent")?;
    run_report(harness, work, &first)?;
    let live = shape(harness.view.items(&first));
    studio.select_thread(Some(second.clone()));
    harness.pump_until("second thread focused", |view| view.resets.get(&second).is_some_and(|count| *count >= 1))?;
    if !turn_done(&harness.view, &second) {
        bail!("the background thread's transcript lacks its turn: {:#?}", harness.view.items(&second));
    }
    check_summary_covers_tools(harness.view.items(&second))?;
    let before = harness.view.resets.get(&first).copied().unwrap_or(0);
    studio.select_thread(Some(first.clone()));
    harness.pump_until("first thread reopened", |view| view.resets.get(&first).copied().unwrap_or(0) > before)?;
    harness.pump_until("user entries resolved", |view| {
        view.items(&first).iter().any(|item| matches!(&item.kind, ItemKind::User { entry: Some(_), .. }))
    })?;
    let reopened = shape(harness.view.items(&first));
    if reopened != live {
        bail!("reopened transcript differs from the live fold:\nlive {live:#?}\nreopened {reopened:#?}");
    }
    println!("ok   reopened transcript equals the live fold ({} items)", live.len());
    let hidden = catalog(harness)?;
    Ok(Ids { first, second, project, hidden, title: String::new() })
}

fn report_at(items: &[Item]) -> Option<usize> {
    items.iter().position(|item| matches!(item.kind, ItemKind::RunReport { .. }))
}

fn offered(items: &[Item]) -> Vec<u64> {
    items
        .iter()
        .filter(|item| matches!(item.kind, ItemKind::TurnSummary { newest: true, .. }))
        .map(|item| item.turn)
        .collect()
}

fn turn_diff(harness: &mut Harness, request: &str, thread: &str) -> anyhow::Result<Vec<(String, Vec<String>)>> {
    harness.studio.turn_diff(request.to_string(), thread.to_string());
    harness.pump_until(&format!("turn diff {request} answered"), |view| view.turn_diffs.contains_key(request))?;
    match harness.view.turn_diffs.get(request) {
        Some(TurnDiffOutcome::Changes { files, .. }) => Ok(files
            .iter()
            .map(|file| {
                let added = file
                    .hunks
                    .iter()
                    .flat_map(|hunk| &hunk.lines)
                    .filter(|line| line.kind == DiffLineKind::Added)
                    .map(|line| line.text.clone())
                    .collect();
                (file.path.clone(), added)
            })
            .collect()),
        other => bail!("turn diff {request} answered {other:?}"),
    }
}

fn file(path: &str, added: &str) -> (String, Vec<String>) {
    (path.to_string(), vec![added.to_string()])
}

fn undo(harness: &mut Harness, request: &str, thread: &str) -> anyhow::Result<UndoOutcome> {
    harness.studio.undo_turn(request.to_string(), thread.to_string());
    harness.pump_until(&format!("undo {request} answered"), |view| view.undone.contains_key(request))?;
    harness.view.undone.get(request).cloned().context("no undo outcome")
}

fn run_report(harness: &mut Harness, work: &Path, thread: &str) -> anyhow::Result<()> {
    let outside = std::path::absolute(work)?.parent().context("the project has no parent")?.join("outside");
    std::fs::create_dir_all(&outside)?;
    let command = format!("echo {UNDONE} > undo.txt && echo {KEPT} > ../outside/kept.txt");
    let before = harness.view.items(thread).to_vec();
    ensure!(report_at(&before).is_none(), "a turn that only wrote inside the project got a run report: {before:#?}");
    let inside = offered(&before);
    ensure!(
        inside.len() == 1,
        "a turn that only wrote inside the project does not offer Undo and Diff on its summary: {inside:?}"
    );
    harness.studio.send("send-report".to_string(), thread.to_string(), prompt(&bash_prompt(&command)), Delivery::Queue);
    harness.pump_until("a run report arrived for the turn that wrote outside the project", |view| {
        report_at(view.items(thread)).is_some() && idle(view, thread)
    })?;
    file_holds(work, "undo.txt", UNDONE)?;
    file_holds(&outside, "kept.txt", KEPT)?;
    let items = harness.view.items(thread);
    let at = report_at(items).context("no run report")?;
    let user = items
        .iter()
        .rposition(|item| matches!(&item.kind, ItemKind::User { text, .. } if text.contains(&command)))
        .context("the prompt is missing")?;
    let reply = items
        .iter()
        .rposition(|item| matches!(&item.kind, ItemKind::Assistant { blocks, .. } if blocks.iter().any(|block| matches!(block, Block::Text { text } if !text.trim().is_empty()))))
        .context("the turn has no reply")?;
    let ItemKind::RunReport { ran, unknown, text } = &items[at].kind else { bail!("no run report") };
    println!("     report {ran:?} {unknown:?} {text:?}");
    let listed = ran.clone();
    let ids: BTreeSet<&str> = listed.iter().map(|line| line.id.as_str()).collect();
    ensure!(
        !listed.is_empty()
            && listed.iter().all(|line| line.what.contains("kept.txt") && !line.what.contains("undo.txt"))
            && ids.len() == listed.len()
            && text.contains("kept.txt")
            && unknown.is_empty(),
        "the run report does not list the write outside the project, each time it ran and nothing else: {ran:?} {unknown:?} {text:?}"
    );
    ensure!(
        user < reply && reply < at && at == items.len() - 1 && items[at].turn == items[user].turn,
        "the run report is not the last row of its turn, after the reply: user {user} reply {reply} report {at}"
    );
    println!(
        "ok   the run report lists only the write outside the project ({} time(s)), after its turn's reply",
        listed.len()
    );
    let newest = offered(items);
    ensure!(
        newest == [items[user].turn] && newest != inside,
        "Undo and Diff are not offered on the newest prompt's turn alone: {newest:?}, before the prompt {inside:?}"
    );
    println!("ok   Undo and Diff moved from the turn before to the newest prompt's turn");
    std::fs::write(work.join("mine.txt"), format!("{MINE}\n"))?;
    let changed = turn_diff(harness, "diff-1", thread)?;
    ensure!(
        changed == [file("mine.txt", MINE), file("undo.txt", UNDONE)],
        "the turn diff is not exactly what changed in the project since the prompt started: {changed:?}"
    );
    println!("ok   the turn diff is the turn's file plus a file written by hand since, and nothing older");
    let UndoOutcome::Restored { paths, left, not_undone, .. } = undo(harness, "undo-1", thread)? else {
        bail!("the first undo restored nothing");
    };
    ensure!(paths == ["mine.txt", "undo.txt"] && left == 1, "the first undo took back {paths:?} with {left} left");
    ensure!(
        !work.join("undo.txt").exists() && !work.join("mine.txt").exists(),
        "undo left undo.txt or mine.txt on disk"
    );
    file_holds(work, "smoke.txt", MARK)?;
    file_holds(work, "again.txt", MARK)?;
    file_holds(&outside, "kept.txt", KEPT)?;
    ensure!(
        not_undone == listed,
        "the undo does not name exactly the steps the run report listed as the ones it cannot take back: {not_undone:?}, report {listed:?}"
    );
    ensure!(report_at(harness.view.items(thread)) == Some(at), "the run report left the transcript after the undo");
    println!("ok   undo took back exactly what the diff showed, the hand-written file included, kept the turn before and named the step it cannot undo");
    let earlier = turn_diff(harness, "diff-2", thread)?;
    ensure!(
        earlier == [file("again.txt", MARK), file("smoke.txt", MARK)],
        "after the undo the turn diff is not the project since the prompt before: {earlier:?}"
    );
    let UndoOutcome::Restored { paths, left, .. } = undo(harness, "undo-2", thread)? else {
        bail!("the second undo restored nothing");
    };
    ensure!(
        paths == ["again.txt", "smoke.txt"]
            && left == 0
            && !work.join("smoke.txt").exists()
            && !work.join("again.txt").exists(),
        "the second undo took back {paths:?} with {left} left"
    );
    println!("ok   the second undo took back the whole project since the prompt before: its own smoke.txt and again.txt, which the other thread wrote meanwhile");
    let last = undo(harness, "undo-3", thread)?;
    ensure!(last == UndoOutcome::NothingToUndo, "an undo with no turn left answered {last:?}");
    println!("ok   the undo after the last answered nothing to undo");
    Ok(())
}

fn catalog(harness: &mut Harness) -> anyhow::Result<ModelKey> {
    harness.studio.load_models();
    harness.pump_until("model catalog loaded", |view| view.models.is_some())?;
    let models = harness.view.models.clone().unwrap_or_default();
    println!(
        "     {} models from {:?}",
        models.len(),
        models.iter().map(|model| &model.provider).collect::<BTreeSet<_>>()
    );
    ensure!(
        models
            .iter()
            .any(|model| model.provider == real_model::PROVIDER && model.id == real_model::MODEL && model.configured),
        "{}/{} is not a configured model in the catalog",
        real_model::PROVIDER,
        real_model::MODEL
    );
    let other = models
        .iter()
        .find(|model| model.id != real_model::MODEL)
        .context("the catalog has no model besides the real one")?;
    Ok(ModelKey { provider: other.provider.clone(), model: other.id.clone() })
}

fn round_two(harness: &mut Harness, ids: &Ids) -> anyhow::Result<()> {
    let studio = Arc::clone(&harness.studio);
    let (first, second) = (ids.first.clone(), ids.second.clone());
    studio.search_threads("search-1".to_string(), MARK.to_uppercase(), 10);
    harness.pump_until("thread content search found both threads", |view| {
        view.search.as_ref().is_some_and(|hits| {
            [&first, &second].iter().all(|id| {
                hits.iter()
                    .any(|hit| &hit.thread == *id && hit.snippet.to_lowercase().contains(MARK) && hit.project.is_some())
            })
        })
    })?;
    studio.search_threads("search-2".to_string(), "no such words anywhere".to_string(), 10);
    harness.pump_until("search without a match is empty", |view| view.search.as_ref().is_some_and(Vec::is_empty))?;
    studio.set_pinned(first.clone(), true);
    studio.set_pinned(second.clone(), true);
    harness.pump_until("both pinned in pin order", |view| pinned_order(view) == [first.clone(), second.clone()])?;
    studio.reorder_pinned(vec![second.clone(), first.clone()]);
    harness.pump_until("pinned reordered", |view| pinned_order(view) == [second.clone(), first.clone()])?;
    studio.set_pinned(second.clone(), false);
    studio.set_auto_settle(first.clone(), false);
    harness.pump_until("auto-settle opt-out shows on the row", |view| {
        view.row(&first).is_some_and(|row| !row.auto_settle) && view.row(&second).is_some_and(|row| row.auto_settle)
    })?;
    studio.set_hidden_model(ids.hidden.provider.clone(), ids.hidden.model.clone(), true);
    harness.pump_until("hidden model listed", |view| view.hidden.contains(&ids.hidden))?;
    Ok(())
}

fn pinned_order(view: &View) -> Vec<String> {
    view.threads.iter().filter(|row| row.shelf == Shelf::Pinned).map(|row| row.id.clone()).collect()
}

fn curate(harness: &mut Harness, ids: &mut Ids) -> anyhow::Result<()> {
    let studio = Arc::clone(&harness.studio);
    let first = ids.first.clone();
    let second = ids.second.clone();
    round_two(harness, ids)?;
    studio.set_pinned(first.clone(), true);
    studio.rename_thread(first.clone(), RENAMED.to_string());
    studio.set_settled(second.clone(), true);
    harness.pump_until("pin, rename and settle applied", |view| {
        view.row(&first).is_some_and(|row| row.pinned && row.shelf == Shelf::Pinned && row.title == RENAMED)
            && view.row(&second).is_some_and(|row| row.shelf == Shelf::Settled)
    })?;
    studio.set_archived(second.clone(), true);
    harness.pump_until("archived thread left the inbox", |view| view.row(&second).is_none())?;
    studio.list_archived("archive-1".to_string());
    harness.pump_until("archive lists the thread", |view| {
        view.archived.as_ref().is_some_and(|rows| rows.iter().any(|row| row.id == second && row.archived))
    })?;
    let entry = harness
        .view
        .items(&first)
        .iter()
        .find_map(|item| match &item.kind {
            ItemKind::User { entry, .. } => entry.clone(),
            ItemKind::Assistant { .. }
            | ItemKind::Tool { .. }
            | ItemKind::TurnSummary { .. }
            | ItemKind::Notice { .. }
            | ItemKind::Compaction { .. }
            | ItemKind::RunReport { .. } => None,
        })
        .context("the user message has no entry id")?;
    studio.edit_from_here(first.clone(), entry);
    let original = first_prompt();
    harness.pump_until("edit from here rewound and filled the composer", |view| {
        view.composer.iter().any(|(thread, text)| thread == &first && *text == original)
            && view.items(&first).is_empty()
    })?;
    studio.send("send-rewind".to_string(), first.clone(), prompt(REWIND), Delivery::Queue);
    harness.pump_until("rewound thread answered the new prompt", |view| {
        !reply_to(view.items(&first), REWIND).trim().is_empty() && idle(view, &first)
    })?;
    let texts = user_texts(&harness.view, &first);
    ensure!(texts == [REWIND], "the rewound thread still carries the old prompt: {texts:?}");
    println!("ok   the rewound thread holds only the new prompt and its answer");
    studio.regenerate_title(first.clone());
    harness.pump_until("title regenerated by a model side question", |view| {
        view.row(&first).is_some_and(|row| row.title != RENAMED && !row.title.trim().is_empty())
    })?;
    ids.title = harness.view.row(&first).map(|row| row.title.clone()).unwrap_or_default();
    println!("     generated title {:?}", ids.title);
    println!("     {} Threads updates, notifications {:?}", harness.view.thread_updates, harness.view.notifications);
    round_four(harness, ids)
}

fn round_four(harness: &mut Harness, ids: &Ids) -> anyhow::Result<()> {
    round_four_resources(harness, ids)?;
    round_four_settings(harness, ids)?;
    round_four_sessions(harness, ids)
}

fn user_texts(view: &View, thread: &str) -> Vec<String> {
    view.items(thread)
        .iter()
        .filter_map(|item| match &item.kind {
            ItemKind::User { text, .. } => Some(text.clone()),
            ItemKind::Assistant { .. }
            | ItemKind::Tool { .. }
            | ItemKind::TurnSummary { .. }
            | ItemKind::Notice { .. }
            | ItemKind::Compaction { .. }
            | ItemKind::RunReport { .. } => None,
        })
        .collect()
}

fn round_four_resources(harness: &mut Harness, ids: &Ids) -> anyhow::Result<()> {
    let studio = Arc::clone(&harness.studio);
    let first = ids.first.clone();
    studio.list_skills("skills-1".to_string(), Some(ids.project.clone()));
    harness.pump_until("skills listed with their source", |view| {
        view.skills.as_ref().is_some_and(|skills| {
            skills.iter().any(|skill| skill.name == "smoke-skill" && skill.source == SkillSource::Personal)
        })
    })?;
    studio.list_commands("commands-1".to_string(), Some(ids.project.clone()));
    harness.pump_until("commands listed by kind", |view| {
        view.commands.as_ref().is_some_and(|commands| {
            [
                ("skill:smoke-skill", CommandKind::Skill),
                ("smoke-template", CommandKind::Template),
                ("compact", CommandKind::Command),
                ("guide", CommandKind::Command),
            ]
            .iter()
            .all(|(name, kind)| commands.iter().any(|command| command.name == *name && command.kind == *kind))
        })
    })?;
    studio.send("send-skill".to_string(), first.clone(), prompt("/skill:smoke-skill please"), Delivery::Queue);
    harness.pump_until("skill command expanded before sending and answered", |view| {
        user_texts(view, &first).iter().any(|text| {
            text.contains("<skill name=\"smoke-skill\"")
                && text.contains("smoke-skill-body")
                && text.ends_with("please")
        }) && !reply_to(view.items(&first), "smoke-skill-body").trim().is_empty()
            && idle(view, &first)
    })?;
    studio.send("send-template".to_string(), first.clone(), prompt("/smoke-template hello"), Delivery::Queue);
    harness.pump_until("prompt template expanded with its argument and answered", |view| {
        user_texts(view, &first).iter().any(|text| text == "Template says hello")
            && !reply_to(view.items(&first), "Template says hello").trim().is_empty()
            && idle(view, &first)
    })?;
    set_autocomplete(harness, false)?;
    studio.send("send-guide".to_string(), first.clone(), prompt(&format!("/guide {GUIDED}")), Delivery::Queue);
    harness.pump_until("guide command expanded to docs/guide.md before sending and answered", |view| {
        user_texts(view, &first).iter().any(|text| {
            text.starts_with("<skill name=\"guide\" location=\"docs/guide.md\">")
                && text.contains(local_studio_core::GUIDE.trim())
                && text.ends_with(GUIDED)
        }) && !reply_to(view.items(&first), GUIDED).trim().is_empty()
            && idle(view, &first)
    })?;
    let mut png = Vec::new();
    image::RgbaImage::from_pixel(640, 320, image::Rgba([40, 90, 200, 255]))
        .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)?;
    studio.send(
        "send-image".to_string(),
        first.clone(),
        PromptDraft {
            text: IMAGE.to_string(),
            images: vec![ImageAttachment { mime_type: "image/png".to_string(), data: png.clone() }],
            files: Vec::new(),
        },
        Delivery::Queue,
    );
    harness.pump_until("user image carried as a downscaled thumbnail and answered", |view| {
        view.items(&first).iter().any(|item| matches!(&item.kind, ItemKind::User { thumbnails, entry: Some(_), .. } if thumbnails.len() == 1 && thumbnails[0].width == 512 && thumbnails[0].height == 256))
            && !reply_to(view.items(&first), IMAGE).trim().is_empty()
            && idle(view, &first)
    })?;
    set_autocomplete(harness, true)?;
    for text in [TOKENS.to_string(), pasted()] {
        studio.send("send-hygiene".to_string(), first.clone(), prompt(&text), Delivery::Queue);
        harness.pump_until("a prompt with code-shaped tokens answered", |view| {
            !reply_to(view.items(&first), &text).trim().is_empty() && idle(view, &first)
        })?;
    }
    let seen = reply_to(harness.view.items(&first), IMAGE);
    ensure!(seen.to_lowercase().contains("blue"), "the model did not see the blue image: {seen:?}");
    println!("ok   the model saw the attached image ({})", seen.trim());
    let entry = harness
        .view
        .items(&first)
        .iter()
        .rev()
        .find_map(|item| match &item.kind {
            ItemKind::User { thumbnails, entry, .. } if !thumbnails.is_empty() => entry.clone(),
            ItemKind::User { .. }
            | ItemKind::Assistant { .. }
            | ItemKind::Tool { .. }
            | ItemKind::TurnSummary { .. }
            | ItemKind::Notice { .. }
            | ItemKind::Compaction { .. }
            | ItemKind::RunReport { .. } => None,
        })
        .context("the image message has no entry")?;
    studio.load_message_image("image-1".to_string(), first.clone(), entry, 0);
    harness.pump_until("full image loaded on demand", |view| view.image.as_ref() == Some(&png))?;
    Ok(())
}

fn round_four_settings(harness: &mut Harness, ids: &Ids) -> anyhow::Result<()> {
    let studio = Arc::clone(&harness.studio);
    let first = ids.first.clone();
    let mut settings = harness.view.settings.clone().context("no settings update")?;
    settings.follow_up_behavior = FollowUpBehavior::Steer;
    settings.response_streaming = ResponseStreaming::Turn;
    studio.update_settings(settings);
    harness.pump_until("settings applied", |view| {
        view.settings.as_ref().is_some_and(|settings| {
            settings.follow_up_behavior == FollowUpBehavior::Steer
                && settings.response_streaming == ResponseStreaming::Turn
        })
    })?;
    harness.view.partial_text = false;
    let slow = bash_prompt("sleep 8 && echo slept");
    studio.send("send-slow".to_string(), first.clone(), prompt(&slow), Delivery::Queue);
    harness.pump_until("slow run started", |view| {
        view.row(&first).is_some_and(|row| row.status == ThreadStatus::Working)
    })?;
    studio.send("send-steer".to_string(), first.clone(), prompt(STEER), Delivery::Default);
    harness.pump_until("default delivery followed the steer setting", |view| view.steered.contains(&first))?;
    let busy = undo(harness, "undo-busy", &first)?;
    ensure!(busy == UndoOutcome::RunInProgress, "an undo during a run answered {busy:?}");
    harness.pump_until("steered run finished", |view| {
        !reply_to(view.items(&first), STEER).trim().is_empty() && idle(view, &first)
    })?;
    let items = harness.view.items(&first);
    let user_at = |needle: &str| {
        items.iter().rposition(|item| matches!(&item.kind, ItemKind::User { text, .. } if text.contains(needle)))
    };
    let (Some(slow_at), Some(steer_at)) = (user_at(&slow), user_at(STEER)) else {
        bail!("the slow prompt or the steer is missing from the transcript");
    };
    ensure!(slow_at < steer_at, "the steer landed before the prompt it steers");
    let reply = reply_to(items, STEER);
    ensure!(reply.to_lowercase().contains("steered"), "the model never received the steer: {reply:?}");
    println!("ok   the steer landed after its prompt and reached the model ({})", reply.trim());
    if harness.view.partial_text {
        bail!("turn streaming showed partial assistant text");
    }
    println!("ok   turn streaming hid partial assistant text");
    Ok(())
}

fn round_four_sessions(harness: &mut Harness, ids: &Ids) -> anyhow::Result<()> {
    let studio = Arc::clone(&harness.studio);
    studio.restart_thread(ids.first.clone());
    harness.pump_until("agent session restarted", |view| {
        view.notices.iter().any(|notice| notice == "The agent session restarted.") && view.row(&ids.first).is_some()
    })?;
    let fan = ModelKey { provider: real_model::PROVIDER.to_string(), model: real_model::MODEL.to_string() };
    studio.start_threads(
        "draft-fan".to_string(),
        Some(ids.project.clone()),
        prompt(FAN),
        settings(),
        vec![fan.clone(), fan],
    );
    harness.pump_until("fan-out threads answered in their own worktrees", |view| {
        let (Some(left), Some(right)) = (view.thread("draft-fan"), view.thread("draft-fan#1")) else { return false };
        let (Some(left), Some(right)) = (view.row(&left), view.row(&right)) else { return false };
        left.fan_out.is_some()
            && left.fan_out == right.fan_out
            && left.worktree.is_some()
            && right.worktree.is_some()
            && left.worktree != right.worktree
            && left.branch != right.branch
            && view.done_by_thread.get(&left.id) == Some(&1)
            && view.done_by_thread.get(&right.id) == Some(&1)
    })?;
    Ok(())
}

fn git(dir: &Path, args: &[&str]) -> anyhow::Result<()> {
    let status = std::process::Command::new("git").args(args).current_dir(dir).status()?;
    if !status.success() {
        bail!("git {args:?} failed");
    }
    Ok(())
}

fn suggestion(harness: &mut Harness, before: &str) -> anyhow::Result<Option<Suggestion>> {
    harness.view.suggestions.clear();
    harness.studio.suggest(COMPOSER.to_string(), before.to_string(), String::new());
    harness.pump_until(&format!("autocomplete answered {before:?}"), |view| !view.suggestions.is_empty())?;
    let (composer, answer) = harness.view.suggestions.remove(0);
    ensure!(composer == COMPOSER, "autocomplete answered another composer: {composer}");
    ensure!(
        answer.as_ref().is_none_or(|answer| answer.before == before),
        "autocomplete answered {before:?} with a suggestion for other text: {answer:?}"
    );
    Ok(answer)
}

fn learned(harness: &mut Harness, when: &str) -> anyhow::Result<Suggestion> {
    let answer = suggestion(harness, TYPED)?.with_context(|| format!("autocomplete suggested nothing {when}"))?;
    ensure!(answer.text.starts_with("rd"), "autocomplete did not complete the learned word {when}: {answer:?}");
    println!("ok   autocomplete completes {TYPED:?} with {:?} {when}", answer.text);
    Ok(answer)
}

fn no_stale_suggestion(harness: &mut Harness, learned: &Suggestion) -> anyhow::Result<()> {
    let typed = format!("{TYPED}{}", &learned.text[..1]);
    ensure!(
        local_studio_core::ghost_text(learned.clone(), typed, String::new()).as_deref() == Some(&learned.text[1..]),
        "typing the next letter of the ghost did not keep the rest of it"
    );
    ensure!(
        local_studio_core::ghost_text(learned.clone(), TYPED.to_string(), "x".to_string()).is_none(),
        "a ghost showed with text after the caret"
    );
    harness.view.suggestions.clear();
    harness.studio.suggest(COMPOSER.to_string(), TYPED.to_string(), String::new());
    harness.studio.suggest(COMPOSER.to_string(), ASTRAY.to_string(), String::new());
    harness.pump_until("autocomplete answered the newest text last", |view| {
        view.suggestions.last().is_some_and(|(_, answer)| answer.is_none())
    })?;
    for (_, answer) in &harness.view.suggestions {
        let Some(answer) = answer else { continue };
        ensure!(answer.before == TYPED, "a suggestion came for text never asked about: {answer:?}");
        ensure!(
            local_studio_core::ghost_text(answer.clone(), ASTRAY.to_string(), String::new()).is_none(),
            "a suggestion for older text would show as a ghost on newer text: {answer:?}"
        );
    }
    println!("ok   no suggestion for older text shows on newer text");
    Ok(())
}

fn set_autocomplete(harness: &mut Harness, on: bool) -> anyhow::Result<()> {
    let mut settings = harness.view.settings.clone().context("no settings update")?;
    settings.autocomplete = on;
    harness.studio.update_settings(settings);
    let step = if on { "autocomplete turned on" } else { "autocomplete turned off" };
    harness.pump_until(step, |view| view.settings.as_ref().is_some_and(|settings| settings.autocomplete == on))
}

fn autocomplete_switch(harness: &mut Harness) -> anyhow::Result<()> {
    set_autocomplete(harness, false)?;
    ensure!(suggestion(harness, TYPED)?.is_none(), "autocomplete suggested while turned off");
    set_autocomplete(harness, true)?;
    println!("ok   autocomplete suggests nothing while its switch is off");
    Ok(())
}

fn pasted() -> String {
    let mut text = vec!["pasteline pasteline"; 45].join("\n");
    text.push_str("\nReply with only the word ok.");
    text
}

fn model_path() -> anyhow::Result<PathBuf> {
    let data = std::env::var_os("LOCAL_STUDIO_DATA_DIR").context("LOCAL_STUDIO_DATA_DIR is not set")?;
    Ok(Path::new(&data).join(AUTOCOMPLETE_FILE))
}

fn seed_model() -> anyhow::Result<()> {
    let path = model_path()?;
    let mut file: serde_json::Value = serde_json::from_slice(&std::fs::read(&path)?)?;
    let words = file["words"].as_object_mut().context("autocomplete.json holds no words")?;
    for (word, count) in SEEDED {
        words.insert(word.to_string(), count.into());
    }
    for index in 0..FILLERS {
        words.insert(format!("filler{index}"), 1.into());
    }
    std::fs::write(&path, serde_json::to_vec(&file)?)?;
    println!("     autocomplete.json seeded with {} entries", words_len(&file));
    Ok(())
}

fn words_len(file: &serde_json::Value) -> usize {
    file["words"].as_object().map_or(0, serde_json::Map::len)
}

fn entries(file: &serde_json::Value) -> usize {
    let nested = |key: &str| {
        file[key]
            .as_object()
            .map_or(0, |maps| maps.values().filter_map(|map| map.as_object()).map(serde_json::Map::len).sum())
    };
    words_len(file) + nested("pairs") + nested("triples")
}

fn inode() -> anyhow::Result<u64> {
    use std::os::unix::fs::MetadataExt;
    Ok(std::fs::metadata(model_path()?)?.ino())
}

fn no_temp_files() -> anyhow::Result<()> {
    let dir = model_path()?.parent().context("no data dir")?.to_path_buf();
    for entry in std::fs::read_dir(dir)? {
        let name = entry?.file_name().to_string_lossy().into_owned();
        ensure!(
            !(name.contains(AUTOCOMPLETE_FILE)
                && Path::new(&name).extension().is_some_and(|extension| extension == "tmp")),
            "a temporary model file was left: {name}"
        );
    }
    Ok(())
}

fn bounded() -> anyhow::Result<()> {
    let file = learned_file()?;
    let count = entries(&file);
    ensure!(count <= 20_000, "autocomplete.json holds {count} entries after the restart, over 20 000");
    let words = file["words"].as_object().context("autocomplete.json holds no words")?;
    ensure!(!words.keys().any(|word| word.starts_with("filler")), "words seen once survived the bound");
    let halved: Vec<Option<u64>> =
        SEEDED.iter().map(|(word, _)| words.get(*word).and_then(serde_json::Value::as_u64)).collect();
    let expected: Vec<Option<u64>> = SEEDED.iter().map(|(_, count)| Some(count / 2)).collect();
    ensure!(halved == expected, "the bound did not halve every count once: {halved:?}, expected {expected:?}");
    println!("ok   a model over 20 000 entries was halved once on load: {count} entries, no word seen once left");
    Ok(())
}

fn refusal_halves(harness: &mut Harness) -> anyhow::Result<()> {
    let shown = suggestion(harness, "Alph")?.context("no ghost for the seeded words")?;
    ensure!(shown.text == "aone", "the seeded words gave {:?}, expected the heaviest, alphaone", shown.text);
    let before = inode()?;
    ensure!(suggestion(harness, "Alphx")?.is_none(), "a ghost showed for a word nobody sent");
    ensure!(inode()? != before, "the refusal was written into the old file, not a new one renamed over it");
    no_temp_files()?;
    let after = suggestion(harness, "Alph")?;
    ensure!(
        after.is_none(),
        "after one refusal of alphaone (16 to 8 against 7 and 2) the ghost should go, got {after:?}"
    );
    println!(
        "ok   one refusal halves a word's weight: 16 + 7 + 2 showed alphaone, 8 + 7 + 2 shows nothing; saved by rename"
    );
    Ok(())
}

fn learned_file() -> anyhow::Result<serde_json::Value> {
    let data = std::env::var_os("LOCAL_STUDIO_DATA_DIR").context("LOCAL_STUDIO_DATA_DIR is not set")?;
    let bytes = std::fs::read(Path::new(&data).join(AUTOCOMPLETE_FILE))?;
    Ok(serde_json::from_slice(&bytes)?)
}

fn refusals(file: &serde_json::Value) -> Option<u64> {
    file["refused"]["word"].as_u64()
}

fn feedback(harness: &mut Harness) -> anyhow::Result<()> {
    suggestion(harness, TYPED)?.context("no ghost to type past")?;
    ensure!(suggestion(harness, &format!("{TYPED}x"))?.is_none(), "a ghost showed for a word nobody sent");
    let refused = refusals(&learned_file()?);
    ensure!(refused == Some(1), "typing past the ghost was not saved as one refusal: {refused:?}");
    let again = suggestion(harness, TYPED)?.context("the refused word was no longer offered")?;
    harness.studio.accept_suggestion(COMPOSER.to_string());
    suggestion(harness, &format!("{TYPED}{}", again.text))?;
    let refused = refusals(&learned_file()?);
    ensure!(refused.is_none(), "accepting the ghost left its refusal: {refused:?}");
    println!("ok   typing past a ghost is saved as a refusal and Tab clears it");
    Ok(())
}

fn learned_only_typed_prose() -> anyhow::Result<()> {
    let file = learned_file()?;
    let words = file["words"].as_object().context("autocomplete.json holds no words")?;
    ensure!(words.contains_key("word"), "autocomplete.json lost the learned word: {file}");
    let fan = words.get("fan").and_then(serde_json::Value::as_u64);
    ensure!(fan == Some(1), "a prompt fanned out to two models was not learned exactly once: fan counted {fan:?}");
    for kept in ["ignore", "these"] {
        ensure!(
            words.contains_key(kept),
            "autocomplete did not learn {kept:?} from the prompt with code-shaped tokens: {file}"
        );
    }
    for skipped in [
        "echo",
        "smoke",
        "txt",
        "please",
        "hello",
        "template",
        "skill",
        "fills",
        "image",
        "color",
        "digitword",
        "camel",
        "notes",
        "camelnotes",
        "https",
        "example",
        "urlpath",
        "pasteline",
    ] {
        ensure!(!words.contains_key(skipped), "autocomplete learned {skipped:?}, which it must skip: {file}");
    }
    println!("ok   autocomplete learned a fanned-out prompt once, no code, no slash command and nothing sent while it was off");
    Ok(())
}

fn second_run(harness: &mut Harness, ids: &Ids) -> anyhow::Result<()> {
    harness.pump_until("restarted core connected", |view| matches!(view.connection, Some(Connection::Ready)))?;
    harness.pump_until("projects and thread state persisted across the restart", |view| {
        view.projects.iter().any(|project| project.id == ids.project)
            && view.row(&ids.first).is_some_and(|row| row.pinned && row.title == ids.title && !row.auto_settle)
            && view.row(&ids.second).is_none()
    })?;
    harness.studio.list_archived("archive-2".to_string());
    harness.pump_until("archive persisted across the restart", |view| {
        view.archived.as_ref().is_some_and(|rows| {
            rows.iter().any(|row| row.id == ids.second && row.archived && row.shelf == Shelf::Settled)
        })
    })?;
    harness.studio.load_models();
    harness.pump_until("hidden models persisted across the restart", |view| {
        view.models.is_some() && view.hidden.contains(&ids.hidden)
    })?;
    let answer = learned(harness, "after a restart")?;
    bounded()?;
    refusal_halves(harness)?;
    no_stale_suggestion(harness, &answer)?;
    feedback(harness)?;
    autocomplete_switch(harness)?;
    harness.studio.load_usage("usage-1".to_string(), UsagePeriod::Day);
    harness.pump_until("usage report loaded", |view| view.usage.is_some())?;
    real_model::check_usage(harness.view.usage.as_ref().context("usage")?)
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
