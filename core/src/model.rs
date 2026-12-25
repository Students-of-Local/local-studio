use crate::workspace::model::{
    Branch, Device, FileContent, FileDiff, FileEntry, GitStatus, KernelState, Keybinding, LocalDashboard, LocalEngine,
    LocalSnapshot, ProjectScript, ProjectSettings, ProviderModel, ProviderStatus, PullRequest, PullRequestDetail,
    SearchHit, Settings, SetupStage, TerminalFrame, UsageReport,
};

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "ffi", derive(uniffi::Record))]
pub struct ModelRef {
    pub provider: String,
    pub id: String,
    pub name: Option<String>,
    pub reasoning: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "ffi", derive(uniffi::Record))]
pub struct ContextUsage {
    pub tokens: u64,
    pub window: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "ffi", derive(uniffi::Record))]
pub struct Project {
    pub id: String,
    pub name: String,
    pub path: String,
    pub icon: Option<String>,
    pub is_git: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
#[cfg_attr(feature = "ffi", derive(uniffi::Enum))]
pub enum Shelf {
    Pinned,
    Active,
    Working,
    Snoozed,
    Settled,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "ffi", derive(uniffi::Enum))]
pub enum ThreadStatus {
    Idle,
    Working,
    Failed,
    Done,
    Woke,
    Monitoring,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "ffi", derive(uniffi::Record))]
#[expect(clippy::struct_excessive_bools, reason = "each flag is one independent property of a sidebar row")]
pub struct ThreadRow {
    pub id: String,
    pub project: Option<String>,
    pub title: String,
    pub shelf: Shelf,
    pub status: ThreadStatus,
    pub status_since: Option<i64>,
    pub updated_at: i64,
    pub snoozed_until: Option<i64>,
    pub pinned: bool,
    pub unread: bool,
    pub branch: Option<String>,
    pub worktree: Option<String>,
    pub provider: Option<String>,
    pub model: Option<String>,
    pub additions: u32,
    pub deletions: u32,
    pub note: Option<String>,
    pub archived: bool,
    pub auto_settle: bool,
    pub live_agents: u32,
    pub fan_out: Option<String>,
    pub pull_request: Option<PullRequest>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "ffi", derive(uniffi::Record))]
pub struct ThreadSearchHit {
    pub thread: String,
    pub title: String,
    pub snippet: String,
    pub project: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "ffi", derive(uniffi::Record))]
pub struct ThreadInfo {
    pub thread: String,
    pub project: Option<String>,
    pub title: String,
    pub cwd: String,
    pub model: Option<ModelRef>,
    pub thinking_level: String,
    pub thinking_levels: Vec<String>,
    pub busy: bool,
    pub run_started_at: Option<i64>,
    pub compacting: bool,
    pub retry_attempt: u32,
    pub queued: u32,
    pub context: Option<ContextUsage>,
    pub branch: Option<String>,
    pub worktree: Option<String>,
    pub service_tier: Option<String>,
    pub service_tiers: Vec<String>,
    pub computer: ComputerAccess,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[cfg_attr(feature = "ffi", derive(uniffi::Enum))]
pub enum ComputerAccess {
    Offered,
    NotOffered,
    #[default]
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "ffi", derive(uniffi::Record))]
pub struct QueuedMessage {
    pub id: String,
    pub text: String,
    pub steering: bool,
    pub sending: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[cfg_attr(feature = "ffi", derive(uniffi::Record))]
pub struct ModelKey {
    pub provider: String,
    pub model: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "ffi", derive(uniffi::Record))]
pub struct SlashCommand {
    pub name: String,
    pub description: String,
    pub source: String,
    pub kind: CommandKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "ffi", derive(uniffi::Enum))]
pub enum NotificationKind {
    TurnDone,
    Failed,
    ComputerInUse,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "ffi", derive(uniffi::Record))]
pub struct ImageAttachment {
    pub mime_type: String,
    pub data: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "ffi", derive(uniffi::Record))]
pub struct PromptDraft {
    pub text: String,
    pub images: Vec<ImageAttachment>,
    pub files: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "ffi", derive(uniffi::Record))]
pub struct Suggestion {
    pub before: String,
    pub text: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "ffi", derive(uniffi::Enum))]
pub enum Delivery {
    Queue,
    Steer,
    Default,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "ffi", derive(uniffi::Enum))]
pub enum WorktreeChoice {
    Local,
    NewWorktree { branch: String, base: Option<String> },
    Existing { path: String },
    Default,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "ffi", derive(uniffi::Record))]
pub struct ThreadSettings {
    pub provider: Option<String>,
    pub model: Option<String>,
    pub thinking_level: Option<String>,
    pub worktree: WorktreeChoice,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "ffi", derive(uniffi::Enum))]
