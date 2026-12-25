use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use base64::prelude::{Engine as _, BASE64_STANDARD};
use decide::{Phase, Report, Run, Seen};
use eukhe_client::daemon_client::{DaemonClient, DaemonClientEvent, RequestRejected, LONG_RUNNING_REQUEST_TIMEOUT_MS};
use eukhe_client::saved_sessions;
use eukhe_types::acceptance::AcceptanceSeed;
use eukhe_types::ai::{ImageContent, ServiceTier, UserContent, UserContentBlock};
use eukhe_types::daemon::{
    DaemonClientKind, DaemonCommand, DaemonErrorInfo, DaemonServerCapability, DaemonSessionClosedReason,
    DaemonSessionSnapshot, DetachReason, ForkPosition, PromptInput, SessionEvent, StreamingBehavior, WorkerLiveness,
    IDLE_SHUTDOWN_CAPABILITY,
};
use eukhe_types::session::AgentMessage;
use eukhe_types::undo::{undo_text, DiffScope};
use local_studio_search::{Entry, Stale};
use serde::de::value::StrDeserializer;
use serde::de::IgnoredAny;
use serde::{Deserialize, Deserializer, Serialize};
#[expect(
    clippy::disallowed_types,
    reason = "eukhe-client answers every daemon command and roster entry as untyped JSON"
)]
use serde_json::Value;
use tokio::sync::{mpsc, oneshot, watch};
use tokio::time::Instant;

mod skill_runs;

use crate::autocomplete::{self, Ask};
use crate::browser::{Browser, BrowserUse};
use crate::computer;
use crate::daemon::{self, DaemonQuery};
use crate::distill::DistillRequest;
use crate::images;
use crate::lss::{self, Lss, LssUse};
use crate::mailbox::{Mailbox, ViewerId};
use crate::mcp::Servers;
use crate::model::{
    Block, ComputerAccess, ComputerUse, Connection, ContextUsage, DaemonMismatch, Delivery, Item, ItemKind, ModelKey,
    ModelOption, ModelRef, NoticeLevel, NotificationKind, PromptDraft, ReportLine, Subagent, ThreadInfo, ThreadRow,
    ThreadSettings, TranscriptOp, TurnDiffOutcome, UndoOutcome, Update, WorktreeChoice,
};
use crate::oneshot::TextGen;
use crate::optimize::OptimizeTarget;
use crate::remote::{Desk, Remote, RemoteTunnel};
use crate::search;
use crate::session::{self, Lane, LiveState};
use crate::skills::{self, Resources};
use crate::store::{self, Store, StoredProject, ThreadFlags};
use crate::swarm::{self, SwarmRun, SwarmState};
use crate::threads::{self, ChildRow, Facts, GitHead, InboxPrefs, RosterRow, SavedRow};
use crate::transcript::{self, SettledTurn, Transcript};
use crate::updates;
use crate::workspace::model::{FollowUpBehavior, NewThreadWorkspace, PullRequest, ResponseStreaming, Settings};
use crate::workspace::{now_ms, Workspace};

const RECONNECT_DELAY: Duration = Duration::from_secs(1);
const SHUTDOWN_TIMEOUT: Duration = Duration::from_secs(3);
const TIMER_PERIOD: Duration = Duration::from_secs(15);
const NOTICE_AFTER_MS: i64 = 5000;
const EVENT_BURST: usize = 512;
const NEW_THREAD_TITLE: &str = "New thread";
const UNANSWERED: &str = "This message may have been sent. Look in the thread before you send it again.";
const SHARED_FOLDER: &str = "Another Local Studio is running on the same data folder. Quit one of them: each overwrites the pins, projects and unread marks the other saves.";
const BODY_LIMIT: usize = 140;
const GENERATED_TITLE_LIMIT: usize = 80;
const TITLE_QUESTION: &str =
    "Reply with a concise 3-7 word title for this conversation, no punctuation. Reply with the title only.";
const TITLE_CONTEXT_LIMIT: usize = 4000;
const STOP_GRACE: Duration = Duration::from_secs(5);
const START_GRACE: Duration = Duration::from_secs(30);
const RELINK_DELAY: Duration = Duration::from_secs(1);
const RELINK_ATTEMPTS: u32 = 20;
const PROBE_TIMEOUT_MS: u64 = 5_000;
const KILL_TIMEOUT_MS: u64 = 15_000;
const INDEX_INLINE_BYTES: usize = 256 * 1024;
const SWARM_PERIOD: Duration = Duration::from_secs(2);
const SWARM_GUIDE: &str = "swarm.md";

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "ffi", derive(uniffi::Record))]
pub struct DaemonLaunch {
    pub program: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "ffi", derive(uniffi::Record))]
pub struct StudioConfig {
    pub socket_path: Option<String>,
    pub session_dir: Option<String>,
    pub data_dir: Option<String>,
    pub launch: Option<DaemonLaunch>,
    pub controller_main: Option<String>,
    pub optimizer_skill: Option<String>,
    pub browser_executable: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "ffi", derive(uniffi::Error))]
pub enum StudioError {
    Runtime { message: String },
    Config { message: String },
}

impl fmt::Display for StudioError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Runtime { message } => write!(formatter, "could not start the Local Studio core: {message}"),
            Self::Config { message } => write!(formatter, "invalid Local Studio configuration: {message}"),
        }
    }
}

impl std::error::Error for StudioError {}

#[cfg_attr(feature = "ffi", uniffi::export(with_foreign))]
pub trait Waker: Send + Sync {
    fn wake(&self);
}

pub(crate) struct Launch {
    pub(crate) draft: String,
    pub(crate) project: Option<String>,
    pub(crate) prompt: PromptDraft,
    pub(crate) settings: ThreadSettings,
    pub(crate) fan_out: Option<String>,
    pub(crate) learn: bool,
}

enum Place {
    Folder(String),
    NewWorktree { project: String, branch: String, base: Option<String> },
}

pub(crate) enum Command {
    ReadThread {
        thread: String,
        answer: oneshot::Sender<(ThreadInfo, Vec<Item>)>,
    },
    AddProject {
        path: String,
    },
    RemoveProject {
        project: String,
    },
    RenameProject {
        project: String,
        name: String,
    },
    SetProjectIcon {
        project: String,
        icon: Option<String>,
    },
    SelectThread {
        viewer: ViewerId,
        thread: Option<String>,
    },
    Join {
        viewer: ViewerId,
    },
    Leave {
        viewer: ViewerId,
    },
    StartThread {
        launch: Launch,
    },
    StartIn {
        launch: Launch,
        worktree: Arc<Path>,
    },
    StartThreads {
        draft: String,
        project: Option<String>,
        prompt: PromptDraft,
        settings: ThreadSettings,
        models: Vec<ModelKey>,
        learn: bool,
    },
    Send {
        request: String,
        thread: String,
        prompt: PromptDraft,
        delivery: Delivery,
        learn: bool,
    },
    Abort {
        thread: String,
    },
    SendQueuedNow {
        thread: String,
        queued: String,
    },
    RemoveQueued {
        viewer: ViewerId,
        thread: String,
        queued: String,
    },
    RenameThread {
        thread: String,
        title: String,
    },
    DeleteThread {
        thread: String,
    },
    SetArchived {
        thread: String,
        archived: bool,
    },
    SetPinned {
        thread: String,
        pinned: bool,
    },
    SetSettled {
        thread: String,
        settled: bool,
    },
    Snooze {
        thread: String,
        until: Option<i64>,
    },
    MarkUnread {
        thread: String,
        unread: bool,
    },
    EditFromHere {
        thread: String,
        entry: String,
    },
    ForkThread {
        draft: String,
        thread: String,
    },
    Settled {
        request: String,
    },
    Compact {
        thread: String,
    },
    SetModel {
        thread: String,
        provider: String,
        model: String,
    },
    SetThinkingLevel {
        thread: String,
        level: String,
    },
    LoadModels {
        answer: Option<(String, String)>,
    },
    SetFavoriteModel {
        provider: String,
        model: String,
        favorite: bool,
    },
    ListCommands {
        request: String,
        project: Option<String>,
    },
    ListSkills {
        request: String,
        project: Option<String>,
    },
    ListArchived {
        request: String,
    },
    Indexed {
        batch: Vec<local_studio_search::Fresh>,
    },
    ModelsLoaded {
        epoch: u64,
        switch_epoch: u64,
        catalog: Result<Catalog, String>,
        fresh: Result<Fresh, String>,
    },
    Renamed {
        thread: String,
        title: String,
    },
    ReorderPinned {
        threads: Vec<String>,
    },
    SetAutoSettle {
        thread: String,
        enabled: bool,
    },
    SetHiddenModel {
        provider: String,
        model: String,
        hidden: bool,
    },
    RegenerateTitle {
        thread: String,
    },
    TitleGenerated {
        thread: String,
        result: Result<String, String>,
    },
    SetServiceTier {
        thread: String,
        tier: Option<String>,
    },
    SetComputerUse {
        request: String,
        enabled: bool,
    },
    SetBrowserUse {
        request: String,
        on: bool,
    },
    SetLssUse {
        request: String,
        on: bool,
    },
    LssInstalled {
        request: String,
        installed: Result<(), String>,
    },
    RestartThread {
        thread: String,
    },
    CancelSubagent {
        thread: String,
        child: String,
    },
    CancelSwarm {
        thread: String,
        run: String,
    },
    RefreshSwarms {
        thread: String,
    },
    LoadMessageImage {
        request: String,
        thread: String,
        entry: String,
        index: u32,
    },
    LoadToolImage {
        request: String,
        thread: String,
        call: String,
        index: u32,
    },
    UndoTurn {
        request: String,
        thread: String,
    },
    TurnDiff {
        request: String,
        thread: String,
    },
    Verify {
        thread: String,
        attempt: u32,
        relink: bool,
    },
    StopCheck {
        thread: String,
        at: i64,
    },
    RestartDaemon {
        force: bool,
    },
    DistillSkill {
        request: String,
        distill: DistillRequest,
    },
    CancelDistill {
        id: String,
    },
    ForgetDistill {
        id: String,
    },
    OptimizeInference {
        request: String,
        target: OptimizeTarget,
    },
    Shutdown {
        done: std::sync::mpsc::Sender<()>,
    },
}

#[cfg_attr(feature = "ffi", derive(uniffi::Object))]
pub struct Studio {
    commands: mpsc::UnboundedSender<Command>,
    asks: std::sync::mpsc::Sender<search::Ask>,
    mailbox: Arc<Mailbox>,
    pub(crate) workspace: Workspace,
    autocomplete: std::sync::mpsc::Sender<Ask>,
    remote: Remote,
    pub(crate) updates: mpsc::UnboundedSender<updates::Ask>,
    _runtime: tokio::runtime::Runtime,
}

#[cfg_attr(feature = "ffi", uniffi::export)]
impl Studio {
    #[cfg_attr(feature = "ffi", uniffi::constructor)]
    #[expect(clippy::too_many_lines, reason = "one actor built in place, a line per field")]
    pub fn new(config: StudioConfig, waker: Arc<dyn Waker>) -> Result<Arc<Self>, StudioError> {
        let socket = daemon::socket_path(config.socket_path.as_deref());
        let data_dir =
            store::data_dir(config.data_dir.as_deref()).map_err(|message| StudioError::Config { message })?;
        std::fs::create_dir_all(&data_dir)
            .map_err(|error| StudioError::Config { message: format!("create {}: {error}", data_dir.display()) })?;
        let store = Store::open(&data_dir).map_err(|error| StudioError::Config { message: format!("{error:#}") })?;
        let home = eukhe_types::platform::home_dir()
            .ok_or_else(|| StudioError::Config { message: "HOME is not set".to_string() })?;
        let session_dir = config.session_dir.map(PathBuf::from);
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .thread_name("local-studio-core")
            .enable_all()
            .build()
            .map_err(|error| StudioError::Runtime { message: error.to_string() })?;
        let mailbox = Arc::new(Mailbox::new(waker));
        if !store.alone() {
            mailbox.notice(NoticeLevel::Warning, SHARED_FOLDER);
        }
        let (client_slot, client_watch) = watch::channel(None);
        let (engine, engine_watch) = watch::channel(None);
        let query = DaemonQuery::new(client_watch.clone(), session_dir.clone());
        let home = home.to_string_lossy().into_owned();
        let text = TextGen::new(client_watch, session_dir.clone(), home.clone());
        let controller_main = config.controller_main.map(PathBuf::from);
        let (commands, receiver) = mpsc::unbounded_channel();
        let workspace = Workspace::new(
            runtime.handle().clone(),
            Arc::clone(&mailbox),
            commands.clone(),
            data_dir.clone(),
            query,
            controller_main,
            text.clone(),
        );
        workspace.start_kernel(daemon::kernel_program(config.launch.as_ref()));
        let browser = Browser::find(Servers::find(config.launch.as_ref()), config.browser_executable);
        let lss = Lss::find(Servers::find(config.launch.as_ref()), &data_dir);
        let autocomplete = autocomplete::spawn(&data_dir, Arc::clone(&mailbox), workspace.settings());
        let settings = workspace.settings();
        let pull_requests = workspace.pull_requests_changed();
        let shared = Arc::new(search::Shared::default());
        let remote_dir = data_dir.clone();
        let actor = Actor {
            socket,
            session_dir,
            launch: config.launch,
            home,
            mailbox: Arc::clone(&mailbox),
            workspace: workspace.clone(),
            settings,
            pull_requests,
            text,
            itself: commands.clone(),
            client_slot,
            client: None,
            store,
            saved: HashMap::new(),
            roster: HashMap::new(),
            first_seen: HashMap::new(),
            children: HashMap::new(),
            threads: HashMap::new(),
            by_active: HashMap::new(),
            heads: HashMap::new(),
            models: Vec::new(),
            models_waiting: Vec::new(),
            utility: None,
            titles: HashMap::new(),
            last_rows: None,
            saved_list: SavedList::Unread,
            protected: None,
            dirty: true,
            bundled: None,
            interactive: true,
            daemon: None,
            daemon_pushed: None,
            computer: HashMap::new(),
            computer_bar: None,
            computer_switch: None,
            browser,
            browser_use: None,
            lss,
            lss_use: None,
            switch_epoch: 0,
            models_epoch: 0,
            state_file: StateFile::Written,
            notice_due: None,
            search: Arc::clone(&shared),
            reindex_all: true,
            retext: Vec::new(),
            no_text: Arc::from(""),
            autocomplete: autocomplete.clone(),
            data_dir,
            optimizer_skill: config.optimizer_skill.filter(|value| !value.is_empty()).map(PathBuf::from),
            skill_roles: HashMap::new(),
            engine,
        };
        runtime.spawn(actor.run(receiver));
        let (updates, update_asks) = mpsc::unbounded_channel();
        runtime.spawn(updates::serve(update_asks, Arc::clone(&mailbox), engine_watch));
        let (asks, asked) = std::sync::mpsc::channel();
        let searcher = Arc::clone(&mailbox);
        std::thread::Builder::new()
            .name("local-studio-search".to_owned())
            .spawn(move || search::serve(&shared, &searcher, &asked))
            .map_err(|error| StudioError::Runtime { message: error.to_string() })?;
        let desk = Desk::new(&commands, &asks, &mailbox, &workspace);
        let remote =
            Remote::open(&remote_dir, desk, runtime.handle()).map_err(|message| StudioError::Config { message })?;
        Ok(Arc::new(Self { commands, asks, mailbox, workspace, autocomplete, remote, updates, _runtime: runtime }))
    }

    pub fn distill_skill(&self, request: String, distill: DistillRequest) {
        self.send_command(Command::DistillSkill { request, distill });
    }

    pub fn cancel_distill(&self, id: String) {
        self.send_command(Command::CancelDistill { id });
    }

    pub fn forget_distill(&self, id: String) {
        self.send_command(Command::ForgetDistill { id });
    }

    pub fn optimize_inference(&self, request: String, target: OptimizeTarget) {
        self.send_command(Command::OptimizeInference { request, target });
    }

    pub fn tick(&self) -> Vec<Update> {
        self.mailbox.drain(ViewerId::GUI)
    }

    pub fn shutdown(&self) {
        self.workspace.shutdown();
        let (done, finished) = std::sync::mpsc::channel();
        if self.commands.send(Command::Shutdown { done }).is_ok() {
            if let Err(error) = finished.recv_timeout(SHUTDOWN_TIMEOUT) {
                self.mailbox.notice(NoticeLevel::Warning, format!("The core did not stop cleanly: {error}"));
            }
        }
    }

    pub fn add_project(&self, path: String) {
        self.send_command(Command::AddProject { path });
    }

    pub fn remove_project(&self, project: String) {
        self.send_command(Command::RemoveProject { project });
    }

    pub fn rename_project(&self, project: String, name: String) {
        self.send_command(Command::RenameProject { project, name });
    }

    pub fn set_project_icon(&self, project: String, icon: Option<String>) {
        self.send_command(Command::SetProjectIcon { project, icon });
    }

    pub fn select_thread(&self, thread: Option<String>) {
        self.send_command(Command::SelectThread { viewer: ViewerId::GUI, thread });
    }

    pub fn start_thread(&self, draft: String, project: Option<String>, prompt: PromptDraft, settings: ThreadSettings) {
        self.start_threads(draft, project, prompt, settings, Vec::new());
    }

    pub fn start_threads(
        &self,
        draft: String,
        project: Option<String>,
        prompt: PromptDraft,
        settings: ThreadSettings,
        models: Vec<ModelKey>,
    ) {
        let learn = self.workspace.autocomplete_on();
        self.send_command(Command::StartThreads { draft, project, prompt, settings, models, learn });
    }

    pub fn send(&self, request: String, thread: String, prompt: PromptDraft, delivery: Delivery) {
        let learn = self.workspace.autocomplete_on();
        self.send_command(Command::Send { request, thread, prompt, delivery, learn });
    }

    pub fn suggest(&self, composer: String, before: String, after: String) {
        self.autocomplete.send(Ask::Suggest { composer, before, after }).ok();
    }

    pub fn accept_suggestion(&self, composer: String) {
        self.autocomplete.send(Ask::Accept { composer }).ok();
    }

    pub fn abort(&self, thread: String) {
        self.send_command(Command::Abort { thread });
    }

    pub fn send_queued_now(&self, thread: String, queued: String) {
        self.send_command(Command::SendQueuedNow { thread, queued });
    }

    pub fn remove_queued(&self, thread: String, queued: String) {
        self.send_command(Command::RemoveQueued { viewer: ViewerId::GUI, thread, queued });
    }

    pub fn rename_thread(&self, thread: String, title: String) {
        self.send_command(Command::RenameThread { thread, title });
    }

    pub fn delete_thread(&self, thread: String) {
        self.send_command(Command::DeleteThread { thread });
    }

    pub fn restart_daemon(&self, force: bool) {
        self.send_command(Command::RestartDaemon { force });
    }

    pub fn set_archived(&self, thread: String, archived: bool) {
        self.send_command(Command::SetArchived { thread, archived });
    }

    pub fn set_pinned(&self, thread: String, pinned: bool) {
        self.send_command(Command::SetPinned { thread, pinned });
    }

    pub fn set_settled(&self, thread: String, settled: bool) {
        self.send_command(Command::SetSettled { thread, settled });
    }

    pub fn snooze(&self, thread: String, until: Option<i64>) {
        self.send_command(Command::Snooze { thread, until });
    }

    pub fn mark_unread(&self, thread: String, unread: bool) {
        self.send_command(Command::MarkUnread { thread, unread });
    }

    pub fn edit_from_here(&self, thread: String, entry: String) {
        self.send_command(Command::EditFromHere { thread, entry });
    }

    pub fn fork_thread(&self, thread: String) {
        self.send_command(Command::ForkThread { draft: format!("fork:{thread}"), thread });
    }

    pub fn compact(&self, thread: String) {
        self.send_command(Command::Compact { thread });
    }

    pub fn set_model(&self, thread: String, provider: String, model: String) {
        self.send_command(Command::SetModel { thread, provider, model });
    }

    pub fn set_thinking_level(&self, thread: String, level: String) {
        self.send_command(Command::SetThinkingLevel { thread, level });
    }

    pub fn load_models(&self) {
        self.send_command(Command::LoadModels { answer: None });
    }

    pub fn set_favorite_model(&self, provider: String, model: String, favorite: bool) {
        self.send_command(Command::SetFavoriteModel { provider, model, favorite });
    }

