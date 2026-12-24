use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

pub const PROTOCOL: u16 = 2;
pub const DEFAULT_PORT: u16 = 18_092;
pub const PAGE: usize = 60;
pub const PAGE_BYTES: usize = 1024 * 1024;
pub const LARGEST: usize = 64 * 1024 * 1024;

macro_rules! wire {
    ($(#[$meta:meta])* enum $name:ident { $($body:tt)* }) => {
        #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
        #[cfg_attr(feature = "ffi", derive(uniffi::Enum))]
        $(#[$meta])*
        pub enum $name { $($body)* }
    };
    ($(#[$meta:meta])* flag $name:ident { $($body:tt)* }) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
        #[cfg_attr(feature = "ffi", derive(uniffi::Enum))]
        $(#[$meta])*
        pub enum $name { $($body)* }
    };
    ($(#[$meta:meta])* struct $name:ident { $($body:tt)* }) => {
        #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
        #[cfg_attr(feature = "ffi", derive(uniffi::Record))]
        $(#[$meta])*
        pub struct $name { $($body)* }
    };
}

wire! { flag Platform { Ios, Android, Mac, Linux } }

wire! { struct Device {
    pub name: String,
    pub platform: Platform,
} }

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Hello {
    pub protocol: u16,
    pub device: Device,
    pub code: Option<String>,
    pub rows: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Greeting {
    Welcome { name: String, version: String, routes: Vec<String> },
    Refused { reason: Refusal },
}

wire! { flag Refusal { UnknownDevice, WrongCode, OldApp, OldHost } }

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Have {
    pub first: u64,
    pub marks: Vec<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Part {
    pub id: String,
    pub at: usize,
    pub size: usize,
    #[serde(with = "serde_bytes")]
    pub bytes: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Up {
    Open { thread: Option<String>, have: Option<Have> },
    Older { thread: String },
    Around { thread: String, snippet: String, query: String },
    Latest { thread: String, have: Option<Have> },
    Do { id: String, action: Action },
    Part { part: Part },
    Did { id: String },
    Ask { id: String, query: Query },
    Ping,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Down {
    Host { state: HostState },
    Projects { projects: Vec<Project> },
    Rows { rows: Vec<Row> },
    RowEdits { edits: Vec<RowEdit> },
    Models { models: Vec<Model> },
    Thread { thread: String, info: Thread },
    Items { thread: String, first: u64, items: Vec<Option<Item>> },
    Insert { thread: String, index: u64, item: Item },
    Put { thread: String, index: u64, item: Item },
    Grow { thread: String, index: u64, text: String },
    Place { thread: String, index: Option<u64> },
    Draft { thread: String, text: String },
    Latest { thread: String, page: Option<Page> },
    Load { load: Load },
    Queue { thread: String, queued: Vec<Queued> },
    Agents { thread: String, agents: Vec<Agent> },
    Git { thread: String, git: Git },
    Alert { thread: String, kind: AlertKind, title: String, body: String },
    Notice { level: Level, text: String },
    Done { id: String, thread: Option<String> },
    Failed { id: String, message: String },
    Held { id: String, bytes: usize },
    Answer { id: String, answer: Answer },
    Pong,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Page {
    pub info: Thread,
    pub first: u64,
    pub items: Vec<Option<Item>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Load {
    pub cores: u32,
    pub hundredths: u32,
}

impl Load {
    #[must_use]
    pub fn idle(self) -> i64 {
        i64::from(self.cores) * 100 - i64::from(self.hundredths)
    }
}

wire! { enum HostState { Ready, Connecting, Lost { reason: String } } }

wire! { struct Project {
    pub id: String,
    pub name: String,
    pub is_git: bool,
} }

wire! { flag Shelf { Pinned, Active, Working, Snoozed, Settled } }

wire! { flag Status { Idle, Working, Failed, Done, Woke, Monitoring } }

wire! { struct Pull {
    pub number: u64,
    pub title: String,
    pub url: String,
    pub state: String,
} }

wire! { struct Row {
    pub id: String,
    pub project: Option<String>,
    pub title: String,
    pub shelf: Shelf,
    pub status: Status,
    pub since: Option<i64>,
    pub updated_at: i64,
    pub snoozed_until: Option<i64>,
    pub unread: bool,
    pub branch: Option<String>,
    pub model: Option<String>,
    pub additions: u32,
    pub deletions: u32,
    pub agents: u32,
    pub pull: Option<Pull>,
} }

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum RowEdit {
    Remove { at: u32 },
    Move { from: u32, to: u32 },
    Insert { at: u32, row: Row },
    Put { at: u32, row: Row },
}

wire! { struct Model {
    pub provider: String,
    pub id: String,
    pub name: String,
    pub thinking_levels: Vec<String>,
    pub favorite: bool,
} }

wire! { struct Thread {
    pub title: String,
    pub project: Option<String>,
    pub provider: Option<String>,
    pub model: Option<String>,
    pub model_name: Option<String>,
    pub thinking_level: String,
    pub thinking_levels: Vec<String>,
    pub busy: bool,
    pub run_started_at: Option<i64>,
    pub compacting: bool,
    pub retry_attempt: u32,
    pub context_tokens: Option<u64>,
    pub context_window: Option<u64>,
    pub branch: Option<String>,
} }

wire! { struct Item {
    pub id: u64,
    pub turn: u64,
    pub at: Option<i64>,
    pub kind: ItemKind,
} }

wire! { struct Clip {
    pub text: String,
    pub size: u64,
} }

wire! { enum Block { Text { text: String }, Thinking { text: String } } }

wire! { flag ToolKind { Read, Edit, Command, Search, Web, Agent, Computer, Other } }

wire! { flag ToolState { Pending, Running, Succeeded, Failed, Aborted } }

wire! { flag Level { Info, Warning, Error } }

wire! { struct Thumbnail {
    pub mime_type: String,
    #[serde(with = "serde_bytes")]
    pub data: Vec<u8>,
    pub width: u32,
    pub height: u32,
} }

wire! { struct FileStat {
    pub path: String,
    pub additions: u32,
    pub deletions: u32,
} }

wire! { enum ItemKind {
    User { text: String, images: u32, entry: Option<String>, thumbnails: Vec<Thumbnail> },
    Assistant { blocks: Vec<Block>, streaming: bool, error: Option<String>, files: Vec<FileStat> },
    Tool {
        call: String,
        name: String,
        kind: ToolKind,
        summary: String,
        arguments: Clip,
        state: ToolState,
        output: Clip,
        thumbnails: Vec<Thumbnail>,
        images: u32,
        file: Option<FileStat>,
        started_at: Option<i64>,
        ended_at: Option<i64>,
    },
    Turn { duration_ms: u64, tools: u32, newest: bool },
    Notice { level: Level, text: String },
    Compaction { summary: String, tokens_before: u64 },
    Report { ran: Vec<String>, unknown: Vec<String>, text: String },
} }

wire! { struct Queued {
    pub id: String,
    pub text: String,
    pub steering: bool,
    pub sending: bool,
} }

wire! { struct Agent {
    pub id: String,
    pub title: String,
    pub status: String,
    pub running: bool,
    pub started_at: Option<i64>,
    pub current_tool: Option<String>,
    pub answer: Option<String>,
} }

wire! { struct Git {
    pub branch: Option<String>,
    pub upstream: Option<String>,
    pub ahead: u32,
    pub behind: u32,
    pub changed_files: u32,
    pub has_remote: bool,
    pub default_branch: Option<String>,
    pub pull: Option<Pull>,
} }

wire! { flag AlertKind { Done, Failed, ComputerInUse } }

wire! { struct Picture {
    pub mime_type: String,
    #[serde(with = "serde_bytes")]
    pub data: Vec<u8>,
} }

wire! { struct Prompt {
    pub text: String,
    pub images: Vec<Picture>,
} }

wire! { flag Delivery { Queue, Steer, Default } }

wire! { enum Workspace { Local, NewWorktree { branch: String, base: Option<String> }, Default } }

wire! { struct Start {
    pub project: Option<String>,
    pub prompt: Prompt,
    pub provider: Option<String>,
    pub model: Option<String>,
    pub thinking_level: Option<String>,
    pub workspace: Workspace,
} }

wire! { enum Action {
    Send { thread: String, prompt: Prompt, delivery: Delivery },
    Start { start: Start },
    Stop { thread: String },
    SendQueuedNow { thread: String, queued: String },
    RemoveQueued { thread: String, queued: String },
    Rename { thread: String, title: String },
    Delete { thread: String },
    Archive { thread: String, on: bool },
    Pin { thread: String, on: bool },
    Settle { thread: String, on: bool },
    Snooze { thread: String, until: Option<i64> },
    Unread { thread: String, on: bool },
    SetModel { thread: String, provider: String, model: String },
    SetThinking { thread: String, level: String },
    Fork { thread: String },
    Compact { thread: String },
    CancelAgent { thread: String, agent: String },
    Undo { thread: String },
    Commit { thread: String, message: Option<String> },
    Push { thread: String },
    Pull { thread: String },
    OpenPull { thread: String, title: String, body: String, draft: bool },
} }

wire! { enum ImageSource {
    Message { entry: String, index: u32 },
    Tool { call: String, index: u32 },
} }

wire! { enum Changes { WorkingTree, Branch, LatestTurn } }

wire! { enum Query {
    Item { thread: String, index: u64 },
    Image { thread: String, source: ImageSource },
    Diff { thread: String, changes: Changes },
    Search { text: String },
    Commands { project: Option<String> },
    Fleet,
} }

wire! { enum Answer {
    Item { arguments: String, output: String, diff: Option<String> },
    Image { image: Picture },
    Diff { files: Vec<DiffFile> },
    Search { hits: Vec<Hit> },
    Commands { commands: Vec<Slash> },
    Fleet { machines: Vec<Machine> },
} }

wire! { flag DiffKind { Context, Added, Removed } }

wire! { struct DiffLine {
    pub kind: DiffKind,
    pub old: Option<u32>,
    pub new: Option<u32>,
    pub text: String,
} }

wire! { struct DiffHunk {
    pub header: String,
    pub lines: Vec<DiffLine>,
} }

wire! { struct DiffFile {
    pub path: String,
    pub old_path: Option<String>,
    pub additions: u32,
    pub deletions: u32,
    pub binary: bool,
    pub hunks: Vec<DiffHunk>,
} }

wire! { struct Hit {
    pub thread: String,
    pub title: String,
    pub snippet: String,
    pub project: Option<String>,
} }

wire! { struct Slash {
    pub name: String,
    pub description: String,
} }

wire! { struct Engine {
    pub name: String,
    pub models: Vec<String>,
    pub live: bool,
    pub detail: Option<String>,
} }

wire! { struct Machine {
    pub name: String,
    pub reachable: bool,
    pub this: bool,
    pub hardware: Option<String>,
    pub engines: Vec<Engine>,
} }

#[must_use]
pub fn pack<T: Serialize>(value: &T) -> Vec<u8> {
    rmp_serde::to_vec_named(value).unwrap_or_default()
}

#[must_use]
pub fn unpack<T: DeserializeOwned>(bytes: &[u8]) -> Option<T> {
    rmp_serde::from_slice(bytes).ok()
}

#[must_use]
pub fn size<T: Serialize>(value: &T) -> usize {
    pack(value).len()
}

#[must_use]
pub fn mark<T: Serialize>(value: &T) -> u64 {
    struct Fnv(u64);
    impl std::io::Write for Fnv {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            for byte in bytes {
                self.0 = (self.0 ^ u64::from(*byte)).wrapping_mul(0x0000_0100_0000_01b3);
            }
            Ok(bytes.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let mut hash = Fnv(0xcbf2_9ce4_8422_2325);
    match rmp_serde::encode::write_named(&mut hash, value) {
        Ok(()) => hash.0,
        Err(_) => 0,
    }
}