pub enum CommandKind {
    Command,
    Template,
    Skill,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "ffi", derive(uniffi::Enum))]
pub enum SkillSource {
    App,
    Repo,
    Project,
    Personal,
    System,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "ffi", derive(uniffi::Record))]
pub struct SkillEntry {
    pub name: String,
    pub description: String,
    pub source: SkillSource,
    pub path: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "ffi", derive(uniffi::Record))]
pub struct Subagent {
    pub id: String,
    pub title: String,
    pub status: String,
    pub running: bool,
    pub started_at: Option<i64>,
    pub duration_ms: Option<u64>,
    pub tokens: u64,
    pub current_tool: Option<String>,
    pub note: Option<String>,
    pub model: Option<String>,
    pub answer: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "ffi", derive(uniffi::Enum))]
pub enum Block {
    Text { text: String },
    Thinking { text: String },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "ffi", derive(uniffi::Enum))]
pub enum ToolState {
    Pending,
    Running,
    Succeeded,
    Failed,
    Aborted,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "ffi", derive(uniffi::Enum))]
pub enum ToolKind {
    Read,
    Edit,
    Command,
    Search,
    Web,
    Agent,
    Computer,
    Other,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "ffi", derive(uniffi::Record))]
pub struct ImageThumbnail {
    pub mime_type: String,
    pub data: Vec<u8>,
    pub width: u32,
    pub height: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "ffi", derive(uniffi::Enum))]
pub enum ToolImage {
    Shown { thumbnail: ImageThumbnail },
    NotLoaded,
    Unreadable,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "ffi", derive(uniffi::Enum))]
pub enum ComputerUse {
    Idle,
    Driving { call: String, label: String, since: i64, screen: Option<ImageThumbnail> },
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "ffi", derive(uniffi::Record))]
pub struct FileChange {
    pub path: String,
    pub additions: u32,
    pub deletions: u32,
    pub diff: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "ffi", derive(uniffi::Enum))]
pub enum NoticeLevel {
    Info,
    Warning,
    Error,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "ffi", derive(uniffi::Record))]
pub struct ReportLine {
    pub id: String,
    pub what: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "ffi", derive(uniffi::Enum))]
pub enum UndoOutcome {
    Restored { paths: Vec<String>, left: u64, not_undone: Vec<ReportLine>, text: String },
    NothingToUndo,
    RunInProgress,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "ffi", derive(uniffi::Enum))]
pub enum TurnDiffOutcome {
    Changes { files: Vec<FileDiff>, skipped: Vec<String> },
    NothingToDiff,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "ffi", derive(uniffi::Enum))]
pub enum ItemKind {
    User {
        text: String,
        images: u32,
        entry: Option<String>,
        thumbnails: Vec<ImageThumbnail>,
    },
    Assistant {
        blocks: Vec<Block>,
        streaming: bool,
        error: Option<String>,
        changed_files: Vec<FileChange>,
    },
    Tool {
        call_id: String,
        name: String,
        kind: ToolKind,
        summary: String,
        arguments: String,
        state: ToolState,
        output: String,
        images: Vec<ToolImage>,
        file_change: Option<FileChange>,
        started_at: Option<i64>,
        ended_at: Option<i64>,
    },
    TurnSummary {
        turn: u64,
        duration_ms: u64,
        tool_count: u32,
        newest: bool,
    },
    Notice {
        level: NoticeLevel,
        text: String,
    },
    Compaction {
        summary: String,
        tokens_before: u64,
    },
    RunReport {
        ran: Vec<ReportLine>,
        unknown: Vec<ReportLine>,
        text: String,
    },
}

impl Block {
    #[must_use]
    pub fn text(&self) -> Option<&str> {
        match self {
            Self::Text { text } => Some(text),
            Self::Thinking { .. } => None,
        }
    }
}

impl ItemKind {
    #[must_use]
    pub fn user_text(&self) -> Option<&str> {
        match self {
            Self::User { text, .. } => Some(text),
            Self::Assistant { .. }
            | Self::Tool { .. }
            | Self::TurnSummary { .. }
            | Self::Notice { .. }
            | Self::Compaction { .. }
            | Self::RunReport { .. } => None,
        }
    }

    pub fn answer_texts(&self) -> impl DoubleEndedIterator<Item = &str> {
        let blocks: &[Block] = match self {
            Self::Assistant { blocks, .. } => blocks,
            Self::User { .. }
            | Self::Tool { .. }
            | Self::TurnSummary { .. }
            | Self::Notice { .. }
            | Self::Compaction { .. }
            | Self::RunReport { .. } => &[],
        };
        blocks.iter().filter_map(Block::text)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "ffi", derive(uniffi::Record))]
pub struct Item {
    pub id: u64,
    pub turn: u64,
    pub created_at: Option<i64>,
    pub kind: ItemKind,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "ffi", derive(uniffi::Enum))]