    pub fn list_commands(&self, request: String, project: Option<String>) {
        self.send_command(Command::ListCommands { request, project });
    }

    pub fn list_skills(&self, request: String, project: Option<String>) {
        self.send_command(Command::ListSkills { request, project });
    }

    pub fn list_archived(&self, request: String) {
        self.send_command(Command::ListArchived { request });
    }

    pub fn search_threads(&self, request: String, query: String, limit: u32) {
        let asked = self.mailbox.ask_search(&request);
        if self.asks.send(search::Ask { asked, request, query, limit }).is_err() {
            self.mailbox.notice(NoticeLevel::Error, "The Local Studio thread search has stopped.");
        }
    }

    pub fn reorder_pinned(&self, threads: Vec<String>) {
        self.send_command(Command::ReorderPinned { threads });
    }

    pub fn set_auto_settle(&self, thread: String, enabled: bool) {
        self.send_command(Command::SetAutoSettle { thread, enabled });
    }

    pub fn set_hidden_model(&self, provider: String, model: String, hidden: bool) {
        self.send_command(Command::SetHiddenModel { provider, model, hidden });
    }

    pub fn regenerate_title(&self, thread: String) {
        self.send_command(Command::RegenerateTitle { thread });
    }

    pub fn set_service_tier(&self, thread: String, tier: Option<String>) {
        self.send_command(Command::SetServiceTier { thread, tier });
    }

    pub fn set_computer_use(&self, request: String, enabled: bool) {
        self.send_command(Command::SetComputerUse { request, enabled });
    }

    pub fn set_browser_use(&self, request: String, on: bool) {
        self.send_command(Command::SetBrowserUse { request, on });
    }

    pub fn set_lss_use(&self, request: String, on: bool) {
        self.send_command(Command::SetLssUse { request, on });
    }

    pub fn set_remote_access(&self, request: String, on: bool) {
        self.answer(request, self.remote.set_on(on));
    }

    pub fn set_remote_tunnel(&self, request: String, tunnel: Option<RemoteTunnel>) {
        self.answer(request, self.remote.set_tunnel(tunnel));
    }

    pub fn pair_device(&self, request: String) {
        self.mailbox.push(match self.remote.pair() {
            Ok(pairing) => Update::RemotePairing { request, pairing },
            Err(message) => Update::RequestFailed { request, message },
        });
    }

    pub fn remove_device(&self, request: String, device: &str) {
        self.answer(request, self.remote.remove(device));
    }

    pub fn restart_thread(&self, thread: String) {
        self.send_command(Command::RestartThread { thread });
    }

    pub fn cancel_subagent(&self, thread: String, child: String) {
        self.send_command(Command::CancelSubagent { thread, child });
    }

    pub fn cancel_swarm(&self, thread: String, run: String) {
        self.send_command(Command::CancelSwarm { thread, run });
    }

    pub fn load_message_image(&self, request: String, thread: String, entry: String, index: u32) {
        self.send_command(Command::LoadMessageImage { request, thread, entry, index });
    }

    pub fn load_tool_image(&self, request: String, thread: String, call: String, index: u32) {
        self.send_command(Command::LoadToolImage { request, thread, call, index });
    }

    pub fn undo_turn(&self, request: String, thread: String) {
        self.send_command(Command::UndoTurn { request, thread });
    }

    pub fn turn_diff(&self, request: String, thread: String) {
        self.send_command(Command::TurnDiff { request, thread });
    }
}

impl Studio {
    fn answer(&self, request: String, done: Result<(), String>) {
        self.mailbox.push(match done {
            Ok(()) => Update::RequestDone { request, message: String::new() },
            Err(message) => Update::RequestFailed { request, message },
        });
    }

