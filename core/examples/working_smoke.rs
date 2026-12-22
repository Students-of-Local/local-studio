use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{bail, ensure, Context};
use eukhe_client::daemon_client::{DaemonClient, DaemonClientEvent};
use eukhe_types::daemon::DaemonCommand;
use local_studio_core::{
    Block, Connection, DaemonLaunch, Item, ItemKind, NotificationKind, PromptDraft, Studio, StudioConfig, ThreadInfo,
    ThreadRow, ThreadStatus, ToolState, TranscriptOp, Update, UsagePeriod, UsageReport, Waker, WorktreeChoice,
};
use serde::Deserialize;
use tokio::sync::mpsc::UnboundedReceiver;

#[path = "support/daemon.rs"]
mod daemon;
#[path = "support/real_model.rs"]
mod real_model;

use daemon::{stop_daemon, Signal};

const STEP_TIMEOUT: Duration = Duration::from_secs(120);
const MARK: &str = "step-done";
const QUIET: Duration = Duration::from_secs(3);
const DIRECT_TIMEOUT_MS: u64 = 5_000;
const PROMPT: &str = "Say one short sentence about what you will do, then use the bash tool to run exactly this command once: `sleep 3 && echo step-done`. After it finishes, reply with only the word done.";

const SHORT_PROMPT: &str = "Use the bash tool to run exactly this command once: `sleep 1 && echo step-done`. After it finishes, reply with only the word done.";

#[derive(Default, Clone, Copy, PartialEq, Eq)]
enum Progress {
    #[default]
    Started,
    ToolDone,
    Answered,
}

#[derive(Clone, Copy)]
enum EndSeen {
    Snapshot,
    Events,
}

#[derive(Clone, Copy)]
enum Vanish {
    NoStartTime,
    IdleBetween { busy_updates: u32, start: Option<i64> },
}

impl std::fmt::Display for Vanish {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NoStartTime => f.write_str("busy without a start time: the counter would vanish"),
            Self::IdleBetween { busy_updates, start } => {
                write!(f, "busy=false after {busy_updates} busy updates, then busy again (start {start:?})")
            }
        }
    }
}

#[derive(Default)]
struct Watch {
    connection: Option<Connection>,
    projects: Vec<String>,
    threads: Vec<ThreadRow>,
    thread: Option<String>,
    working_seen: bool,
    busy_infos: u32,
    idle_while_working: Vec<Vanish>,
    pending_idle: Option<Vanish>,
    starts: Vec<i64>,
    finished: bool,
    progress: Progress,
    began: bool,
    end_seen: Option<EndSeen>,
    done_notes: u32,
    failed_notes: u32,
    usage: Option<UsageReport>,
}

impl Watch {
    fn row(&self) -> Option<&ThreadRow> {
        self.thread.as_deref().and_then(|thread| self.threads.iter().find(|row| row.id == thread))
    }

    fn working(&self) -> bool {
        self.row().is_some_and(|row| matches!(row.status, ThreadStatus::Working))
    }
}

fn advance(progress: Progress, item: &Item) -> Progress {
    match &item.kind {
        ItemKind::Tool { state: ToolState::Succeeded, output, .. }
            if output.contains(MARK) && progress == Progress::Started =>
        {
            Progress::ToolDone
        }
        ItemKind::Assistant { blocks, streaming: false, .. }
            if progress == Progress::ToolDone
                && blocks.iter().any(|block| matches!(block, Block::Text { text } if !text.trim().is_empty())) =>
        {
            Progress::Answered
        }
        ItemKind::User { .. }
        | ItemKind::Assistant { .. }
        | ItemKind::Tool { .. }
        | ItemKind::TurnSummary { .. }
        | ItemKind::Notice { .. }
        | ItemKind::Compaction { .. }
        | ItemKind::RunReport { .. } => progress,
    }
}

fn observe(watch: &mut Watch, item: &Item) {
    watch.began |= matches!(item.kind, ItemKind::User { .. });
    watch.progress = advance(watch.progress, item);
    if watch.progress == Progress::Answered {
        watch.end_seen.get_or_insert(EndSeen::Events);
    }
}

