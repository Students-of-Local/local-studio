use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::time::{Duration, Instant};

use anyhow::{bail, Context};
use eukhe_client::daemon_client::{DaemonClient, DaemonClientEvent};
use eukhe_types::daemon::DaemonCommand;
use local_studio_core::{
    Block, Connection, DaemonLaunch, Item, ItemKind, NotificationKind, PromptDraft, Studio, StudioConfig, ThreadRow,
    ThreadStatus, ToolState, TranscriptOp, Update, UsagePeriod, UsageReport, Waker, WorktreeChoice,
};
use serde_json::{Map, Value};
use tokio::sync::mpsc::UnboundedReceiver;

#[path = "support/real_model.rs"]
mod real_model;

const STEP_TIMEOUT: Duration = Duration::from_secs(120);
const MARK: &str = "step-done";
const QUIET: Duration = Duration::from_secs(3);
const DIRECT_TIMEOUT_MS: u64 = 5_000;
const PROMPT: &str = "Say one short sentence about what you will do, then use the bash tool to run exactly this command once: `sleep 3 && echo step-done`. After it finishes, reply with only the word done.";

const SHORT_PROMPT: &str = "Use the bash tool to run exactly this command once: `sleep 1 && echo step-done`. After it finishes, reply with only the word done.";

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

#[derive(Default)]
struct Watch {
    connection: Option<Connection>,
    projects: Vec<String>,
    threads: Vec<ThreadRow>,
    thread: Option<String>,
    working_seen: bool,
    busy_infos: u32,
    idle_while_working: Vec<String>,
    pending_idle: Option<String>,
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
        let thread = self.thread.as_deref()?;
        self.threads.iter().find(|row| row.id == thread)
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
        Update::Thread { thread, info } => {
            if watch.thread.as_deref() != Some(thread.as_str()) || watch.finished {
                return;
            }
            if info.busy {
                watch.busy_infos += 1;
                if let Some(problem) = watch.pending_idle.take() {
                    watch.idle_while_working.push(problem);
                }
                match info.run_started_at {
                    Some(start) if watch.starts.last() != Some(&start) => watch.starts.push(start),
                    Some(_) => {}
                    None => {
                        watch
                            .idle_while_working
                            .push("busy without a start time: the counter would vanish".to_string());
                    }
                }
            } else if watch.busy_infos > 0 {
                watch.pending_idle = Some(format!(
                    "busy=false after {} busy updates, then busy again (start {:?})",
                    watch.busy_infos, info.run_started_at
                ));
            }
        }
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
        | Update::Models { .. }
        | Update::DaemonDefault { .. }
        | Update::Commands { .. }
        | Update::Skills { .. }
        | Update::Subagents { .. }
        | Update::MessageImage { .. }
        | Update::Notification { .. }
        | Update::ComputerUse { .. }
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
    if watch.done_notes != 1 || watch.failed_notes != 0 {
        bail!(
            "{turn}: {} finished and {} failed notifications for one finished run; exactly one finished is owed",
            watch.done_notes,
            watch.failed_notes
        );
    }
    if watch.working() {
        bail!("{turn}: the thread still shows as working after its run ended in the daemon");
    }
    println!("ok   {turn}: exactly one finished notification, the row is not working");
    Ok(())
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
            let supervisor = client
                .hello()
                .get("supervisorPid")
                .and_then(Value::as_u64)
                .and_then(|pid| u32::try_from(pid).ok())
                .context("the daemon hello names no supervisor pid")?;
            let data = client.request_ok(DaemonCommand::RosterSubscribe { id: None, rest: Map::default() }).await?;
            let active = data
                .get("roster")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(|entry| entry.get("summary"))
                .find(|summary| summary.get("sessionId").and_then(Value::as_str) == Some(thread))
                .and_then(|summary| summary.get("activeSessionId"))
                .and_then(Value::as_str)
                .context("the roster names no active session for the thread")?
                .to_string();
            if !client.upgrade_direct(&active).await? {
                bail!("the daemon gave no direct link to the thread's session worker");
            }
            anyhow::Ok((client, events, active, supervisor))
        })?;
        Ok(Self { runtime, client, _events: events, active, supervisor })
    }

    fn streaming(&self) -> anyhow::Result<bool> {
        let command =
            DaemonCommand::GetState { id: None, active_session_id: self.active.clone(), rest: Map::default() };
        let state = self.runtime.block_on(self.client.request_ok_with_timeout(command, DIRECT_TIMEOUT_MS))?;
        state.get("isStreaming").and_then(Value::as_bool).context("the session worker reported no isStreaming")
    }
}