    fn send_command(&self, command: Command) {
        if self.commands.send(command).is_err() {
            self.mailbox.notice(NoticeLevel::Error, "The Local Studio core has stopped.");
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct AttachData {
    active_session_id: String,
    snapshot: DaemonSessionSnapshot,
}

#[derive(Deserialize)]
struct Messages {
    messages: Vec<AgentMessage>,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct Hello {
    supervisor_pid: Option<u32>,
    runtime: Option<HelloRuntime>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct HelloRuntime {
    #[serde(default)]
    executable_path: PathBuf,
}

#[derive(Deserialize, Default)]
struct RosterReply<T> {
    roster: Vec<T>,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct AgentRef {
    agent_id: Option<String>,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct KernelNotice {
    kernel_unavailable: Option<String>,
}

#[derive(Deserialize, Default)]
struct ForkMessages {
    messages: Vec<ForkMessage>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ForkMessage {
    entry_id: Option<String>,
    text: Option<String>,
}

#[derive(Deserialize, Default)]
struct QueueReply {
    status: Option<MutationStatus>,
}

#[derive(Deserialize, Clone, Copy)]
#[serde(rename_all = "lowercase")]
enum MutationStatus {
    Applied,
    Rejected,
}

#[derive(Serialize)]
#[serde(tag = "type", rename_all = "camelCase")]
enum QueueMutation<'a> {
    Replace { text: &'a str, lane: Lane },
    Delete,
}

#[derive(Deserialize, Default)]
struct DeleteReply {
    ok: Option<bool>,
    error: Option<String>,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct NavigateReply {
    editor_text: Option<String>,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct TreeReply {
    leaf_id: Option<String>,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct ForkState {
    session_id: Option<String>,
    cwd: Option<String>,
    session_file: Option<String>,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct FreshState<'a> {
    #[serde(borrow, default)]
    model: session::Loose<session::WireModel<'a>>,
    thinking_level: Option<String>,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct StreamingReply {
    is_streaming: Option<bool>,
    activity: Option<Activity>,
}

#[derive(Deserialize, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
enum Activity {
    Idle,
    #[serde(other)]
    Other,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct StatsReply {
    #[serde(default)]
    context_usage: session::Loose<session::Context>,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct ToolReply {
    tool_definition: Option<IgnoredAny>,
}

#[derive(Deserialize, Default)]
struct LivenessReply {
    liveness: Option<WorkerLiveness>,
}

#[derive(Deserialize, Default)]
struct ChildrenReply {
    children: Vec<RlmChild>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RlmChild {
    id: Option<String>,
    label: Option<String>,
    session_name: Option<String>,
    status: Option<String>,
    duration_ms: Option<u64>,
    model: Option<String>,
    answer_preview: Option<String>,
}

#[derive(Deserialize, Default)]
struct ChildModels<'a> {
    #[serde(borrow)]
    children: Vec<ChildModel<'a>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ChildModel<'a> {
    #[serde(borrow)]
    id: Option<&'a str>,
    #[serde(borrow)]
    session_name: Option<&'a str>,
    #[serde(borrow)]
    model: Option<&'a str>,
}

impl ChildModels<'_> {
    fn named(&self, name: &str) -> Option<swarm::Child> {
        let child = self.children.iter().find(|child| child.session_name == Some(name))?;
        Some(swarm::Child { id: child.id?.to_owned(), model: child.model.map(str::to_owned) })
    }
}

#[derive(Deserialize, Clone, Copy)]
#[serde(rename_all = "lowercase")]
enum ChildStatus {
    Running,
    Queued,
    Pending,
    Working,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct SideQuestion<'a> {
    #[serde(borrow)]
    id: &'a str,
    status: Option<QuestionStatus>,
    #[serde(borrow)]
    answer: Option<&'a str>,
    #[serde(borrow)]
    error_message: Option<&'a str>,
}

#[derive(Deserialize, Clone, Copy)]
#[serde(rename_all = "lowercase")]
enum QuestionStatus {
    Running,
    Complete,
    Cancelled,
    Error,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct SessionConfig<'a> {
    cwd: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    session_dir: Option<Cow<'a, str>>,
    #[serde(skip_serializing_if = "<[String]>::is_empty")]
    skills: &'a [String],
    #[serde(skip_serializing_if = "Option::is_none")]
    acceptance: Option<&'a AcceptanceSeed>,
}

#[derive(Serialize)]
#[serde(tag = "type", rename = "image", rename_all = "camelCase")]
struct PromptImage<'a> {
    data: String,
    mime_type: &'a str,
}

fn read<'de, T: Deserialize<'de> + Default>(data: impl Deserializer<'de>) -> T {
    Option::<T>::deserialize(data).ok().flatten().unwrap_or_default()
}

fn entries_command(active: &str) -> DaemonCommand {
    DaemonCommand::GetUserMessagesForForking { id: None, active_session_id: active.to_owned(), rest: daemon::no_rest() }
}

fn access_command(active: &str) -> DaemonCommand {
    DaemonCommand::GetToolDefinition {
        id: None,
        active_session_id: active.to_owned(),
        name: computer::OBSERVE.to_owned(),
        rest: daemon::no_rest(),
    }
}

fn word<'de, T: Deserialize<'de>>(text: &'de str) -> Option<T> {
    T::deserialize(StrDeserializer::<serde::de::value::Error>::new(text)).ok()
}

#[expect(
    clippy::disallowed_types,
    reason = "eukhe-types takes session configs, images and queue mutations as untyped JSON"
)]
async fn call(client: &DaemonClient, command: DaemonCommand) -> Result<Value, String> {
    client.request_ok(command).await.map_err(|error| format!("{error:#}"))
}

#[expect(
    clippy::disallowed_types,
    reason = "eukhe-types takes session configs, images and queue mutations as untyped JSON"
)]
async fn fresh_session(client: &DaemonClient, config: Value) -> Result<Fresh, String> {
    let active = daemon::open_unsaved(client, config).await?;
    read_and_close(client, active).await
}

#[expect(
    clippy::disallowed_types,
    reason = "eukhe-types takes session configs, images and queue mutations as untyped JSON"
)]
async fn models_and_defaults(client: &DaemonClient, config: Value) -> (Result<Catalog, String>, Result<Fresh, String>) {
    let active = match daemon::open_unsaved(client, config).await {
        Ok(active) => active,
        Err(error) => return (Err(error.clone()), Err(error)),
    };
    let catalog =
        DaemonCommand::GetModelCatalog { id: None, active_session_id: active.clone(), rest: daemon::no_rest() };
    let catalog = call(client, catalog)
        .await
        .and_then(|data| session::model_options(&data).map_err(|error| format!("Unreadable model catalog: {error:#}")));
    (catalog, read_and_close(client, active).await)
}

async fn read_and_close(client: &DaemonClient, active: String) -> Result<Fresh, String> {
    let state = DaemonCommand::GetState { id: None, active_session_id: active.clone(), rest: daemon::no_rest() };
    let state = call(client, state).await;
    let tool = call(client, access_command(&active)).await;
    let kill = DaemonCommand::Kill { id: None, active_session_id: active, rest: daemon::no_rest() };
    let killed = call(client, kill).await;
    let state = state?;
    let state: FreshState<'_> = read(&state);
    let tool: ToolReply = read(&tool?);
    killed?;
    let model = state
        .model
        .get()
        .map(ModelRef::from)
        .filter(|model| !model.provider.is_empty())
        .map(|model| ModelKey { provider: model.provider, model: model.id });
    Ok(Fresh { model, thinking_level: state.thinking_level, computer: tool.tool_definition.is_some() })
}

#[expect(
    clippy::disallowed_types,
    reason = "eukhe-types takes session configs, images and queue mutations as untyped JSON"
)]
fn wire(value: impl Serialize) -> Result<Value, String> {
    serde_json::to_value(value).map_err(|error| error.to_string())
}

async fn read_resources(client: &DaemonClient, active: &str) -> Result<Resources, String> {
    let command =
        DaemonCommand::GetResourceSnapshot { id: None, active_session_id: active.to_owned(), rest: daemon::no_rest() };
    call(client, command).await.map(|data| Resources::parse(&data))
}

#[expect(
    clippy::disallowed_types,
    reason = "eukhe-types takes session configs, images and queue mutations as untyped JSON"
)]
async fn folder_resources(client: &DaemonClient, config: Value) -> Result<Resources, String> {
    let active = daemon::open_unsaved(client, config).await?;
    let listed = read_resources(client, &active).await;
    call(client, DaemonCommand::Kill { id: None, active_session_id: active, rest: daemon::no_rest() }).await?;
    listed
}

struct Live {
    active: String,
    seen: u64,
    state: LiveState,
    transcript: Transcript,
    sending: Vec<String>,
    shown: HashMap<u64, Vec<Block>>,
}

#[derive(Default, Clone, Copy)]
struct Sent {
    at: i64,
    after: Option<i64>,
}

#[derive(Default)]
struct Thread {
    path: Option<String>,
    cwd: Option<String>,
    live: Option<Live>,
    computer: ComputerAccess,
    entries: Vec<(String, String)>,
    title: Option<String>,
    prompt: Option<String>,
    run_started_at: Option<i64>,
    failed_at: Option<i64>,
    run: Run,
    sent: Sent,
    stopping: Option<i64>,
    reopen: bool,
    resources: Option<Resources>,
    rlm_children: Vec<Subagent>,
    swarms: Vec<SwarmRun>,
    swarm_due: bool,
    computer_noticed: bool,
    text: Option<Arc<str>>,
}

impl Thread {
    fn working(&self) -> bool {
        self.run.owed() || self.live.as_ref().is_some_and(|live| live.state.busy)
    }

    fn unsure(&self) -> bool {
        self.working() && self.stopping.is_none() && !starting(self)
    }

    fn step(&mut self, seen: Seen) -> Report {
        let was = self.run.owed();
        let report = self.run.step(seen);
        if !was && self.run.owed() {
            self.failed_at = None;
        }
        if !self.run.owed() {
            self.stopping = None;
        }
        report
    }
}

struct Actor {
    socket: PathBuf,
    session_dir: Option<PathBuf>,
    launch: Option<DaemonLaunch>,
    home: String,
    mailbox: Arc<Mailbox>,
    workspace: Workspace,
    settings: watch::Receiver<Settings>,
    pull_requests: watch::Receiver<u64>,
    text: TextGen,
    itself: mpsc::UnboundedSender<Command>,
    client_slot: watch::Sender<Option<DaemonClient>>,
    client: Option<DaemonClient>,
    store: Store,
    saved: HashMap<String, SavedRow>,
    roster: HashMap<String, RosterRow>,
    first_seen: HashMap<String, i64>,
    children: HashMap<String, ChildRow>,
    threads: HashMap<String, Thread>,
    by_active: HashMap<String, String>,
    heads: HashMap<String, GitHead>,
    models: Vec<ModelOption>,
    models_waiting: Vec<Option<(String, String)>>,
    models_epoch: u64,
    utility: Option<String>,
    titles: HashMap<String, String>,
    last_rows: Option<Vec<ThreadRow>>,
    saved_list: SavedList,
    protected: Option<Vec<String>>,
    dirty: bool,
    bundled: Option<String>,
    interactive: bool,
    daemon: Option<DaemonFacts>,
    daemon_pushed: Option<Update>,
    computer: HashMap<String, ComputerUse>,
    computer_bar: Option<String>,
    computer_switch: Option<bool>,
    browser: Browser,
    browser_use: Option<BrowserUse>,
    lss: Lss,
    lss_use: Option<LssUse>,
    switch_epoch: u64,
    state_file: StateFile,
    notice_due: Option<Instant>,
    search: Arc<search::Shared>,
    reindex_all: bool,
    retext: Vec<String>,
    no_text: Arc<str>,
    autocomplete: std::sync::mpsc::Sender<Ask>,
    data_dir: PathBuf,
    optimizer_skill: Option<PathBuf>,
    skill_roles: HashMap<String, skill_runs::SkillRole>,
    engine: watch::Sender<Option<PathBuf>>,
}

#[derive(Default)]
struct SessionExtras {
    skills: Vec<String>,
    acceptance: Option<AcceptanceSeed>,
}

static NO_EXTRAS: SessionExtras = SessionExtras { skills: Vec::new(), acceptance: None };

struct ChosenModel {
    model: Option<ModelKey>,
    thinking: Option<String>,
}

struct NewSession<'a> {
    draft: &'a str,
    cwd: String,
    project: Option<String>,
    fan_out: Option<String>,
    prompt: &'a str,
    chosen: ChosenModel,
    extras: SessionExtras,
}

type Catalog = (Vec<ModelOption>, Vec<String>);

pub(crate) struct Fresh {
    model: Option<ModelKey>,
    thinking_level: Option<String>,
    computer: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum SavedList {
    Unread,
    Read,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum StateFile {
    Written,
    Behind,
}

struct DaemonFacts {
    version: Option<String>,
    pid: Option<u32>,
    mismatch: Option<DaemonMismatch>,
}

async fn reader_died(client: Option<&DaemonClient>) {
    let Some(client) = client else { return std::future::pending().await };
    let mut dead = client.reader_dead();
    dead.wait_for(|dead| *dead).await.ok();
}

async fn wait_until(at: Option<Instant>) {
    match at {
        Some(at) => tokio::time::sleep_until(at).await,
        None => std::future::pending().await,
    }
}

impl Actor {
    async fn run(mut self, mut commands: mpsc::UnboundedReceiver<Command>) {
        self.push_projects();
        self.settle_stored_distills();
        self.push_distills();
        self.mailbox.push(Update::Optimizer { bundled: self.optimizer_skill.is_some() });
        if let Err(error) = self.read_browser_use() {
            self.mailbox.notice(NoticeLevel::Warning, format!("Could not read whether browser use is on: {error}"));
        }
        if let Err(error) = self.read_lss_use() {
            self.mailbox.notice(NoticeLevel::Warning, format!("Could not read whether search is on: {error}"));
        }
        let launch = self.launch.clone();
        self.bundled =
            tokio::task::spawn_blocking(move || daemon::bundled_version(launch.as_ref())).await.ok().flatten();
        let (_, mut events) = mpsc::unbounded_channel::<DaemonClientEvent>();
        let mut retry_at = Some(Instant::now());
        let mut timer = tokio::time::interval(TIMER_PERIOD);
        loop {
            if retry_at.is_some_and(|at| at <= Instant::now()) {
                self.mailbox.push(Update::Connection { state: Connection::Connecting });
                match daemon::connect(
                    &self.socket,
                    self.launch.as_ref(),
                    self.bundled.as_deref(),
                    self.interactive,
                    &self.mailbox,
                )
                .await
                {
                    Ok((client, receiver)) => {
                        events = receiver;
                        retry_at = None;
                        self.interactive = false;
                        self.connected(client).await;
                    }
                    Err(error) => {
                        self.mailbox
                            .push(Update::Connection { state: Connection::Lost { reason: format!("{error:#}") } });
                        retry_at = Some(Instant::now() + RECONNECT_DELAY);
                    }
                }
                self.settle_skill_runs().await;
                self.flush();
                continue;
            }
            tokio::select! {
                Some(command) = commands.recv() => match command {
                    Command::Shutdown { done } => {
                        self.stop(&done).await;
                        return;
                    }
                    command => self.handle(command).await,
                },
                Some(event) = events.recv() => {
                    self.event(event).await;
                    for _ in 0..EVENT_BURST {
                        let Ok(event) = events.try_recv() else { break };
                        self.event(event).await;
                    }
                }
                () = reader_died(self.client.as_ref()) => {
                    events = mpsc::unbounded_channel().1;
                    self.disconnected();
                    retry_at = Some(Instant::now() + RECONNECT_DELAY);
                }
                () = wait_until(retry_at) => {}
                () = wait_until(self.notice_due) => self.notice_due = None,
                _ = timer.tick() => self.on_timer(),
                _ = self.settings.changed() => self.dirty = true,
                _ = self.pull_requests.changed() => self.dirty = true,
            }
            self.settle_skill_runs().await;
            self.flush();
        }
    }

    async fn connected(&mut self, client: DaemonClient) {
        self.client_slot.send_replace(Some(client.clone()));
        self.mailbox.push(Update::Connection { state: Connection::Ready });
        let version = Some(client.daemon_build().version).filter(|version| !version.is_empty()).map(str::to_owned);
        let hello = read::<Hello>(client.hello());
        let pid = hello.supervisor_pid;
        let program = hello.runtime.map(|runtime| runtime.executable_path).filter(|path| path.is_absolute());
        self.engine.send_replace(program);
        let mismatch = self.bundled.as_deref().and_then(|bundled| daemon::mismatch(bundled, client.daemon_build()));
        self.daemon = Some(DaemonFacts { version, pid, mismatch });
        self.push_daemon();
        if client.supports_server_capability(DaemonServerCapability::AgentRoster.as_str()) {
            match client.request_ok(DaemonCommand::RosterSubscribe { id: None, rest: daemon::no_rest() }).await {
                Ok(data) => {
                    #[expect(clippy::disallowed_types, reason = "threads::listed reads each roster entry")]
                    let roster = read::<RosterReply<Value>>(&data).roster;
                    self.roster_changed(&roster, &[], true, false);
                }
                Err(error) => self.mailbox.notice(NoticeLevel::Warning, format!("{error:#}")),
            }
        }
        self.client = Some(client.clone());
        self.refresh_saved().await;
        self.flush();
        let mut reopen: Vec<String> = self
            .threads
            .iter_mut()
            .filter(|(_, thread)| thread.reopen)
            .map(|(id, thread)| {
                thread.reopen = false;
                id.clone()
            })
            .collect();
        for watched in self.mailbox.all_watched() {
            if !reopen.contains(&watched) {
                reopen.push(watched);
            }
        }
        for id in reopen {
            let opened = self.ensure_open(&id).await;
            self.report(opened);
        }
        self.load_models();
        self.dirty = true;
    }

    fn disconnected(&mut self) {
        self.client = None;
        self.client_slot.send_replace(None);
        self.by_active.clear();
        self.utility = None;
        self.roster.clear();
        self.titles.clear();
        self.daemon = None;
        self.daemon_pushed = None;
        for thread in self.threads.values_mut() {
            if thread.live.is_some() {
                thread.reopen = thread.working();
                thread.live = None;
            }
            thread.step(Seen::Dropped);
            thread.run_started_at = None;
        }
        self.mailbox
            .push(Update::Connection { state: Connection::Lost { reason: "The Eukhe daemon stopped.".to_string() } });
        self.dirty = true;
    }

    async fn stop(&mut self, done: &std::sync::mpsc::Sender<()>) {
        self.write_state();
        if let Some(client) = &self.client {
            for live in self.threads.values().filter_map(|thread| thread.live.as_ref()) {
                let detach = DaemonCommand::Detach {
                    id: None,
                    active_session_id: Some(live.active.clone()),
                    reason: None,
                    rest: daemon::no_rest(),
                };
                if let Err(error) = client.request_ok(detach).await {
                    self.mailbox.notice(NoticeLevel::Warning, format!("{error:#}"));
                }
            }
            client.close();
        }
        if done.send(()).is_err() {
            self.mailbox.notice(NoticeLevel::Warning, "The core stopped after its caller stopped waiting.");
        }
    }

    fn on_timer(&mut self) {
        let now = now_ms();
        for flags in self.store.threads.values_mut() {
            if let Some(until) = flags.snoozed_until.filter(|until| *until <= now) {
                flags.snoozed_until = None;
                flags.woke_at = Some(until);
                self.state_file = StateFile::Behind;
            }
        }
        for (id, thread) in &self.threads {
            if thread.unsure() {
                self.itself.send(Command::Verify { thread: id.clone(), attempt: 0, relink: false }).ok();
            }
        }
        self.dirty = true;
    }

    fn push_daemon(&mut self) {
        let Some(facts) = &self.daemon else { return };
        let mismatch =
            facts.mismatch.clone().map(|mismatch| DaemonMismatch { busy_sessions: self.busy_sessions(), ..mismatch });
        let update = Update::Daemon {
            socket: self.socket.to_string_lossy().into_owned(),
            version: facts.version.clone(),
            pid: facts.pid,
            mismatch,
        };
        if self.daemon_pushed.as_ref() != Some(&update) {
            self.daemon_pushed = Some(update.clone());
            self.mailbox.push(update);
        }
    }

    fn busy_sessions(&self) -> u32 {
        let mut busy: HashSet<&str> =
            self.roster.values().filter(|row| row.running).map(|row| row.session_id.as_str()).collect();
        busy.extend(self.threads.keys().filter(|id| self.running(id)).map(String::as_str));
        let children = self.children.values().filter(|child| child.agent.running).count();
        u32::try_from(busy.len() + children).unwrap_or(u32::MAX)
    }

    #[expect(clippy::too_many_lines, reason = "one arm per GUI command, each a call into the method that does it")]
    async fn handle(&mut self, command: Command) {
        match command {
            Command::AddProject { path } => self.add_project(&path),
            Command::RemoveProject { project } => {
                let Some(path) = self.store.project_id(&project) else {
                    self.mailbox.notice(NoticeLevel::Error, format!("Unknown project {project}."));
                    return;
                };
                self.store.projects.retain(|known| known.path != path);
                self.projects_changed();
            }
            Command::RenameProject { project, name } => {
                let name = name.trim().to_string();
                if name.is_empty() {
                    self.mailbox.notice(NoticeLevel::Warning, "A project needs a name.");
                    return;
                }
                self.edit_project(&project, |known| known.name = name);
            }
            Command::SetProjectIcon { project, icon } => {
                self.edit_project(&project, |known| known.icon = icon.filter(|icon| !icon.trim().is_empty()));
            }
            Command::SelectThread { viewer, thread } => self.select(viewer, thread).await,
            Command::Join { viewer } => self.join(viewer),
            Command::Leave { viewer } => {
                if let Some(thread) = self.mailbox.leave(viewer) {
                    self.release(&thread).await;
                }
            }
            Command::StartThread { launch } => self.launch(vec![launch]).await,
            Command::StartIn { launch, worktree } => {
                self.start_thread(launch, worktree.to_string_lossy().into_owned()).await;
                let rows = self.rows(false);
                self.protect_worktrees(&rows);
                drop(worktree);
            }
            Command::StartThreads { draft, project, prompt, settings, models, learn } => {
                let launch = Launch { draft, project, prompt, settings, fan_out: None, learn };
                self.launch(fan_out(launch, models)).await;
            }
            Command::Send { request, thread, prompt, delivery, learn } => {
                match self.send_prompt(&thread, &prompt, delivery).await {
                    Ok(()) => {
                        self.mailbox.push(Update::Sent { request, thread });
                        if learn {
                            self.learn(prompt.text);
                        }
                    }
                    Err(message) => self.mailbox.push(Update::RequestFailed { request, message }),
                }
            }
            Command::Abort { thread } => self.stop_run(&thread).await,
            Command::SendQueuedNow { thread, queued } => self.send_queued_now(&thread, &queued).await,
            Command::RemoveQueued { viewer, thread, queued } => self.remove_queued(viewer, &thread, &queued).await,
            Command::RenameThread { thread, title } => self.rename(&thread, &title),
            Command::DeleteThread { thread } => self.delete(&thread).await,
            Command::SetArchived { thread, archived } => self.flag(&thread, |flags, _| flags.archived = archived),
            Command::SetPinned { thread, pinned } => {
                self.flag(&thread, |flags, now| flags.pin_order = pinned.then_some(now));
            }
            Command::SetSettled { thread, settled } => self.flag(&thread, |flags, now| {
                if settled {
                    flags.settled_at = Some(now);
                    flags.unsettled_at = None;
                } else {
                    flags.settled_at = None;
                    flags.unsettled_at = Some(now);
                }
            }),
            Command::Snooze { thread, until } => self.flag(&thread, |flags, _| {
                flags.snoozed_until = until;
                flags.woke_at = None;
            }),
            Command::MarkUnread { thread, unread } => self.flag(&thread, |flags, now| {
                flags.unread = unread;
                flags.done_at = unread.then_some(now);
            }),
            Command::EditFromHere { thread, entry } => {
                let result = self.edit_from_here(&thread, entry).await;
                self.report(result);
            }
            Command::ForkThread { draft, thread } => {
                if let Err(message) = self.fork(&draft, &thread).await {
                    if ViewerId::asker(&draft).0 == ViewerId::GUI {
                        self.mailbox.notice(NoticeLevel::Error, message);
                    } else {
                        self.mailbox.push(Update::RequestFailed { request: draft, message });
                    }
                }
            }
            Command::Settled { request } => {
                self.mailbox.push(Update::RequestDone { request, message: String::new() });
            }
            Command::Compact { thread } => match self.ensure_open(&thread).await {
                Ok(active) => {
                    let command = DaemonCommand::Compact {
                        id: None,
                        active_session_id: active,
                        custom_instructions: None,
                        rest: daemon::no_rest(),
                    };
                    self.report(self.run_apart(command));
                }
                Err(error) => self.mailbox.notice(NoticeLevel::Error, error),
            },
            Command::SetModel { thread, provider, model } => {
                let result = self.apply_model(&thread, Some(ModelKey { provider, model }), None).await;
                self.report(result);
            }
            Command::SetThinkingLevel { thread, level } => {
                let result = self.apply_model(&thread, None, Some(level)).await;
                self.report(result);
            }
            Command::LoadModels { answer } => {
                self.models_waiting.push(answer);
                if self.client.is_some() {
                    self.load_models();
                }
            }
            Command::ModelsLoaded { epoch, switch_epoch, catalog, fresh } => {
                if epoch == self.models_epoch {
                    self.models_loaded(switch_epoch, catalog, fresh);
                }
            }
            Command::Renamed { thread, title } => self.renamed(&thread, title),
            Command::SetFavoriteModel { provider, model, favorite } => {
                toggle_key(&mut self.store.favorites, ModelKey { provider, model }, favorite);
                self.save();
                self.push_models();
            }
            Command::SetHiddenModel { provider, model, hidden } => {
                toggle_key(&mut self.store.hidden, ModelKey { provider, model }, hidden);
                self.save();
                self.push_models();
            }
            Command::ListCommands { request, project } => {
                self.list_resources(request, project.as_deref(), |request, resources| Update::Commands {
                    request,
                    commands: resources.commands(),
                });
            }
            Command::ListSkills { request, project } => {
                self.list_resources(request, project.as_deref(), |request, resources| Update::Skills {
                    request,
                    skills: resources.skills(),
                });
            }
            Command::ListArchived { request } => {
                let threads = self.rows(true);
                self.mailbox.push(Update::ArchivedThreads { request, threads });
            }
            Command::Indexed { batch } => {
                self.reindex_all = true;
                self.index_rows(None, Some(batch));
                self.search.wake();
            }
            Command::ReorderPinned { threads } => {
                for (rank, thread) in threads.iter().enumerate() {
                    let rank = i64::try_from(rank).unwrap_or(i64::MAX).saturating_add(1);
                    if self.store.flags(thread).is_some_and(|flags| flags.pin_order.is_some()) {
                        self.store.update(thread, |flags| flags.pin_order = Some(rank));
                    }
                }
                self.save();
                self.dirty = true;
            }
            Command::SetAutoSettle { thread, enabled } => {
                self.flag(&thread, |flags, _| flags.auto_settle_disabled = !enabled);
            }
            Command::RegenerateTitle { thread } => {
                let result = self.regenerate_title(&thread).await;
                self.report(result.map_err(|error| format!("Could not regenerate the title: {error}")));
            }
            Command::TitleGenerated { thread, result } => {
                self.take_title(&thread, result.as_deref().map_err(String::as_str));
            }
            Command::SetServiceTier { thread, tier } => {
                let result = self.set_service_tier(&thread, tier.as_deref()).await;
                self.report(result);
            }
            Command::SetComputerUse { request, enabled } => {
                let result = self.set_computer_use(enabled).await;
                if let Some(on) = self.computer_switch {
                    self.mailbox.push(Update::ComputerSwitch { on });
                }
                self.mailbox.answer(request, result, |request, ()| Update::RequestDone {
                    request,
                    message: if enabled {
                        "Computer use is on for threads opened from now on.".to_string()
                    } else {
                        "Computer use is off.".to_string()
                    },
                });
            }
            Command::SetBrowserUse { request, on } => {
                let result = self.set_browser_use(on).await;
                if let Some(state) = self.browser_use {
                    self.mailbox.push(Update::BrowserUse { state });
                }
                self.mailbox.answer(request, result, |request, ()| Update::RequestDone {
                    request,
                    message: if on {
                        "Browser use is on for threads opened from now on.".to_string()
                    } else {
                        "Browser use is off for threads opened from now on.".to_string()
                    },
                });
            }
            Command::SetLssUse { request, on } => self.set_lss_use(request, on).await,
            Command::LssInstalled { request, installed } => {
                let added = match installed {
                    Ok(()) => self.lss.add().await,
                    Err(error) => Err(error),
                };
                self.lss_settled(request, true, added);
            }
            Command::RestartThread { thread } => {
                let result = self.restart_thread(&thread).await;
                self.report(result.map_err(|error| format!("Could not restart the thread: {error}")));
            }
            Command::CancelSubagent { thread, child } => {
                let result = match self.live_active(&thread) {
                    Some(active) => {
                        self.call(DaemonCommand::CancelRlmChild {
                            id: None,
                            active_session_id: active.to_owned(),
                            child_id: child,
                            rest: daemon::no_rest(),
                        })
                        .await
                    }
                    None => Err("That thread is not open.".to_string()),
                };
                self.report(result);
                self.refresh_subagents(&thread).await;
            }
            Command::CancelSwarm { thread, run } => {
                let result = self.cancel_swarm(&thread, run).await;
                self.report(result);
                self.refresh_subagents(&thread).await;
            }
            Command::RefreshSwarms { thread } => {
                if let Some(known) = self.threads.get_mut(&thread) {
                    known.swarm_due = false;
                }
                if self.read_children(&thread).await {
                    self.emit_subagents(&thread);
                }
            }
            Command::ReadThread { thread, answer } => self.read_thread(&thread, answer),
            Command::LoadMessageImage { request, thread, entry, index } => {
                let image = self.message_image(&thread, &entry, index).await;
                self.mailbox.answer(request, image, loaded_image);
            }
            Command::LoadToolImage { request, thread, call, index } => {
                let image = self.tool_image(&thread, &call, index).await;
                self.mailbox.answer(request, image, loaded_image);
            }
            Command::UndoTurn { request, thread } => {
                let undo = self.undo_turn(&thread).await;
                self.mailbox.answer(request, undo, |request, outcome| Update::TurnUndone { request, thread, outcome });
            }
            Command::TurnDiff { request, thread } => {
                let diff = self.turn_diff(&thread).await;
                self.mailbox.answer(request, diff, |request, outcome| Update::TurnDiff { request, thread, outcome });
            }
            Command::Verify { thread, attempt, relink } => self.verify(&thread, attempt, relink).await,
            Command::StopCheck { thread, at } => self.stop_check(&thread, at).await,
            Command::RestartDaemon { force } => self.restart_daemon(force).await,
            Command::DistillSkill { request, distill } => self.distill_skill(request, distill).await,
            Command::CancelDistill { id } => self.cancel_distill(&id).await,
            Command::ForgetDistill { id } => self.forget_distill(&id).await,
            Command::OptimizeInference { request, target } => self.optimize_inference(request, target).await,
            Command::Shutdown { done } => self.stop(&done).await,
        }
    }

    fn add_project(&mut self, path: &str) {
        let canonical = match std::fs::canonicalize(path) {
            Ok(canonical) if canonical.is_dir() => canonical,
            Ok(_) => {
                self.mailbox.notice(NoticeLevel::Error, format!("{path} is not a folder."));
                return;
            }
            Err(error) => {
                self.mailbox.notice(NoticeLevel::Error, format!("Cannot add {path}: {error}"));
                return;
            }
        };
        let path = canonical.to_string_lossy().into_owned();
        if self.store.projects.iter().any(|known| known.path == path) {
            self.mailbox.notice(NoticeLevel::Info, format!("{path} is already a project."));
            return;
        }
        let name = canonical.file_name().map_or_else(|| path.clone(), |name| name.to_string_lossy().into_owned());
        self.store.projects.push(StoredProject { path, name, icon: None });
        self.projects_changed();
    }

    fn edit_project(&mut self, project: &str, change: impl FnOnce(&mut StoredProject)) {
        let path = self.store.project_id(project);
        let Some(known) = self.store.projects.iter_mut().find(|known| Some(&known.path) == path.as_ref()) else {
            self.mailbox.notice(NoticeLevel::Error, format!("Unknown project {project}."));
            return;
        };
        change(known);
        self.projects_changed();
    }

    fn projects_changed(&mut self) {
        self.save();
        self.push_projects();
        self.dirty = true;
    }

    fn push_projects(&mut self) {
        self.reindex_all = true;
        let projects = self.store.projects.iter().map(threads::project_record).collect();
        self.mailbox.push(Update::Projects { projects });
        self.workspace.watch_projects(self.store.projects.iter().map(|project| project.path.clone()).collect());
    }

    fn flag(&mut self, thread: &str, change: impl FnOnce(&mut store::ThreadFlags, i64)) {
        if !self.known(thread) {
            self.mailbox.notice(NoticeLevel::Error, format!("Unknown thread {thread}."));
            return;
        }
        let now = now_ms();
        self.store.update(thread, |flags| change(flags, now));
        self.save();
        self.dirty = true;
    }

    fn push_models(&self) {
        self.mailbox.push(Update::Models {
            models: self.models.clone(),
            favorites: self.store.favorites.clone(),
            hidden: self.store.hidden.clone(),
        });
    }

    fn save(&mut self) {
        self.state_file = StateFile::Behind;
    }

    fn write_state(&mut self) {
        if std::mem::replace(&mut self.state_file, StateFile::Written) == StateFile::Written {
            return;
        }
        self.report(self.store.save().map_err(|error| format!("Could not save Local Studio state: {error:#}")));
    }

    fn note_user_at(&mut self, id: &str, at: Option<i64>) {
        if at <= self.store.activity_at(id) {
            return;
        }
        self.store.update(id, |flags| flags.activity_at = at);
        self.save();
        self.dirty = true;
    }

    fn join(&self, viewer: ViewerId) {
        let connection = if self.client.is_some() { Connection::Ready } else { Connection::Connecting };
        let mut batch = vec![
            Update::Connection { state: connection },
            Update::Projects { projects: self.store.projects.iter().map(threads::project_record).collect() },
            Update::Models {
                models: self.models.clone(),
                favorites: self.store.favorites.clone(),
                hidden: self.store.hidden.clone(),
            },
        ];
        batch.extend(self.last_rows.clone().map(|threads| Update::Threads { threads }));
        self.mailbox.push_to(viewer, batch);
    }

    async fn select(&mut self, viewer: ViewerId, thread: Option<String>) {
        if let Some(id) = thread.as_deref() {
            if !self.known(id) {
                self.mailbox.notice(NoticeLevel::Error, format!("Unknown thread {id}."));
                return;
            }
        }
        let previous = self.mailbox.focus(viewer, thread.clone()).filter(|previous| Some(previous) != thread.as_ref());
        if let Some(update) = self.computer_bar() {
            self.mailbox.push(update);
        }
        if let Some(id) = &thread {
            self.focus(viewer, id).await;
        }
        if let Some(previous) = previous {
            self.release(&previous).await;
        }
        if let Some(id) = thread {
            self.refresh_subagents(&id).await;
        }
    }

    async fn focus(&mut self, viewer: ViewerId, id: &str) {
        let unseen = self
            .store
            .flags(id)
            .is_some_and(|flags| flags.unread || flags.done_at.is_some() || flags.woke_at.is_some());
        if unseen {
            self.store.update(id, |flags| {
                flags.unread = false;
                flags.done_at = None;
                flags.woke_at = None;
            });
            self.save();
            self.dirty = true;
        }
        if self.live_active(id).is_some() {
            self.refresh_status(id);
        }
        self.emit_focus(id, Some(viewer));
        self.reopen_focused(id).await;
    }

    fn emit_focus(&mut self, id: &str, only: Option<ViewerId>) {
        let Some(live) = self.threads.get(id).and_then(|thread| thread.live.as_ref()) else { return };
        let queued = live.state.queue.messages(&live.sending);
        let reset = snapshot(self.settings.borrow().response_streaming, live);
        let mut batch = Vec::new();
        batch.extend(self.info(id).map(|info| Update::Thread { thread: id.to_string(), info }));
        batch.push(Update::Transcript { thread: id.to_string(), op: reset });
        batch.push(Update::Queue { thread: id.to_string(), queued });
        match only {
            Some(viewer) => self.mailbox.push_to(viewer, batch),
            None => self.mailbox.push_all(batch),
        }
        let driving = self.computer_use(id);
        self.mailbox.push_all(driving);
    }

    fn computer_use(&mut self, id: &str) -> Vec<Update> {
        let mut batch = self.computer_state(id);
        batch.extend(self.computer_bar());
        batch
    }

    fn computer_bar(&mut self) -> Option<Update> {
        let focused = self.mailbox.focused(ViewerId::GUI);
        let shown = focused.as_ref().filter(|focused| self.computer.contains_key(*focused)).or_else(|| {
            self.computer
                .iter()
                .filter_map(|(id, state)| match state {
                    ComputerUse::Driving { since, .. } => Some((*since, id)),
                    ComputerUse::Idle => None,
                })
                .max()
                .map(|(_, id)| id)
        });
        (shown != self.computer_bar.as_ref()).then(|| {
            let thread = shown.cloned();
            self.computer_bar.clone_from(&thread);
            Update::ComputerBar { thread }
        })
    }

    fn computer_state(&mut self, id: &str) -> Vec<Update> {
        let title = self.title(id);
        let Some(thread) = self.threads.get_mut(id) else {
            return self
                .computer
                .remove(id)
                .map(|_| Update::ComputerUse { thread: id.to_string(), state: ComputerUse::Idle })
                .into_iter()
                .collect();
        };
        let previous = self.computer.get(id);
        if thread.reopen {
            return Vec::new();
        }
        let driving = thread.live.as_ref().and_then(|live| live.transcript.driving().map(|driving| (live, driving)));
        let next = match driving {
            Some((live, (call, target))) => {
                let since = match previous {
                    Some(ComputerUse::Driving { call: known, since, .. }) if known == call => *since,
                    _ => now_ms(),
                };
                ComputerUse::Driving {
                    call: call.to_string(),
                    label: computer::label(target.as_deref()),
                    since,
                    screen: live.transcript.latest_screen().cloned(),
                }
            }
            None => ComputerUse::Idle,
        };
        let mut batch = Vec::new();
        if !thread.computer_noticed {
            let used = match &next {
                ComputerUse::Driving { label, since, .. } => {
                    let left = since + NOTICE_AFTER_MS - now_ms();
                    if left > 0 {
                        let due = Instant::now() + Duration::from_millis(left.unsigned_abs());
                        self.notice_due = Some(self.notice_due.map_or(due, |known| known.min(due)));
                        None
                    } else {
                        Some(label.clone())
                    }
                }
                ComputerUse::Idle => thread
                    .run_started_at
                    .zip(thread.live.as_ref())
                    .and_then(|(start, live)| live.transcript.drove_since(start)),
            };
            if let Some(label) = used {
                thread.computer_noticed = true;
                batch.push(Update::Notification {
                    thread: id.to_string(),
                    kind: NotificationKind::ComputerInUse,
                    title,
                    body: label,
                });
            }
        }
        if previous.unwrap_or(&ComputerUse::Idle) == &next {
            return batch;
        }
        match &next {
            ComputerUse::Driving { .. } => {
                self.computer.insert(id.to_string(), next.clone());
            }
            ComputerUse::Idle => {
                self.computer.remove(id);
            }
        }
        batch.insert(0, Update::ComputerUse { thread: id.to_string(), state: next });
        batch
    }

    fn emit_info(&self, id: &str) {
        if !self.mailbox.watched(id) {
            return;
        }
        if let Some(info) = self.info(id) {
            self.mailbox.push(Update::Thread { thread: id.to_string(), info });
        }
    }

    fn emit_queue(&self, id: &str) {
        let queued = self
            .threads
            .get(id)
            .and_then(|thread| thread.live.as_ref())
            .map(|live| live.state.queue.messages(&live.sending))
            .unwrap_or_default();
        self.mailbox.push(Update::Queue { thread: id.to_string(), queued });
    }

    fn info(&self, id: &str) -> Option<ThreadInfo> {
        let thread = self.threads.get(id)?;
        let live = thread.live.as_ref()?;
        let mut info = live.state.info(id, self.title(id));
        info.project = self.project_of(id, &live.state.cwd).map(str::to_owned);
        let running = self.running(id);
        info.busy = running;
        info.run_started_at = if running { thread.run_started_at } else { None };
        let head = threads::git_head(&live.state.cwd);
        info.branch = head.branch;
        info.worktree = head.worktree;
        info.computer = match (thread.computer, self.computer_switch) {
            (ComputerAccess::Offered, Some(true)) | (ComputerAccess::NotOffered, _) => thread.computer,
            (ComputerAccess::Offered, Some(false)) => ComputerAccess::NotOffered,
            (ComputerAccess::Offered, None) | (ComputerAccess::Unknown, _) => ComputerAccess::Unknown,
        };
        Some(info)
    }

    fn title(&self, id: &str) -> String {
        let thread = self.threads.get(id);
        let live = thread.and_then(|thread| thread.live.as_ref());
        thread
            .and_then(|thread| thread.title.as_deref())
            .or_else(|| live.and_then(|live| live.state.name.as_deref()))
            .or_else(|| self.roster_for(id).and_then(|row| row.title.as_deref()))
            .or_else(|| self.saved.get(id).and_then(|row| row.title.as_deref()))
            .or_else(|| live.and_then(|live| live.transcript.first_user_text()))
            .or_else(|| thread.and_then(|thread| thread.prompt.as_deref()))
            .map(threads::clean_title)
            .filter(|title| !title.is_empty())
            .unwrap_or_else(|| NEW_THREAD_TITLE.to_owned())
    }

    fn note_text(&mut self, id: &str) {
        let Some(thread) = self.threads.get_mut(id) else { return };
        let Some(live) = thread.live.as_ref() else { return };
        let known = thread.text.as_deref().or_else(|| self.saved.get(id).map(|saved| &*saved.text)).unwrap_or_default();
        thread.text = Some(Arc::from(live.transcript.search_text(known)));
        if let Some(cwd) = thread.cwd.as_deref() {
            self.heads.remove(cwd);
        }
        self.retext.push(id.to_owned());
        self.dirty = true;
    }

    fn text_with(&self, id: &str, sent: &str) -> String {
        let text = self
            .threads
            .get(id)
            .and_then(|thread| thread.text.as_deref())
            .or_else(|| self.saved.get(id).map(|saved| &*saved.text))
            .unwrap_or_default();
        transcript::search_text_with(text, sent)
    }

    fn note_sent(&mut self, id: &str, text: String) {
        let Some(thread) = self.threads.get_mut(id) else { return };
        thread.text = Some(Arc::from(text));
        self.retext.push(id.to_owned());
        self.dirty = true;
    }

    fn roster_for(&self, id: &str) -> Option<&RosterRow> {
        self.roster.values().find(|row| row.session_id == id)
    }

    fn known(&self, id: &str) -> bool {
        self.threads.contains_key(id) || self.saved.contains_key(id) || self.roster_for(id).is_some()
    }

    fn live_active(&self, id: &str) -> Option<&str> {
        self.threads.get(id).and_then(|thread| thread.live.as_ref()).map(|live| live.active.as_str())
    }

    fn session_config<'a>(&'a self, cwd: &'a str, extras: &'a SessionExtras) -> SessionConfig<'a> {
        SessionConfig {
            cwd,
            session_dir: self.session_dir.as_deref().map(Path::to_string_lossy),
            skills: &extras.skills,
            acceptance: extras.acceptance.as_ref(),
        }
    }

    fn client(&self) -> Result<&DaemonClient, String> {
        self.client.as_ref().ok_or_else(|| "Not connected to the Eukhe daemon yet.".to_owned())
    }

    #[expect(
        clippy::disallowed_types,
        reason = "eukhe-client answers every daemon command as untyped JSON; callers read it into a reply struct"
    )]
    async fn call(&self, command: DaemonCommand) -> Result<Value, String> {
        call(self.client()?, command).await
    }