fn on_info(watch: &mut Watch, thread: &str, info: &ThreadInfo) {
    if watch.thread.as_deref() != Some(thread) || watch.finished {
        return;
    }
    if info.busy {
        watch.busy_infos += 1;
        watch.idle_while_working.extend(watch.pending_idle.take());
        let Some(start) = info.run_started_at else {
            watch.idle_while_working.push(Vanish::NoStartTime);
            return;
        };
        watch.starts.push(start);
        watch.starts.dedup();
    } else if watch.busy_infos > 0 {
        watch.pending_idle = Some(Vanish::IdleBetween { busy_updates: watch.busy_infos, start: info.run_started_at });
    }
}

fn apply(watch: &mut Watch, update: Update) {
    match update {
        Update::Transcript { thread, op } if watch.thread.as_deref() == Some(thread.as_str()) => match op {
            TranscriptOp::Reset { items } => {
                if watch.progress != Progress::Answered
                    && items.iter().fold(Progress::Started, advance) == Progress::Answered
                {
                    watch.end_seen.get_or_insert(EndSeen::Snapshot);
                }
                for item in &items {
                    observe(watch, item);
                }
            }
            TranscriptOp::Insert { item, .. } | TranscriptOp::Update { item, .. } => observe(watch, &item),
        },
        Update::Usage { report, .. } => watch.usage = Some(report),
        Update::Connection { state } => watch.connection = Some(state),
        Update::Projects { projects } => watch.projects = projects.into_iter().map(|project| project.id).collect(),
        Update::Threads { threads } => {
            watch.threads = threads;
            if watch.working() {
                watch.working_seen = true;
            } else if watch.working_seen && watch.row().is_some() {
                watch.finished = true;
            }
        }
        Update::ThreadStarted { thread, .. } => watch.thread = Some(thread),
        Update::Thread { thread, info } => on_info(watch, &thread, &info),
        Update::Notice { level, text } => println!("     notice {level:?}: {text}"),
        Update::Notification { thread, kind, .. } if watch.thread.as_deref() == Some(thread.as_str()) => match kind {
            NotificationKind::TurnDone => watch.done_notes += 1,
            NotificationKind::Failed => watch.failed_notes += 1,
            NotificationKind::ComputerInUse => {}
        },
        Update::ArchivedThreads { .. }
        | Update::ThreadSearch { .. }
        | Update::Transcript { .. }
        | Update::Queue { .. }
        | Update::ComposerText { .. }
        | Update::Suggestion { .. }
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
        | Update::BrowserUse { .. }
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
        | Update::Distills { .. }
        | Update::Optimizer { .. }
        | Update::Optimization { .. }
        | Update::RequestDone { .. }
        | Update::RequestFailed { .. } => {}
    }
}

fn pump(
    studio: &Studio,
    signal: &Signal,
    watch: &mut Watch,
    step: &str,
    done: impl Fn(&Watch) -> bool,
) -> anyhow::Result<()> {
    let deadline = Instant::now() + STEP_TIMEOUT;
    loop {
        for update in studio.tick() {
            apply(watch, update);
        }
        if done(watch) {
            println!("ok   {step}");
            return Ok(());
        }
        let Some(left) = deadline.checked_duration_since(Instant::now()) else {
            bail!("timed out waiting for: {step}");
        };
        signal.wait(left.min(Duration::from_millis(100)));
    }
}

fn settle(studio: &Studio, signal: &Signal, watch: &mut Watch) {
    let until = Instant::now() + QUIET;
    while let Some(left) = until.checked_duration_since(Instant::now()) {
        for update in studio.tick() {
            apply(watch, update);
        }
        signal.wait(left.min(Duration::from_millis(100)));
    }
}

fn one_finished_notification(watch: &Watch, turn: &str) -> anyhow::Result<()> {
    ensure!(
        watch.done_notes == 1 && watch.failed_notes == 0,
        "{turn}: {} finished and {} failed notifications for one finished run; exactly one finished is owed",
        watch.done_notes,
        watch.failed_notes
    );
    ensure!(!watch.working(), "{turn}: the thread still shows as working after its run ended in the daemon");
    println!("ok   {turn}: exactly one finished notification, the row is not working");
    Ok(())
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Hello {
    supervisor_pid: Option<u32>,
}

#[derive(Deserialize)]
struct Roster<'a> {
    #[serde(borrow, default)]
    roster: Vec<RosterEntry<'a>>,
}

