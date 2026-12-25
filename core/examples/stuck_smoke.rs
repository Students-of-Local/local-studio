use std::path::Path;
use std::time::{Duration, Instant};

use anyhow::{ensure, Context};
use eukhe_types::daemon::DaemonCommand;
use local_studio_core::{
    Delivery, ItemKind, StudioConfig, ThreadRow, ThreadStatus, ToolState, TranscriptOp, Update, WorktreeChoice,
};
use serde::Deserialize;

mod support;

use support::scratch::{arguments, Scratch};
use support::session::{prompt, Fold};
use support::{daemon, live, real_model};

type Session = support::session::Session<Watch>;

const STOP_BOUND: Duration = Duration::from_secs(20);
const CRASH_BOUND: Duration = Duration::from_secs(45);
const DELETE_BOUND: Duration = Duration::from_secs(20);
const PROMPT: &str =
    "Use the bash tool to run exactly this command once: `sleep 90 && echo slept`. Then reply with only the word done.";
const AGAIN: &str =
    "Use the bash tool to run exactly this command once: `sleep 12 && echo again`. Then reply with only the word done.";
const QUEUED: &str = "Reply with only the word queued.";
const RENAMED: &str = "Renamed after Stop";

#[derive(Default)]
struct Watch {
    threads: Vec<ThreadRow>,
    focused: Option<String>,
    tool_running: bool,
    tool_succeeded: bool,
    busy: Option<bool>,
    waiting: usize,
}

impl Watch {
    fn row(&self, thread: &str) -> Option<&ThreadRow> {
        self.threads.iter().find(|row| row.id == thread)
    }

    fn working(&self, thread: &str) -> bool {
        self.row(thread).is_some_and(|row| matches!(row.status, ThreadStatus::Working))
    }

    fn observe(&mut self, kind: &ItemKind) {
        if let ItemKind::Tool { state, .. } = kind {
            self.tool_running = matches!(state, ToolState::Running | ToolState::Pending);
            self.tool_succeeded = matches!(state, ToolState::Succeeded);
        }
    }
}

impl Fold for Watch {
    const STEP: Duration = Duration::from_secs(120);

