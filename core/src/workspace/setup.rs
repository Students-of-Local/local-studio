use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use tokio::io::{AsyncBufReadExt, AsyncRead, BufReader};
use tokio::sync::{mpsc, oneshot, watch};

use super::cleanup::canonical;
use super::model::{ProjectScript, SetupStage, SetupStageState};
use super::{git, process, Workspace};
use crate::mailbox::Mailbox;
use crate::model::{NoticeLevel, Update};

const TAIL_LINES: usize = 30;
const TAIL_CHARS: usize = 4000;
const PUSH_INTERVAL: Duration = Duration::from_millis(250);
const KILL_GRACE: Duration = Duration::from_secs(2);
const START_GRACE: Duration = Duration::from_mins(10);
const LAST_OUTPUT: Duration = Duration::from_secs(1);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Outcome {
    Ready,
    Cancelled,
    Local,
}

#[derive(Default)]
pub(crate) struct Setups {
    controls: Mutex<HashMap<String, watch::Sender<Outcome>>>,
    pids: Mutex<HashMap<String, u32>>,
    worktrees: Mutex<HashMap<String, (PathBuf, Option<Instant>)>>,
}

impl Setups {
    pub(crate) fn signal(&self, draft: &str, signal: Outcome) -> bool {
        let controls = self.controls.lock().unwrap_or_else(PoisonError::into_inner);
        controls.get(draft).is_some_and(|control| control.send(signal).is_ok())
    }

    fn prepare(&self, draft: &str, worktree: PathBuf) {
        self.worktrees.lock().unwrap_or_else(PoisonError::into_inner).insert(draft.to_string(), (worktree, None));
    }

    pub(crate) fn preparing(&self, worktree: &Path) -> bool {
        let mut worktrees = self.worktrees.lock().unwrap_or_else(PoisonError::into_inner);
        worktrees.retain(|_, (_, ended)| ended.is_none_or(|at| at.elapsed() < START_GRACE));
        worktrees.values().any(|(path, _)| path == worktree)
    }

    fn register(&self, draft: &str) -> watch::Receiver<Outcome> {
        let (sender, receiver) = watch::channel(Outcome::Ready);
        self.controls.lock().unwrap_or_else(PoisonError::into_inner).insert(draft.to_string(), sender);
        receiver
    }

    fn finish(&self, draft: &str) {
        self.controls.lock().unwrap_or_else(PoisonError::into_inner).remove(draft);
        if let Some((_, ended)) = self.worktrees.lock().unwrap_or_else(PoisonError::into_inner).get_mut(draft) {
            *ended = Some(Instant::now());
        }
        self.untrack(draft);
    }

    fn track(&self, draft: &str, pid: u32) {
        self.pids.lock().unwrap_or_else(PoisonError::into_inner).insert(draft.to_string(), pid);
    }

    fn untrack(&self, draft: &str) {
        self.pids.lock().unwrap_or_else(PoisonError::into_inner).remove(draft);
    }

    pub(crate) fn stop_all(&self) {
        let pids = std::mem::take(&mut *self.pids.lock().unwrap_or_else(PoisonError::into_inner));
        for pid in pids.into_values() {
            process::signal_pid_group("-KILL", pid);
        }
        self.controls.lock().unwrap_or_else(PoisonError::into_inner).clear();
    }
}

struct Progress {
    draft: String,
    stages: Vec<SetupStage>,
    tail: VecDeque<String>,
    mailbox: Arc<Mailbox>,
    pushed: Instant,
    dirty: bool,
}

impl Progress {
    fn new(draft: &str, names: Vec<String>, mailbox: Arc<Mailbox>) -> Self {
        Self {
            draft: draft.to_string(),
            stages: names
                .into_iter()
                .map(|name| SetupStage { name, state: SetupStageState::Pending, output_tail: String::new() })
                .collect(),
            tail: VecDeque::new(),
            mailbox,
            pushed: Instant::now(),
            dirty: false,
        }
    }

    fn set(&mut self, index: usize, state: SetupStageState) {
        if let Some(stage) = self.stages.get_mut(index) {
            stage.state = state;
        }
        self.tail.clear();
        self.push(false, None);
    }

    fn skip_from(&mut self, index: usize) {
        for stage in self.stages.iter_mut().skip(index) {
            stage.state = SetupStageState::Skipped;
        }
    }