    fn report<T>(&self, result: Result<T, String>) {
        if let Err(error) = result {
            self.mailbox.notice(NoticeLevel::Error, error);
        }
    }

    async fn undo_turn(&mut self, id: &str) -> Result<UndoOutcome, String> {
        let active = self.ensure_open(id).await?;
        let client = self.client()?;
        let folder = self.threads.get(id).and_then(|thread| thread.cwd.clone());
        let turn = match &folder {
            Some(folder) => self.workspace.turn(folder).await,
            None => None,
        };
        match client.undo_turn(&active).await {
            Ok(reply) => {
                if let Some(folder) = folder {
                    self.workspace.files_undone(folder, reply.restored.clone(), turn);
                }
                Ok(UndoOutcome::Restored {
                    text: undo_text(&reply),
                    paths: reply.restored,
                    left: reply.left,
                    not_undone: reply
                        .not_undone
                        .into_iter()
                        .map(|effect| ReportLine { id: effect.id, what: effect.command })
                        .collect(),
                })
            }
            Err(error) => match refusal(&error) {
                Refusal::NothingToUndo => Ok(UndoOutcome::NothingToUndo),
                Refusal::RunInProgress => Ok(UndoOutcome::RunInProgress),
                Refusal::NothingToDiff | Refusal::Other => Err(format!("{error:#}")),
            },
        }
    }

    async fn turn_diff(&mut self, id: &str) -> Result<TurnDiffOutcome, String> {
        let active = self.ensure_open(id).await?;
        let client = self.client()?;
        match client.get_turn_diff(&active, DiffScope::Turn).await {
            Ok(reply) => Ok(TurnDiffOutcome::Changes {
                files: crate::workspace::parse_diff(&reply.diff),
                skipped: reply.skipped,
            }),
            Err(error) => match refusal(&error) {
                Refusal::NothingToDiff => Ok(TurnDiffOutcome::NothingToDiff),
                Refusal::NothingToUndo | Refusal::RunInProgress | Refusal::Other => Err(format!("{error:#}")),
            },
        }
    }

    async fn ensure_open(&mut self, id: &str) -> Result<String, String> {
        if let Some(active) = self.live_active(id) {
            return Ok(active.to_owned());
        }
        let (path, cwd) = self.session_file(id)?;
        let config = wire(self.session_config(&cwd, &NO_EXTRAS))?;
        let created = saved_sessions::create_resident(self.client()?, Some(path), config)
            .await
            .map_err(|error| format!("{error:#}"))?;
        let entry = self.threads.entry(id.to_string()).or_default();
        entry.path = Some(created.session_file);
        entry.cwd = Some(cwd);
        self.attach(id, &created.active_session_id).await?;
        Ok(created.active_session_id)
    }

    fn session_file(&self, id: &str) -> Result<(String, String), String> {
        let thread = self.threads.get(id);
        let roster = self.roster_for(id);
        let path =
            self.session_path(id).ok_or_else(|| format!("The session file of thread {id} is unknown."))?.to_owned();
        let cwd = thread
            .and_then(|thread| thread.cwd.as_deref())
            .or_else(|| roster.map(|row| row.cwd.as_str()))
            .or_else(|| self.saved.get(id).map(|row| row.cwd.as_str()))
            .filter(|cwd| !cwd.is_empty())
            .unwrap_or(&self.home)
            .to_owned();
        Ok((path, cwd))
    }

    fn read_thread(&self, id: &str, answer: oneshot::Sender<(ThreadInfo, Vec<Item>)>) {
        let live = self.threads.get(id).and_then(|thread| thread.live.as_ref());
        if let Some((info, live)) = self.info(id).zip(live) {
            answer.send((info, shown_items(self.settings.borrow().response_streaming, live))).ok();
            return;
        }
        let Ok((path, cwd)) = self.session_file(id) else { return };
        let (Ok(client), Ok(config)) = (self.client().cloned(), wire(self.session_config(&cwd, &NO_EXTRAS))) else {
            return;
        };
        let project = self.project_of(id, &cwd).map(str::to_owned);
        let (thread, title) = (id.to_owned(), self.title(id));
        tokio::spawn(async move {
            let created = saved_sessions::create_resident(&client, Some(path), config).await.ok()?;
            let active = created.active_session_id;
            let state =
                DaemonCommand::GetState { id: None, active_session_id: active.clone(), rest: daemon::no_rest() };
            let state = call(&client, state).await.ok()?;
            let messages = DaemonCommand::GetMessages { id: None, active_session_id: active, rest: daemon::no_rest() };
            let messages = Messages::deserialize(call(&client, messages).await.ok()?).ok()?;
            let mut live = LiveState::default();
            live.merge(&state);
            let mut transcript = Transcript::default();
            transcript.ledger(&state);
            transcript.reset(&messages.messages, live.busy);
            let info = ThreadInfo { project, ..live.info(&thread, title) };
            answer.send((info, transcript.items().to_vec())).ok()
        });
    }

    async fn attach(&mut self, id: &str, active: &str) -> Result<(), String> {
        let data = saved_sessions::attach(self.client()?, active, DaemonClientKind::Interactive)
            .await
            .map_err(|error| format!("{error:#}"))?;
        let attach = AttachData::deserialize(&data).map_err(|error| format!("Unreadable session snapshot: {error}"))?;
        let mut state = LiveState::default();
        state.merge(&attach.snapshot.state);
        if let Some(notice) = read::<KernelNotice>(&attach.snapshot.state).kernel_unavailable {
            if eukhe_types::platform::agent_dir().is_none_or(|dir| eukhe_types::kernel_notice::first_showing(&dir)) {
                self.mailbox.notice(NoticeLevel::Warning, notice);
            }
        }
        let mut transcript = Transcript::default();
        transcript.ledger(&attach.snapshot.state);
        transcript.reset(&attach.snapshot.messages, state.busy);
        let failed = !state.busy && transcript::ended_in_error(&attach.snapshot.messages);
        let settled = transcript.take_settled();
        let thread = self.threads.entry(id.to_string()).or_default();
        thread.title = None;
        transcript.set_entries(&thread.entries);
        if let Some(old) = thread.live.take() {
            transcript.keep_images(&old.transcript);
            self.by_active.remove(&old.active);
        }
        if let Some(file) = state.session_file.clone() {
            thread.path = Some(file);
        }
        if !state.cwd.is_empty() {
            thread.cwd = Some(state.cwd.clone());
        }
        if state.busy {
            thread.run_started_at = thread.run_started_at.or_else(|| transcript.last_user_at()).or(Some(now_ms()));
        }
        let last_user_at = transcript.last_user_at();
        thread.resources = None;
        thread.live = Some(Live {
            active: attach.active_session_id.clone(),
            seen: attach.snapshot.last_event_sequence,
            state,
            transcript,
            sending: Vec::new(),
            shown: HashMap::new(),
        });
        let entries = entries_command(&attach.active_session_id);
        let access = access_command(&attach.active_session_id);
        self.by_active.insert(attach.active_session_id, id.to_owned());
        self.refresh_status(id);
        self.note_user_at(id, last_user_at);
        for turn in settled {
            self.workspace.record_turn_files(id.to_string(), turn.turn, turn.files);
        }
        if self.settle_run(id) {
            self.report_end(id, failed);
            self.note_text(id);
        } else if failed && self.skill_roles.contains_key(id) {
            self.threads.entry(id.to_owned()).or_default().failed_at = Some(now_ms());
        }
        let focused = self.mailbox.watched(id);
        if focused {
            self.emit_focus(id, None);
        }
        let client = self.client()?;
        let access = tokio::spawn({
            let client = client.clone();
            async move { client.request_ok(access).await.map(|data| read::<ToolReply>(&data)) }
        });
        let entries = client.request_ok(entries).await.map(|data| read::<ForkMessages>(&data));
        let access = access.await.map_err(anyhow::Error::from).and_then(std::convert::identity);
        self.take_entries(id, entries.map_err(|error| format!("{error:#}")), focused);
        self.take_computer_access(id, access.map_err(|error| format!("{error:#}")));
        self.dirty = true;
        Ok(())
    }

    async fn fetch_entries(&mut self, id: &str, emit: bool) {
        let Some(active) = self.live_active(id) else { return };
        let reply = self.call(entries_command(active)).await.map(|data| read::<ForkMessages>(&data));
        self.take_entries(id, reply, emit);
    }

    fn take_entries(&mut self, id: &str, reply: Result<ForkMessages, String>, emit: bool) {
        let reply = match reply {
            Ok(reply) => reply,
            Err(error) => {
                self.mailbox.notice(NoticeLevel::Warning, error);
                return;
            }
        };
        let entries: Vec<(String, String)> = reply
            .messages
            .into_iter()
            .filter_map(|message| Some((message.entry_id?, message.text.unwrap_or_default())))
            .collect();
        let Some(thread) = self.threads.get_mut(id) else { return };
        thread.entries = entries;
        let Some(live) = thread.live.as_mut() else { return };
        let ops = live.transcript.set_entries(&thread.entries);
        if emit {
            for op in ops {
                self.mailbox.push(Update::Transcript { thread: id.to_string(), op });
            }
        }
    }

    async fn release(&mut self, id: &str) {
        if self.mailbox.watched(id) {
            return;
        }
        let Some(thread) = self.threads.get_mut(id) else { return };
        let Some(live) = thread.live.as_ref() else { return };
        if thread.working() || live.state.queue.len() > 0 || self.titles.values().any(|title| title == id) {
            return;
        }
        let active = live.active.clone();
        thread.live = None;
        self.by_active.remove(&active);
        let detach = DaemonCommand::Detach {
            id: None,
            active_session_id: Some(active),
            reason: Some(DetachReason::Switch),
            rest: daemon::no_rest(),
        };
        if let Err(error) = self.call(detach).await {
            self.mailbox.notice(NoticeLevel::Warning, error);
        }
    }

    async fn launch(&mut self, launches: Vec<Launch>) {
        let mut waiting = Vec::new();
        for launch in launches {
            match self.place(&launch) {
                Ok(Place::Folder(folder)) => self.start_thread(launch, folder).await,
                Ok(Place::NewWorktree { project, branch, base }) => waiting.push((launch, project, branch, base)),
                Err(message) => self.mailbox.push(Update::RequestFailed { request: launch.draft, message }),
            }
        }
        if waiting.is_empty() {
            return;
        }
        let (workspace, mailbox, itself) = (self.workspace.clone(), Arc::clone(&self.mailbox), self.itself.clone());
        tokio::spawn(async move {
            for (launch, project, branch, base) in waiting {
                let project = Path::new(&project);
                match workspace.prepare_worktree(&launch.draft, project, &branch, base.as_deref()).await {
                    Ok(worktree) => {
                        itself.send(Command::StartIn { launch, worktree }).ok();
                    }
                    Err(message) => mailbox.push(Update::RequestFailed { request: launch.draft, message }),
                }
            }
        });
    }

    fn place(&self, launch: &Launch) -> Result<Place, String> {
        self.client()?;
        let project = self.known_project(launch.project.as_deref())?;
        let folder = |project: Option<String>| Place::Folder(project.unwrap_or_else(|| self.home.clone()));
        Ok(match launch.settings.worktree.clone() {
            WorktreeChoice::Local => folder(project),
            WorktreeChoice::Existing { path } => Place::Folder(path),
            WorktreeChoice::NewWorktree { branch, base } => {
                let project = project.ok_or_else(|| "A new worktree needs a project.".to_owned())?;
                Place::NewWorktree { project, branch, base }
            }
            WorktreeChoice::Default => {
                let place = self.workspace.effective_settings(project.as_deref()).new_thread_workspace;
                match (place, project) {
                    (NewThreadWorkspace::Worktree, Some(project)) if threads::is_git(&project) => {
                        Place::NewWorktree { project, branch: format!("local-studio/{}", now_ms()), base: None }
                    }
                    (NewThreadWorkspace::Worktree | NewThreadWorkspace::Local, project) => folder(project),
                }
            }
        })
    }

    fn known_project(&self, project: Option<&str>) -> Result<Option<String>, String> {
        project
            .map(|project| self.store.project_id(project).ok_or_else(|| format!("Unknown project {project}.")))
            .transpose()
    }

    async fn start_thread(&mut self, launch: Launch, folder: String) {
        let Launch { draft, project, prompt, settings, fan_out, learn } = launch;
        let id = match self.create_thread(&draft, project.as_deref(), folder, settings, fan_out, &prompt.text).await {
            Ok(id) => id,
            Err(message) => {
                self.mailbox.push(Update::RequestFailed { request: draft, message });
                return;
            }
        };
        match self.send_prompt(&id, &prompt, Delivery::Queue).await {
            Ok(()) => {
                self.mailbox.push(Update::Sent { request: draft, thread: id });
                if learn {
                    self.learn(prompt.text);
                }
            }
            Err(message) => self.mailbox.push(Update::RequestFailed { request: draft, message }),
        }
    }

    fn learn(&self, prompt: String) {
        self.autocomplete.send(Ask::Learn { prompt }).ok();
    }