    fn apply(&mut self, update: Update) -> anyhow::Result<()> {
        match update {
            Update::Transcript { thread, op } if self.focused.as_deref() == Some(thread.as_str()) => match op {
                TranscriptOp::Reset { items } => {
                    (self.tool_running, self.tool_succeeded) = (false, false);
                    for item in &items {
                        self.observe(&item.kind);
                    }
                }
                TranscriptOp::Insert { item, .. } | TranscriptOp::Update { item, .. } => self.observe(&item.kind),
            },
            Update::Thread { thread, info } if self.focused.as_deref() == Some(thread.as_str()) => {
                self.busy = Some(info.busy);
            }
            Update::Queue { thread, queued } if self.focused.as_deref() == Some(thread.as_str()) => {
                self.waiting = queued.len();
            }
            Update::Threads { threads } => self.threads = threads,
            _ => {}
        }
        Ok(())
    }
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

fn daemon_view(socket: &Path, thread: &str) -> anyhow::Result<(Option<u32>, bool)> {
    let summary = daemon::on_daemon(socket, async |client| live::summary(client, thread).await)?;
    let state = live::ask(socket, thread, |active| DaemonCommand::GetState {
        id: None,
        active_session_id: active,
        rest: daemon::no_rest(),
    });
    let streaming = state.is_ok_and(|state: SessionState| state.is_streaming == Some(true));
    Ok((summary.and_then(|summary| summary.worker_pid), streaming))
}

fn parent_of(pid: u32) -> anyhow::Result<u32> {
    let output = std::process::Command::new("ps").args(["-o", "ppid=", "-p", &pid.to_string()]).output()?;
    std::str::from_utf8(&output.stdout)?.trim().parse().context("read the worker's parent pid")
}

fn kill_worker(socket: &Path, thread: &str) -> anyhow::Result<u32> {
    let (supervisor, summary) = daemon::on_daemon(socket, async |client| {
        Ok((Hello::deserialize(client.hello())?.supervisor_pid, live::summary(client, thread).await?))
    })?;
    let supervisor = supervisor.context("the daemon hello names no supervisor pid")?;
    let pid =
        summary.and_then(|summary| summary.worker_pid).context("the roster names no worker pid for the thread")?;
    let parent = parent_of(pid)?;
    ensure!(
        parent == supervisor,
        "worker {pid} is not a child of this smoke's daemon {supervisor} (parent {parent}); not killing it"
    );
    let status = std::process::Command::new("kill").args(["-KILL", &pid.to_string()]).status()?;
    ensure!(status.success(), "kill -KILL {pid} failed: {status}");
    println!("ok   killed session worker {pid} (child of this smoke's daemon {supervisor})");
    Ok(pid)
}

fn agree(session: &mut Session, socket: &Path, thread: &str, killed: u32) -> anyhow::Result<()> {
    let started = Instant::now();
    let mut streak = 0;
    while streak < 3 {
        session.settle(Duration::from_secs(1))?;
        let (worker, streaming) = daemon_view(socket, thread)?;
        let gui = session.view.working(thread);
        streak = if worker != Some(killed) && gui == streaming { streak + 1 } else { 0 };
        println!("     worker {worker:?}, the daemon runs the thread={streaming}, the row shows Working={gui}");
        ensure!(
            started.elapsed() < CRASH_BOUND,
            "timed out after {} s: the row shows Working={gui} while the daemon runs the thread={streaming} (worker {worker:?})",
            CRASH_BOUND.as_secs()
        );
    }
    println!("ok   worker killed: the row agrees with the daemon ({:.1} s)", started.elapsed().as_secs_f64());
    Ok(())
}

fn start_long_turn(session: &mut Session, project: &str, draft: &str) -> anyhow::Result<String> {
    let thread = session.start(draft, project, PROMPT, real_model::thread_settings(WorktreeChoice::Local))?;
    session.view.focused = Some(thread.clone());
    session.view.tool_running = false;
    session.view.busy = None;
    session.studio.select_thread(Some(thread.clone()));
    session.pump(&format!("{draft}: the long bash step runs and the row shows Working"), |watch| {
        watch.tool_running && watch.working(&thread)
    })?;
    Ok(thread)
}

fn delete(session: &mut Session, thread: &str, step: &str) -> anyhow::Result<()> {
    session.studio.delete_thread(thread.to_string());
    session.pump_within(step, DELETE_BOUND, |watch| watch.row(thread).is_none())
}

fn stop(session: &mut Session, socket: &Path, thread: &str, step: &str) -> anyhow::Result<()> {
    session.studio.abort(thread.to_owned());
    session.pump_within(&format!("{step}: the row leaves Working within the bound"), STOP_BOUND, |watch| {
        !watch.working(thread) && watch.row(thread).is_some()
    })?;
    session
        .pump_within(&format!("{step}: the thread reports not busy"), STOP_BOUND, |watch| watch.busy == Some(false))?;
    ensure!(!daemon_view(socket, thread)?.1, "the daemon still runs the thread after Stop");
    println!("ok   the daemon agrees the thread stopped");
    Ok(())
}

fn stop_with_queue(session: &mut Session, socket: &Path, project: &str) -> anyhow::Result<()> {
    let thread = start_long_turn(session, project, "draft-queued")?;
    session.studio.send("send-queued".to_owned(), thread.clone(), prompt(QUEUED), Delivery::Queue);
    session.pump("a follow-up waits behind the running step", |watch| watch.waiting == 1)?;
    stop(session, socket, &thread, "Stop with a follow-up waiting")?;
    session.studio.rename_thread(thread.clone(), RENAMED.to_owned());
    session.pump("the stopped thread shows its new name", |watch| {
        watch.row(&thread).is_some_and(|row| row.title == RENAMED)
    })?;
    session.settle(Duration::from_secs(3))?;
    ensure!(!session.view.working(&thread), "the stopped thread shows Working again after a rename");
    println!("ok   the stopped thread stays out of Working after a rename");
    delete(session, &thread, "Delete after that Stop removes the thread")
}

fn send_after_stop(session: &mut Session, thread: &str) -> anyhow::Result<()> {
    session.studio.send("send-again".to_owned(), thread.to_owned(), prompt(AGAIN), Delivery::Queue);
    session.pump("a message sent right after Stop starts its bash step", |watch| {
        watch.tool_running && watch.working(thread)
    })?;
    session.pump("the message sent right after Stop runs to its end", |watch| {
        watch.tool_succeeded && !watch.working(thread)
    })
}

fn drive(config: StudioConfig, work: &Path, socket: &Path) -> anyhow::Result<()> {
    Session::run(config, Watch::default(), |session| {
        let project = session.add_project(work)?;
        let kept = session.start(
            "draft-usage",
            &project,
            "Reply with only the word ok.",
            real_model::thread_settings(WorktreeChoice::Local),
        )?;
        session.pump("kept thread: a short real turn ends and leaves Working", |watch| {
            watch.row(&kept).is_some_and(|row| !matches!(row.status, ThreadStatus::Working))
        })?;

        let stopped = start_long_turn(session, &project, "draft-stop")?;
        stop(session, socket, &stopped, "Stop")?;
        send_after_stop(session, &stopped)?;
        delete(session, &stopped, "Delete after Stop removes the thread")?;

        stop_with_queue(session, socket, &project)?;

        let crashed = start_long_turn(session, &project, "draft-crash")?;
        let killed = kill_worker(socket, &crashed)?;
        agree(session, socket, &crashed, killed)?;
        stop(session, socket, &crashed, "Stop after the worker restart")?;
        delete(session, &crashed, "Delete after the worker died removes the thread")?;

        let running = start_long_turn(session, &project, "draft-running")?;
        delete(session, &running, "Stop and Delete removes a running thread")?;

        real_model::check_usage(&session.usage()?)
    })
}

fn main() -> anyhow::Result<()> {
    let [daemon, root] = arguments("usage: stuck_smoke <eukhe> <scratch dir>")?;
    let scratch = Scratch::open(&daemon, &root)?;
    let _credentials = real_model::install(&scratch.agent)?;
    let outcome = drive(scratch.config(), &scratch.work, &scratch.socket);
    scratch.finish(outcome)?;
    println!("PASS stuck smoke");
    Ok(())
}