    fn output(&mut self, index: usize, line: String) {
        self.tail.push_back(line);
        self.tail.drain(..self.tail.len().saturating_sub(TAIL_LINES));
        let mut text = String::new();
        for line in &self.tail {
            if !text.is_empty() {
                text.push('\n');
            }
            text.push_str(line);
        }
        let start = text.ceil_char_boundary(text.len().saturating_sub(TAIL_CHARS));
        text.drain(..start);
        if let Some(stage) = self.stages.get_mut(index) {
            stage.output_tail = text;
        }
        self.dirty = true;
        if self.pushed.elapsed() >= PUSH_INTERVAL {
            self.push(false, None);
        }
    }

    fn flush(&mut self) {
        if self.dirty {
            self.push(false, None);
        }
    }

    fn push(&mut self, done: bool, error: Option<String>) {
        self.pushed = Instant::now();
        self.dirty = false;
        self.mailbox.push(Update::WorktreeSetup {
            thread: self.draft.clone(),
            stages: self.stages.clone(),
            done,
            error,
        });
    }
}

fn forward_lines<R: AsyncRead + Unpin + Send + 'static>(reader: Option<R>, lines: mpsc::UnboundedSender<String>) {
    if let Some(reader) = reader {
        tokio::spawn(async move {
            let mut reader = BufReader::new(reader).lines();
            while let Ok(Some(line)) = reader.next_line().await {
                if lines.send(line).is_err() {
                    break;
                }
            }
        });
    }
}

fn shell() -> String {
    std::env::var("SHELL").ok().filter(|shell| Path::new(shell).is_file()).unwrap_or_else(|| "/bin/sh".to_string())
}

fn stop_script(pid: Option<u32>) {
    let Some(pid) = pid else { return };
    process::signal_pid_group("-TERM", pid);
    tokio::spawn(async move {
        tokio::time::sleep(KILL_GRACE).await;
        process::signal_pid_group("-KILL", pid);
    });
}

async fn run_script(
    setups: &Setups,
    progress: &mut Progress,
    index: usize,
    script: &ProjectScript,
    project: &Path,
    worktree: &Path,
    signal: &mut watch::Receiver<Outcome>,
) -> Result<Outcome, String> {
    let mut command = tokio::process::Command::new(shell());
    command
        .args(["-lc", &script.command])
        .current_dir(worktree)
        .env("LOCAL_STUDIO_PROJECT_ROOT", project)
        .env("LOCAL_STUDIO_WORKTREE_PATH", worktree)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    process::own_group(command.as_std_mut());
    let mut child = command.spawn().map_err(|error| format!("could not run {}: {error}", script.name))?;
    let pid = child.id();
    if let Some(pid) = pid {
        setups.track(&progress.draft, pid);
    }
    let (lines, mut received) = mpsc::unbounded_channel();
    forward_lines(child.stdout.take(), lines.clone());
    forward_lines(child.stderr.take(), lines);
    let mut flush = tokio::time::interval(PUSH_INTERVAL);
    let end = loop {
        tokio::select! {
            Some(line) = received.recv() => progress.output(index, line),
            _ = flush.tick() => progress.flush(),
            status = child.wait() => {
                let rest = async {
                    while let Some(line) = received.recv().await {
                        progress.output(index, line);
                    }
                };
                let _ = tokio::time::timeout(LAST_OUTPUT, rest).await;
                let code = status.ok().and_then(|status| status.code());
                break if code == Some(0) {
                    Ok(Outcome::Ready)
                } else {
                    let status = code.map_or_else(|| "a signal".to_string(), |code| format!("status {code}"));
                    Err(format!("{} exited with {status}.", script.name))
                };
            }
            changed = signal.changed() => {
                let outcome = changed.map_or(Outcome::Cancelled, |()| *signal.borrow());
                stop_script(pid);
                let _ = child.wait().await;
                break Ok(outcome);
            }
        }
    };
    setups.untrack(&progress.draft);
    end
}

impl Workspace {
    pub(crate) fn cancel_worktree_setup(&self, thread: &str) {
        self.signal_setup(thread, Outcome::Cancelled);
    }

    pub(crate) fn skip_worktree_setup(&self, thread: &str) {
        self.signal_setup(thread, Outcome::Local);
    }

    fn signal_setup(&self, thread: &str, signal: Outcome) {
        if !self.inner.setups.signal(thread, signal) {
            self.inner.mailbox.notice(NoticeLevel::Info, format!("{thread} has no worktree setup running."));
        }
    }