pub enum TranscriptOp {
    Reset { items: Vec<Item> },
    Insert { index: u64, item: Item },
    Update { index: u64, item: Item },
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "ffi", derive(uniffi::Record))]
pub struct ModelOption {
    pub provider: String,
    pub id: String,
    pub name: String,
    pub reasoning: bool,
    pub thinking_levels: Vec<String>,
    pub context_window: u64,
    pub configured: bool,
    pub service_tiers: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "ffi", derive(uniffi::Enum))]
pub enum Connection {
    Connecting,
    Ready,
    Lost { reason: String },
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "ffi", derive(uniffi::Record))]
pub struct DaemonMismatch {
    pub daemon_version: String,
    pub app_version: String,
    pub message: String,
    pub busy_sessions: u32,
}

#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "ffi", derive(uniffi::Enum))]
#[expect(clippy::large_enum_variant, reason = "each update is built once and moved to the GUI, never stored in bulk")]
pub enum Update {
    Connection { state: Connection },
    Projects { projects: Vec<Project> },
    Threads { threads: Vec<ThreadRow> },
    ArchivedThreads { request: String, threads: Vec<ThreadRow> },
    ThreadSearch { request: String, hits: Vec<ThreadSearchHit> },
    ThreadStarted { draft: String, thread: String },
    Thread { thread: String, info: ThreadInfo },
    Transcript { thread: String, op: TranscriptOp },
    Queue { thread: String, queued: Vec<QueuedMessage> },
    Sent { request: String, thread: String },
    ComposerText { thread: String, text: String },
    Suggestion { composer: String, suggestion: Option<Suggestion> },
    Models { models: Vec<ModelOption>, favorites: Vec<ModelKey>, hidden: Vec<ModelKey> },
    DaemonDefault { model: Option<ModelKey>, thinking_level: Option<String> },
    Commands { request: String, commands: Vec<SlashCommand> },
    Skills { request: String, skills: Vec<SkillEntry> },
    Subagents { thread: String, agents: Vec<Subagent> },
    Swarms { thread: String, runs: Vec<crate::swarm::SwarmRun> },
    MessageImage { request: String, mime_type: String, data: Vec<u8> },
    Notification { thread: String, kind: NotificationKind, title: String, body: String },
    ComputerUse { thread: String, state: ComputerUse },
    ComputerBar { thread: Option<String> },
    ComputerSwitch { on: bool },
    BrowserUse { state: crate::browser::BrowserUse },
    LssUse { state: crate::lss::LssUse },
    GitStatus { project: String, status: GitStatus },
    Branches { request: String, branches: Vec<Branch>, total: u32 },
    Diff { request: String, files: Vec<FileDiff> },
    TurnUndone { request: String, thread: String, outcome: UndoOutcome },
    TurnDiff { request: String, thread: String, outcome: TurnDiffOutcome },
    Files { request: String, entries: Vec<FileEntry> },
    FileContent { request: String, path: String, content: FileContent },
    SearchResults { request: String, results: Vec<SearchHit> },
    PullRequests { request: String, pulls: Vec<PullRequest> },
    PullRequestDetail { request: String, detail: PullRequestDetail },
    Devices { request: String, devices: Vec<Device> },
    TerminalOpened { request: String, terminal: String },
    TerminalFrame { terminal: String, frame: TerminalFrame },
    TerminalText { request: String, terminal: String, text: String },
    TerminalExited { terminal: String, code: Option<i32> },
    Usage { request: String, report: UsageReport },
    Local { request: String, snapshot: LocalSnapshot },
    LocalDashboard { dashboard: LocalDashboard },
    Providers { providers: Vec<ProviderStatus>, engines: Vec<LocalEngine>, errors: Vec<String> },
    ProviderModels { request: String, base_url: String, models: Vec<ProviderModel> },
    Settings { settings: Settings },
    Keybindings { bindings: Vec<Keybinding> },
    ProjectScripts { project: String, scripts: Vec<ProjectScript> },
    ProjectSettings { project: String, settings: ProjectSettings, effective: Settings },
    WorktreeSetup { thread: String, stages: Vec<SetupStage>, done: bool, error: Option<String> },
    Daemon { socket: String, version: Option<String>, pid: Option<u32>, mismatch: Option<DaemonMismatch> },
    Kernel { state: KernelState },
    Distills { distills: Vec<crate::distill::DistillState> },
    Optimizer { bundled: bool },
    Optimization { thread: String, outcome: crate::optimize::OptimizeOutcome },
    Remote { state: crate::remote::RemoteState },
    RemotePairing { request: String, pairing: crate::remote::Pairing },
    Release { state: crate::updates::AppUpdate },
    RequestDone { request: String, message: String },
    RequestFailed { request: String, message: String },
    Notice { level: NoticeLevel, text: String },
}