#[derive(Deserialize)]
struct RosterEntry<'a> {
    #[serde(borrow)]
    summary: Option<Summary<'a>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Summary<'a> {
    #[serde(borrow)]
    session_id: Option<&'a str>,
    #[serde(borrow)]
    active_session_id: Option<&'a str>,
}

impl<'a> Roster<'a> {
    fn active_session(&self, thread: &str) -> Option<&'a str> {
        self.roster
            .iter()
            .filter_map(|entry| entry.summary.as_ref())
            .find(|summary| summary.session_id == Some(thread))
            .and_then(|summary| summary.active_session_id)
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SessionState {
    is_streaming: Option<bool>,
}

struct Observer {
    runtime: tokio::runtime::Runtime,
    client: DaemonClient,
    _events: UnboundedReceiver<DaemonClientEvent>,
    active: String,
    supervisor: u32,
}

impl Observer {
    fn open(socket: &Path, thread: &str) -> anyhow::Result<Self> {
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build()?;
        let (client, events, active, supervisor) = runtime.block_on(async {
            let (client, events) = DaemonClient::connect(socket).await?;
            let supervisor = Hello::deserialize(client.hello())?
                .supervisor_pid
                .context("the daemon hello names no supervisor pid")?;
            let data = client.request_ok(DaemonCommand::RosterSubscribe { id: None, rest: daemon::no_rest() }).await?;
            let active = Roster::deserialize(&data)?
                .active_session(thread)
                .context("the roster names no active session for the thread")?
                .to_owned();
            ensure!(
                client.upgrade_direct(&active).await?,
                "the daemon gave no direct link to the thread's session worker"
            );
            anyhow::Ok((client, events, active, supervisor))
        })?;
        Ok(Self { runtime, client, _events: events, active, supervisor })
    }