    async fn create_thread(
        &mut self,
        draft: &str,
        project: Option<&str>,
        cwd: String,
        settings: ThreadSettings,
        fan_out: Option<String>,
        prompt: &str,
    ) -> Result<String, String> {
        let project = self.known_project(project)?;
        let effective = self.workspace.effective_settings(project.as_deref());
        let provider = settings.provider.or(effective.default_provider);
        let model = settings.model.or(effective.default_model);
        let chosen = ChosenModel {
            model: provider.zip(model).map(|(provider, model)| ModelKey { provider, model }),
            thinking: settings.thinking_level.or(effective.default_thinking_level),
        };
        self.create_at(NewSession { draft, cwd, project, fan_out, prompt, chosen, extras: SessionExtras::default() })
            .await
    }

    async fn create_at(&mut self, new: NewSession<'_>) -> Result<String, String> {
        let NewSession { draft, cwd, project, fan_out, prompt, chosen, mut extras } = new;
        extras.skills.extend(
            self.store
                .distills
                .iter()
                .filter(|run| chosen.model.as_ref() == Some(&run.student) && run.capable())
                .map(|run| run.skill_dir().to_string_lossy().into_owned()),
        );
        let client = self.client()?;
        let created = saved_sessions::create_resident(client, None, wire(self.session_config(&cwd, &extras))?)
            .await
            .map_err(|error| format!("{error:#}"))?;
        let id = created.session_id;
        self.threads.insert(
            id.clone(),
            Thread {
                path: Some(created.session_file),
                cwd: Some(cwd),
                prompt: Some(prompt.to_owned()),
                ..Thread::default()
            },
        );
        let now = now_ms();
        self.store.update(&id, |flags| {
            flags.activity_at = Some(now);
            flags.project = project;
            flags.fan_out = fan_out;
        });
        self.save();
        self.attach(&id, &created.active_session_id).await?;
        let ChosenModel { model, thinking } = chosen;
        if model.is_some() || thinking.is_some() {
            if let Err(error) = self.apply_model(&id, model, thinking).await {
                self.mailbox.notice(NoticeLevel::Warning, error);
            }
        }
        self.mailbox.push(Update::ThreadStarted { draft: draft.to_owned(), thread: id.clone() });
        self.dirty = true;
        Ok(id)
    }

    async fn send_prompt(&mut self, id: &str, prompt: &PromptDraft, delivery: Delivery) -> Result<(), String> {
        if !self.known(id) {
            return Err(format!("Unknown thread {id}."));
        }
        let message = prompt_text(prompt);
        if message.trim().is_empty() && prompt.images.is_empty() {
            return Err("Write a message first.".to_owned());
        }
        let active = self.ensure_open(id).await?;
        let message = if let Some(request) = swarm::request(&message) {
            self.swarm_brief(id, request)?
        } else if message.starts_with('/') || message.contains('$') {
            self.expand(id, &active, &message).await
        } else {
            message
        };
        let images = if prompt.images.is_empty() {
            None
        } else {
            let images: Vec<PromptImage<'_>> = prompt
                .images
                .iter()
                .map(|image| PromptImage { data: BASE64_STANDARD.encode(&image.data), mime_type: &image.mime_type })
                .collect();
            Some(wire(images)?)
        };
        let behavior = match delivery {
            Delivery::Queue => StreamingBehavior::FollowUp,
            Delivery::Steer => StreamingBehavior::Steer,
            Delivery::Default => match self.workspace.effective_settings(self.thread_project(id)).follow_up_behavior {
                FollowUpBehavior::Queue => StreamingBehavior::FollowUp,
                FollowUpBehavior::Steer => StreamingBehavior::Steer,
            },
        };
        if skills::is_session_command(&message) {
            let input = PromptInput { images, ..prompt_input(behavior) };
            self.run_apart(DaemonCommand::Prompt {
                id: None,
                active_session_id: active,
                message,
                input,
                rest: daemon::no_rest(),
            })?;
            return Ok(());
        }
        let thread = self.threads.entry(id.to_owned()).or_default();
        let before = (thread.run, thread.failed_at, thread.sent, thread.run_started_at);
        let seen = match thread.live.as_ref() {
            Some(live) if live.state.busy => Seen::SentWhileBusy,
            live => {
                thread.sent = Sent { at: now_ms(), after: live.and_then(|live| live.transcript.last_user_at()) };
                thread.run_started_at = None;
                Seen::Sent
            }
        };
        thread.step(seen);
        thread.run_started_at = thread.run_started_at.or(Some(now_ms()));
        if let Some(cwd) = thread.cwd.as_deref().filter(|_| matches!(seen, Seen::Sent)) {
            self.workspace.keep_files(cwd);
        }
        self.emit_info(id);
        self.store.update(id, |flags| {
            flags.settled_at = None;
            flags.unread = false;
            flags.done_at = None;
        });
        self.save();
        self.dirty = true;
        let indexed = self.text_with(id, &message);
        let input = PromptInput { images, ..prompt_input(behavior) };
        if let Err(error) = self.admit(active, message, input).await {
            if let Some(thread) = self.threads.get_mut(id) {
                (thread.run, thread.failed_at, thread.sent, thread.run_started_at) = before;
            }
            self.emit_info(id);
            return Err(error);
        }
        self.note_sent(id, indexed);
        Ok(())
    }

    async fn admit(&self, active: String, message: String, input: PromptInput) -> Result<(), String> {
        let command =
            DaemonCommand::Prompt { id: None, active_session_id: active, message, input, rest: daemon::no_rest() };
        let Err(error) = self.client()?.request_ok(command).await else { return Ok(()) };
        Err(if rejection(&error).is_some() { format!("{error:#}") } else { format!("{UNANSWERED} ({error:#})") })
    }

    fn run_apart(&self, command: DaemonCommand) -> Result<(), String> {
        let client = self.client()?.clone();
        let mailbox = Arc::clone(&self.mailbox);
        tokio::spawn(async move {
            if let Err(error) = client.request_ok_with_timeout(command, LONG_RUNNING_REQUEST_TIMEOUT_MS).await {
                mailbox.notice(NoticeLevel::Error, format!("{error:#}"));
            }
        });
        Ok(())
    }

    fn thread_project(&self, id: &str) -> Option<&str> {
        self.project_of(id, self.threads.get(id).and_then(|thread| thread.cwd.as_deref()).unwrap_or_default())
    }

    fn project_of(&self, id: &str, cwd: &str) -> Option<&str> {
        let project = self.store.threads.get(id).and_then(|flags| flags.project.as_deref());
        threads::project_for(cwd, project, &self.store.projects)
    }

    fn refresh_status(&self, id: &str) {
        let Some(cwd) = self.threads.get(id).and_then(|thread| thread.cwd.as_deref()) else { return };
        let worktree = threads::git_head(cwd).worktree;
        let folders: HashSet<&str> = match &worktree {
            Some(worktree) => HashSet::from([worktree.as_str()]),
            None => self.thread_project(id).into_iter().chain([cwd]).collect(),
        };
        for folder in folders.into_iter().filter(|folder| Path::new(folder).is_dir()) {
            self.workspace.git_status(folder.to_owned());
        }
    }

    async fn expand(&mut self, id: &str, active: &str, message: &str) -> String {
        if let Some(resources) = self.threads.get(id).and_then(|thread| thread.resources.as_ref()) {
            return resources.expand(message);
        }
        let command = DaemonCommand::GetResourceSnapshot {
            id: None,
            active_session_id: active.to_owned(),
            rest: daemon::no_rest(),
        };
        match self.call(command).await {
            Ok(data) => {
                let resources = Resources::parse(&data);
                let expanded = resources.expand(message);
                if let Some(thread) = self.threads.get_mut(id) {
                    thread.resources = Some(resources);
                }
                expanded
            }
            Err(error) => {
                self.mailbox.notice(NoticeLevel::Warning, format!("Could not read the skills: {error}"));
                Resources::default().expand(message)
            }
        }
    }

    async fn send_queued_now(&mut self, id: &str, queued: &str) {
        let Some(live) = self.threads.get(id).and_then(|thread| thread.live.as_ref()) else {
            self.mailbox.notice(NoticeLevel::Info, "Nothing is queued in that thread.");
            return;
        };
        let Some(found @ (lane, _, text)) = live.state.queue.find(queued) else {
            self.mailbox.notice(NoticeLevel::Info, "That queued message was already sent.");
            return;
        };
        let result = match lane {
            Lane::FollowUp => {
                let next_steering = format!("steering:{}", live.state.queue.steering.len());
                let mutation = QueueMutation::Replace { text, lane: Lane::Steering };
                self.mutate_queued(&live.active, found, &mutation).await.map(|reply| (reply, next_steering))
            }
            Lane::Steering
                if self.client.as_ref().is_some_and(|client| {
                    client.supports_server_capability(DaemonServerCapability::AbortAndSendQueued.as_str())
                }) =>
            {
                self.call(DaemonCommand::AbortAndSendQueued {
                    id: None,
                    active_session_id: live.active.clone(),
                    rest: daemon::no_rest(),
                })
                .await
                .map(|data| (read(&data), queued.to_owned()))
            }
            Lane::Steering => Err("This daemon cannot send a steering message early.".to_owned()),
        };
        match result {
            Ok((QueueReply { status: Some(MutationStatus::Rejected) }, _)) => {
                self.mailbox.notice(NoticeLevel::Info, "The queue changed; try again.");
            }
            Ok((_, sending)) => {
                if let Some(live) = self.threads.get_mut(id).and_then(|thread| thread.live.as_mut()) {
                    live.sending.push(sending);
                }
                self.emit_queue(id);
            }
            Err(error) => self.mailbox.notice(NoticeLevel::Error, error),
        }
    }

    async fn remove_queued(&self, viewer: ViewerId, id: &str, queued: &str) {
        let Some(live) = self.threads.get(id).and_then(|thread| thread.live.as_ref()) else {
            self.mailbox.notice(NoticeLevel::Info, "Nothing is queued in that thread.");
            return;
        };
        let Some(found @ (_, _, text)) = live.state.queue.find(queued) else {
            self.mailbox.notice(NoticeLevel::Info, "That queued message was already sent.");
            return;
        };
        match self.mutate_queued(&live.active, found, &QueueMutation::Delete).await {
            Ok(QueueReply { status: Some(MutationStatus::Rejected) }) => {
                self.mailbox.notice(NoticeLevel::Info, "The queue changed; try again.");
            }
            Ok(_) => {
                let text = text.to_owned();
                self.mailbox.push_to(viewer, vec![Update::ComposerText { thread: id.to_owned(), text }]);
            }
            Err(error) => self.mailbox.notice(NoticeLevel::Error, error),
        }
    }

    async fn mutate_queued(
        &self,
        active: &str,
        (lane, index, text): (Lane, u64, &str),
        mutation: &QueueMutation<'_>,
    ) -> Result<QueueReply, String> {
        let command = DaemonCommand::MutateQueuedMessage {
            id: None,
            active_session_id: active.to_owned(),
            lane: wire(lane)?,
            index,
            expected_text: text.to_owned(),
            mutation: wire(mutation)?,
            rest: daemon::no_rest(),
        };
        self.call(command).await.map(|data| read(&data))
    }

    fn rename(&self, id: &str, title: &str) {
        let title = title.trim().to_owned();
        if title.is_empty() {
            self.mailbox.notice(NoticeLevel::Warning, "A thread needs a title.");
            return;
        }
        if !self.known(id) {
            self.mailbox.notice(NoticeLevel::Error, format!("Unknown thread {id}."));
            return;
        }
        let command = if let Some(active) = self.live_active(id) {
            DaemonCommand::SetSessionName {
                id: None,
                active_session_id: active.to_owned(),
                name: title.clone(),
                worker_token: None,
                rest: daemon::no_rest(),
            }
        } else {
            let Some(path) = self.session_path(id) else {
                self.mailbox.notice(NoticeLevel::Error, format!("The session file of thread {id} is unknown."));
                return;
            };
            DaemonCommand::RenameSavedSession {
                id: None,
                active_session_id: self.roster_for(id).and_then(|row| row.active_session_id.clone()),
                session_path: path.to_owned(),
                name: title.clone(),
                rest: daemon::no_rest(),
            }
        };
        let client = match self.client() {
            Ok(client) => client.clone(),
            Err(error) => {
                self.mailbox.notice(NoticeLevel::Error, error);
                return;
            }
        };
        let (thread, mailbox, itself) = (id.to_owned(), Arc::clone(&self.mailbox), self.itself.clone());
        tokio::spawn(async move {
            match client.request_ok(command).await {
                Ok(_) => {
                    itself.send(Command::Renamed { thread, title }).ok();
                }
                Err(error) => mailbox.notice(NoticeLevel::Error, format!("{error:#}")),
            }
        });
    }

    fn renamed(&mut self, id: &str, title: String) {
        if !self.known(id) {
            return;
        }
        if let Some(saved) = self.saved.get_mut(id) {
            saved.title = Some(title.clone());
        }
        self.threads.entry(id.to_owned()).or_default().title = Some(title);
        self.emit_info(id);
        self.dirty = true;
    }

    fn session_path(&self, id: &str) -> Option<&str> {
        self.threads
            .get(id)
            .and_then(|thread| thread.path.as_deref())
            .or_else(|| self.saved.get(id).map(|row| row.path.as_str()))
            .or_else(|| self.roster_for(id).and_then(|row| row.session_file.as_deref()))
    }

    async fn delete(&mut self, id: &str) {
        if !self.known(id) {
            self.mailbox.notice(NoticeLevel::Error, format!("Unknown thread {id}."));
            return;
        }
        let Some(path) = self.session_path(id).map(str::to_owned) else {
            self.mailbox.notice(NoticeLevel::Error, format!("The session file of thread {id} is unknown."));
            return;
        };
        if let Some(active) = self.daemon_active(id) {
            let kill = DaemonCommand::Kill { id: None, active_session_id: active.clone(), rest: daemon::no_rest() };
            if let Err(error) = self.probe(kill, KILL_TIMEOUT_MS).await {
                if self.liveness(&active).await != Some(WorkerLiveness::Gone) {
                    self.mailbox.notice(NoticeLevel::Error, format!("Could not stop the thread to delete it: {error}"));
                    return;
                }
            }
            self.forget_run(id);
        }
        let command = DaemonCommand::DeleteSavedSession {
            id: None,
            active_session_id: None,
            session_path: path,
            rest: daemon::no_rest(),
        };
        match self.call(command).await.map(|data| read::<DeleteReply>(&data)) {
            Ok(DeleteReply { ok: Some(false), error }) => {
                let reason = error.as_deref().unwrap_or("unknown error");
                self.mailbox.notice(NoticeLevel::Error, format!("Could not delete the thread: {reason}"));
            }
            Ok(_) => {
                let worktree = self
                    .threads
                    .get(id)
                    .and_then(|thread| thread.cwd.as_deref())
                    .or_else(|| self.saved.get(id).map(|row| row.cwd.as_str()))
                    .and_then(|cwd| threads::git_head(cwd).worktree);
                self.threads.remove(id);
                self.saved.remove(id);
                self.roster.retain(|_, row| row.session_id != id);
                self.store.threads.remove(id);
                self.save();
                self.mailbox.unfocus(id);
                self.dirty = true;
                let rows = self.rows(false);
                self.protect_worktrees(&rows);
                self.workspace.thread_deleted(worktree);
            }
            Err(error) => self.mailbox.notice(NoticeLevel::Error, error),
        }
    }

    async fn edit_from_here(&mut self, id: &str, entry: String) -> Result<(), String> {
        let active = self.ensure_open(id).await?;
        let command = DaemonCommand::NavigateTree {
            id: None,
            active_session_id: active.clone(),
            target_id: entry,
            summarize: None,
            custom_instructions: None,
            replace_instructions: None,
            label: None,
            rest: daemon::no_rest(),
        };
        let reply: NavigateReply = read(&self.call(command).await?);
        if reply.editor_text.is_some() && matches!(self.step(id, Seen::Ended), Report::Finished) {
            self.report_end(id, false);
        }
        if let Err(error) = self.attach(id, &active).await {
            self.mailbox.notice(NoticeLevel::Error, error);
        }
        if let Some(text) = reply.editor_text {
            self.mailbox.push(Update::ComposerText { thread: id.to_owned(), text });
        }
        Ok(())
    }

    async fn fork(&mut self, draft: &str, id: &str) -> Result<(), String> {
        let active = self.ensure_open(id).await?;
        let tree: TreeReply = read(
            &self
                .call(DaemonCommand::GetSessionTree {
                    id: None,
                    active_session_id: active.clone(),
                    rest: daemon::no_rest(),
                })
                .await?,
        );
        let leaf = tree.leaf_id.ok_or_else(|| "The thread has nothing to fork yet.".to_owned())?;
        self.call(DaemonCommand::Fork {
            id: None,
            active_session_id: active.clone(),
            entry_id: leaf,
            position: Some(ForkPosition::At),
            rest: daemon::no_rest(),
        })
        .await?;
        let state: ForkState = read(
            &self
                .call(DaemonCommand::GetState { id: None, active_session_id: active.clone(), rest: daemon::no_rest() })
                .await?,
        );
        let fork_id = state
            .session_id
            .filter(|fork| *fork != id)
            .ok_or_else(|| "The daemon did not report the fork's session.".to_owned())?;
        let (cwd, path) = (state.cwd, state.session_file);
        let seen = self.handed_over(id);
        self.close_live(id, seen);
        self.by_active.remove(&active);
        let project = self.store.threads.get(id).and_then(|flags| flags.project.clone());
        let now = now_ms();
        self.store.update(&fork_id, |fork| {
            fork.activity_at = Some(now);
            fork.project = project;
        });
        self.save();
        let text = Some(Arc::from(self.text_with(id, "")));
        self.threads.insert(fork_id.clone(), Thread { path, cwd, text, ..Thread::default() });
        self.attach(&fork_id, &active).await?;
        self.note_text(&fork_id);
        self.mailbox.push(Update::ThreadStarted { draft: draft.to_owned(), thread: fork_id });
        Ok(())
    }

    async fn apply_model(&mut self, id: &str, key: Option<ModelKey>, level: Option<String>) -> Result<(), String> {
        let mut active = self.ensure_open(id).await?;
        if let Some(ModelKey { provider, model }) = key {
            let command = |active: String| DaemonCommand::SetModel {
                id: None,
                active_session_id: active,
                provider: provider.clone(),
                model_id: model.clone(),
                rest: daemon::no_rest(),
            };
            if let Err(error) = self.call(command(active.clone())).await {
                let listed = self
                    .models
                    .iter()
                    .any(|option| option.configured && option.provider == provider && option.id == model);
                if !listed || self.running(id) {
                    return Err(error);
                }
                active = self.reopen_session(id).await?;
                self.call(command(active.clone())).await?;
            }
        }
        if let Some(level) = level {
            self.call(DaemonCommand::SetThinkingLevel {
                id: None,
                active_session_id: active,
                level,
                rest: daemon::no_rest(),
            })
            .await?;
        }
        self.reload_state(id).await;
        Ok(())
    }

    async fn reload_state(&mut self, id: &str) {
        let Some(active) = self.live_active(id).map(str::to_owned) else { return };
        match self.call(DaemonCommand::GetState { id: None, active_session_id: active, rest: daemon::no_rest() }).await
        {
            Ok(state) => {
                if let Some(live) = self.threads.get_mut(id).and_then(|thread| thread.live.as_mut()) {
                    live.state.merge(&state);
                    live.transcript.ledger(&state);
                }
                self.emit_info(id);
                self.dirty = true;
            }
            Err(error) => self.mailbox.notice(NoticeLevel::Warning, error),
        }
    }

    async fn messages(&self, active: &str) -> Result<Vec<AgentMessage>, String> {
        let command =
            DaemonCommand::GetMessages { id: None, active_session_id: active.to_owned(), rest: daemon::no_rest() };
        let data = self.call(command).await?;
        Messages::deserialize(data)
            .map(|reply| reply.messages)
            .map_err(|error| format!("Unreadable transcript: {error}"))
    }

    async fn reload_context(&mut self, id: &str) {
        let Some(active) = self.live_active(id).map(str::to_owned) else { return };
        let command = DaemonCommand::GetSessionStats { id: None, active_session_id: active, rest: daemon::no_rest() };
        let Ok(stats) = self.call(command).await else { return };
        let context = read::<StatsReply>(&stats).context_usage.get().map(ContextUsage::from);
        let Some(live) = self.threads.get_mut(id).and_then(|thread| thread.live.as_mut()) else { return };
        if live.state.context != context {
            live.state.context = context;
            self.emit_info(id);
        }
    }