struct Paused(u32);

impl Paused {
    fn pause(pid: u32) -> anyhow::Result<Self> {
        let status = std::process::Command::new("kill").args(["-STOP", &pid.to_string()]).status()?;
        if !status.success() {
            bail!("kill -STOP {pid} failed: {status}");
        }
        Ok(Self(pid))
    }
}

impl Drop for Paused {
    fn drop(&mut self) {
        match std::process::Command::new("kill").args(["-CONT", &self.0.to_string()]).status() {
            Ok(status) if status.success() => {}
            Ok(status) => println!("FAIL kill -CONT {} failed: {status}", self.0),
            Err(error) => println!("FAIL kill -CONT {} failed: {error}", self.0),
        }
    }
}

fn end_during_resync(studio: &Studio, signal: &Signal, socket: &Path, project: &str) -> anyhow::Result<()> {
    let mut watch = Watch::default();
    studio.start_thread(
        "draft-resync".to_string(),
        Some(project.to_string()),
        PromptDraft { text: SHORT_PROMPT.to_string(), images: Vec::new(), files: Vec::new() },
        real_model::thread_settings(WorktreeChoice::Local),
    );
    pump(studio, signal, &mut watch, "second thread started", |watch| watch.thread.is_some())?;
    let thread = watch.thread.clone().context("thread id")?;
    studio.select_thread(Some(thread.clone()));
    let observer = Observer::open(socket, &thread)?;
    pump(studio, signal, &mut watch, "its run began", |watch| watch.began)?;
    let paused = Paused::pause(observer.supervisor)?;
    let deadline = Instant::now() + STEP_TIMEOUT;
    while observer.streaming()? {
        if Instant::now() > deadline {
            bail!("timed out waiting for the session worker to end the run while its supervisor is paused");
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    for update in studio.tick() {
        apply(&mut watch, update);
    }
    if watch.done_notes + watch.failed_notes != 0 || watch.end_seen.is_some() {
        bail!("the core learned of the run's end while the supervisor (pid {}) was paused", observer.supervisor);
    }
    println!("ok   the run ended in its worker while the supervisor (pid {}) was paused", observer.supervisor);
    drop(paused);
    pump(studio, signal, &mut watch, "the core heard of the end", |watch| {
        watch.end_seen.is_some() || watch.done_notes + watch.failed_notes > 0
    })?;
    settle(studio, signal, &mut watch);
    match watch.end_seen {
        Some(EndSeen::Snapshot) => {
            println!("ok   a re-attach snapshot showed the finished turn before any of its events did");
        }
        Some(EndSeen::Events) => {
            bail!("the run's events showed its end before any re-attach snapshot: the step did not land a resync at the run's end");
        }
        None => bail!("no transcript update showed the finished turn: the step did not land a resync at the run's end"),
    }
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
        studio.start_thread(
            "draft-working".to_string(),
            Some(watch.projects[0].clone()),
            PromptDraft { text: PROMPT.to_string(), images: Vec::new(), files: Vec::new() },
            real_model::thread_settings(WorktreeChoice::Local),
        );
        pump(&studio, &signal, &mut watch, "thread started", |watch| watch.thread.is_some())?;
        let thread = watch.thread.clone().context("thread id")?;
        studio.select_thread(Some(thread));
        pump(&studio, &signal, &mut watch, "real turn with a tool step finished", |watch| watch.finished)?;
        pump(&studio, &signal, &mut watch, "the tool succeeded and the model answered after it", |watch| {
            watch.progress == Progress::Answered
        })?;
        if watch.busy_infos == 0 {
            bail!("the focused thread never reported busy while it worked");
        }
        if let Some(problem) = watch.idle_while_working.first() {
            bail!("the working row would vanish mid-turn: {problem} ({} times)", watch.idle_while_working.len());
        }
        if watch.starts.len() != 1 {
            bail!("the elapsed time restarted mid-turn: starts {:?}", watch.starts);
        }
        println!("ok   busy for the whole turn ({} updates), one start time", watch.busy_infos);
        settle(&studio, &signal, &mut watch);
        one_finished_notification(&watch, "plain run")?;
        end_during_resync(&studio, &signal, socket, &watch.projects[0])?;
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
        launch: Some(DaemonLaunch { program: daemon.to_string_lossy().into_owned() }),
    };
    let outcome = drive(config, &work, &socket);
    let stopped = stop_daemon(&socket);
    outcome?;
    stopped?;
    println!("PASS working smoke");
    Ok(())
}