    fn streaming(&self) -> anyhow::Result<bool> {
        let command =
            DaemonCommand::GetState { id: None, active_session_id: self.active.clone(), rest: daemon::no_rest() };
        let state = self.runtime.block_on(self.client.request_ok_with_timeout(command, DIRECT_TIMEOUT_MS))?;
        SessionState::deserialize(&state)?.is_streaming.context("the session worker reported no isStreaming")
    }
}

struct Paused(u32);

impl Paused {
    fn pause(pid: u32) -> anyhow::Result<Self> {
        let status = std::process::Command::new("kill").args(["-STOP", &pid.to_string()]).status()?;
        ensure!(status.success(), "kill -STOP {pid} failed: {status}");
        Ok(Self(pid))
    }
}

impl Drop for Paused {
    fn drop(&mut self) {
        let failure = std::process::Command::new("kill")
            .args(["-CONT", &self.0.to_string()])
            .status()
            .map_or_else(|error| Some(error.to_string()), |status| (!status.success()).then(|| status.to_string()));
        if let Some(failure) = failure {
            println!("FAIL kill -CONT {} failed: {failure}", self.0);
        }
    }
}

fn end_during_resync(studio: &Studio, signal: &Signal, socket: &Path, project: String) -> anyhow::Result<()> {
    let mut watch = Watch::default();
    studio.start_thread(
        "draft-resync".to_string(),
        Some(project),
        PromptDraft { text: SHORT_PROMPT.to_string(), images: Vec::new(), files: Vec::new() },
        real_model::thread_settings(WorktreeChoice::Local),
    );
    pump(studio, signal, &mut watch, "second thread started", |watch| watch.thread.is_some())?;
    studio.select_thread(watch.thread.clone());
    let observer = Observer::open(socket, watch.thread.as_deref().context("thread id")?)?;
    pump(studio, signal, &mut watch, "its run began", |watch| watch.began)?;
    let paused = Paused::pause(observer.supervisor)?;
    let deadline = Instant::now() + STEP_TIMEOUT;
    while observer.streaming()? {
        ensure!(
            Instant::now() <= deadline,
            "timed out waiting for the session worker to end the run while its supervisor is paused"
        );
        std::thread::sleep(Duration::from_millis(50));
    }
    for update in studio.tick() {
        apply(&mut watch, update);
    }
    ensure!(
        watch.done_notes + watch.failed_notes == 0 && watch.end_seen.is_none(),
        "the core learned of the run's end while the supervisor (pid {}) was paused",
        observer.supervisor
    );
    println!("ok   the run ended in its worker while the supervisor (pid {}) was paused", observer.supervisor);
    drop(paused);
    pump(studio, signal, &mut watch, "the core heard of the end", |watch| {
        watch.end_seen.is_some() || watch.done_notes + watch.failed_notes > 0
    })?;
    settle(studio, signal, &mut watch);
    ensure!(
        watch.end_seen.is_some(),
        "no transcript update showed the finished turn: the step did not land a resync at the run's end"
    );
    ensure!(
        !matches!(watch.end_seen, Some(EndSeen::Events)),
        "the run's events showed its end before any re-attach snapshot: the step did not land a resync at the run's end"
    );
    println!("ok   a re-attach snapshot showed the finished turn before any of its events did");
    one_finished_notification(&watch, "run ended during a resync")
}

fn drive(config: StudioConfig, work: &Path, socket: &Path) -> anyhow::Result<()> {
    let signal = Arc::new(Signal::default());
    let studio = Studio::new(config, Arc::clone(&signal) as Arc<dyn Waker>)?;
    let mut watch = Watch::default();
    let outcome = (|| {
        pump(&studio, &signal, &mut watch, "daemon connected", |watch| {
            matches!(watch.connection, Some(Connection::Ready))
        })?;
        studio.add_project(work.to_string_lossy().into_owned());
        pump(&studio, &signal, &mut watch, "project added", |watch| watch.projects.len() == 1)?;
        let project = watch.projects.pop().context("project id")?;
        studio.start_thread(
            "draft-working".to_string(),
            Some(project.clone()),
            PromptDraft { text: PROMPT.to_string(), images: Vec::new(), files: Vec::new() },
            real_model::thread_settings(WorktreeChoice::Local),
        );
        pump(&studio, &signal, &mut watch, "thread started", |watch| watch.thread.is_some())?;
        studio.select_thread(Some(watch.thread.clone().context("thread id")?));
        pump(&studio, &signal, &mut watch, "real turn with a tool step finished", |watch| watch.finished)?;
        pump(&studio, &signal, &mut watch, "the tool succeeded and the model answered after it", |watch| {
            watch.progress == Progress::Answered
        })?;
        ensure!(watch.busy_infos > 0, "the focused thread never reported busy while it worked");
        if let Some(problem) = watch.idle_while_working.first() {
            bail!("the working row would vanish mid-turn: {problem} ({} times)", watch.idle_while_working.len());
        }
        ensure!(watch.starts.len() == 1, "the elapsed time restarted mid-turn: starts {:?}", watch.starts);
        println!("ok   busy for the whole turn ({} updates), one start time", watch.busy_infos);
        settle(&studio, &signal, &mut watch);
        one_finished_notification(&watch, "plain run")?;
        end_during_resync(&studio, &signal, socket, project)?;
        studio.load_usage("usage-1".to_string(), UsagePeriod::Day);
        pump(&studio, &signal, &mut watch, "usage report loaded", |watch| watch.usage.is_some())?;
        real_model::check_usage(watch.usage.as_ref().context("usage")?)
    })();
    studio.shutdown();
    outcome
}

fn main() -> anyhow::Result<()> {
    let usage = "usage: working_smoke <eukhe> <scratch dir>";
    let mut args = std::env::args_os().skip(1);
    let daemon = PathBuf::from(args.next().context(usage)?);
    let root = PathBuf::from(args.next().context(usage)?);
    let agent_dir = root.join("agent");
    let work = root.join("work");
    std::fs::create_dir_all(&work)?;
    let _credentials = real_model::install(&agent_dir)?;
    std::env::set_var("LOCAL_STUDIO_DATA_DIR", root.join("data"));
    std::env::set_var("EUKHE_CODING_AGENT_DIR", &agent_dir);
    let socket = root.join("d.sock");
    let config = StudioConfig {
        socket_path: Some(socket.to_string_lossy().into_owned()),
        session_dir: Some(agent_dir.join("sessions").to_string_lossy().into_owned()),
        data_dir: None,
        controller_main: None,
        optimizer_skill: None,
        browser_executable: None,
        launch: Some(DaemonLaunch { program: daemon.to_string_lossy().into_owned() }),
    };
    let outcome = drive(config, &work, &socket);
    let stopped = stop_daemon(&socket);
    outcome.and(stopped)?;
    println!("PASS working smoke");
    Ok(())
}