    async fn set_computer_use(&mut self, enabled: bool) -> Result<(), String> {
        let active = self.utility_session().await?;
        self.call(DaemonCommand::Cvar {
            id: None,
            active_session_id: active,
            line: format!("set computer.enabled {enabled}"),
            global: true,
            rest: daemon::no_rest(),
        })
        .await?;
        let on = self.fresh_session().await?.computer;
        self.take_switch(on);
        if on == enabled {
            Ok(())
        } else {
            Err(format!("Eukhe still opens new threads with computer use {}.", if on { "on" } else { "off" }))
        }
    }

    async fn set_browser_use(&mut self, on: bool) -> Result<(), String> {
        let set = self.browser.set(on).await;
        let state = self.read_browser_use()?;
        set?;
        if (state == BrowserUse::On) == on {
            Ok(())
        } else {
            Err(if on {
                "Eukhe did not add the browser server to settings.json.".to_string()
            } else {
                "Eukhe still lists the browser server in settings.json.".to_string()
            })
        }
    }

    async fn set_lss_use(&mut self, request: String, on: bool) {
        if self.lss_use == Some(LssUse::Installing) {
            let message = lss::lss_use_reason(LssUse::Installing).unwrap_or_default();
            self.mailbox.push(Update::RequestFailed { request, message });
            return;
        }
        if on && !self.lss.installed() && self.lss.state() == Ok(LssUse::Off) {
            self.show_lss_use(LssUse::Installing);
            let (itself, folder) = (self.itself.clone(), self.lss.folder());
            tokio::spawn(async move {
                let installed = lss::install(&folder).await;
                itself.send(Command::LssInstalled { request, installed }).ok();
            });
            return;
        }
        let set = if on { self.lss.add().await } else { self.lss.remove().await };
        self.lss_settled(request, on, set);
    }

    fn lss_settled(&mut self, request: String, on: bool, set: Result<(), String>) {
        self.lss_use = None;
        let settled = self.read_lss_use().and_then(|state| {
            set?;
            if (state == LssUse::On) == on {
                Ok(())
            } else {
                Err("Eukhe did not change the search server in settings.json.".to_owned())
            }
        });
        self.mailbox.answer(request, settled, |request, ()| Update::RequestDone {
            request,
            message: if on {
                "Search is on for threads opened from now on.".to_owned()
            } else {
                "Search is off for threads opened from now on.".to_owned()
            },
        });
    }

    fn read_lss_use(&mut self) -> Result<LssUse, String> {
        let state = self.lss.state()?;
        self.show_lss_use(state);
        Ok(state)
    }

    fn show_lss_use(&mut self, state: LssUse) {
        if self.lss_use != Some(state) {
            self.lss_use = Some(state);
            self.mailbox.push(Update::LssUse { state });
        }
    }

    fn read_browser_use(&mut self) -> Result<BrowserUse, String> {
        let state = self.browser.state()?;
        if self.browser_use != Some(state) {
            self.browser_use = Some(state);
            self.mailbox.push(Update::BrowserUse { state });
        }
        Ok(state)
    }

    fn take_switch(&mut self, on: bool) {
        self.switch_epoch += 1;
        if self.computer_switch == Some(on) {
            return;
        }
        self.computer_switch = Some(on);
        self.mailbox.push(Update::ComputerSwitch { on });
        for id in self.mailbox.all_watched() {
            self.emit_info(&id);
        }
    }

    fn take_computer_access(&mut self, id: &str, reply: Result<ToolReply, String>) {
        let access = match reply {
            Ok(ToolReply { tool_definition: Some(_) }) => ComputerAccess::Offered,
            Ok(ToolReply { tool_definition: None }) => ComputerAccess::NotOffered,
            Err(error) => {
                self.mailbox.notice(NoticeLevel::Warning, error);
                ComputerAccess::Unknown
            }
        };
        let Some(thread) = self.threads.get_mut(id) else { return };
        if thread.computer != access {
            thread.computer = access;
            self.emit_info(id);
        }
    }

    async fn utility_session(&mut self) -> Result<String, String> {
        if let Some(active) = self.mailbox.all_watched().iter().find_map(|id| self.live_active(id)) {
            return Ok(active.to_owned());
        }
        if let Some(active) =
            self.threads.values().find_map(|thread| thread.live.as_ref().map(|live| live.active.clone()))
        {
            return Ok(active);
        }
        if let Some(active) = self.utility.clone() {
            return Ok(active);
        }
        let mut saved = self.roster.values().filter(|row| row.session_file.is_some());
        if let Some(active) = saved.find_map(|row| row.active_session_id.clone()) {
            return Ok(active);
        }
        let config = wire(self.session_config(&self.home, &NO_EXTRAS))?;
        let active = daemon::open_unsaved(self.client()?, config).await?;
        self.utility = Some(active.clone());
        Ok(active)
    }

    fn load_models(&mut self) {
        self.models_epoch += 1;
        let (epoch, switch_epoch) = (self.models_epoch, self.switch_epoch);
        let ready =
            self.client().cloned().and_then(|client| Ok((client, wire(self.session_config(&self.home, &NO_EXTRAS))?)));
        let (client, config) = match ready {
            Ok(ready) => ready,
            Err(error) => {
                self.mailbox.notice(NoticeLevel::Warning, format!("Could not load the models: {error}"));
                self.answer_models();
                return;
            }
        };
        let itself = self.itself.clone();
        tokio::spawn(async move {
            let mut loaded = models_and_defaults(&client, config.clone()).await;
            if loaded.1.is_err() {
                loaded = models_and_defaults(&client, config).await;
            }
            let (catalog, fresh) = loaded;
            itself.send(Command::ModelsLoaded { epoch, switch_epoch, catalog, fresh }).ok();
        });
    }

    fn models_loaded(&mut self, switch_epoch: u64, catalog: Result<Catalog, String>, fresh: Result<Fresh, String>) {
        match fresh {
            Ok(Fresh { model, thinking_level, computer }) => {
                self.mailbox.push(Update::DaemonDefault { model, thinking_level });
                if switch_epoch == self.switch_epoch {
                    self.take_switch(computer);
                }
            }
            Err(error) => {
                self.mailbox.push(Update::DaemonDefault { model: None, thinking_level: None });
                self.mailbox
                    .notice(NoticeLevel::Warning, format!("Could not read the daemon's default model: {error}"));
            }
        }
        match catalog {
            Ok((models, errors)) => {
                self.models = models;
                self.workspace.models_loaded(&self.models, errors);
                self.push_models();
            }
            Err(error) => self.mailbox.notice(NoticeLevel::Error, error),
        }
        self.answer_models();
    }

    fn answer_models(&mut self) {
        for (request, message) in std::mem::take(&mut self.models_waiting).into_iter().flatten() {
            self.mailbox.push(Update::RequestDone { request, message });
        }
    }

    async fn fresh_session(&self) -> Result<Fresh, String> {
        fresh_session(self.client()?, wire(self.session_config(&self.home, &NO_EXTRAS))?).await
    }

    fn list_resources(&self, request: String, project: Option<&str>, update: fn(String, &Resources) -> Update) {
        let project = project.and_then(|project| self.store.project_id(project));
        let attached = project.as_deref().and_then(|project| {
            self.threads.iter().find_map(|(id, thread)| {
                let live = thread.live.as_ref()?;
                (self.project_of(id, &live.state.cwd) == Some(project)).then(|| live.active.clone())
            })
        });
        let config = wire(self.session_config(project.as_deref().unwrap_or(&self.home), &NO_EXTRAS));
        let client = self.client().cloned();
        let mailbox = Arc::clone(&self.mailbox);
        tokio::spawn(async move {
            let listed = async {
                let client = client?;
                match attached {
                    Some(active) => read_resources(&client, &active).await,
                    None => folder_resources(&client, config?).await,
                }
            };
            mailbox.answer(request, listed.await, |request, resources| update(request, &resources));
        });
    }

    async fn set_service_tier(&mut self, id: &str, tier: Option<&str>) -> Result<(), String> {
        let active = self.ensure_open(id).await?;
        let service_tier = tier
            .map(|tier| word::<ServiceTier>(tier).ok_or_else(|| format!("Unknown service tier {tier}.")))
            .transpose()?;
        self.call(DaemonCommand::SetServiceTier {
            id: None,
            active_session_id: active,
            service_tier,
            rest: daemon::no_rest(),
        })
        .await?;
        self.reload_state(id).await;
        Ok(())
    }

    async fn restart_thread(&mut self, id: &str) -> Result<(), String> {
        if !self.known(id) {
            return Err(format!("Unknown thread {id}."));
        }
        self.reopen_session(id).await?;
        self.mailbox.notice(NoticeLevel::Info, "The agent session restarted.");
        Ok(())
    }

    fn running(&self, id: &str) -> bool {
        self.threads.get(id).is_some_and(Thread::working) || self.roster_for(id).is_some_and(|row| row.running)
    }

    fn handed_over(&self, id: &str) -> Seen {
        if self.roster_for(id).is_some_and(|row| row.running) {
            Seen::HandedOverRunning
        } else {
            Seen::HandedOverIdle
        }
    }

    fn drop_row(&mut self, agent: &str) {
        if let Some(row) = self.roster.remove(agent) {
            self.row_gone(&row);
        }
    }

    fn row_gone(&mut self, row: &RosterRow) {
        if let Some(thread) = self.threads.get_mut(&row.session_id).filter(|thread| thread.live.is_none()) {
            thread.step(Seen::RowGone);
        }
    }

    fn close_live(&mut self, id: &str, seen: Seen) {
        if let Some(thread) = self.threads.get_mut(id) {
            thread.live = None;
            thread.step(seen);
            thread.run_started_at = None;
        }
    }

    fn step(&mut self, id: &str, seen: Seen) -> Report {
        self.threads.get_mut(id).map_or(Report::Nothing, |thread| thread.step(seen))
    }

    fn daemon_active(&self, id: &str) -> Option<String> {
        self.live_active(id)
            .or_else(|| self.roster_for(id).and_then(|row| row.active_session_id.as_deref()))
            .map(str::to_owned)
    }

    fn later(&self, delay: Duration, command: Command) {
        let itself = self.itself.clone();
        tokio::spawn(async move {
            tokio::time::sleep(delay).await;
            itself.send(command).ok();
        });
    }

