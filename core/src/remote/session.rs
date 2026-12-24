use std::collections::{HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use local_studio_remote::wire::{
    unpack, Action, Answer, Changes, Delivery as WireDelivery, Down, ImageSource, Level, Load, Part, Picture, Prompt,
    Query, Start, Up, Workspace as Place, LARGEST,
};
use local_studio_remote::{Incoming, Outgoing, SocketError};
use serde::{Deserialize, Serialize};
use tokio::sync::{mpsc, oneshot, Notify};
use tokio::time::{sleep_until, Instant};

use super::view::{self, Seek, Told, View};
use crate::mailbox::{Mailbox, ViewerId};
use crate::model::{Delivery, ImageAttachment, PromptDraft, ThreadSettings, UndoOutcome, Update, WorktreeChoice};
use crate::search;
use crate::studio::{Command, Launch, Waker};
use crate::workspace::model::DiffScope;
use crate::workspace::Workspace;

const FLUSH_EVERY: Duration = Duration::from_millis(40);
const LEDGER: usize = 256;
const HITS: u32 = 40;
const SILENT_FOR: Duration = Duration::from_secs(30);
const INTERRUPTED: &str =
    "Local Studio stopped before it could confirm this, so it may already be done. Look before you try again.";
const TOO_LARGE: &str = "This message is too large to send from a phone. Send fewer or smaller photos.";
const NOT_OPEN: &str = "Open the thread first.";
const UNREADABLE: &str = "The host could not read this message. Update both apps and send it again.";
const NOT_SEEN: &str = "The connection was lost before this reached the host. Look at the thread before you try again.";

#[derive(Clone)]
pub(crate) struct Desk {
    pub(crate) commands: mpsc::UnboundedSender<Command>,
    pub(crate) asks: std::sync::mpsc::Sender<search::Ask>,
    pub(crate) mailbox: Arc<Mailbox>,
    pub(crate) workspace: Workspace,
}

impl Desk {
    pub(crate) fn new(
        commands: &mpsc::UnboundedSender<Command>,
        asks: &std::sync::mpsc::Sender<search::Ask>,
        mailbox: &Arc<Mailbox>,
        workspace: &Workspace,
    ) -> Self {
        Self {
            commands: commands.clone(),
            asks: asks.clone(),
            mailbox: Arc::clone(mailbox),
            workspace: workspace.clone(),
        }
    }
}

pub(super) struct Attach {
    pub(super) outgoing: Outgoing,
    pub(super) incoming: Incoming,
    pub(super) rows: Option<u64>,
}

#[derive(Default)]
struct Bell(Notify);

impl Waker for Bell {
    fn wake(&self) {
        self.0.notify_one();
    }
}

#[derive(Clone, Serialize, Deserialize)]
enum Outcome {
    Taken,
    Starting,
    Done { thread: Option<String> },
    Failed { message: String },
}

#[derive(Clone, Serialize, Deserialize)]
struct Entry {
    id: String,
    outcome: Outcome,
}

impl Outcome {
    fn open(&self) -> bool {
        matches!(self, Self::Taken | Self::Starting)
    }
}

struct Ledger {
    path: PathBuf,
    entries: VecDeque<Entry>,
}

impl Ledger {
    fn open(path: PathBuf) -> Self {
        let mut entries: VecDeque<Entry> =
            std::fs::read(&path).ok().and_then(|bytes| serde_json::from_slice(&bytes).ok()).unwrap_or_default();
        for entry in &mut entries {
            if entry.outcome.open() {
                entry.outcome = Outcome::Failed { message: INTERRUPTED.to_owned() };
            }
        }
        Self { path, entries }
    }

    fn outcome(&self, id: &str) -> Option<&Outcome> {
        self.entries.iter().find(|entry| entry.id == id).map(|entry| &entry.outcome)
    }

    fn take(&mut self, id: &str, outcome: Outcome) -> Result<(), String> {
        while self.entries.len() >= LEDGER {
            self.entries.pop_front();
        }
        self.entries.push_back(Entry { id: id.to_owned(), outcome });
        self.save()
    }

    fn settle(&mut self, id: &str, outcome: Outcome) -> bool {
        let open = |entry: &&mut Entry| entry.id == id && entry.outcome.open();
        let Some(entry) = self.entries.iter_mut().find(open) else { return false };
        entry.outcome = outcome;
        self.save().ok();
        true
    }

    fn save(&self) -> Result<(), String> {
        let temporary = self.path.with_extension("tmp");
        serde_json::to_vec(&self.entries)
            .map_err(std::io::Error::from)
            .and_then(|bytes| std::fs::write(&temporary, bytes))
            .and_then(|()| std::fs::rename(&temporary, &self.path))
            .map_err(|error| format!("The host could not record this, so it did nothing: {error}"))
    }
}

pub(super) struct Session {
    desk: Desk,
    viewer: ViewerId,
    bell: Arc<Bell>,
    ledger: Ledger,
    view: View,
    told: Option<Told>,
    upload: Option<(String, Vec<u8>)>,
    pages: (mpsc::UnboundedSender<Down>, mpsc::UnboundedReceiver<Down>),
    projects: HashSet<String>,
    folders: HashMap<String, String>,
}

struct Line {
    outgoing: Outgoing,
    incoming: Incoming,
    silent_at: Instant,
}

enum Step {
    Attach(Option<Attach>),
    Up(Result<Option<Up>, SocketError>),
    Page(Down),
    Flush,
    Rang,
}

impl Session {
    pub(super) fn new(desk: Desk, ledger: PathBuf) -> Self {
        let bell = Arc::new(Bell::default());
        let viewer = desk.mailbox.join(Arc::clone(&bell) as Arc<dyn Waker>);
        Self {
            desk,
            viewer,
            bell,
            ledger: Ledger::open(ledger),
            view: View::default(),
            told: None,
            upload: None,
            pages: mpsc::unbounded_channel(),
            projects: HashSet::new(),
            folders: HashMap::new(),
        }
    }

    pub(super) async fn run(mut self, mut attaches: mpsc::UnboundedReceiver<Attach>, presence: impl Fn(bool)) {
        let mut line: Option<Line> = None;
        let mut rang = false;
        let mut flush_at = Instant::now();
        let mut newer: Option<Option<Attach>> = None;
        loop {
            let silent_at = line.as_ref().map(|line| line.silent_at);
            let step = if let Some(attach) = newer.take() {
                Step::Attach(attach)
            } else {
                tokio::select! {
                    biased;
                    attach = attaches.recv() => Step::Attach(attach),
                    () = sleep_until(flush_at), if rang => Step::Flush,
                    () = self.bell.0.notified(), if !rang => Step::Rang,
                    Some(page) = self.pages.1.recv() => Step::Page(page),
                    up = async {
                        match line.as_mut() {
                            Some(line) => line.incoming.receive().await,
                            None => std::future::pending().await,
                        }
                    } => Step::Up(up),
                    () = async {
                        match silent_at {
                            Some(at) => sleep_until(at).await,
                            None => std::future::pending().await,
                        }
                    } => Step::Up(Err(SocketError::Timeout)),
                }
            };
            let mut downs = Vec::new();
            if let (Step::Up(Ok(_)), Some(line)) = (&step, line.as_mut()) {
                line.silent_at = Instant::now() + SILENT_FOR;
            }
            match step {
                Step::Attach(None) => {
                    if let Some(mut line) = line {
                        line.outgoing.close().await;
                        presence(false);
                    }
                    self.command(Command::Leave { viewer: self.viewer });
                    return;
                }
                Step::Attach(Some(attach)) => {
                    if line.is_none() {
                        presence(true);
                    } else {
                        self.unlink();
                    }
                    self.updates(&mut Vec::new());
                    self.view = View::new(attach.rows, self.told.take());
                    self.select(None);
                    self.command(Command::Join { viewer: self.viewer });
                    line = Some(Line {
                        outgoing: attach.outgoing,
                        incoming: attach.incoming,
                        silent_at: Instant::now() + SILENT_FOR,
                    });
                    downs.push(Down::Pong);
                    downs.extend(load().map(|load| Down::Load { load }));
                }
                Step::Page(page) => downs.push(page),
                Step::Up(Ok(Some(up))) => self.up(up, &mut downs),
                Step::Up(Ok(None)) => downs.push(Down::Pong),
                Step::Up(Err(_)) => {
                    line = None;
                    self.unlink();
                    presence(false);
                }
                Step::Rang => {
                    rang = true;
                    continue;
                }
                Step::Flush => {
                    rang = false;
                    flush_at = Instant::now() + FLUSH_EVERY;
                    self.updates(&mut downs);
                }
            }
            if downs.is_empty() {
                continue;
            }
            if let Some(open) = line.as_mut() {
                let started = Instant::now();
                let sent = tokio::select! {
                    sent = open.outgoing.send(&downs) => sent.is_ok(),
                    attach = attaches.recv() => {
                        newer = Some(attach);
                        false
                    }
                };
                open.silent_at += started.elapsed();
                if !sent {
                    line = None;
                    self.unlink();
                    presence(false);
                }
            }
        }
    }

    fn unlink(&mut self) {
        self.told = std::mem::take(&mut self.view).told();
        self.select(None);
    }

    fn command(&self, command: Command) {
        self.desk.commands.send(command).ok();
    }

    fn select(&self, thread: Option<String>) {
        self.command(Command::SelectThread { viewer: self.viewer, thread });
    }

    fn up(&mut self, up: Up, downs: &mut Vec<Down>) {
        match up {
            Up::Ping => {
                downs.push(Down::Pong);
                downs.extend(load().map(|load| Down::Load { load }));
            }
            Up::Open { thread, have } => {
                self.updates(downs);
                self.view.open(thread.clone(), have);
                self.select(thread);
            }
            Up::Older { thread } => self.view.older(&thread, downs),
            Up::Around { thread, snippet, query } => {
                self.updates(downs);
                self.view.around(&thread, Seek { snippet, query }, downs);
            }
            Up::Latest { thread, have } => {
                let (answer, read) = oneshot::channel();
                self.command(Command::ReadThread { thread: thread.clone(), answer });
                let pages = self.pages.0.clone();
                tokio::spawn(async move {
                    let page = read.await.ok().map(|(info, items)| view::latest(&thread, have, &info, items));
                    pages.send(Down::Latest { thread, page }).ok();
                });
            }
            Up::Ask { id, query } => {
                if let Err(message) = self.ask(&id, query, downs) {
                    downs.push(Down::Failed { id, message });
                }
            }
            Up::Did { id } => match self.ledger.outcome(&id) {
                Some(outcome) => downs.extend(told(id, outcome.clone())),
                None => downs.push(Down::Failed { id, message: NOT_SEEN.to_owned() }),
            },
            Up::Part { part } => self.part(part, downs),
            Up::Do { id, action } => {
                if let Some(outcome) = self.ledger.outcome(&id) {
                    downs.extend(told(id, outcome.clone()));
                    return;
                }
                let taken = if matches!(action, Action::Start { .. }) { Outcome::Starting } else { Outcome::Taken };
                let taken = self.ledger.take(&id, taken);
                if let Err(message) = taken.and_then(|()| self.act(&id, action)) {
                    self.settle(id, Outcome::Failed { message }, downs);
                }
            }
        }
    }

    fn part(&mut self, part: Part, downs: &mut Vec<Down>) {
        let Part { id, at, size, bytes } = part;
        if let Some(outcome) = self.ledger.outcome(&id) {
            downs.extend(told(id, outcome.clone()));
            return;
        }
        let mut held = self.upload.take().filter(|(known, _)| *known == id).map(|(_, held)| held).unwrap_or_default();
        if held.len() == at {
            held.extend(bytes);
        }
        if size > LARGEST {
            downs.push(Down::Failed { id, message: TOO_LARGE.to_owned() });
        } else if held.len() < size {
            downs.push(Down::Held { id: id.clone(), bytes: held.len() });
            self.upload = Some((id, held));
        } else if let Some(whole @ Up::Do { .. }) = unpack(&held) {
            self.up(whole, downs);
        } else {
            downs.push(Down::Failed { id, message: UNREADABLE.to_owned() });
        }
    }

    fn settle(&mut self, id: String, outcome: Outcome, downs: &mut Vec<Down>) {
        if self.ledger.settle(&id, outcome.clone()) {
            downs.extend(told(id, outcome));
        }
    }

    fn folder(&self, thread: &str) -> Result<String, String> {
        self.folders.get(thread).cloned().ok_or_else(|| NOT_OPEN.to_owned())
    }

    fn project(&self, project: Option<String>) -> Result<Option<String>, String> {
        match project {
            Some(id) if !self.projects.contains(&id) => Err("That project is no longer on this host.".to_owned()),
            known => Ok(known),
        }
    }

    fn act(&self, id: &str, action: Action) -> Result<(), String> {
        let request = self.viewer.request(id);
        let learn = self.desk.workspace.autocomplete_on();
        let command = match action {
            Action::Send { thread, prompt, delivery } => {
                let delivery = match delivery {
                    WireDelivery::Queue => Delivery::Queue,
                    WireDelivery::Steer => Delivery::Steer,
                    WireDelivery::Default => Delivery::Default,
                };
                self.command(Command::Send { request, thread, prompt: draft(prompt), delivery, learn });
                return Ok(());
            }
            Action::Start { start } => {
                let Start { project, prompt, provider, model, thinking_level, workspace } = start;
                let worktree = match workspace {
                    Place::Local => WorktreeChoice::Local,
                    Place::NewWorktree { branch, base } => WorktreeChoice::NewWorktree { branch, base },
                    Place::Default => WorktreeChoice::Default,
                };
                let project = self.project(project)?;
                let settings = ThreadSettings { provider, model, thinking_level, worktree };
                let launch = Launch { draft: request, project, prompt: draft(prompt), settings, fan_out: None, learn };
                self.command(Command::StartThread { launch });
                return Ok(());
            }
            Action::Fork { thread } => {
                self.command(Command::ForkThread { draft: request, thread });
                return Ok(());
            }
            Action::Undo { thread } => {
                self.command(Command::UndoTurn { request, thread });
                return Ok(());
            }
            Action::Commit { thread, message } => {
                self.desk.workspace.commit(request, self.folder(&thread)?, message);
                return Ok(());
            }
            Action::Push { thread } => {
                self.desk.workspace.push_branch(request, self.folder(&thread)?);
                return Ok(());
            }
            Action::Pull { thread } => {
                self.desk.workspace.pull(request, self.folder(&thread)?);
                return Ok(());
            }
            Action::OpenPull { thread, title, body, draft } => {
                self.desk.workspace.create_pull_request(request, self.folder(&thread)?, title, body, draft);
                return Ok(());
            }
            Action::Stop { thread } => Command::Abort { thread },
            Action::SendQueuedNow { thread, queued } => Command::SendQueuedNow { thread, queued },
            Action::RemoveQueued { thread, queued } => Command::RemoveQueued { viewer: self.viewer, thread, queued },
            Action::Rename { thread, title } => Command::RenameThread { thread, title },
            Action::Delete { thread } => Command::DeleteThread { thread },
            Action::Archive { thread, on } => Command::SetArchived { thread, archived: on },
            Action::Pin { thread, on } => Command::SetPinned { thread, pinned: on },
            Action::Settle { thread, on } => Command::SetSettled { thread, settled: on },
            Action::Snooze { thread, until } => Command::Snooze { thread, until },
            Action::Unread { thread, on } => Command::MarkUnread { thread, unread: on },
            Action::SetModel { thread, provider, model } => Command::SetModel { thread, provider, model },
            Action::SetThinking { thread, level } => Command::SetThinkingLevel { thread, level },
            Action::Compact { thread } => Command::Compact { thread },
            Action::CancelAgent { thread, agent } => Command::CancelSubagent { thread, child: agent },
        };
        self.command(command);
        self.command(Command::Settled { request });
        Ok(())
    }

    fn ask(&self, id: &str, query: Query, downs: &mut Vec<Down>) -> Result<(), String> {
        let request = self.viewer.request(id);
        match query {
            Query::Item { thread, index } => {
                let item = self.view.item(&thread, index).ok_or_else(|| NOT_OPEN.to_owned())?;
                downs.push(Down::Answer { id: id.to_owned(), answer: view::whole(item) });
            }
            Query::Image { thread, source } => self.command(match source {
                ImageSource::Message { entry, index } => Command::LoadMessageImage { request, thread, entry, index },
                ImageSource::Tool { call, index } => Command::LoadToolImage { request, thread, call, index },
            }),
            Query::Diff { thread, changes } => {
                let folder = self.folder(&thread)?;
                let scope = match changes {
                    Changes::WorkingTree => DiffScope::WorkingTree,
                    Changes::Branch => DiffScope::Branch { base: None },
                    Changes::LatestTurn => DiffScope::LatestTurn { thread },
                };
                self.desk.workspace.load_diff(request, folder, scope);
            }
            Query::Search { text } => {
                let asked = self.desk.mailbox.ask_search(&request);
                self.desk
                    .asks
                    .send(search::Ask { asked, request, query: text, limit: HITS })
                    .ok()
                    .ok_or("Thread search has stopped on the host.")?;
            }
            Query::Commands { project } => {
                self.command(Command::ListCommands { request, project: self.project(project)? });
            }
            Query::Fleet => self.desk.workspace.local_snapshot(request),
        }
        Ok(())
    }

    fn updates(&mut self, downs: &mut Vec<Down>) {
        for update in self.desk.mailbox.drain(self.viewer) {
            self.update(update, downs);
        }
        self.view.settle(downs);
    }

    fn done(&mut self, request: &str, thread: Option<String>, downs: &mut Vec<Down>) {
        self.settle(ViewerId::asker(request).1.to_owned(), Outcome::Done { thread }, downs);
    }

    fn update(&mut self, update: Update, downs: &mut Vec<Down>) {
        match update {
            Update::Connection { state } => downs.push(Down::Host { state: view::host(state) }),
            Update::Projects { projects } => {
                self.projects = projects.iter().map(|project| project.id.clone()).collect();
                downs.push(Down::Projects { projects: view::projects(projects) });
            }
            Update::Threads { threads } => self.view.rows(&threads, downs),
            Update::Models { models, favorites, hidden } => {
                downs.push(Down::Models { models: view::models(models, &favorites, &hidden) });
            }
            Update::Thread { thread, info } => {
                self.folders.insert(thread.clone(), info.cwd.clone());
                if let Some(folder) = self.view.info(&thread, &info, downs) {
                    self.desk.workspace.git_status(folder);
                }
            }
            Update::Transcript { thread, op } => self.view.transcript(&thread, op, downs),
            Update::Queue { thread, queued } => downs.push(Down::Queue { thread, queued: view::queued(queued) }),
            Update::Subagents { thread, agents } => {
                downs.push(Down::Agents { thread, agents: view::agents(agents) });
            }
            Update::GitStatus { project, status } => self.view.git(&project, &status, downs),
            Update::Notification { thread, kind, title, body } => {
                downs.push(Down::Alert { thread, kind: view::alert(kind), title, body });
            }
            Update::Notice { level, text } => downs.push(Down::Notice { level: view::level(level), text }),
            Update::RequestDone { request, .. } | Update::PullRequests { request, .. } => {
                self.done(&request, None, downs);
            }
            Update::Sent { request, thread } => self.done(&request, Some(thread), downs),
            Update::ThreadStarted { draft, thread } => {
                if matches!(self.ledger.outcome(ViewerId::asker(&draft).1), Some(Outcome::Taken)) {
                    self.done(&draft, Some(thread), downs);
                }
            }
            Update::TurnUndone { request, outcome, .. } => match outcome {
                UndoOutcome::Restored { text, not_undone, .. } => {
                    let level = if not_undone.is_empty() { Level::Info } else { Level::Warning };
                    downs.push(Down::Notice { level, text: text.trim_end().to_owned() });
                    self.done(&request, None, downs);
                }
                UndoOutcome::NothingToUndo => self.refuse(&request, "There is nothing to undo.", downs),
                UndoOutcome::RunInProgress => self.refuse(&request, "Stop the run before you undo.", downs),
            },
            Update::RequestFailed { request, message } => {
                let id = ViewerId::asker(&request).1.to_owned();
                if self.ledger.outcome(&id).is_some() {
                    self.settle(id, Outcome::Failed { message }, downs);
                } else {
                    downs.push(Down::Failed { id, message });
                }
            }
            Update::MessageImage { request, mime_type, data } => {
                answered(&request, Answer::Image { image: Picture { mime_type, data } }, downs);
            }
            Update::Diff { request, files } => answered(&request, view::diff(files), downs),
            Update::ThreadSearch { request, hits } => answered(&request, view::hits(hits), downs),
            Update::Commands { request, commands } => answered(&request, view::commands(commands), downs),
            Update::Local { request, snapshot } => answered(&request, view::fleet(snapshot), downs),
            Update::ComposerText { thread, text } => downs.push(Down::Draft { thread, text }),
            Update::ArchivedThreads { .. }
            | Update::Suggestion { .. }
            | Update::DaemonDefault { .. }
            | Update::Skills { .. }
            | Update::ComputerUse { .. }
            | Update::ComputerBar { .. }
            | Update::ComputerSwitch { .. }
            | Update::BrowserUse { .. }
            | Update::LssUse { .. }
            | Update::Swarms { .. }
            | Update::Branches { .. }
            | Update::TurnDiff { .. }
            | Update::Files { .. }
            | Update::FileContent { .. }
            | Update::SearchResults { .. }
            | Update::PullRequestDetail { .. }
            | Update::Devices { .. }
            | Update::TerminalOpened { .. }
            | Update::TerminalFrame { .. }
            | Update::TerminalText { .. }
            | Update::TerminalExited { .. }
            | Update::Usage { .. }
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
            | Update::Remote { .. }
            | Update::Release { .. }
            | Update::RemotePairing { .. } => {}
        }
    }

    fn refuse(&mut self, request: &str, message: &str, downs: &mut Vec<Down>) {
        let id = ViewerId::asker(request).1.to_owned();
        self.settle(id, Outcome::Failed { message: message.to_owned() }, downs);
    }
}

fn load() -> Option<Load> {
    let average = if cfg!(target_os = "macos") {
        let asked = std::process::Command::new("sysctl").args(["-n", "vm.loadavg"]).env("LC_ALL", "C").output().ok()?;
        String::from_utf8(asked.stdout).ok()?
    } else {
        std::fs::read_to_string("/proc/loadavg").ok()?
    };
    let (whole, part) = average.split_whitespace().find_map(|word| word.split_once('.'))?;
    let hundredths = whole.parse::<u32>().ok()?.checked_mul(100)?.checked_add(part.parse().ok()?)?;
    let cores = u32::try_from(std::thread::available_parallelism().ok()?.get()).ok()?;
    Some(Load { cores, hundredths })
}

fn told(id: String, outcome: Outcome) -> Option<Down> {
    match outcome {
        Outcome::Taken | Outcome::Starting => None,
        Outcome::Done { thread } => Some(Down::Done { id, thread }),
        Outcome::Failed { message } => Some(Down::Failed { id, message }),
    }
}

fn answered(request: &str, answer: Answer, downs: &mut Vec<Down>) {
    downs.push(Down::Answer { id: ViewerId::asker(request).1.to_owned(), answer });
}

fn draft(prompt: Prompt) -> PromptDraft {
    PromptDraft {
        text: prompt.text,
        images: prompt
            .images
            .into_iter()
            .map(|image| ImageAttachment { mime_type: image.mime_type, data: image.data })
            .collect(),
        files: Vec::new(),
    }
}
