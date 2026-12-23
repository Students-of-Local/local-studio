use std::path::Path;
use std::time::{Duration, Instant};

use anyhow::{bail, ensure, Context};
use eukhe_client::daemon_client::{DaemonClient, DaemonClientEvent};
use eukhe_types::daemon::DaemonCommand;
use local_studio_core::{
    Block, Item, ItemKind, NotificationKind, StudioConfig, ThreadInfo, ThreadRow, ThreadStatus, ToolState,
    TranscriptOp, Update, WorktreeChoice,
};
use serde::Deserialize;
use tokio::sync::mpsc::UnboundedReceiver;

mod support;

use support::scratch::{arguments, Scratch};
use support::session::Fold;
use support::{daemon, live, real_model};

type Session = support::session::Session<Watch>;

const STEP: Duration = Duration::from_secs(120);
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

impl Fold for Watch {
    const STEP: Duration = STEP;

    fn apply(&mut self, update: Update) -> anyhow::Result<()> {
        match update {
            Update::Transcript { thread, op } if self.thread.as_deref() == Some(thread.as_str()) => match op {
                TranscriptOp::Reset { items } => {
                    if self.progress != Progress::Answered
                        && items.iter().fold(Progress::Started, advance) == Progress::Answered
                    {
                        self.end_seen.get_or_insert(EndSeen::Snapshot);
                    }
                    for item in &items {
                        observe(self, item);
                    }
                }
                TranscriptOp::Insert { item, .. } | TranscriptOp::Update { item, .. } => observe(self, &item),
            },
            Update::Threads { threads } => {
                self.threads = threads;
                if self.working() {
                    self.working_seen = true;
                } else if self.working_seen && self.row().is_some() {
                    self.finished = true;
                }
            }
            Update::Thread { thread, info } => on_info(self, &thread, &info),
            Update::Notification { thread, kind, .. } if self.thread.as_deref() == Some(thread.as_str()) => {
                match kind {
                    NotificationKind::TurnDone => self.done_notes += 1,
                    NotificationKind::Failed => self.failed_notes += 1,
                    NotificationKind::ComputerInUse => {}
                }
            }
            Update::Transcript { .. }
            | Update::ThreadStarted { .. }
            | Update::Connection { .. }
            | Update::Projects { .. }
            | Update::Usage { .. }
            | Update::Notice { .. }
            | Update::ArchivedThreads { .. }
            | Update::ThreadSearch { .. }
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
            | Update::Sent { .. }
            | Update::Remote { .. }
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
            let active = live::active(&client, thread).await?;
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

fn follow(session: &mut Session, project: &str, draft: &str, prompt: &str) -> anyhow::Result<String> {
    let thread = session.start(draft, project, prompt, real_model::thread_settings(WorktreeChoice::Local))?;
    let mut watch = Watch { thread: Some(thread.clone()), ..Watch::default() };
    std::mem::swap(&mut watch.threads, &mut session.view.threads);
    watch.working_seen = watch.working();
    session.view = watch;
    session.studio.select_thread(Some(thread.clone()));
    Ok(thread)
}

fn end_during_resync(session: &mut Session, socket: &Path, project: &str) -> anyhow::Result<()> {
    let thread = follow(session, project, "draft-resync", SHORT_PROMPT)?;
    let observer = Observer::open(socket, &thread)?;
    session.pump("its run began", |watch| watch.began)?;
    let paused = Paused::pause(observer.supervisor)?;
    let deadline = Instant::now() + STEP;
    while observer.streaming()? {
        ensure!(
            Instant::now() <= deadline,
            "timed out waiting for the session worker to end the run while its supervisor is paused"
        );
        std::thread::sleep(Duration::from_millis(50));
    }
    session.drain()?;
    ensure!(
        session.view.done_notes + session.view.failed_notes == 0 && session.view.end_seen.is_none(),
        "the core learned of the run's end while the supervisor (pid {}) was paused",
        observer.supervisor
    );
    println!("ok   the run ended in its worker while the supervisor (pid {}) was paused", observer.supervisor);
    drop(paused);
    session.pump("the core heard of the end", |watch| {
        watch.end_seen.is_some() || watch.done_notes + watch.failed_notes > 0
    })?;
    session.settle(QUIET)?;
    match session.view.end_seen {
        Some(EndSeen::Snapshot) => {
            println!("ok   a re-attach snapshot showed the finished turn before any of its events did");
        }
        Some(EndSeen::Events) => bail!(
            "the run's events showed its end before any re-attach snapshot: the step did not land a resync at the run's end"
        ),
        None => bail!(
            "no transcript update showed the finished turn: the step did not land a resync at the run's end"
        ),
    }
    one_finished_notification(&session.view, "run ended during a resync")
}

fn drive(config: StudioConfig, work: &Path, socket: &Path) -> anyhow::Result<()> {
    Session::run(config, Watch::default(), |session| {
        let project = session.add_project(work)?;
        follow(session, &project, "draft-working", PROMPT)?;
        session.pump("real turn with a tool step finished", |watch| watch.finished)?;
        session
            .pump("the tool succeeded and the model answered after it", |watch| watch.progress == Progress::Answered)?;
        let watch = &session.view;
        ensure!(watch.busy_infos > 0, "the focused thread never reported busy while it worked");
        if let Some(problem) = watch.idle_while_working.first() {
            bail!("the working row would vanish mid-turn: {problem} ({} times)", watch.idle_while_working.len());
        }
        ensure!(watch.starts.len() == 1, "the elapsed time restarted mid-turn: starts {:?}", watch.starts);
        println!("ok   busy for the whole turn ({} updates), one start time", watch.busy_infos);
        session.settle(QUIET)?;
        one_finished_notification(&session.view, "plain run")?;
        end_during_resync(session, socket, &project)?;
        real_model::check_usage(&session.usage()?)
    })
}

fn main() -> anyhow::Result<()> {
    let [daemon, root] = arguments("usage: working_smoke <eukhe> <scratch dir>")?;
    let scratch = Scratch::open(&daemon, &root)?;
    let _credentials = real_model::install(&scratch.agent)?;
    let outcome = drive(scratch.config(), &scratch.work, &scratch.socket);
    scratch.finish(outcome)?;
    println!("PASS working smoke");
    Ok(())
}