    #[expect(
        clippy::disallowed_types,
        reason = "eukhe-client answers every daemon command as untyped JSON; callers read it into a reply struct"
    )]
    async fn probe(&self, command: DaemonCommand, timeout_ms: u64) -> Result<Value, String> {
        let Some(client) = &self.client else {
            return Err("Not connected to the Eukhe daemon.".to_owned());
        };
        client.request_ok_with_timeout(command, timeout_ms).await.map_err(|error| format!("{error:#}"))
    }

    async fn liveness(&self, active: &str) -> Option<WorkerLiveness> {
        let command = DaemonCommand::GetWorkerLiveness {
            id: None,
            active_session_id: active.to_string(),
            rest: daemon::no_rest(),
        };
        read::<LivenessReply>(&self.probe(command, PROBE_TIMEOUT_MS).await.ok()?).liveness
    }

    fn forget_run(&mut self, id: &str) {
        let info = if self.mailbox.watched(id) { self.info(id) } else { None };
        if let Some(thread) = self.threads.get_mut(id) {
            if let Some(live) = thread.live.take() {
                self.by_active.remove(&live.active);
            }
            thread.step(Seen::Dropped);
            thread.run_started_at = None;
        }
        self.rest_row(id);
        if let Some(mut info) = info {
            info.busy = false;
            info.run_started_at = None;
            info.compacting = false;
            self.mailbox.push(Update::Thread { thread: id.to_string(), info });
        }
    }

    fn rest_row(&mut self, id: &str) {
        for row in self.roster.values_mut().filter(|row| row.session_id == id) {
            row.running = false;
        }
        self.dirty = true;
    }

    async fn reopen_focused(&mut self, id: &str) {
        if !self.mailbox.watched(id) || self.client.is_none() {
            return;
        }
        let opened = self.ensure_open(id).await;
        self.report(opened);
    }

    async fn run_lost(&mut self, id: &str, reason: &str) {
        let was = self.running(id);
        self.forget_run(id);
        if was {
            if let Some(thread) = self.threads.get_mut(id) {
                thread.failed_at = Some(now_ms());
            }
            let title = self.title(id);
            let body = format!("The run stopped: {reason}.");
            self.mailbox.notice(NoticeLevel::Warning, format!("“{title}”: {body}"));
            self.mailbox.push(Update::Notification {
                thread: id.to_string(),
                kind: NotificationKind::Failed,
                title,
                body,
            });
        }
        self.reopen_focused(id).await;
    }

    async fn resync(&mut self, id: &str, active: &str) {
        if let Err(error) = self.attach(id, active).await {
            self.run_lost(id, &error).await;
            return;
        }
        self.emit_info(id);
        self.release(id).await;
    }

    fn settle_run(&mut self, id: &str) -> bool {
        let listed = self.roster_for(id).is_some_and(|row| row.running);
        let Some(thread) = self.threads.get_mut(id) else { return false };
        let Some(live) = thread.live.as_ref() else { return false };
        let left = pending_left(thread.sent.at);
        let seen = if live.state.busy {
            Seen::SnapshotBusy
        } else if live.transcript.last_user_at() > thread.sent.after {
            Seen::SnapshotDelivered
        } else if live.state.queue.len() > 0 || left.is_some() {
            Seen::SnapshotWaiting
        } else {
            Seen::SnapshotNeverStarted
        };
        let waiting = matches!(seen, Seen::SnapshotWaiting);
        match thread.step(seen) {
            Report::Finished => {
                thread.run_started_at = thread.run_started_at.filter(|_| listed);
                self.dirty = true;
                true
            }
            Report::NeverStarted => {
                thread.run_started_at = None;
                thread.failed_at = Some(now_ms());
                let title = self.title(id);
                let body = format!("The run never started: Eukhe did not begin it within {} s.", START_GRACE.as_secs());
                self.mailbox.notice(NoticeLevel::Error, format!("“{title}”: {body}"));
                self.mailbox.push(Update::Notification {
                    thread: id.to_string(),
                    kind: NotificationKind::Failed,
                    title,
                    body,
                });
                self.dirty = true;
                false
            }
            Report::Nothing => {
                match thread.run.phase() {
                    Phase::Idle => thread.run_started_at = thread.run_started_at.filter(|_| listed),
                    Phase::Sent if waiting => self.later(
                        left.unwrap_or(START_GRACE),
                        Command::Verify { thread: id.to_string(), attempt: 0, relink: false },
                    ),
                    Phase::Sent | Phase::Open => {}
                }
                false
            }
        }
    }

    async fn verify(&mut self, id: &str, attempt: u32, relink: bool) {
        let Some(thread) = self.threads.get(id) else { return };
        if !relink && (thread.stopping.is_some() || starting(thread) || !self.running(id)) {
            return;
        }
        let Some(active) = self.daemon_active(id) else {
            self.run_lost(id, "Eukhe no longer has a session for this thread").await;
            return;
        };
        match self.liveness(&active).await {
            Some(WorkerLiveness::Gone) => {
                self.run_lost(id, "Eukhe stopped the thread's session worker").await;
                return;
            }
            Some(WorkerLiveness::Recovering) => {
                self.retry_verify(id, attempt, relink, "its session worker did not come back").await;
                return;
            }
            Some(WorkerLiveness::Live) | None => {}
        }
        if !relink && self.live_active(id) == Some(active.as_str()) {
            let command =
                DaemonCommand::GetState { id: None, active_session_id: active.clone(), rest: daemon::no_rest() };
            match self.probe(command, PROBE_TIMEOUT_MS).await {
                Ok(state) if read::<StreamingReply>(&state).is_streaming == Some(true) => {
                    if let Some(thread) = self.threads.get_mut(id) {
                        if let Some(live) = thread.live.as_mut() {
                            live.state.merge(&state);
                        }
                        thread.step(Seen::SnapshotBusy);
                        thread.run_started_at = thread.run_started_at.or(Some(now_ms()));
                    }
                    self.emit_info(id);
                    return;
                }
                Ok(_) => {}
                Err(error) => {
                    self.retry_verify(id, attempt, relink, &error).await;
                    return;
                }
            }
        }
        self.resync(id, &active).await;
    }

    async fn retry_verify(&mut self, id: &str, attempt: u32, relink: bool, reason: &str) {
        if attempt < RELINK_ATTEMPTS {
            self.later(RELINK_DELAY, Command::Verify { thread: id.to_string(), attempt: attempt + 1, relink });
        } else {
            self.run_lost(id, reason).await;
        }
    }

    fn stop_holds(&self, id: &str) -> bool {
        self.threads.get(id).is_some_and(|thread| thread.stopping.is_some_and(|at| thread.sent.at <= at))
    }

    async fn stop_run(&mut self, id: &str) {
        let Some(active) = self.daemon_active(id) else {
            if self.running(id) {
                self.forget_run(id);
                self.mailbox
                    .notice(NoticeLevel::Info, "The thread was not running in Eukhe; it no longer shows as working.");
            } else {
                self.mailbox.notice(NoticeLevel::Info, "That thread is not running.");
            }
            return;
        };
        let at = now_ms();
        self.threads.entry(id.to_string()).or_default().stopping = Some(at);
        let abort = DaemonCommand::Abort { id: None, active_session_id: active, rest: daemon::no_rest() };
        match self.probe(abort, PROBE_TIMEOUT_MS).await {
            Ok(_) => self.later(STOP_GRACE, Command::StopCheck { thread: id.to_string(), at }),
            Err(error) => {
                self.mailbox.notice(NoticeLevel::Warning, format!("Eukhe did not take the stop request: {error}"));
                self.itself.send(Command::StopCheck { thread: id.to_string(), at }).ok();
            }
        }
    }

    async fn stop_check(&mut self, id: &str, at: i64) {
        let latest = |thread: &&mut Thread| thread.stopping.is_none_or(|stopping| stopping == at);
        let Some(thread) = self.threads.get_mut(id).filter(latest) else { return };
        let ended = thread.stopping.take().is_none();
        if thread.sent.at > at || !self.running(id) {
            return;
        }
        let Some(active) = self.daemon_active(id) else {
            self.forget_run(id);
            self.reopen_focused(id).await;
            return;
        };
        if self.liveness(&active).await == Some(WorkerLiveness::Gone) {
            self.forget_run(id);
            self.reopen_focused(id).await;
            return;
        }
        let command = DaemonCommand::GetState { id: None, active_session_id: active.clone(), rest: daemon::no_rest() };
        let state = self.probe(command, PROBE_TIMEOUT_MS).await.map(|state| read::<StreamingReply>(&state));
        if ended {
            if state.is_ok_and(|state| state.activity == Some(Activity::Idle)) {
                self.rest_row(id);
                self.emit_info(id);
            }
            return;
        }
        if state.is_ok_and(|state| state.is_streaming != Some(true)) {
            self.resync(id, &active).await;
            if self.running(id) {
                self.forget_run(id);
            }
            return;
        }
        let grace = STOP_GRACE.as_secs();
        let kill = DaemonCommand::Kill { id: None, active_session_id: active, rest: daemon::no_rest() };
        let reason = match self.probe(kill, KILL_TIMEOUT_MS).await {
            Ok(_) => format!("did not stop within {grace} s, so Local Studio stopped its Eukhe session worker"),
            Err(error) => format!(
                "did not stop within {grace} s and Eukhe did not confirm stopping its session worker ({error}); it is shown as stopped"
            ),
        };
        let title = self.title(id);
        self.forget_run(id);
        self.mailbox.notice(NoticeLevel::Warning, format!("“{title}” {reason}."));
        self.reopen_focused(id).await;
    }

    async fn restart_daemon(&mut self, force: bool) {
        let Some(client) = self.client.clone() else {
            self.mailbox.notice(NoticeLevel::Info, "Not connected to the Eukhe daemon yet.");
            return;
        };
        if self.launch.is_none() {
            self.mailbox.notice(
                NoticeLevel::Error,
                "Local Studio has no Eukhe program to start, so it cannot restart the daemon.",
            );
            return;
        }
        let busy = self.busy_sessions();
        if !force && busy > 0 {
            self.push_daemon();
            self.mailbox.notice(
                NoticeLevel::Warning,
                format!("{busy} Eukhe sessions are running; confirm to restart the daemon anyway."),
            );
            return;
        }
        let if_idle = (!force && client.supports_server_capability(IDLE_SHUTDOWN_CAPABILITY)).then_some(true);
        let command =
            DaemonCommand::Shutdown { id: None, force: force.then_some(true), if_idle, rest: daemon::no_rest() };
        match client.request(command).await {
            Ok(response) if !response.success => {
                let reason = response.error.unwrap_or_else(|| "a session holds work".to_string());
                self.mailbox.notice(
                    NoticeLevel::Warning,
                    format!("The Eukhe daemon did not restart ({reason}); confirm to restart it anyway."),
                );
            }
            Ok(_) | Err(_) => {
                self.interactive = true;
                self.mailbox.notice(NoticeLevel::Info, "Restarting the Eukhe daemon…");
            }
        }
    }

    async fn reopen_session(&mut self, id: &str) -> Result<String, String> {
        let active = self.daemon_active(id);
        if let Some(active) = active {
            self.by_active.remove(&active);
            self.close_live(id, Seen::Dropped);
            self.call(DaemonCommand::Kill { id: None, active_session_id: active, rest: daemon::no_rest() }).await?;
        }
        let active = self.ensure_open(id).await?;
        self.dirty = true;
        Ok(active)
    }

    async fn refresh_subagents(&mut self, id: &str) {
        if self.live_active(id).is_none() {
            return;
        }
        self.read_children(id).await;
        self.emit_subagents(id);
    }

    async fn read_children(&mut self, id: &str) -> bool {
        let Some(active) = self.live_active(id).map(str::to_owned) else { return false };
        let command =
            DaemonCommand::GetRlmChildren { id: None, active_session_id: active.clone(), rest: daemon::no_rest() };
        let Ok(data) = self.call(command).await else { return false };
        let children = read::<ChildrenReply>(&data).children.into_iter().filter_map(RlmChild::subagent).collect();
        if let Some(thread) = self.threads.get_mut(id) {
            thread.rlm_children = children;
        }
        self.refresh_swarms(id, active, &read::<ChildModels<'_>>(&data)).await
    }

    async fn refresh_swarms(&mut self, id: &str, active: String, children: &ChildModels<'_>) -> bool {
        let known = self
            .client
            .as_ref()
            .is_some_and(|client| client.supports_server_capability(DaemonServerCapability::WorkflowActivity.as_str()));
        if !known {
            return false;
        }
        let command = DaemonCommand::WorkflowActivity { id: None, active_session_id: active, rest: daemon::no_rest() };
        let read = self.call(command).await.and_then(|data| swarm::runs(&data, |name| children.named(name)));
        let runs = match read {
            Ok(runs) => runs,
            Err(error) => {
                self.mailbox.notice(NoticeLevel::Warning, error);
                return false;
            }
        };
        let running = runs.iter().any(|run| run.state == SwarmState::Running);
        let Some(thread) = self.threads.get_mut(id) else { return false };
        let due = running && !thread.swarm_due;
        thread.swarm_due |= running;
        let changed = thread.swarms != runs;
        if changed {
            thread.swarms = runs;
            self.emit_swarms(id);
        }
        if due {
            self.later(SWARM_PERIOD, Command::RefreshSwarms { thread: id.to_owned() });
        }
        changed
    }

    fn emit_swarms(&self, id: &str) {
        let runs = self.threads.get(id).map(|thread| thread.swarms.clone()).unwrap_or_default();
        self.mailbox.push(Update::Swarms { thread: id.to_owned(), runs });
    }

    async fn cancel_swarm(&self, id: &str, run: String) -> Result<(), String> {
        let active = self.live_active(id).ok_or("That thread is not open.")?.to_owned();
        let command =
            DaemonCommand::WorkflowCancel { id: None, active_session_id: active, run_id: run, rest: daemon::no_rest() };
        self.call(command).await.map(drop)
    }

    fn swarm_brief(&self, id: &str, request: &str) -> Result<String, String> {
        if request.is_empty() {
            return Err("Write what the swarm should do after /swarm.".to_owned());
        }
        let settings = self.workspace.effective_settings(self.thread_project(id));
        let worker = settings
            .swarm_worker_provider
            .zip(settings.swarm_worker_model)
            .map(|(provider, model)| ModelKey { provider, model })
            .ok_or("Choose a swarm worker model in Settings › General first.")?;
        let listed =
            |option: &ModelOption| option.configured && option.provider == worker.provider && option.id == worker.model;
        if self.models.is_empty() {
            return Err("The models are still loading. Send this again in a moment.".to_owned());
        }
        if !self.models.iter().any(listed) {
            return Err(format!(
                "The swarm worker model {}/{} is not available. Choose another in Settings › General.",
                worker.provider, worker.model
            ));
        }
        let lead = self
            .threads
            .get(id)
            .and_then(|thread| thread.live.as_ref()?.state.model.as_ref())
            .map(|model| ModelKey { provider: model.provider.clone(), model: model.id.clone() })
            .ok_or("This thread has no model to lead a swarm.")?;
        let guide = self.data_dir.join(SWARM_GUIDE);
        std::fs::write(&guide, swarm::GUIDE).map_err(|error| format!("write {}: {error}", guide.display()))?;
        Ok(swarm::brief(request, &guide, &worker, &lead))
    }

    fn live_agents(&self, id: &str) -> u32 {
        if self.children.is_empty() && self.threads.get(id).is_none_or(|thread| thread.rlm_children.is_empty()) {
            return 0;
        }
        u32::try_from(self.subagents(id).iter().filter(|agent| agent.running).count()).unwrap_or(u32::MAX)
    }

    fn subagents(&self, id: &str) -> Vec<Subagent> {
        let thread = self.threads.get(id);
        let active = thread.and_then(|thread| thread.live.as_ref()).map(|live| live.active.as_str());
        let roster_active = self.roster_for(id).and_then(|row| row.active_session_id.as_deref());
        let mut agents: Vec<Subagent> = self
            .children
            .values()
            .filter(|child| {
                child.parent_session_id.as_deref() == Some(id)
                    || child
                        .parent_active_session_id
                        .as_deref()
                        .is_some_and(|parent| Some(parent) == active || Some(parent) == roster_active)
            })
            .map(|child| child.agent.clone())
            .collect();
        for known in thread.map(|thread| thread.rlm_children.as_slice()).unwrap_or_default() {
            match agents.iter_mut().find(|agent| agent.id == known.id) {
                Some(agent) => {
                    agent.duration_ms = known.duration_ms.or(agent.duration_ms);
                    agent.answer.clone_from(&known.answer);
                    if agent.model.is_none() {
                        agent.model.clone_from(&known.model);
                    }
                }
                None => agents.push(known.clone()),
            }
        }
        agents.sort_by(|left, right| right.running.cmp(&left.running).then_with(|| left.id.cmp(&right.id)));
        agents
    }

    fn emit_subagents(&self, id: &str) {
        self.mailbox.push(Update::Subagents { thread: id.to_string(), agents: self.subagents(id) });
    }

    async fn message_image(&mut self, id: &str, entry: &str, index: u32) -> Result<(String, Vec<u8>), String> {
        let active = self.ensure_open(id).await?;
        let forks: ForkMessages = read(&self.call(entries_command(&active)).await?);
        let mut entries = forks.messages.iter().filter_map(|message| message.entry_id.as_deref());
        entries.position(|known| known == entry).ok_or_else(|| "Unknown message.".to_owned())?;
        let from_end = entries.count();
        let content = self
            .messages(&active)
            .await?
            .into_iter()
            .rev()
            .filter_map(|message| match message {
                AgentMessage::User(user) => Some(user.content),
                AgentMessage::Assistant(_)
                | AgentMessage::ToolResult(_)
                | AgentMessage::BashExecution(_)
                | AgentMessage::Custom(_)
                | AgentMessage::BranchSummary(_)
                | AgentMessage::CompactionSummary(_) => None,
            })
            .nth(from_end)
            .ok_or_else(|| "That message is no longer in the conversation.".to_owned())?;
        let UserContent::Blocks(blocks) = content else { return Err("That message has no images.".to_owned()) };
        let image = nth_image(&blocks, index).ok_or_else(|| "That image is not in the message.".to_owned())?;
        let bytes = images::decode_base64(&image.data).ok_or_else(|| "The image data is unreadable.".to_owned())?;
        Ok((image.mime_type.clone(), bytes))
    }

    async fn tool_image(&mut self, id: &str, call: &str, index: u32) -> Result<(String, Vec<u8>), String> {
        let active = self.ensure_open(id).await?;
        let at = usize::try_from(index).unwrap_or(usize::MAX);
        let content = self
            .messages(&active)
            .await?
            .into_iter()
            .rev()
            .find_map(|message| match message {
                AgentMessage::ToolResult(result) if result.tool_call_id == call => Some(result.content),
                AgentMessage::ToolResult(_)
                | AgentMessage::User(_)
                | AgentMessage::Assistant(_)
                | AgentMessage::BashExecution(_)
                | AgentMessage::Custom(_)
                | AgentMessage::BranchSummary(_)
                | AgentMessage::CompactionSummary(_) => None,
            })
            .ok_or_else(|| "That tool call is no longer in the conversation.".to_owned())?;
        let image = nth_image(&content, index).ok_or_else(|| "That image is not in the tool result.".to_owned())?;
        let bytes = images::decode_base64(&image.data)
            .filter(|bytes| !bytes.is_empty())
            .ok_or_else(|| "The image data is unreadable.".to_owned())?;
        let loaded = transcript::tool_image(image);
        let shown =
            self.threads.get_mut(id).and_then(|thread| thread.live.as_mut()?.transcript.show_image(call, at, loaded));
        let mut batch = Vec::new();
        if let (Some(op), true) = (shown, self.mailbox.watched(id)) {
            batch.push(Update::Transcript { thread: id.to_owned(), op });
        }
        batch.extend(self.computer_use(id));
        self.mailbox.push_all(batch);
        Ok((image.mime_type.clone(), bytes))
    }

    async fn refresh_saved(&mut self) {
        let command = DaemonCommand::ListSavedSessions {
            id: None,
            active_session_id: None,
            cwd: Some(self.home.clone()),
            session_dir: self.session_dir.as_ref().map(|dir| dir.to_string_lossy().into_owned()),
            scope: Value::Null,
            rest: daemon::no_rest(),
        };
        match self.call(command).await {
            Ok(data) => {
                self.saved_list = SavedList::Read;
                self.saved = threads::saved_rows(&data).into_iter().map(|row| (row.id.clone(), row)).collect();
                let now = now_ms();
                for row in self.saved.values() {
                    if self.store.activity_at(&row.id).is_none() {
                        let created = row.created.unwrap_or(now);
                        self.store.update(&row.id, |flags| flags.activity_at = Some(created));
                        self.state_file = StateFile::Behind;
                    }
                }
                self.heads.clear();
                for thread in self.threads.values_mut() {
                    thread.title = None;
                    thread.text = None;
                }
                self.reindex_all = true;
                self.dirty = true;
            }
            Err(error) => self.mailbox.notice(NoticeLevel::Error, format!("Could not list the threads: {error}")),
        }
    }

    #[expect(clippy::disallowed_types, reason = "threads::listed reads each roster entry")]
    fn roster_changed(&mut self, changed: &[Value], removed: &[String], resync: bool, transitions: bool) {
        let mut children_changed = false;
        if resync {
            for row in std::mem::take(&mut self.roster).into_values() {
                self.row_gone(&row);
            }
            children_changed = !self.children.is_empty();
            self.children.clear();
        }
        for agent in removed {
            self.drop_row(agent);
            children_changed |= self.children.remove(agent).is_some();
        }
        for entry in changed {
            let Some(agent) = read::<AgentRef>(entry).agent_id else { continue };
            let row = match threads::listed(&agent, entry) {
                Some(threads::Listed::Child(child)) => {
                    self.drop_row(&agent);
                    children_changed |= self.children.get(&agent) != Some(&child);
                    self.children.insert(agent, child);
                    continue;
                }
                Some(threads::Listed::Thread(row)) => row,
                None => {
                    self.drop_row(&agent);
                    continue;
                }
            };
            if row.active_session_id.is_some() && row.active_session_id == self.utility {
                continue;
            }
            let was_running = self.roster.get(&agent).is_some_and(|old| old.running);
            let restarted = self
                .roster
                .get(&agent)
                .and_then(|old| old.worker.as_ref())
                .zip(row.worker.as_ref())
                .is_some_and(|(old, new)| old != new);
            let id = row.session_id.clone();
            let attached = self.threads.get(&id).is_some_and(|thread| thread.live.is_some());
            if !attached && !was_running && row.running {
                self.threads.entry(id.clone()).or_default().step(Seen::RosterRunning);
                if transitions {
                    self.store.update(&id, |flags| flags.settled_at = None);
                    self.save();
                }
            }
            if !attached
                && was_running
                && !row.running
                && matches!(self.step(&id, Seen::RosterIdle), Report::Finished)
                && transitions
            {
                self.report_end(&id, row.failed);
            }
            let flipped = was_running != row.running;
            let stopped = was_running && !row.running;
            let idle = !row.running;
            let moved = row
                .active_session_id
                .as_deref()
                .is_some_and(|active| self.live_active(&id).is_some_and(|live| live != active));
            self.roster.insert(agent, row);
            let unsure = self.threads.get(&id).is_some_and(Thread::unsure);
            if attached && restarted {
                self.later(RELINK_DELAY, Command::Verify { thread: id.clone(), attempt: 0, relink: true });
            } else if unsure && (idle || moved) {
                self.itself.send(Command::Verify { thread: id.clone(), attempt: 0, relink: moved }).ok();
            }
            if stopped && !self.running(&id) {
                if let Some(thread) = self.threads.get_mut(&id) {
                    thread.run_started_at = None;
                }
            }
            if flipped {
                self.emit_info(&id);
            }
        }
        self.push_daemon();
        if children_changed {
            for id in self.mailbox.all_watched() {
                self.emit_subagents(&id);
            }
        }
        self.dirty = true;
    }

    fn report_end(&mut self, id: &str, failed: bool) {
        let Some(thread) = self.threads.get_mut(id) else { return };
        if thread.failed_at.is_none() {
            thread.failed_at = failed.then(now_ms);
            self.run_finished(id, failed);
        } else {
            self.mark_done(id);
        }
    }

    fn mark_done(&mut self, id: &str) {
        if !self.mailbox.watched(id) {
            let now = now_ms();
            self.store.update(id, |flags| {
                flags.unread = true;
                flags.done_at = Some(now);
            });
            self.save();
        }
    }

    fn run_finished(&mut self, id: &str, failed: bool) {
        self.mark_done(id);
        let title = self.title(id);
        let (kind, body) = if failed {
            (NotificationKind::Failed, "The run failed.".to_string())
        } else {
            let answer = self
                .threads
                .get(id)
                .and_then(|thread| thread.live.as_ref())
                .and_then(|live| live.transcript.last_answer())
                .map(threads::clean_title)
                .unwrap_or_default();
            (NotificationKind::TurnDone, answer)
        };
        self.mailbox.push(Update::Notification { thread: id.to_string(), kind, title, body });
        self.dirty = true;
    }

    async fn event(&mut self, event: DaemonClientEvent) {
        match event {
            DaemonClientEvent::SessionEvent { active_session_id, event, meta_sequence } => {
                self.session_event(&active_session_id, &event, meta_sequence).await;
            }
            DaemonClientEvent::UndecodableSessionEvent { active_session_id, error } => {
                if self.by_active.contains_key(&active_session_id) {
                    self.mailbox.notice(NoticeLevel::Warning, format!("Skipped an unreadable session event: {error}"));
                }
            }
            DaemonClientEvent::SessionClosed { active_session_id, reason } => {
                if self.utility.as_deref() == Some(active_session_id.as_str()) {
                    self.utility = None;
                }
                let Some(id) = self.by_active.remove(&active_session_id) else { return };
                let seen = self.handed_over(&id);
                self.close_live(&id, seen);
                if self.mailbox.watched(&id) && !matches!(word(&reason), Some(DaemonSessionClosedReason::Replaced)) {
                    self.mailbox.notice(NoticeLevel::Info, format!("The thread's session closed ({reason})."));
                }
                self.dirty = true;
            }
            DaemonClientEvent::SessionBinding { previous_active_session_id, active_session_id } => {
                if self.utility.as_deref() == Some(previous_active_session_id.as_str()) {
                    self.utility = Some(active_session_id.clone());
                }
                if let Some(id) = self.by_active.remove(&previous_active_session_id) {
                    let attached = self.attach(&id, &active_session_id).await;
                    self.report(attached);
                }
            }
            DaemonClientEvent::RosterUpdate { changed, removed, resync } => {
                self.roster_changed(&changed, &removed, resync, true);
            }
            DaemonClientEvent::DaemonClosing { reason } => {
                self.mailbox.notice(NoticeLevel::Info, format!("The Eukhe daemon is closing ({reason})."));
            }
            DaemonClientEvent::DirectLinkLost { active_session_id } => {
                if let Some(thread) = self.by_active.get(&active_session_id).cloned() {
                    self.later(RELINK_DELAY, Command::Verify { thread, attempt: 0, relink: true });
                }
            }
            DaemonClientEvent::SessionListItem { .. }
            | DaemonClientEvent::SessionListProgress { .. }
            | DaemonClientEvent::HeartbeatsChanged
            | DaemonClientEvent::StateTreeUpdate { .. } => {}
            DaemonClientEvent::SideQuestionEvent { event, .. } => self.title_answered(read(&event)).await,
        }
    }

    async fn regenerate_title(&mut self, id: &str) -> Result<(), String> {
        if self.titles.values().any(|title| title == id) {
            return Err("A title is already being generated for this thread.".to_owned());
        }
        let settings = self.workspace.effective_settings(self.thread_project(id));
        if let (Some(provider), Some(model)) = (settings.text_generation_provider, settings.text_generation_model) {
            let excerpt = self
                .saved
                .get(id)
                .map(|row| Cow::Borrowed(char_prefix(&row.text, TITLE_CONTEXT_LIMIT)))
                .or_else(|| {
                    self.threads
                        .get(id)
                        .and_then(|thread| thread.live.as_ref()?.transcript.first_user_text())
                        .map(Cow::Borrowed)
                })
                .unwrap_or_else(|| Cow::Owned(self.title(id)));
            let prompt = format!("{TITLE_QUESTION}\n\nConversation:\n{excerpt}");
            let text = self.text.clone();
            let itself = self.itself.clone();
            let thread = id.to_owned();
            tokio::spawn(async move {
                let result = text.one_shot(prompt, Some(&provider), Some(&model)).await;
                itself.send(Command::TitleGenerated { thread, result }).ok();
            });
            return Ok(());
        }
        let active = self.ensure_open(id).await?;
        let request = format!("title:{id}:{}", now_ms());
        let command = DaemonCommand::StartSideQuestion {
            id: None,
            active_session_id: active,
            side_question_id: request.clone(),
            question: TITLE_QUESTION.to_owned(),
            previous_turns: None,
            rest: daemon::no_rest(),
        };
        if let Err(error) = self.call(command).await {
            self.release(id).await;
            return Err(error);
        }
        self.titles.insert(request, id.to_owned());
        Ok(())
    }

    async fn title_answered(&mut self, event: SideQuestion<'_>) {
        let ended = match event.status {
            Some(QuestionStatus::Running) => return,
            Some(QuestionStatus::Complete) => Ok(event.answer.unwrap_or_default()),
            Some(QuestionStatus::Cancelled) => Err("cancelled"),
            Some(QuestionStatus::Error) => Err("error"),
            None => Err(""),
        };
        let Some(id) = self.titles.remove(event.id) else { return };
        self.take_title(&id, ended.map_err(|status| event.error_message.unwrap_or(status)));
        self.release(&id).await;
    }

    fn take_title(&self, id: &str, answer: Result<&str, &str>) {
        match answer.map(clean_generated_title) {
            Ok(Some(title)) => self.rename(id, &title),
            Ok(None) => self.mailbox.notice(NoticeLevel::Warning, "The model returned no usable title."),
            Err(error) => {
                self.mailbox.notice(NoticeLevel::Error, format!("Could not regenerate the title: {error}"));
            }
        }
    }

    async fn session_event(&mut self, active: &str, event: &SessionEvent, sequence: u64) {
        let Some(id) = self.by_active.get(active).cloned() else { return };
        let focused = self.mailbox.watched(&id);
        let now = now_ms();
        let mode = self.settings.borrow().response_streaming;
        let Some(thread) = self.threads.get_mut(&id) else { return };
        let Some(live) = thread.live.as_mut() else { return };
        if sequence != 0 {
            if sequence <= live.seen {
                let late = live.transcript.late_images(event);
                self.show_late(&id, late);
                return;
            }
            live.seen = sequence;
        }
        let mut batch: Vec<Update> = if focused {
            live.transcript
                .apply(event)
                .into_iter()
                .filter_map(|op| coalesce(mode, &mut live.shown, op))
                .map(|op| Update::Transcript { thread: id.clone(), op })
                .collect()
        } else {
            live.transcript.apply(event);
            Vec::new()
        };
        let changed = live.state.apply(event);
        let settled = live.transcript.take_settled();
        let mut failure = None;
        let mut user_at = None;
        match event {
            SessionEvent::AgentStart => {
                if !thread.run.owed() {
                    thread.run_started_at = None;
                }
                thread.step(Seen::Started);
                thread.run_started_at = thread.run_started_at.or(Some(now));
                thread.failed_at = None;
                thread.computer_noticed = false;
                self.store.update(&id, |flags| flags.settled_at = None);
                self.dirty = true;
            }
            SessionEvent::MessageStart { message: AgentMessage::User(user), .. } => {
                user_at = Some(i64::try_from(user.timestamp).unwrap_or(now));
            }
            SessionEvent::TurnEnd { error: Some(error), .. } => {
                thread.failed_at = Some(now);
                failure = Some(error.as_str());
            }
            SessionEvent::AutoRetryEnd { success: false, final_error, .. } => {
                thread.failed_at = Some(now);
                failure = Some(final_error.as_deref().unwrap_or("The retries ran out."));
            }
            SessionEvent::SessionActionUpdate { .. } => live.sending.clear(),
            _ => {}
        }
        self.note_user_at(&id, user_at);
        batch.extend(self.computer_use(&id));
        self.mailbox.push_all(batch);
        if changed {
            self.emit_info(&id);
            self.dirty = true;
        }
        if matches!(event, SessionEvent::SessionActionUpdate { .. }) {
            self.emit_queue(&id);
        }
        self.record_turns(&id, settled);
        if let Some(error) = failure {
            let title = self.title(&id);
            self.mailbox.push(Update::Notification {
                thread: id.clone(),
                kind: NotificationKind::Failed,
                title,
                body: transcript::truncate(error, BODY_LIMIT),
            });
            self.dirty = true;
        }
        match event {
            SessionEvent::AgentStart if self.stop_holds(&id) => self.stop_run(&id).await,
            SessionEvent::AgentEnd { messages } => self.agent_end(&id, transcript::ended_in_error(messages)).await,
            SessionEvent::CompactionEnd { result: Some(_), .. } => {
                if let Err(error) = self.attach(&id, active).await {
                    self.mailbox.notice(NoticeLevel::Error, error);
                }
            }
            SessionEvent::ToolExecutionEnd { tool_name, .. } if tool_name == swarm::TOOL => {
                self.refresh_subagents(&id).await;
            }
            _ => {}
        }
    }

    fn record_turns(&mut self, id: &str, settled: Vec<SettledTurn>) {
        if let Some(turn) = settled.last() {
            let (additions, deletions) = (turn.additions, turn.deletions);
            self.store.update(id, |flags| {
                flags.additions = additions;
                flags.deletions = deletions;
            });
            self.save();
        }
        for turn in settled {
            self.workspace.record_turn_files(id.to_owned(), turn.turn, turn.files);
        }
    }

    fn show_late(&mut self, id: &str, late: Vec<TranscriptOp>) {
        if late.is_empty() {
            return;
        }
        let mut batch = Vec::new();
        if self.mailbox.watched(id) {
            batch.extend(late.into_iter().map(|op| Update::Transcript { thread: id.to_owned(), op }));
        }
        batch.extend(self.computer_use(id));
        self.mailbox.push_all(batch);
    }

    async fn agent_end(&mut self, id: &str, failed: bool) {
        let finished = matches!(self.step(id, Seen::Ended), Report::Finished);
        if !self.running(id) {
            if let Some(thread) = self.threads.get_mut(id) {
                thread.run_started_at = None;
            }
        }
        self.fetch_entries(id, self.mailbox.watched(id)).await;
        if finished {
            self.report_end(id, failed);
        }
        self.reload_context(id).await;
        if self.mailbox.watched(id) {
            self.refresh_subagents(id).await;
        }
        self.note_text(id);
        self.emit_info(id);
        self.refresh_status(id);
        self.release(id).await;
    }

    fn protect_worktrees(&mut self, rows: &[ThreadRow]) {
        if self.saved_list != SavedList::Read {
            return;
        }
        let mut protected: Vec<String> = rows.iter().filter_map(|row| row.worktree.clone()).collect();
        protected.sort();
        protected.dedup();
        if self.protected.as_ref() != Some(&protected) {
            self.workspace.protect_worktrees(&protected);
            self.protected = Some(protected);
        }
    }

    fn rows(&mut self, archived: bool) -> Vec<ThreadRow> {
        let now = now_ms();
        let prefs = {
            let settings = self.settings.borrow();
            InboxPrefs {
                working_section: settings.working_section,
                auto_settle_inactive: settings.auto_settle_inactive,
                auto_settle_inactive_days: settings.auto_settle_inactive_days,
                auto_settle_merged: settings.auto_settle_merged,
            }
        };
        let mut ids: HashSet<&str> = self.saved.keys().map(String::as_str).collect();
        ids.extend(self.roster.values().filter(|row| row.session_file.is_some()).map(|row| row.session_id.as_str()));
        ids.extend(self.threads.iter().filter(|(_, thread)| thread.path.is_some()).map(|(id, _)| id.as_str()));
        let unfiled = ThreadFlags::default();
        let mut places: HashMap<String, (GitHead, Option<PullRequest>)> = HashMap::new();
        let mut rows = Vec::with_capacity(ids.len());
        for id in ids {
            let flags = self.store.threads.get(id).unwrap_or(&unfiled);
            if flags.archived != archived {
                continue;
            }
            let activity = flags.activity_at.unwrap_or_else(|| *self.first_seen.entry(id.to_owned()).or_insert(now));
            let mut facts = self.facts(id, activity, now);
            let (head, pull) = if let Some(place) = places.get(&facts.cwd) {
                place.clone()
            } else {
                let head = self.heads.entry(facts.cwd.clone()).or_insert_with(|| threads::git_head(&facts.cwd)).clone();
                let pull =
                    head.branch.as_deref().and_then(|branch| self.workspace.thread_pull_request(&facts.cwd, branch));
                places.insert(facts.cwd.clone(), (head.clone(), pull.clone()));
                (head, pull)
            };
            facts.pull_request = pull;
            rows.push(threads::row(facts, flags, &self.store.projects, prefs, head, now));
        }
        threads::arrange(rows)
    }

    fn facts(&self, id: &str, activity_at: i64, now: i64) -> Facts {
        let thread = self.threads.get(id);
        let live = thread.and_then(|thread| thread.live.as_ref());
        let roster = self.roster_for(id);
        let saved = self.saved.get(id);
        let cwd = live
            .map(|live| live.state.cwd.as_str())
            .filter(|cwd| !cwd.is_empty())
            .or_else(|| thread.and_then(|thread| thread.cwd.as_deref()))
            .or_else(|| roster.map(|row| row.cwd.as_str()))
            .or_else(|| saved.map(|row| row.cwd.as_str()))
            .unwrap_or_default()
            .to_owned();
        let model = live.and_then(|live| live.state.model.as_ref());
        Facts {
            id: id.to_owned(),
            title: self.title(id),
            activity_at,
            working: thread.is_some_and(Thread::working) || roster.is_some_and(|row| row.running),
            run_started_at: thread.and_then(|thread| thread.run_started_at),
            failed_at: thread
                .and_then(|thread| thread.failed_at)
                .or_else(|| roster.filter(|row| row.failed).map(|row| row.updated_at.unwrap_or(now))),
            provider: model
                .map(|model| model.provider.as_str())
                .filter(|provider| !provider.is_empty())
                .or_else(|| roster.and_then(|row| row.provider.as_deref()))
                .or_else(|| saved.and_then(|row| row.provider.as_deref()))
                .map(str::to_owned),
            model: model
                .map(|model| model.id.as_str())
                .or_else(|| roster.and_then(|row| row.model.as_deref()))
                .or_else(|| saved.and_then(|row| row.model.as_deref()))
                .map(str::to_owned),
            note: roster.and_then(|row| row.note.clone()),
            monitoring: roster.is_some_and(|row| row.monitoring),
            live_agents: self.live_agents(id),
            pull_request: None,
            cwd,
        }
    }

    fn flush(&mut self) {
        self.flush_rows();
        self.write_state();
    }

    fn flush_rows(&mut self) {
        let mut ids: Vec<String> = self.computer.keys().cloned().collect();
        ids.extend(
            self.threads
                .iter()
                .filter(|(_, thread)| thread.live.as_ref().is_some_and(|live| live.transcript.driving().is_some()))
                .map(|(id, _)| id.clone()),
        );
        ids.sort();
        ids.dedup();
        for id in ids {
            let batch = self.computer_use(&id);
            self.mailbox.push_all(batch);
        }
        if !self.dirty {
            return;
        }
        self.dirty = false;
        let rows = self.rows(false);
        self.protect_worktrees(&rows);
        if self.last_rows.as_ref() != Some(&rows) {
            let previous = self.last_rows.replace(rows.clone());
            self.index_rows(Some(previous.as_deref().unwrap_or_default()), None);
            self.mailbox.push_threads(rows);
        } else if self.reindex_all || !self.retext.is_empty() {
            self.index_rows(None, None);
        }
    }

    fn index_rows(&mut self, previous: Option<&[ThreadRow]>, landed: Option<Vec<local_studio_search::Fresh>>) {
        let Some(rows) = self.last_rows.as_deref() else { return };
        let all = std::mem::take(&mut self.reindex_all);
        let retext = std::mem::take(&mut self.retext);
        let before: Option<HashMap<&str, &ThreadRow>> =
            previous.map(|previous| previous.iter().map(|row| (row.id.as_str(), row)).collect());
        let now: HashSet<&str> = rows.iter().map(|row| row.id.as_str()).collect();
        let entries = rows
            .iter()
            .filter(|row| {
                all || retext.contains(&row.id)
                    || before.as_ref().is_some_and(|known| known.get(row.id.as_str()).is_none_or(|old| *old != *row))
            })
            .map(|row| Entry {
                thread: &row.id,
                title: &row.title,
                project: row
                    .project
                    .as_deref()
                    .and_then(|id| self.store.projects.iter().find(|project| project.path == id))
                    .map(|project| (project.path.as_str(), project.name.as_str())),
                text: self
                    .threads
                    .get(&row.id)
                    .and_then(|thread| thread.text.as_ref())
                    .or_else(|| self.saved.get(&row.id).map(|saved| &saved.text))
                    .unwrap_or(&self.no_text),
                recency: row.updated_at,
            });
        let mut catalog = self.search.lock();
        if let Some(batch) = landed {
            catalog.land(batch);
        }
        catalog.index.retain(|thread| now.contains(thread));
        let mut stale = Vec::new();
        for entry in entries {
            if !catalog.index.sync(&entry) {
                stale.push(entry.stale());
            }
        }
        if catalog.building {
            return;
        }
        if stale.iter().map(Stale::text_len).sum::<usize>() <= INDEX_INLINE_BYTES {
            for doc in stale {
                catalog.index.insert(doc.prepare());
            }
            return;
        }
        catalog.building = true;
        drop(catalog);
        let itself = self.itself.clone();
        tokio::task::spawn_blocking(move || {
            let batch = local_studio_search::prepare_all(stale);
            itself.send(Command::Indexed { batch }).ok();
        });
    }
}