    pub(crate) async fn prepare_worktree(
        &self,
        draft: &str,
        project: &Path,
        branch: &str,
        base: Option<&str>,
    ) -> Result<PathBuf, String> {
        let project_key = project.to_string_lossy();
        let scripts: Vec<ProjectScript> = self.read_project(&project_key, |entry| {
            entry.scripts.iter().filter(|script| script.run_on_worktree_setup).cloned().collect()
        });
        let from_origin = self.effective_settings(Some(&project_key)).new_worktrees_start_from_origin;
        let mut names = Vec::with_capacity(scripts.len() + 1);
        names.push("Create worktree".to_string());
        names.extend(scripts.iter().map(|script| script.name.clone()));
        let mut progress = Progress::new(draft, names, Arc::clone(&self.inner.mailbox));
        let mut signal = self.inner.setups.register(draft);
        progress.set(0, SetupStageState::Running);
        let typed = base.map(str::trim).filter(|base| !base.is_empty());
        let origin = if typed.is_none() && from_origin { git::origin_base(project).await } else { None };
        let base = typed.or(origin.as_deref());
        let created = git::create_worktree(project, &self.inner.data_dir.join("worktrees"), branch, base).await;
        let worktree = created.inspect_err(|error| {
            progress.set(0, SetupStageState::Failed);
            progress.skip_from(1);
            progress.push(true, Some(error.clone()));
            self.inner.setups.finish(draft);
        })?;
        self.inner.setups.prepare(draft, canonical(&worktree));
        progress.set(0, SetupStageState::Done);
        let early = *signal.borrow_and_update();
        if early != Outcome::Ready {
            let _ = git::remove_worktree(project, &worktree).await;
            progress.skip_from(1);
            self.inner.setups.finish(draft);
            progress.push(true, early.notice());
            return early.prepared(project, worktree);
        }
        if scripts.is_empty() {
            progress.push(true, None);
            self.inner.setups.finish(draft);
            return Ok(worktree);
        }
        let (ready, outcome) = oneshot::channel();
        let run = SetupRun {
            workspace: self.clone(),
            last_waiting: scripts.iter().rposition(|script| script.wait_for_setup),
            scripts,
            progress,
            signal,
            project: project.to_path_buf(),
            worktree: worktree.clone(),
        };
        self.inner.runtime.spawn(run.run(ready));
        outcome.await.unwrap_or(Outcome::Ready).prepared(project, worktree)
    }
}

const CANCELLED: &str = "Worktree setup was cancelled.";

impl Outcome {
    fn notice(self) -> Option<String> {
        matches!(self, Self::Cancelled).then(|| CANCELLED.to_string())
    }

    fn prepared(self, project: &Path, worktree: PathBuf) -> Result<PathBuf, String> {
        match self {
            Self::Ready => Ok(worktree),
            Self::Local => Ok(project.to_path_buf()),
            Self::Cancelled => Err(CANCELLED.to_string()),
        }
    }
}

struct SetupRun {
    workspace: Workspace,
    scripts: Vec<ProjectScript>,
    last_waiting: Option<usize>,
    progress: Progress,
    signal: watch::Receiver<Outcome>,
    project: PathBuf,
    worktree: PathBuf,
}

impl SetupRun {
    async fn run(mut self, ready: oneshot::Sender<Outcome>) {
        let setups = &self.workspace.inner.setups;
        let mut ready = Some(ready);
        if self.last_waiting.is_none() {
            send_ready(ready.take());
        }
        let mut error = None;
        for (offset, script) in self.scripts.iter().enumerate() {
            let index = offset + 1;
            self.progress.set(index, SetupStageState::Running);
            let end =
                run_script(setups, &mut self.progress, index, script, &self.project, &self.worktree, &mut self.signal)
                    .await;
            match end {
                Ok(Outcome::Ready) => self.progress.set(index, SetupStageState::Done),
                Ok(outcome @ (Outcome::Cancelled | Outcome::Local)) => {
                    self.progress.set(index, SetupStageState::Skipped);
                    self.progress.skip_from(index + 1);
                    if let Some(ready) = ready.take() {
                        let _ = git::remove_worktree(&self.project, &self.worktree).await;
                        self.progress.push(true, outcome.notice());
                        let _ = ready.send(outcome);
                    } else {
                        self.progress.push(true, Some(CANCELLED.to_string()));
                    }
                    setups.finish(&self.progress.draft);
                    return;
                }
                Err(failure) => {
                    self.progress.set(index, SetupStageState::Failed);
                    self.progress.skip_from(index + 1);
                    error = Some(failure);
                    break;
                }
            }
            if Some(offset) == self.last_waiting {
                send_ready(ready.take());
            }
        }
        self.progress.push(true, error);
        send_ready(ready.take());
        setups.finish(&self.progress.draft);
    }
}

fn send_ready(ready: Option<oneshot::Sender<Outcome>>) {
    if let Some(ready) = ready {
        let _ = ready.send(Outcome::Ready);
    }
}
