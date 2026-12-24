use std::cmp::Reverse;
use std::collections::{HashMap, HashSet};
use std::fmt;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use tokio::sync::mpsc::{self, UnboundedReceiver, UnboundedSender};
use tokio::sync::Notify;
use tokio::task::JoinSet;
use tokio::time::{interval_at, sleep_until, timeout, Instant, MissedTickBehavior};

use crate::channel::{Identity, Key};
use crate::disk::{Disk, Parts, Pending, SavedHost, SavedInbox, SavedThread};
use crate::link::{key_text, parse_key, Access, PairingLink};
use crate::socket::{dial, Incoming, Outgoing, SocketError};
use crate::wire::{
    mark, pack, Action, Agent, AlertKind, Answer, Delivery, Device, Down, Git, Greeting, Have, Hello, HostState, Item,
    ItemKind, Level, Load, Model, Page, Part, Project, Prompt, Query, Queued, Refusal, Row, RowEdit, Shelf, Start,
    Status, Thread, Up, PROTOCOL,
};

const STAGGER: Duration = Duration::from_millis(200);
const PING_EVERY: Duration = Duration::from_secs(12);
const SILENT_FOR: Duration = Duration::from_secs(22);
const FIRST_RETRY: Duration = Duration::from_millis(500);
const LAST_RETRY: Duration = Duration::from_secs(15);
const STEADY_AFTER: Duration = Duration::from_secs(10);
const FIRST_UPGRADE: Duration = Duration::from_secs(30);
const LAST_UPGRADE: Duration = Duration::from_secs(600);
const DELIVERED_FOR: Duration = Duration::from_secs(5);
const DRAIN_FOR: Duration = Duration::from_secs(20);
const LINGER_FOR: Duration = Duration::from_secs(10);
const SAVE_AFTER: Duration = Duration::from_secs(3);
const STALE_MS: i64 = 10_000;
const AHEAD: usize = 8;
const PIECE: usize = 32 * 1024;
const UNCONFIRMED: usize = 128 * 1024;
const NOT_CONNECTED: &str = "Not connected to the host, so nothing was done.";
const NO_ROOM: &str = "No connected computer has this project and this model.";

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "ffi", derive(uniffi::Error))]
pub enum PhoneError {
    Storage { message: String },
    Identity { message: String },
}

impl fmt::Display for PhoneError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Storage { message } => write!(formatter, "could not open the app's storage: {message}"),
            Self::Identity { message } => write!(formatter, "could not read this device's key: {message}"),
        }
    }
}

impl std::error::Error for PhoneError {}

#[cfg_attr(feature = "ffi", uniffi::export(with_foreign))]
pub trait Waker: Send + Sync {
    fn wake(&self);
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "ffi", derive(uniffi::Enum))]
pub enum Reach {
    Direct,
    Tunnel,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "ffi", derive(uniffi::Enum))]
pub enum LinkState {
    Resting,
    Connecting,
    Online { reach: Reach, route: String },
    Offline { reason: String },
    Refused { reason: Refusal },
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "ffi", derive(uniffi::Record))]
pub struct HostView {
    pub id: String,
    pub name: String,
    pub link: LinkState,
    pub engine: HostState,
    pub routes: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "ffi", derive(uniffi::Enum))]
pub enum InboxGroup {
    Pinned,
    Working,
    Ready,
    Recent,
    Snoozed,
    Settled,
}

const GROUPS: [InboxGroup; 6] = [
    InboxGroup::Pinned,
    InboxGroup::Working,
    InboxGroup::Ready,
    InboxGroup::Recent,
    InboxGroup::Snoozed,
    InboxGroup::Settled,
];

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "ffi", derive(uniffi::Record))]
pub struct InboxRow {
    pub host: String,
    pub host_name: String,
    pub project_name: Option<String>,
    pub row: Row,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "ffi", derive(uniffi::Record))]
pub struct InboxSection {
    pub group: InboxGroup,
    pub rows: Vec<InboxRow>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "ffi", derive(uniffi::Record))]
pub struct Outbound {
    pub id: String,
    pub text: String,
    pub images: u32,
    pub at: i64,
    pub error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "ffi", derive(uniffi::Record))]
pub struct Shown {
    pub host: String,
    pub thread: String,
    pub info: Option<Thread>,
    pub queued: Vec<Queued>,
    pub agents: Vec<Agent>,
    pub git: Option<Git>,
    pub outbound: Vec<Outbound>,
    pub live: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "ffi", derive(uniffi::Enum))]
#[expect(clippy::large_enum_variant, reason = "each change is built once and moved to the GUI, never stored in bulk")]
pub enum Change {
    Hosts { hosts: Vec<HostView> },
    Inbox { sections: Vec<InboxSection> },
    Catalog { host: String, projects: Vec<Project>, models: Vec<Model> },
    Shown { shown: Option<Shown> },
    Items { host: String, thread: String, first: u64, items: Vec<Item> },
    Insert { host: String, thread: String, index: u64, item: Item },
    Put { host: String, thread: String, index: u64, item: Item },
    Place { host: String, thread: String, index: u64 },
    Draft { host: String, thread: String, text: String },
    Paired { host: String },
    PairFailed { message: String },
    Started { request: String, host: String, thread: String },
    Done { request: String },
    Unsent { request: String, message: String, prompt: Prompt },
    Answer { request: String, answer: Answer },
    Failed { request: String, message: String },
    Alert { host: String, thread: String, kind: AlertKind, title: String, body: String },
    Notice { level: Level, text: String },
    Resting,
}

struct Changes {
    queue: Mutex<Vec<Change>>,
    waker: Arc<dyn Waker>,
}

impl Changes {
    fn push(&self, change: Change) {
        let was_empty = {
            let mut queue = self.queue.lock().unwrap_or_else(PoisonError::into_inner);
            let was_empty = queue.is_empty();
            let mut place = None;
            match &change {
                Change::Hosts { .. } => queue.retain(|old| !matches!(old, Change::Hosts { .. })),
                Change::Inbox { .. } => queue.retain(|old| !matches!(old, Change::Inbox { .. })),
                Change::Shown { .. } => queue.retain(|old| !matches!(old, Change::Shown { .. })),
                Change::Items { .. } => {
                    queue.retain(|old| {
                        !matches!(old, Change::Items { .. } | Change::Insert { .. } | Change::Put { .. })
                    });
                    place = queue.extract_if(.., |old| matches!(old, Change::Place { .. })).last();
                }
                Change::Put { index, .. } => {
                    if matches!(queue.last(), Some(Change::Put { index: last, .. }) if last == index) {
                        queue.pop();
                    }
                }
                Change::Catalog { .. }
                | Change::Insert { .. }
                | Change::Place { .. }
                | Change::Draft { .. }
                | Change::Paired { .. }
                | Change::PairFailed { .. }
                | Change::Started { .. }
                | Change::Done { .. }
                | Change::Unsent { .. }
                | Change::Answer { .. }
                | Change::Failed { .. }
                | Change::Alert { .. }
                | Change::Notice { .. }
                | Change::Resting => {}
            }
            queue.push(change);
            queue.extend(place);
            was_empty
        };
        if was_empty {
            self.waker.wake();
        }
    }
}

enum Command {
    Pair { link: String },
    Forget { host: String },
    Open { host: String, thread: String, seek: Option<Seek> },
    Close,
    Older,
    Act { request: String, host: String, action: Action },
    StartAnywhere { request: String, project: Option<String>, start: Start },
    Retry { request: String },
    Discard { request: String },
    Ask { request: String, host: String, query: Query },
    Foreground { on: bool },
    Reconnect,
    Linked { host: Key, attempt: u64, route: String, name: String, routes: Vec<String> },
    Refused { host: Key, attempt: u64, reason: Refusal },
    Unlinked { host: Key, attempt: u64, error: String },
    Downs { host: Key, attempt: u64, downs: Vec<Down> },
}