enum Refusal {
    NothingToUndo,
    NothingToDiff,
    RunInProgress,
    Other,
}

fn rejection(error: &anyhow::Error) -> Option<&RequestRejected> {
    error.chain().find_map(|cause| cause.downcast_ref::<RequestRejected>())
}

fn refusal(error: &anyhow::Error) -> Refusal {
    let info = rejection(error).and_then(|rejected| rejected.error_info.as_ref());
    match info {
        Some(DaemonErrorInfo::NothingToUndo) => Refusal::NothingToUndo,
        Some(DaemonErrorInfo::NothingToDiff) => Refusal::NothingToDiff,
        Some(DaemonErrorInfo::RunInProgress) => Refusal::RunInProgress,
        Some(
            DaemonErrorInfo::MissingSessionCwd { .. }
            | DaemonErrorInfo::SessionImportFileNotFound { .. }
            | DaemonErrorInfo::SessionAlreadyActive { .. }
            | DaemonErrorInfo::SessionRecovering { .. }
            | DaemonErrorInfo::CommandResultUncertain { .. }
            | DaemonErrorInfo::ModelProviderUnauthenticated { .. }
            | DaemonErrorInfo::WorkerOverloaded
            | DaemonErrorInfo::DaemonBusy
            | DaemonErrorInfo::PrefixRefused
            | DaemonErrorInfo::Unknown,
        )
        | None => Refusal::Other,
    }
}

fn visible(mode: ResponseStreaming, blocks: Vec<Block>) -> Vec<Block> {
    blocks
        .into_iter()
        .filter_map(|block| match block {
            Block::Thinking { .. } => Some(block),
            Block::Text { mut text } => {
                match mode {
                    ResponseStreaming::Turn => text.clear(),
                    ResponseStreaming::Paragraph => text.truncate(text.rfind("\n\n").unwrap_or(0)),
                    ResponseStreaming::Token => {}
                }
                (!text.trim().is_empty()).then_some(Block::Text { text })
            }
        })
        .collect()
}

fn snapshot(mode: ResponseStreaming, live: &Live) -> TranscriptOp {
    TranscriptOp::Reset { items: shown_items(mode, live) }
}

fn shown_items(mode: ResponseStreaming, live: &Live) -> Vec<Item> {
    let mut items = live.transcript.items().to_vec();
    for item in &mut items {
        if let ItemKind::Assistant { blocks, streaming: true, .. } = &mut item.kind {
            *blocks = visible(mode, std::mem::take(blocks));
        }
    }
    items
}

fn coalesce(
    mode: ResponseStreaming,
    shown: &mut HashMap<u64, Vec<Block>>,
    mut op: TranscriptOp,
) -> Option<TranscriptOp> {
    if mode == ResponseStreaming::Token {
        return Some(op);
    }
    let item = match &mut op {
        TranscriptOp::Insert { item, .. } | TranscriptOp::Update { item, .. } => item,
        TranscriptOp::Reset { .. } => return Some(op),
    };
    let ItemKind::Assistant { blocks, streaming: true, .. } = &mut item.kind else {
        shown.remove(&item.id);
        return Some(op);
    };
    let visible = visible(mode, std::mem::take(blocks));
    if shown.get(&item.id) == Some(&visible) {
        return None;
    }
    shown.insert(item.id, visible.clone());
    *blocks = visible;
    Some(op)
}

impl RlmChild {
    fn subagent(self) -> Option<Subagent> {
        let text = |value: Option<String>| value.filter(|value| !value.is_empty());
        let status = text(self.status).unwrap_or_default();
        Some(Subagent {
            id: text(self.id)?,
            title: text(self.label)
                .or_else(|| text(self.session_name))
                .map_or_else(|| "Subagent".to_owned(), |title| threads::clean_title(&title)),
            running: matches!(
                word(&status),
                Some(ChildStatus::Running | ChildStatus::Queued | ChildStatus::Pending | ChildStatus::Working)
            ),
            status,
            started_at: None,
            duration_ms: self.duration_ms,
            tokens: 0,
            current_tool: None,
            note: None,
            model: text(self.model),
            answer: text(self.answer_preview),
        })
    }
}

fn clean_generated_title(answer: &str) -> Option<String> {
    let line = transcript::first_line(answer)?;
    let line = line.trim_start_matches(['#', '*', '-', '>', ' ']);
    let line = line.strip_prefix("Title:").unwrap_or(line).trim();
    let mut title = String::with_capacity(line.len());
    for word in line
        .split_whitespace()
        .map(|word| word.trim_matches(|c: char| matches!(c, '"' | '\'' | '`' | '*' | '_' | '“' | '”' | '‘' | '’')))
        .filter(|word| !word.is_empty())
    {
        if !title.is_empty() {
            title.push(' ');
        }
        title.push_str(word);
    }
    let title = title.trim_end_matches(['.', '!', '?', ',', ';', ':']).trim();
    if title.is_empty() {
        return None;
    }
    Some(char_prefix(title, GENERATED_TITLE_LIMIT).trim_end().to_owned())
}

fn nth_image(blocks: &[UserContentBlock], index: u32) -> Option<&ImageContent> {
    transcript::images_in(blocks).nth(usize::try_from(index).unwrap_or(usize::MAX))
}

fn loaded_image(request: String, (mime_type, data): (String, Vec<u8>)) -> Update {
    Update::MessageImage { request, mime_type, data }
}

fn toggle_key(keys: &mut Vec<ModelKey>, key: ModelKey, present: bool) {
    keys.retain(|known| *known != key);
    if present {
        keys.push(key);
    }
}

fn prompt_text(prompt: &PromptDraft) -> String {
    let mut text = prompt.text.trim_end().to_owned();
    let mut separator = if text.is_empty() { "" } else { "\n\n" };
    for file in prompt.files.iter().map(|file| file.trim()).filter(|file| !file.is_empty()) {
        text.push_str(separator);
        text.push('@');
        text.push_str(file);
        separator = "\n";
    }
    text
}

fn fan_out(launch: Launch, models: Vec<ModelKey>) -> Vec<Launch> {
    if models.is_empty() {
        return vec![launch];
    }
    let base = match &launch.settings.worktree {
        WorktreeChoice::NewWorktree { base, .. } => base.clone(),
        WorktreeChoice::Local | WorktreeChoice::Existing { .. } | WorktreeChoice::Default => None,
    };
    let group = format!("fanout-{}", now_ms());
    models
        .into_iter()
        .enumerate()
        .map(|(index, key)| {
            let mut branch = format!("local-studio/{group}-{index}-");
            push_slug(&mut branch, key.provider.chars().chain(['-']).chain(key.model.chars()));
            Launch {
                draft: if index == 0 { launch.draft.clone() } else { format!("{}#{index}", launch.draft) },
                project: launch.project.clone(),
                prompt: launch.prompt.clone(),
                settings: ThreadSettings {
                    provider: Some(key.provider),
                    model: Some(key.model),
                    thinking_level: launch.settings.thinking_level.clone(),
                    worktree: if launch.project.is_some() {
                        WorktreeChoice::NewWorktree { branch, base: base.clone() }
                    } else {
                        WorktreeChoice::Local
                    },
                },
                fan_out: Some(group.clone()),
                learn: launch.learn && index == 0,
            }
        })
        .collect()
}

fn prompt_input(behavior: StreamingBehavior) -> PromptInput {
    PromptInput {
        content: None,
        images: None,
        streaming_behavior: Some(behavior),
        queue_if_busy: Some(true),
        expand_prompt_templates: None,
        source: None,
        agent_message_id: None,
        custom_message: None,
        queue_key: None,
        prefix_messages: None,
        admission_id: None,
        rlm_notice_nonce: None,
        reply_to: None,
    }
}

fn push_slug(out: &mut String, text: impl IntoIterator<Item = char>) {
    let mut started = false;
    let mut gap = false;
    for c in text {
        if c.is_ascii_alphanumeric() || c == '.' || c == '_' {
            if gap && started {
                out.push('-');
            }
            out.push(c.to_ascii_lowercase());
            started = true;
            gap = false;
        } else {
            gap = true;
        }
    }
}

fn char_prefix(text: &str, limit: usize) -> &str {
    text.char_indices().nth(limit).and_then(|(end, _)| text.split_at_checked(end)).map_or(text, |(head, _)| head)
}

fn starting(thread: &Thread) -> bool {
    match thread.run.phase() {
        Phase::Sent => {
            !thread.live.as_ref().is_some_and(|live| live.state.busy) && pending_left(thread.sent.at).is_some()
        }
        Phase::Idle | Phase::Open => false,
    }
}

fn pending_left(sent: i64) -> Option<Duration> {
    let elapsed = Duration::from_millis(u64::try_from(now_ms().saturating_sub(sent)).unwrap_or(0));
    START_GRACE.checked_sub(elapsed).filter(|left| !left.is_zero())
}