#[cfg_attr(feature = "ffi", derive(uniffi::Object))]
pub struct Phone {
    commands: UnboundedSender<Command>,
    changes: Arc<Changes>,
    _runtime: tokio::runtime::Runtime,
}

#[cfg_attr(feature = "ffi", uniffi::export)]
pub fn new_identity() -> Result<Vec<u8>, PhoneError> {
    Identity::generate()
        .map(|identity| identity.to_bytes())
        .map_err(|error| PhoneError::Identity { message: error.to_string() })
}

#[cfg_attr(feature = "ffi", uniffi::export)]
impl Phone {
    #[cfg_attr(feature = "ffi", uniffi::constructor)]
    pub fn new(
        folder: String,
        identity: &[u8],
        device: Device,
        waker: Arc<dyn Waker>,
    ) -> Result<Arc<Self>, PhoneError> {
        let identity = Identity::from_bytes(identity)
            .ok_or_else(|| PhoneError::Identity { message: "it is not 64 bytes long".to_owned() })?;
        let storage = |error: std::io::Error| PhoneError::Storage { message: error.to_string() };
        let disk = Disk::open(PathBuf::from(folder)).map_err(storage)?;
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .thread_name("local-studio-phone")
            .enable_all()
            .build()
            .map_err(storage)?;
        let changes = Arc::new(Changes { queue: Mutex::default(), waker });
        let (commands, receiver) = mpsc::unbounded_channel();
        let engine = Engine::new(identity, device, disk, Arc::clone(&changes), commands.clone());
        runtime.spawn(engine.run(receiver));
        Ok(Arc::new(Self { commands, changes, _runtime: runtime }))
    }

    pub fn tick(&self) -> Vec<Change> {
        std::mem::take(&mut *self.changes.queue.lock().unwrap_or_else(PoisonError::into_inner))
    }

    pub fn pair(&self, link: String) {
        self.order(Command::Pair { link });
    }

    pub fn forget_host(&self, host: String) {
        self.order(Command::Forget { host });
    }

    pub fn open(&self, host: String, thread: String) {
        self.order(Command::Open { host, thread, seek: None });
    }

    pub fn open_at(&self, host: String, thread: String, snippet: String, query: String) {
        self.order(Command::Open { host, thread, seek: Some(Seek { snippet, query }) });
    }

    pub fn close(&self) {
        self.order(Command::Close);
    }

    pub fn load_older(&self) {
        self.order(Command::Older);
    }

    pub fn send(&self, host: String, thread: String, prompt: Prompt, delivery: Delivery) -> String {
        self.act(host, Action::Send { thread, prompt, delivery })
    }

    pub fn start(&self, host: String, start: Start) -> String {
        self.act(host, Action::Start { start })
    }

    pub fn start_anywhere(&self, project: Option<String>, start: Start) -> String {
        let request = fresh_id();
        self.order(Command::StartAnywhere { request: request.clone(), project, start });
        request
    }

    pub fn act(&self, host: String, action: Action) -> String {
        let request = fresh_id();
        self.order(Command::Act { request: request.clone(), host, action });
        request
    }

    pub fn retry(&self, request: String) {
        self.order(Command::Retry { request });
    }

    pub fn discard(&self, request: String) {
        self.order(Command::Discard { request });
    }

    pub fn ask(&self, host: String, query: Query) -> String {
        let request = fresh_id();
        self.order(Command::Ask { request: request.clone(), host, query });
        request
    }

    pub fn set_foreground(&self, on: bool) {
        self.order(Command::Foreground { on });
    }

    pub fn network_changed(&self) {
        self.order(Command::Reconnect);
    }
}

impl Phone {
    fn order(&self, command: Command) {
        if self.commands.send(command).is_err() {
            self.changes
                .push(Change::Notice { level: Level::Error, text: "The connection engine stopped.".to_owned() });
        }
    }
}

fn fresh_id() -> String {
    match Identity::generate() {
        Ok(identity) => key_text(&identity.public),
        Err(_) => format!("t{}", now_ms()),
    }
}

fn now_ms() -> i64 {
    let since = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
    i64::try_from(since.as_millis()).unwrap_or(i64::MAX)
}

struct Link {
    attempt: u64,
    up: UnboundedSender<Up>,
    since: Instant,
}

struct Pairing {
    code: String,
    before: Option<SavedHost>,
}

#[derive(Clone)]
struct Seek {
    snippet: String,
    query: String,
}

struct Host {
    saved: SavedHost,
    key: Key,
    pairing: Option<Pairing>,
    inbox: SavedInbox,
    inbox_unsaved: bool,
    fetching: Option<String>,
    fetched: HashMap<String, i64>,
    load: Option<Load>,
    engine: HostState,
    state: LinkState,
    link: Option<Link>,
    dialing: Option<Link>,
    retry_at: Option<Instant>,
    retry: Duration,
    upgrade_at: Option<Instant>,
    upgrade: Duration,
}

struct Open {
    host: Key,
    thread: String,
    first: u64,
    items: Vec<Item>,
    info: Option<Thread>,
    queued: Vec<Queued>,
    agents: Vec<Agent>,
    git: Option<Git>,
    live: bool,
    unsaved: bool,
    seek: Option<Seek>,
}

struct Engine {
    identity: Arc<Identity>,
    device: Device,
    disk: Disk,
    changes: Arc<Changes>,
    itself: UnboundedSender<Command>,
    hosts: Vec<Host>,
    outbox: Vec<Pending>,
    delivered: Vec<(Pending, Instant)>,
    asks: HashMap<String, (Key, Query)>,
    open: Option<Open>,
    foreground: bool,
    resting_at: Option<Instant>,
    save_at: Option<Instant>,
    attempts: u64,
}

fn reach(route: &str) -> Reach {
    if route.starts_with("wss://") {
        Reach::Tunnel
    } else {
        Reach::Direct
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Waits {
    OnDisk,
    InMemory,
    Briefly,
}

fn waits(action: &Action) -> Waits {
    match action {
        Action::Send { .. } | Action::Start { .. } => Waits::OnDisk,
        Action::Rename { .. }
        | Action::Archive { .. }
        | Action::Pin { .. }
        | Action::Settle { .. }
        | Action::Snooze { .. }
        | Action::Unread { .. }
        | Action::SetModel { .. }
        | Action::SetThinking { .. } => Waits::InMemory,
        Action::Stop { .. }
        | Action::SendQueuedNow { .. }
        | Action::RemoveQueued { .. }
        | Action::Delete { .. }
        | Action::Fork { .. }
        | Action::Compact { .. }
        | Action::CancelAgent { .. }
        | Action::Undo { .. }
        | Action::Commit { .. }
        | Action::Push { .. }
        | Action::Pull { .. }
        | Action::OpenPull { .. } => Waits::Briefly,
    }
}

fn order(pending: &Pending) -> Up {
    let id = pending.id.clone();
    if waits(&pending.action) == Waits::Briefly && now_ms() - pending.at > STALE_MS {
        Up::Did { id }
    } else {
        Up::Do { id, action: pending.action.clone() }
    }
}

fn hand(pending: &mut Pending, link: &Link) -> bool {
    if pending.parts.is_none() {
        let order = order(pending);
        let bytes = pack(&order);
        if waits(&pending.action) == Waits::Briefly || bytes.len() <= PIECE {
            return link.up.send(order).is_ok();
        }
        pending.parts = Some(Parts { bytes, held: 0, sent: Some(0) });
    }
    let Some(Parts { bytes, held, sent }) = &mut pending.parts else { return false };
    let part = |at: usize, piece: &[u8]| {
        link.up
            .send(Up::Part { part: Part { id: pending.id.clone(), at, size: bytes.len(), bytes: piece.to_vec() } })
            .is_ok()
    };
    let Some(sent) = sent else {
        part(0, &[]);
        return false;
    };
    while sent.saturating_sub(*held) < UNCONFIRMED {
        let Some(piece) = bytes.get(*sent..).and_then(|rest| rest.chunks(PIECE).next()) else { break };
        if !part(*sent, piece) {
            break;
        }
        *sent += piece.len();
    }
    *sent == bytes.len()
}

fn target(action: &Action) -> Option<&str> {
    match action {
        Action::Send { thread, .. }
        | Action::Stop { thread }
        | Action::SendQueuedNow { thread, .. }
        | Action::RemoveQueued { thread, .. }
        | Action::Rename { thread, .. }
        | Action::Delete { thread }
        | Action::Archive { thread, .. }
        | Action::Pin { thread, .. }
        | Action::Settle { thread, .. }
        | Action::Snooze { thread, .. }
        | Action::Unread { thread, .. }
        | Action::SetModel { thread, .. }
        | Action::SetThinking { thread, .. }
        | Action::Fork { thread }
        | Action::Compact { thread }
        | Action::CancelAgent { thread, .. }
        | Action::Undo { thread }
        | Action::Commit { thread, .. }
        | Action::Push { thread }
        | Action::Pull { thread }
        | Action::OpenPull { thread, .. } => Some(thread),
        Action::Start { .. } => None,
    }
}

fn foreseen(mut row: Row, pending: &[Pending], host: &str) -> Option<Row> {
    let ahead = pending.iter().filter(|pending| {
        pending.host == host && pending.error.is_none() && target(&pending.action) == Some(row.id.as_str())
    });
    let actions: Vec<&Action> = ahead.map(|pending| &pending.action).collect();
    for action in actions {
        match action {
            Action::Delete { .. } | Action::Archive { on: true, .. } => return None,
            Action::Rename { title, .. } => row.title.clone_from(title),
            Action::Pin { on, .. } => row.shelf = if *on { Shelf::Pinned } else { Shelf::Active },
            Action::Settle { on, .. } => row.shelf = if *on { Shelf::Settled } else { Shelf::Active },
            Action::Snooze { until, .. } => {
                row.snoozed_until = *until;
                row.shelf = if until.is_some() { Shelf::Snoozed } else { Shelf::Active };
            }
            Action::Unread { on, .. } => {
                row.unread = *on;
                if !*on && matches!(row.status, Status::Done | Status::Woke) {
                    row.status = Status::Idle;
                }
            }
            Action::Send { .. } => row.status = Status::Working,
            Action::Archive { on: false, .. }
            | Action::Start { .. }
            | Action::Stop { .. }
            | Action::SendQueuedNow { .. }
            | Action::RemoveQueued { .. }
            | Action::SetModel { .. }
            | Action::SetThinking { .. }
            | Action::Fork { .. }
            | Action::Compact { .. }
            | Action::CancelAgent { .. }
            | Action::Undo { .. }
            | Action::Commit { .. }
            | Action::Push { .. }
            | Action::Pull { .. }
            | Action::OpenPull { .. } => {}
        }
    }
    Some(row)
}

fn group(row: &Row) -> InboxGroup {
    match (row.shelf, row.status) {
        (Shelf::Snoozed, _) => InboxGroup::Snoozed,
        (_, Status::Working | Status::Monitoring) => InboxGroup::Working,
        (Shelf::Pinned, _) => InboxGroup::Pinned,
        (Shelf::Settled, _) => InboxGroup::Settled,
        (_, Status::Done | Status::Failed | Status::Woke) => InboxGroup::Ready,
        (_, Status::Idle) if row.unread => InboxGroup::Ready,
        (Shelf::Active | Shelf::Working, Status::Idle) => InboxGroup::Recent,
    }
}

fn sections(hosts: &[Host], outbox: &[Pending]) -> Vec<InboxSection> {
    let mut grouped: HashMap<InboxGroup, Vec<InboxRow>> = HashMap::new();
    for host in hosts {
        let names: HashMap<&str, &str> =
            host.inbox.projects.iter().map(|project| (project.id.as_str(), project.name.as_str())).collect();
        let mut seen = HashMap::<InboxGroup, i64>::new();
        for row in host.inbox.rows.iter().filter_map(|row| foreseen(row.clone(), outbox, &host.saved.key)) {
            let group = group(&row);
            let ceiling = seen.entry(group).or_insert(i64::MAX);
            *ceiling = row.updated_at.min(*ceiling);
            grouped.entry(group).or_default().push(InboxRow {
                host: host.saved.key.clone(),
                host_name: host.saved.name.clone(),
                project_name: row.project.as_deref().and_then(|id| names.get(id)).map(|name| (*name).to_owned()),
                row,
            });
        }
    }
    let many = hosts.len() > 1;
    GROUPS
        .into_iter()
        .filter_map(|group| {
            let mut rows = grouped.remove(&group)?;
            if many && group != InboxGroup::Pinned {
                rows.sort_by_key(|row| std::cmp::Reverse(row.row.updated_at));
            }
            Some(InboxSection { group, rows })
        })
        .collect()
}

fn outbound(pending: &Pending) -> Option<Outbound> {
    let Action::Send { prompt, .. } = &pending.action else { return None };
    Some(Outbound {
        id: pending.id.clone(),
        text: prompt.text.clone(),
        images: u32::try_from(prompt.images.len()).unwrap_or(u32::MAX),
        at: pending.at,
        error: pending.error.clone(),
    })
}

fn edit_rows(rows: &mut Vec<Row>, edits: Vec<RowEdit>) -> Option<()> {
    let place = |at: u32| usize::try_from(at).ok();
    for edit in edits {
        match edit {
            RowEdit::Remove { at } => {
                let at = place(at).filter(|at| *at < rows.len())?;
                rows.remove(at);
            }
            RowEdit::Move { from, to } => {
                let from = place(from).filter(|from| *from < rows.len())?;
                let to = place(to).filter(|to| *to < rows.len())?;
                let row = rows.remove(from);
                rows.insert(to, row);
            }
            RowEdit::Insert { at, row } => {
                let at = place(at).filter(|at| *at <= rows.len())?;
                rows.insert(at, row);
            }
            RowEdit::Put { at, row } => *rows.get_mut(place(at)?)? = row,
        }
    }
    Some(())
}

fn grow(item: &mut Item, more: &str) -> bool {
    match &mut item.kind {
        ItemKind::Assistant { blocks, .. } => match blocks.last_mut() {
            Some(crate::wire::Block::Text { text } | crate::wire::Block::Thinking { text }) => {
                text.push_str(more);
                true
            }
            None => false,
        },
        ItemKind::User { .. }
        | ItemKind::Tool { .. }
        | ItemKind::Turn { .. }
        | ItemKind::Notice { .. }
        | ItemKind::Compaction { .. }
        | ItemKind::Report { .. } => false,
    }
}

impl Open {
    fn new(host: Key, thread: String, saved: Option<SavedThread>) -> Self {
        let SavedThread { first, items, info } = saved.unwrap_or_default();
        Self {
            host,
            thread,
            first,
            items,
            info,
            queued: Vec::new(),
            agents: Vec::new(),
            git: None,
            live: false,
            unsaved: false,
            seek: None,
        }
    }

    fn have(&self) -> Option<Have> {
        (!self.items.is_empty()).then(|| Have { first: self.first, marks: self.items.iter().map(mark).collect() })
    }

    fn place(&self, index: u64) -> Option<usize> {
        usize::try_from(index.checked_sub(self.first)?).ok()
    }

    fn take_items(&mut self, first: u64, items: Vec<Option<Item>>) -> bool {
        let mut old: Vec<Option<Item>> = std::mem::take(&mut self.items).into_iter().map(Some).collect();
        let before = self.first;
        let count = items.len();
        self.items = items
            .into_iter()
            .zip(first..)
            .map_while(|(item, index)| {
                item.or_else(|| old.get_mut(usize::try_from(index.checked_sub(before)?).ok()?)?.take())
            })
            .collect();
        self.first = first;
        self.items.len() == count
    }
}

impl Engine {
    fn new(
        identity: Identity,
        device: Device,
        disk: Disk,
        changes: Arc<Changes>,
        itself: UnboundedSender<Command>,
    ) -> Self {
        let hosts = disk
            .hosts()
            .into_iter()
            .filter_map(|saved| {
                let key = parse_key(&saved.key)?;
                let inbox = disk.inbox(&saved.key);
                Some(Host::new(key, saved, inbox))
            })
            .collect();
        Self {
            identity: Arc::new(identity),
            device,
            outbox: disk.outbox(),
            disk,
            changes,
            itself,
            hosts,
            delivered: Vec::new(),
            asks: HashMap::new(),
            open: None,
            foreground: true,
            resting_at: None,
            save_at: None,
            attempts: 0,
        }
    }

    async fn run(mut self, mut commands: UnboundedReceiver<Command>) {
        self.show_hosts();
        self.show_inbox();
        for index in 0..self.hosts.len() {
            self.show_catalog(index);
            self.dial(index, false);
        }
        loop {
            let due = self.next_due();
            tokio::select! {
                command = commands.recv() => match command {
                    Some(command) => self.handle(command),
                    None => return,
                },
                () = async {
                    match due {
                        Some(at) => sleep_until(at).await,
                        None => std::future::pending().await,
                    }
                } => self.on_due(),
            }
        }
    }

    fn next_due(&self) -> Option<Instant> {
        self.hosts
            .iter()
            .flat_map(|host| [host.retry_at, host.upgrade_at])
            .chain([self.resting_at, self.save_at, self.delivered.first().map(|(_, until)| *until)])
            .flatten()
            .min()
    }

    fn on_due(&mut self) {
        let now = Instant::now();
        let due = |at: &mut Option<Instant>| at.take_if(|at| *at <= now).is_some();
        for index in 0..self.hosts.len() {
            let Some(host) = self.hosts.get_mut(index) else { continue };
            let (retry, upgrade) = (due(&mut host.retry_at), due(&mut host.upgrade_at));
            if retry {
                self.dial(index, false);
            } else if upgrade {
                self.dial(index, true);
            }
        }
        if due(&mut self.save_at) {
            self.save(false);
        }
        if due(&mut self.resting_at) {
            self.rest();
        }
        let before = self.delivered.len();
        self.delivered.retain(|(_, until)| *until > now);
        if self.delivered.len() != before {
            self.show_thread();
        }
    }

    fn handle(&mut self, command: Command) {
        match command {
            Command::Pair { link } => self.pair(&link),
            Command::Forget { host } => self.forget(&host),
            Command::Open { host, thread, seek } => self.open(&host, thread, seek),
            Command::Close => self.close(),
            Command::Older => {
                if let Some(open) = self.open.as_ref().filter(|open| open.live && open.first > 0) {
                    self.up(open.host, Up::Older { thread: open.thread.clone() });
                }
            }
            Command::Act { request, host, action } => self.act(request, host, action),
            Command::StartAnywhere { request, project, start } => {
                self.start_anywhere(request, project.as_deref(), start);
            }
            Command::Retry { request } => self.retry(&request),
            Command::Discard { request } => {
                self.outbox.retain(|pending| pending.id != request);
                self.save_outbox();
                self.show_thread();
                self.deliver();
            }
            Command::Ask { request, host, query } => {
                let Some(key) = parse_key(&host) else { return };
                self.asks.insert(request.clone(), (key, query.clone()));
                self.up(key, Up::Ask { id: request, query });
            }
            Command::Foreground { on } => self.set_foreground(on),
            Command::Reconnect => {
                if self.foreground {
                    self.redial_all();
                }
            }
            Command::Linked { host, attempt, route, name, routes } => self.linked(host, attempt, route, name, routes),
            Command::Refused { host, attempt, reason } => self.refused(host, attempt, reason),
            Command::Unlinked { host, attempt, error } => self.unlinked(host, attempt, error),
            Command::Downs { host, attempt, downs } => {
                let current = self.host(host).and_then(|host| host.link.as_ref()).map(|link| link.attempt);
                if current == Some(attempt) {
                    for down in downs {
                        self.down(host, down);
                    }
                }
            }
        }
    }

    fn host(&self, key: Key) -> Option<&Host> {
        self.hosts.iter().find(|host| host.key == key)
    }

    fn up(&self, host: Key, up: Up) {
        if let Some(link) = self.host(host).and_then(|host| host.link.as_ref()) {
            link.up.send(up).ok();
        }
    }

    fn watch(&self) {
        let Some(open) = &self.open else { return };
        self.up(open.host, Up::Open { thread: Some(open.thread.clone()), have: open.have() });
        self.seek();
    }

    fn seek(&self) {
        let Some(open) = &self.open else { return };
        if let Some(Seek { snippet, query }) = open.seek.clone() {
            self.up(open.host, Up::Around { thread: open.thread.clone(), snippet, query });
        }
    }

    fn report(&self, what: &str, result: std::io::Result<()>) {
        if let Err(error) = result {
            self.changes.push(Change::Notice { level: Level::Error, text: format!("Could not save {what}: {error}") });
        }
    }

    fn pair(&mut self, link: &str) {
        let link = match link.parse::<PairingLink>() {
            Ok(link) => link,
            Err(error) => {
                self.changes.push(Change::PairFailed { message: error.to_string() });
                return;
            }
        };
        let saved = SavedHost {
            key: key_text(&link.key),
            name: link.name,
            routes: link.routes,
            access: link.access,
            last: None,
        };
        let known = self.hosts.iter().position(|host| host.key == link.key);
        let index = known.unwrap_or(self.hosts.len());
        if known.is_none() {
            self.hosts.push(Host::new(link.key, saved.clone(), SavedInbox::default()));
        }
        if let Some(host) = self.hosts.get_mut(index) {
            let old = std::mem::replace(&mut host.saved, saved);
            let before = host.pairing.take().map_or_else(|| known.map(|_| old), |pairing| pairing.before);
            host.pairing = Some(Pairing { code: link.code, before });
        }
        self.dial(index, false);
        self.show_hosts();
    }

    fn forget(&mut self, host: &str) {
        self.hosts.retain(|known| known.saved.key != host);
        self.outbox.retain(|pending| pending.host != host);
        if self.open.as_ref().is_some_and(|open| key_text(&open.host) == host) {
            self.open = None;
            self.show_thread();
        }
        let gone = self.disk.forget_host(host);
        self.report("the removed host", gone);
        self.save_hosts();
        self.save_outbox();
        self.show_hosts();
        self.show_inbox();
    }

    fn save_hosts(&self) {
        let paired = |host: &Host| match &host.pairing {
            None => Some(host.saved.clone()),
            Some(pairing) => pairing.before.clone(),
        };
        let hosts: Vec<SavedHost> = self.hosts.iter().filter_map(paired).collect();
        self.report("the hosts", self.disk.save_hosts(&hosts));
    }

    fn save_outbox(&self) {
        let kept: Vec<&Pending> =
            self.outbox.iter().filter(|pending| waits(&pending.action) == Waits::OnDisk).collect();
        self.report("the unsent messages", self.disk.save_outbox(&kept));
    }

    fn save_soon(&mut self) {
        self.save_at = self.save_at.or_else(|| Some(Instant::now() + SAVE_AFTER));
    }

    fn save(&mut self, unfinished: bool) {
        for index in 0..self.hosts.len() {
            let Some(host) = self.hosts.get_mut(index) else { continue };
            if std::mem::take(&mut host.inbox_unsaved) {
                let saved = self.disk.save_inbox(&host.saved.key, &host.inbox);
                self.report("the inbox", saved);
            }
        }
        let Some(open) = self.open.as_mut().filter(|open| open.unsaved) else { return };
        if !unfinished && open.info.as_ref().is_some_and(|info| info.busy) {
            return;
        }
        open.unsaved = false;
        let saved = SavedThread { first: open.first, items: std::mem::take(&mut open.items), info: open.info.take() };
        let result = self.disk.save_thread(&key_text(&open.host), &open.thread, &saved);
        SavedThread { items: open.items, info: open.info, .. } = saved;
        if result.is_ok() && open.live && open.info.as_ref().is_some_and(|info| !info.busy) {
            if let Some(host) = self.hosts.iter_mut().find(|host| host.key == open.host) {
                host.keep(&open.thread);
            }
        }
        self.report("the conversation", result);
    }

    fn open(&mut self, host: &str, thread: String, seek: Option<Seek>) {
        let Some(key) = parse_key(host) else { return };
        if let Some(open) = self.open.as_mut().filter(|open| open.host == key && open.thread == thread) {
            open.seek = seek;
            self.seek();
            return;
        }
        self.close();
        let saved = self.disk.thread(host, &thread);
        self.open = Some(Open { seek, ..Open::new(key, thread, saved) });
        self.watch();
        self.show_items();
        self.show_thread();
    }

    fn close(&mut self) {
        if self.open.is_none() {
            return;
        }
        self.save(true);
        if let Some(open) = self.open.take() {
            self.up(open.host, Up::Open { thread: None, have: None });
        }
        self.show_thread();
    }

    fn act(&mut self, request: String, host: String, action: Action) {
        let Some(known) = self.hosts.iter().find(|known| known.saved.key == host) else {
            self.changes.push(Change::Failed { request, message: "That host is no longer paired.".to_owned() });
            return;
        };
        let waits = waits(&action);
        let near = known.link.is_some() || matches!(known.state, LinkState::Connecting | LinkState::Online { .. });
        if waits == Waits::Briefly && !near {
            self.changes.push(Change::Failed { request, message: NOT_CONNECTED.to_owned() });
            return;
        }
        self.outbox.push(Pending { id: request, host, at: now_ms(), action, error: None, sent: false, parts: None });
        self.deliver();
        if waits == Waits::OnDisk {
            self.save_outbox();
            self.show_thread();
        }
        self.show_inbox();
    }

    fn start_anywhere(&mut self, request: String, project: Option<&str>, mut start: Start) {
        let place = |host: &Host| {
            let ready = host.link.is_some() && host.engine == HostState::Ready;
            let model = |known: &Model| {
                start.provider.as_ref().is_none_or(|provider| *provider == known.provider)
                    && start.model.as_ref().is_none_or(|id| *id == known.id)
            };
            if !ready || !host.inbox.models.iter().any(model) {
                return None;
            }
            let project = match project {
                None => None,
                Some(name) => Some(host.inbox.projects.iter().find(|known| known.name == name)?.id.clone()),
            };
            let working = host.inbox.rows.iter().filter(|row| row.status == Status::Working).count();
            Some(((host.load.map(Load::idle), Reverse(working)), host.saved.key.clone(), project))
        };
        match self.hosts.iter().filter_map(place).max_by_key(|(room, ..)| *room) {
            Some((_, host, project)) => {
                start.project = project;
                self.act(request, host, Action::Start { start });
            }
            None => {
                self.changes.push(Change::Unsent { request, message: NO_ROOM.to_owned(), prompt: start.prompt });
            }
        }
    }

    fn retry(&mut self, request: &str) {
        let Some(at) = self.outbox.iter().position(|pending| pending.id == request) else { return };
        let mut pending = self.outbox.remove(at);
        pending.id = fresh_id();
        pending.error = None;
        pending.sent = false;
        pending.parts = None;
        self.outbox.push(pending);
        self.deliver();
        self.save_outbox();
        self.show_thread();
    }

    fn set_foreground(&mut self, on: bool) {
        if on == self.foreground {
            return;
        }
        self.foreground = on;
        if on {
            self.resting_at = None;
            self.redial_all();
            self.watch();
            return;
        }
        self.save(true);
        if let Some(open) = &self.open {
            self.up(open.host, Up::Open { thread: None, have: None });
        }
        self.resting_at = Some(Instant::now() + if self.owing() { DRAIN_FOR } else { LINGER_FOR });
    }

    fn owing(&self) -> bool {
        self.outbox.iter().any(|pending| pending.error.is_none())
    }

    fn rest(&mut self) {
        for host in &mut self.hosts {
            host.link = None;
            host.dialing = None;
            host.retry_at = None;
            host.upgrade_at = None;
            if !matches!(host.state, LinkState::Refused { .. }) {
                host.state = LinkState::Resting;
            }
        }
        if let Some(open) = self.open.as_mut() {
            open.live = false;
            self.show_thread();
        }
        self.show_hosts();
        self.changes.push(Change::Resting);
    }

    fn redial_all(&mut self) {
        for index in 0..self.hosts.len() {
            if let Some(host) = self.hosts.get_mut(index) {
                host.retry = FIRST_RETRY;
                host.upgrade = FIRST_UPGRADE;
            }
            self.dial(index, false);
        }
        self.show_hosts();
    }

    fn dial(&mut self, index: usize, better_only: bool) {
        self.attempts += 1;
        let attempt = self.attempts;
        let Some(host) = self.hosts.get_mut(index) else { return };
        host.retry_at = None;
        host.upgrade_at = None;
        let routes: Vec<String> = match &host.state {
            LinkState::Online { route, .. } if better_only => {
                host.saved.routes.iter().take_while(|known| *known != route).cloned().collect()
            }
            _ => {
                let mut routes = host.saved.routes.clone();
                if let Some(at) = routes.iter().position(|route| host.saved.last.as_ref() == Some(route)) {
                    let last = routes.remove(at);
                    routes.insert(0, last);
                }
                routes
            }
        };
        if host.link.is_none() {
            host.state = LinkState::Connecting;
        }
        let hello = Hello {
            protocol: PROTOCOL,
            device: self.device.clone(),
            code: host.pairing.as_ref().map(|pairing| pairing.code.clone()),
            rows: (!host.inbox.rows.is_empty()).then(|| mark(&host.inbox.rows)),
        };
        let (up, orders) = mpsc::unbounded_channel();
        host.dialing = Some(Link { attempt, up, since: Instant::now() });
        let plan = Plan {
            identity: Arc::clone(&self.identity),
            host: host.key,
            attempt,
            routes,
            access: host.saved.access.clone(),
            hello,
            events: self.itself.clone(),
        };
        tokio::spawn(plan.run(orders));
    }

    fn linked(&mut self, key: Key, attempt: u64, route: String, name: String, routes: Vec<String>) {
        let Some(host) = self.hosts.iter_mut().find(|host| host.key == key) else { return };
        let Some(link) = host.dialing.take_if(|link| link.attempt == attempt) else { return };
        let paired = host.pairing.take().is_some();
        host.link = Some(Link { since: Instant::now(), ..link });
        host.load = None;
        if let Some(thread) = host.fetching.take() {
            host.fetched.remove(&thread);
        }
        let best = host.saved.routes.first().is_none_or(|first| *first == route);
        host.upgrade_at = (!best).then(|| Instant::now() + host.upgrade);
        host.upgrade = (host.upgrade * 2).min(LAST_UPGRADE);
        let mut known = routes;
        known.extend(host.saved.routes.iter().filter(|old| reach(old) == Reach::Tunnel || **old == route).cloned());
        let moved = host.saved.last.replace(route.clone()).as_ref() != Some(&route);
        host.state = LinkState::Online { reach: reach(&route), route };
        let mut seen = HashSet::new();
        known.retain(|route| seen.insert(route.clone()));
        let changed = paired || moved || host.saved.name != name || host.saved.routes != known;
        host.saved.name = name;
        host.saved.routes = known;
        if changed {
            self.save_hosts();
        }
        if paired {
            self.changes.push(Change::Paired { host: key_text(&key) });
        }
        if self.foreground && self.open.as_ref().is_some_and(|open| open.host == key) {
            self.watch();
        }
        let host = key_text(&key);
        for pending in self.outbox.iter_mut().filter(|pending| pending.host == host) {
            pending.sent = false;
            if let Some(parts) = &mut pending.parts {
                parts.sent = None;
            }
        }
        self.deliver();
        for (request, (_, query)) in self.asks.iter().filter(|(_, (host, _))| *host == key) {
            self.up(key, Up::Ask { id: request.clone(), query: query.clone() });
        }
        self.show_hosts();
        self.fetch(key);
    }

    fn deliver(&mut self) {
        for host in &self.hosts {
            let Some(link) = &host.link else { continue };
            let owed =
                |pending: &&mut Pending| pending.host == host.saved.key && pending.error.is_none() && !pending.sent;
            let mut uploading = false;
            for pending in self.outbox.iter_mut().filter(owed) {
                if !uploading || waits(&pending.action) == Waits::Briefly {
                    pending.sent = hand(pending, link);
                    uploading |= !pending.sent;
                }
            }
        }
    }

    fn held(&mut self, id: &str, bytes: usize) {
        let pending = self.outbox.iter_mut().find(|pending| pending.id == id);
        if let Some(parts) = pending.and_then(|pending| pending.parts.as_mut()) {
            parts.held = bytes;
            parts.sent.get_or_insert(bytes);
        }
        self.deliver();
    }

    fn fetch(&mut self, key: Key) {
        let Some(host) = self.hosts.iter_mut().find(|host| host.key == key) else { return };
        let Some(link) = host.link.as_ref().filter(|_| self.foreground && host.fetching.is_none()) else { return };
        let open = self.open.as_ref().filter(|open| open.host == key).map(|open| &open.thread);
        let mut newest: Vec<&Row> = host.inbox.rows.iter().collect();
        newest.sort_unstable_by_key(|row| Reverse(row.updated_at));
        let missing = |row: &&Row| {
            let current = |copies: &HashMap<String, i64>| copies.get(&row.id).is_some_and(|at| *at >= row.updated_at);
            let kept = current(&host.inbox.kept) && self.disk.holds(&host.saved.key, &row.id);
            row.status != Status::Working && open != Some(&row.id) && !current(&host.fetched) && !kept
        };
        let Some(row) = newest.into_iter().take(AHEAD).find(missing) else { return };
        let saved = self.disk.thread(&host.saved.key, &row.id);
        let have = Open::new(key, row.id.clone(), saved).have();
        link.up.send(Up::Latest { thread: row.id.clone(), have }).ok();
        host.fetched.insert(row.id.clone(), row.updated_at);
        host.fetching = Some(row.id.clone());
    }

    fn fetched(&mut self, key: Key, thread: String, page: Option<Page>) {
        let Some(host) = self.hosts.iter_mut().find(|host| host.key == key) else { return };
        if host.fetching.take_if(|fetching| *fetching == thread).is_none() {
            return;
        }
        let shown = self.open.as_ref().is_some_and(|open| open.host == key && open.thread == thread);
        if let Some(page) = page.filter(|_| !shown) {
            let saved = self.disk.thread(&host.saved.key, &thread);
            let mut copy = Open::new(key, thread, saved);
            if copy.take_items(page.first, page.items) {
                let saved = SavedThread { first: copy.first, items: copy.items, info: Some(page.info) };
                let result = self.disk.save_thread(&host.saved.key, &copy.thread, &saved);
                if result.is_ok() {
                    host.keep(&copy.thread);
                }
                self.report("a thread for reading offline", result);
                self.save_soon();
            }
        }
        self.fetch(key);
    }

    fn refused(&mut self, key: Key, attempt: u64, reason: Refusal) {
        let Some(index) = self.hosts.iter().position(|host| host.key == key) else { return };
        let Some(host) = self.hosts.get_mut(index) else { return };
        if host.dialing.take_if(|link| link.attempt == attempt).is_none() {
            return;
        }
        if let Some(pairing) = host.pairing.take() {
            let message = match reason {
                Refusal::WrongCode | Refusal::UnknownDevice => {
                    "The pairing code was used or ran out. Show a new one on the host."
                }
                Refusal::OldApp => "This app is older than the host. Update the app.",
                Refusal::OldHost => "The host is older than this app. Update Local Studio on it.",
            };
            self.changes.push(Change::PairFailed { message: message.to_owned() });
            if let Some(saved) = pairing.before {
                host.saved = saved;
                if host.link.is_none() {
                    self.dial(index, false);
                }
            } else {
                self.hosts.remove(index);
            }
        } else {
            host.link = None;
            host.state = LinkState::Refused { reason };
        }
        self.show_hosts();
    }

    fn unlinked(&mut self, key: Key, attempt: u64, error: String) {
        let Some(index) = self.hosts.iter().position(|host| host.key == key) else { return };
        let Some(host) = self.hosts.get_mut(index) else { return };
        let was_link = host.link.take_if(|link| link.attempt == attempt);
        let steady = was_link.as_ref().is_some_and(|link| link.since.elapsed() >= STEADY_AFTER);
        let was_link = was_link.is_some();
        let was_dial = host.dialing.take_if(|link| link.attempt == attempt).is_some();
        if !was_link && !was_dial {
            return;
        }
        if let Some(pairing) = host.pairing.take_if(|_| was_dial) {
            self.changes.push(Change::PairFailed { message: format!("Could not reach the host. {error}") });
            if let Some(saved) = pairing.before {
                host.saved = saved;
            } else {
                self.hosts.remove(index);
                self.show_hosts();
                return;
            }
        }
        if host.link.is_some() {
            host.upgrade_at = Some(Instant::now() + host.upgrade);
            host.upgrade = (host.upgrade * 2).min(LAST_UPGRADE);
            self.show_hosts();
            return;
        }
        if host.dialing.is_some() {
            return;
        }
        host.state = if was_link { LinkState::Connecting } else { LinkState::Offline { reason: error } };
        if self.foreground {
            if steady {
                host.retry = FIRST_RETRY;
                host.retry_at = Some(Instant::now());
            } else {
                let jitter = u64::from(now_ms().unsigned_abs().to_le_bytes()[0]);
                host.retry_at = Some(Instant::now() + host.retry + Duration::from_millis(jitter));
                host.retry = (host.retry * 2).min(LAST_RETRY);
            }
        }
        if !was_link {
            let unsent = |pending: &mut Pending| {
                pending.host == host.saved.key && !pending.sent && waits(&pending.action) == Waits::Briefly
            };
            for Pending { id: request, .. } in self.outbox.extract_if(.., unsent) {
                self.changes.push(Change::Failed { request, message: NOT_CONNECTED.to_owned() });
            }
        }
        if let Some(open) = self.open.as_mut().filter(|open| open.host == key) {
            open.live = false;
            self.show_thread();
        }
        self.show_hosts();
    }

    fn down(&mut self, key: Key, down: Down) {
        match down {
            Down::Host { state } => {
                if let Some(host) = self.hosts.iter_mut().find(|host| host.key == key) {
                    host.engine = state;
                }
                self.show_hosts();
            }
            Down::Projects { projects } => self.catalog(key, |inbox| inbox.projects = projects),
            Down::Models { models } => self.catalog(key, |inbox| inbox.models = models),
            Down::Rows { rows } => self.rows(key, |known| {
                *known = rows;
                Some(())
            }),
            Down::RowEdits { edits } => self.rows(key, |rows| edit_rows(rows, edits)),
            Down::Thread { thread, info } => self.shown(key, &thread, |open| open.info = Some(info)),
            Down::Queue { thread, queued } => {
                self.settle_delivered(&thread);
                self.shown(key, &thread, |open| open.queued = queued);
            }
            Down::Agents { thread, agents } => self.shown(key, &thread, |open| open.agents = agents),
            Down::Git { thread, git } => self.shown(key, &thread, |open| open.git = Some(git)),
            Down::Items { thread, first, items } => self.items(key, &thread, first, items),
            Down::Insert { thread, index, item } => self.insert(key, &thread, index, item),
            Down::Put { thread, index, item } => self.put(key, &thread, index, |known| {
                *known = item;
                true
            }),
            Down::Grow { thread, index, text } => self.put(key, &thread, index, |known| grow(known, &text)),
            Down::Place { thread, index } => self.place(key, thread, index),
            Down::Draft { thread, text } => {
                self.changes.push(Change::Draft { host: key_text(&key), thread, text });
            }
            Down::Latest { thread, page } => self.fetched(key, thread, page),
            Down::Load { load } => {
                if let Some(host) = self.hosts.iter_mut().find(|host| host.key == key) {
                    host.load = Some(load);
                }
            }
            Down::Alert { thread, kind, title, body } => {
                self.changes.push(Change::Alert { host: key_text(&key), thread, kind, title, body });
            }
            Down::Notice { level, text } => self.changes.push(Change::Notice { level, text }),
            Down::Done { id, thread } => {
                self.done(key, id, thread);
                self.deliver();
            }
            Down::Failed { id, message } => {
                self.failed(id, message);
                self.deliver();
            }
            Down::Held { id, bytes } => self.held(&id, bytes),
            Down::Answer { id, answer } => {
                if self.asks.remove(&id).is_some() {
                    self.changes.push(Change::Answer { request: id, answer });
                }
            }
            Down::Pong => {}
        }
    }

    fn catalog(&mut self, key: Key, change: impl FnOnce(&mut SavedInbox)) {
        let Some(index) = self.hosts.iter().position(|host| host.key == key) else { return };
        if let Some(host) = self.hosts.get_mut(index) {
            change(&mut host.inbox);
            host.inbox_unsaved = true;
        }
        self.save_soon();
        self.show_catalog(index);
        self.show_inbox();
    }

    fn rows(&mut self, key: Key, change: impl FnOnce(&mut Vec<Row>) -> Option<()>) {
        let Some(index) = self.hosts.iter().position(|host| host.key == key) else { return };
        let Some(host) = self.hosts.get_mut(index) else { return };
        if change(&mut host.inbox.rows).is_none() {
            host.inbox.rows.clear();
            self.dial(index, false);
            return;
        }
        let SavedInbox { rows, kept, .. } = &mut host.inbox;
        kept.retain(|id, _| rows.iter().any(|row| row.id == *id && row.status != Status::Working));
        host.fetched.retain(|id, _| rows.iter().any(|row| row.id == *id && row.status != Status::Working));
        host.inbox_unsaved = true;
        self.save_soon();
        self.show_inbox();
        self.fetch(key);
    }

    fn place(&mut self, key: Key, thread: String, index: Option<u64>) {
        let Some(open) = self.open.as_mut().filter(|open| open.host == key && open.thread == thread) else { return };
        open.seek = None;
        if let Some(index) = index {
            self.changes.push(Change::Place { host: key_text(&key), thread, index });
        }
    }

    fn shown(&mut self, key: Key, thread: &str, change: impl FnOnce(&mut Open)) {
        let Some(open) = self.open.as_mut().filter(|open| open.host == key && open.thread == thread) else { return };
        change(open);
        open.unsaved = true;
        self.save_soon();
        self.show_thread();
    }

    fn items(&mut self, key: Key, thread: &str, first: u64, items: Vec<Option<Item>>) {
        let Some(open) = self.open.as_mut().filter(|open| open.host == key && open.thread == thread) else { return };
        if !open.take_items(first, items) {
            self.reopen();
            return;
        }
        open.live = true;
        open.unsaved = true;
        self.save_soon();
        self.settle_delivered(thread);
        self.show_items();
        self.show_thread();
    }

    fn reopen(&mut self) {
        let Some(open) = self.open.as_mut() else { return };
        open.items.clear();
        open.first = 0;
        self.watch();
    }

    fn insert(&mut self, key: Key, thread: &str, index: u64, item: Item) {
        let Some(open) = self.open.as_mut().filter(|open| open.host == key && open.thread == thread) else { return };
        let Some(at) = open.place(index).filter(|at| *at <= open.items.len()) else {
            self.reopen();
            return;
        };
        let user = matches!(item.kind, ItemKind::User { .. });
        open.items.insert(at, item.clone());
        open.unsaved = true;
        self.save_soon();
        self.changes.push(Change::Insert { host: key_text(&key), thread: thread.to_owned(), index, item });
        if user {
            self.settle_delivered(thread);
            self.show_thread();
        }
    }

    fn put(&mut self, key: Key, thread: &str, index: u64, change: impl FnOnce(&mut Item) -> bool) {
        let Some(open) = self.open.as_mut().filter(|open| open.host == key && open.thread == thread) else { return };
        let at = open.place(index);
        let Some(item) = at.and_then(|at| open.items.get_mut(at)) else {
            self.reopen();
            return;
        };
        if !change(item) {
            self.reopen();
            return;
        }
        let item = item.clone();
        open.unsaved = true;
        self.save_soon();
        self.changes.push(Change::Put { host: key_text(&key), thread: thread.to_owned(), index, item });
    }

    fn settle_delivered(&mut self, thread: &str) {
        self.delivered.retain(|(pending, _)| target(&pending.action) != Some(thread));
    }

    fn done(&mut self, key: Key, id: String, thread: Option<String>) {
        let Some(at) = self.outbox.iter().position(|pending| pending.id == id) else { return };
        let pending = self.outbox.remove(at);
        if waits(&pending.action) == Waits::OnDisk {
            self.save_outbox();
        }
        match (&pending.action, thread) {
            (Action::Send { .. }, _) => self.delivered.push((pending, Instant::now() + DELIVERED_FOR)),
            (Action::Start { .. } | Action::Fork { .. }, Some(thread)) => {
                self.changes.push(Change::Started { request: id, host: key_text(&key), thread });
            }
            _ => self.changes.push(Change::Done { request: id }),
        }
        self.show_inbox();
        self.rest_if_done();
    }

    fn failed(&mut self, id: String, message: String) {
        if self.asks.remove(&id).is_some() {
            self.changes.push(Change::Failed { request: id, message });
            return;
        }
        let Some(at) = self.outbox.iter().position(|pending| pending.id == id) else { return };
        match self.outbox.get_mut(at) {
            Some(pending) if matches!(pending.action, Action::Send { .. }) => pending.error = Some(message),
            _ => match self.outbox.remove(at).action {
                Action::Start { start } => {
                    self.changes.push(Change::Unsent { request: id, message, prompt: start.prompt });
                }
                _ => self.changes.push(Change::Failed { request: id, message }),
            },
        }
        self.save_outbox();
        self.show_thread();
        self.show_inbox();
        self.rest_if_done();
    }

    fn rest_if_done(&mut self) {
        if !self.foreground && !self.owing() {
            self.resting_at = self.resting_at.map(|at| at.min(Instant::now() + LINGER_FOR));
        }
    }

    fn show_hosts(&self) {
        let hosts = self
            .hosts
            .iter()
            .map(|host| HostView {
                id: host.saved.key.clone(),
                name: host.saved.name.clone(),
                link: host.state.clone(),
                engine: host.engine.clone(),
                routes: host.saved.routes.clone(),
            })
            .collect();
        self.changes.push(Change::Hosts { hosts });
    }

    fn show_catalog(&self, index: usize) {
        let Some(host) = self.hosts.get(index) else { return };
        self.changes.push(Change::Catalog {
            host: host.saved.key.clone(),
            projects: host.inbox.projects.clone(),
            models: host.inbox.models.clone(),
        });
    }

    fn show_inbox(&self) {
        self.changes.push(Change::Inbox { sections: sections(&self.hosts, &self.outbox) });
    }

    fn show_items(&self) {
        let Some(open) = &self.open else { return };
        self.changes.push(Change::Items {
            host: key_text(&open.host),
            thread: open.thread.clone(),
            first: open.first,
            items: open.items.clone(),
        });
    }

    fn show_thread(&self) {
        let shown = self.open.as_ref().map(|open| {
            let waiting = self.delivered.iter().map(|(pending, _)| pending).chain(&self.outbox);
            Shown {
                host: key_text(&open.host),
                thread: open.thread.clone(),
                info: open.info.clone(),
                queued: open.queued.clone(),
                agents: open.agents.clone(),
                git: open.git.clone(),
                outbound: waiting
                    .filter(|pending| target(&pending.action) == Some(&open.thread))
                    .filter_map(outbound)
                    .collect(),
                live: open.live,
            }
        });
        self.changes.push(Change::Shown { shown });
    }
}

impl Host {
    fn new(key: Key, saved: SavedHost, inbox: SavedInbox) -> Self {
        Self {
            saved,
            key,
            pairing: None,
            inbox,
            inbox_unsaved: false,
            fetching: None,
            fetched: HashMap::new(),
            load: None,
            engine: HostState::Connecting,
            state: LinkState::Connecting,
            link: None,
            dialing: None,
            retry_at: None,
            retry: FIRST_RETRY,
            upgrade_at: None,
            upgrade: FIRST_UPGRADE,
        }
    }

    fn keep(&mut self, thread: &str) {
        let row = self.inbox.rows.iter().find(|row| row.id == thread && row.status != Status::Working);
        if let Some(at) = row.map(|row| row.updated_at) {
            self.inbox.kept.insert(thread.to_owned(), at);
            self.inbox_unsaved = true;
        }
    }
}

struct Plan {
    identity: Arc<Identity>,
    host: Key,
    attempt: u64,
    routes: Vec<String>,
    access: Option<Access>,
    hello: Hello,
    events: UnboundedSender<Command>,
}

type Connected = (String, Greeting, Outgoing, Incoming);

impl Plan {
    async fn run(self, orders: UnboundedReceiver<Up>) {
        let (host, attempt, events) = (self.host, self.attempt, self.events.clone());
        let error = match self.race().await {
            Ok((_, Greeting::Refused { reason }, mut outgoing, _)) => {
                outgoing.close().await;
                events.send(Command::Refused { host, attempt, reason }).ok();
                return;
            }
            Ok((route, Greeting::Welcome { name, routes, .. }, outgoing, incoming)) => {
                events.send(Command::Linked { host, attempt, route, name, routes }).ok();
                match pump(host, attempt, orders, outgoing, incoming, &events).await {
                    Ok(()) => return,
                    Err(error) => error.to_string(),
                }
            }
            Err(error) => error,
        };
        events.send(Command::Unlinked { host, attempt, error }).ok();
    }

    async fn race(self) -> Result<Connected, String> {
        let plan = Arc::new(self);
        let mut routes = plan.routes.iter().cloned();
        let mut next = routes.next();
        let mut next_at = Instant::now();
        let mut dials = JoinSet::new();
        let mut errors = Vec::new();
        loop {
            tokio::select! {
                () = sleep_until(next_at), if next.is_some() => {
                    let Some(route) = std::mem::replace(&mut next, routes.next()) else { continue };
                    next_at = Instant::now() + STAGGER;
                    let plan = Arc::clone(&plan);
                    dials.spawn(async move {
                        let access = plan.access.as_ref().filter(|_| reach(&route) == Reach::Tunnel);
                        let dialed = dial(&route, access, &plan.identity, &plan.host, &plan.hello);
                        match Box::pin(dialed).await {
                            Ok((greeting, outgoing, incoming)) => Ok((route, greeting, outgoing, incoming)),
                            Err(error) => Err(format!("{route}: {error}")),
                        }
                    });
                }
                Some(dialed) = dials.join_next() => {
                    errors.push(match dialed {
                        Ok(Ok(connected)) => return Ok(connected),
                        Ok(Err(error)) => error,
                        Err(error) => error.to_string(),
                    });
                    next_at = Instant::now();
                }
                else => return Err(errors.join("; ")),
            }
        }
    }
}

async fn pump(
    host: Key,
    attempt: u64,
    mut orders: UnboundedReceiver<Up>,
    mut outgoing: Outgoing,
    mut incoming: Incoming,
    events: &UnboundedSender<Command>,
) -> Result<(), SocketError> {
    let alive = Notify::new();
    let write = async {
        outgoing.send(&Up::Ping).await?;
        let mut pings = interval_at(Instant::now() + PING_EVERY, PING_EVERY);
        pings.set_missed_tick_behavior(MissedTickBehavior::Delay);
        loop {
            let up = tokio::select! {
                biased;
                _ = pings.tick() => Some(Up::Ping),
                order = orders.recv() => order,
            };
            let Some(up) = up else {
                outgoing.close().await;
                return Ok::<(), SocketError>(());
            };
            outgoing.send(&up).await?;
        }
    };
    let read = async {
        loop {
            let downs = incoming.receive::<Vec<Down>>().await?;
            alive.notify_one();
            let Some(downs) = downs else { continue };
            if events.send(Command::Downs { host, attempt, downs }).is_err() {
                return Ok::<(), SocketError>(());
            }
        }
    };
    let watch = async {
        while timeout(SILENT_FOR, alive.notified()).await.is_ok() {}
        Err(SocketError::Timeout)
    };
    tokio::select! {
        ended = write => ended,
        ended = read => ended,
        ended = watch => ended,
    }
}
