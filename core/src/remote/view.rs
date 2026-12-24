use std::collections::{BTreeSet, HashMap};

use local_studio_remote::wire::{self, mark, size, Down, Have, RowEdit, PAGE, PAGE_BYTES};
use local_studio_search::locate;

use crate::model::{
    Block, CommandKind, Connection, FileChange, ImageThumbnail, Item, ItemKind, ModelKey, ModelOption, NoticeLevel,
    NotificationKind, Project, QueuedMessage, ReportLine, Shelf, SlashCommand, Subagent, ThreadInfo, ThreadRow,
    ThreadSearchHit, ThreadStatus, ToolImage, ToolKind, ToolState, TranscriptOp,
};
use crate::workspace::model::{DiffLineKind, FileDiff, GitStatus, LocalEngineState, LocalSnapshot, PullRequest};

const ARGUMENTS: usize = 2048;
const OUTPUT: usize = 4096;
const CACHED_WINDOW: usize = 400;
const ABOVE: usize = 4;

#[derive(Default)]
pub(super) struct View {
    rows: Option<Vec<wire::Row>>,
    claimed_rows: Option<u64>,
    open: Option<Open>,
}

pub(super) struct Told(Vec<wire::Row>);

struct Open {
    thread: String,
    cwd: Option<String>,
    have: Option<Have>,
    first: usize,
    items: Vec<Item>,
    sent: Vec<wire::Item>,
    dirty: BTreeSet<usize>,
    live: bool,
    seek: Option<Seek>,
}

pub(super) struct Seek {
    pub(super) snippet: String,
    pub(super) query: String,
}

fn small(value: usize) -> u32 {
    u32::try_from(value).unwrap_or(u32::MAX)
}

fn wide(value: usize) -> u64 {
    u64::try_from(value).unwrap_or(u64::MAX)
}

impl View {
    pub(super) fn new(claimed_rows: Option<u64>, told: Option<Told>) -> Self {
        let rows = told.map(|Told(rows)| rows).filter(|rows| claimed_rows == Some(mark(rows)));
        Self { claimed_rows: claimed_rows.filter(|_| rows.is_none()), rows, open: None }
    }

    pub(super) fn told(self) -> Option<Told> {
        self.rows.map(Told)
    }

    pub(super) fn open(&mut self, thread: Option<String>, have: Option<Have>) {
        self.open = thread.map(|thread| Open::new(thread, have));
    }

    pub(super) fn item(&self, thread: &str, index: u64) -> Option<&Item> {
        let open = self.open.as_ref().filter(|open| open.thread == thread)?;
        open.items.get(usize::try_from(index).ok()?)
    }

    fn opened(&mut self, thread: &str) -> Option<&mut Open> {
        self.open.as_mut().filter(|open| open.thread == thread)
    }

    pub(super) fn rows(&mut self, threads: &[ThreadRow], out: &mut Vec<Down>) {
        let rows: Vec<wire::Row> = threads.iter().map(row).collect();
        match &self.rows {
            None if self.claimed_rows.take() == Some(mark(&rows)) => {}
            None => out.push(Down::Rows { rows: rows.clone() }),
            Some(sent) => {
                let edits = edits(sent, &rows);
                if edits.len() > rows.len() / 2 + 4 {
                    out.push(Down::Rows { rows: rows.clone() });
                } else if !edits.is_empty() {
                    out.push(Down::RowEdits { edits });
                }
            }
        }
        self.rows = Some(rows);
    }

    pub(super) fn info(&mut self, thread: &str, info: &ThreadInfo, out: &mut Vec<Down>) -> Option<String> {
        let open = self.opened(thread)?;
        let moved = open.cwd.as_deref() != Some(info.cwd.as_str());
        open.cwd = Some(info.cwd.clone());
        out.push(Down::Thread { thread: thread.to_owned(), info: thread_info(info) });
        moved.then(|| info.cwd.clone())
    }

    pub(super) fn git(&self, project: &str, status: &GitStatus, out: &mut Vec<Down>) {
        let Some(open) = self.open.as_ref().filter(|open| open.cwd.as_deref() == Some(project)) else { return };
        if status.is_repo {
            out.push(Down::Git { thread: open.thread.clone(), git: git(status) });
        }
    }

    pub(super) fn transcript(&mut self, thread: &str, op: TranscriptOp, out: &mut Vec<Down>) {
        let Some(open) = self.opened(thread) else { return };
        match op {
            TranscriptOp::Reset { items } => open.reset(items, out),
            TranscriptOp::Insert { index, item } => open.insert(index, item, out),
            TranscriptOp::Update { index, item } => {
                let Ok(index) = usize::try_from(index) else { return };
                if let Some(known) = open.items.get_mut(index) {
                    *known = item;
                    open.dirty.insert(index);
                }
            }
        }
    }

    pub(super) fn settle(&mut self, out: &mut Vec<Down>) {
        if let Some(open) = &mut self.open {
            open.settle(out);
        }
    }

    pub(super) fn older(&mut self, thread: &str, out: &mut Vec<Down>) {
        let Some(open) = self.opened(thread).filter(|open| open.live && open.first > 0) else { return };
        open.settle(out);
        open.reach(page(&open.items, open.first), out);
    }

    pub(super) fn around(&mut self, thread: &str, seek: Seek, out: &mut Vec<Down>) {
        let Some(open) = self.opened(thread) else { return };
        open.seek = Some(seek);
        open.settle(out);
        open.find(out);
    }
}

pub(super) fn latest(thread: &str, have: Option<Have>, info: &ThreadInfo, items: Vec<Item>) -> wire::Page {
    let mut open = Open::new(thread.to_owned(), have);
    let items = open.window(items);
    wire::Page { info: thread_info(info), first: wide(open.first), items }
}

fn page(items: &[Item], end: usize) -> usize {
    let mut room = PAGE_BYTES;
    let fits = items.iter().take(end).rev().take(PAGE).take_while(|next| {
        let open = room > 0;
        room = room.saturating_sub(size(&item(next)));
        open
    });
    end - fits.count()
}

impl Open {
    fn new(thread: String, have: Option<Have>) -> Self {
        Self {
            thread,
            cwd: None,
            have,
            first: 0,
            items: Vec::new(),
            sent: Vec::new(),
            dirty: BTreeSet::new(),
            live: false,
            seek: None,
        }
    }

    fn reset(&mut self, items: Vec<Item>, out: &mut Vec<Down>) {
        let items = self.window(items);
        out.push(Down::Items { thread: self.thread.clone(), first: wide(self.first), items });
        self.find(out);
    }

    fn reach(&mut self, first: usize, out: &mut Vec<Down>) {
        let Some(more) = self.first.checked_sub(first).filter(|more| *more > 0) else { return };
        let older: Vec<wire::Item> = self.items.iter().skip(first).take(more).map(item).collect();
        let kept = std::iter::repeat_n(None, self.sent.len());
        let items = older.iter().cloned().map(Some).chain(kept).collect();
        out.push(Down::Items { thread: self.thread.clone(), first: wide(first), items });
        self.sent.splice(0..0, older);
        self.first = first;
    }

    fn find(&mut self, out: &mut Vec<Down>) {
        let Some(Seek { snippet, query }) = self.seek.take_if(|_| self.live) else { return };
        let texts = self.items.iter().enumerate().flat_map(|(index, item)| {
            item.kind.user_text().into_iter().chain(item.kind.answer_texts()).map(move |text| (index, text))
        });
        let index = locate(texts, &snippet, &query);
        if let Some(index) = index {
            self.reach(index.saturating_sub(ABOVE).min(self.first), out);
        }
        out.push(Down::Place { thread: self.thread.clone(), index: index.map(wide) });
    }

    fn window(&mut self, items: Vec<Item>) -> Vec<Option<wire::Item>> {
        let count = items.len();
        let page = page(&items, count);
        let cached = self.have.take().and_then(|have| Some((usize::try_from(have.first).ok()?, have.marks)));
        let (known_first, marks) =
            if self.live { (self.first, self.sent.iter().map(mark).collect()) } else { cached.unwrap_or_default() };
        let reuse = !marks.is_empty() && known_first < count && count - known_first <= CACHED_WINDOW.max(marks.len());
        self.first = if reuse { known_first.min(page) } else { page };
        self.items = items;
        self.dirty.clear();
        self.sent = self.items.iter().skip(self.first).map(item).collect();
        self.live = true;
        self.sent
            .iter()
            .zip(self.first..)
            .map(|(item, index)| {
                let known = index.checked_sub(known_first).and_then(|at| marks.get(at));
                (known != Some(&mark(item))).then(|| item.clone())
            })
            .collect()
    }

    fn insert(&mut self, index: u64, new: Item, out: &mut Vec<Down>) {
        let Some(at) = usize::try_from(index).ok().filter(|at| *at <= self.items.len()) else { return };
        self.settle(out);
        let shown = item(&new);
        self.items.insert(at, new);
        let place = at.checked_sub(self.first).filter(|place| *place <= self.sent.len());
        if let Some(place) = place {
            self.sent.insert(place, shown.clone());
            out.push(Down::Insert { thread: self.thread.clone(), index, item: shown });
        } else {
            self.first += 1;
            let items = self.sent.iter().cloned().map(Some).collect();
            out.push(Down::Items { thread: self.thread.clone(), first: wide(self.first), items });
        }
    }

    fn settle(&mut self, out: &mut Vec<Down>) {
        for index in std::mem::take(&mut self.dirty) {
            let Some(place) = index.checked_sub(self.first) else { continue };
            let (Some(now), Some(sent)) = (self.items.get(index).map(item), self.sent.get_mut(place)) else { continue };
            if *sent == now {
                continue;
            }
            let thread = self.thread.clone();
            out.push(match growth(sent, &now) {
                Some(text) => Down::Grow { thread, index: wide(index), text },
                None => Down::Put { thread, index: wide(index), item: now.clone() },
            });
            *sent = now;
        }
    }
}

fn growth(old: &wire::Item, new: &wire::Item) -> Option<String> {
    use wire::{Block as Wire, ItemKind as Kind};
    let (Kind::Assistant { blocks: before, .. }, Kind::Assistant { blocks: after, .. }) = (&old.kind, &new.kind) else {
        return None;
    };
    let (last_before, last_after) = (before.last()?, after.last()?);
    let (short, long) = match (last_before, last_after) {
        (Wire::Text { text: short }, Wire::Text { text: long })
        | (Wire::Thinking { text: short }, Wire::Thinking { text: long }) => (short, long),
        (Wire::Text { .. }, Wire::Thinking { .. }) | (Wire::Thinking { .. }, Wire::Text { .. }) => return None,
    };
    let more = long.strip_prefix(short.as_str()).filter(|more| !more.is_empty())?;
    let mut grown = old.clone();
    if let Kind::Assistant { blocks, .. } = &mut grown.kind {
        *blocks.last_mut()? = last_after.clone();
    }
    (grown == *new).then(|| more.to_owned())
}

fn edits(old: &[wire::Row], new: &[wire::Row]) -> Vec<RowEdit> {
    let places: HashMap<&str, usize> = new.iter().enumerate().map(|(at, row)| (row.id.as_str(), at)).collect();
    let mut work: Vec<&wire::Row> = old.iter().collect();
    let mut edits = Vec::new();
    for at in (0..work.len()).rev() {
        if work.get(at).is_some_and(|row| !places.contains_key(row.id.as_str())) {
            work.remove(at);
            edits.push(RowEdit::Remove { at: small(at) });
        }
    }
    for (at, row) in new.iter().enumerate() {
        if work.get(at).is_none_or(|known| known.id != row.id) {
            let Some(found) = work.iter().skip(at).position(|known| known.id == row.id) else {
                work.insert(at, row);
                edits.push(RowEdit::Insert { at: small(at), row: row.clone() });
                continue;
            };
            let (from, to) = if found == 1 {
                let place = work.get(at).and_then(|known| places.get(known.id.as_str())).copied().unwrap_or(at + 1);
                (at, place.min(work.len() - 1))
            } else {
                (at + found, at)
            };
            let moved = work.remove(from);
            work.insert(to, moved);
            edits.push(RowEdit::Move { from: small(from), to: small(to) });
        }
        if let Some(known) = work.get_mut(at).filter(|known| **known != row) {
            *known = row;
            edits.push(RowEdit::Put { at: small(at), row: row.clone() });
        }
    }
    edits
}

fn head(text: &str, limit: usize) -> wire::Clip {
    let kept = text.get(..text.floor_char_boundary(limit)).unwrap_or(text);
    wire::Clip { text: kept.to_owned(), size: wide(text.len()) }
}

fn tail(text: &str, limit: usize) -> wire::Clip {
    let from = text.ceil_char_boundary(text.len().saturating_sub(limit));
    wire::Clip { text: text.get(from..).unwrap_or(text).to_owned(), size: wide(text.len()) }
}

fn stat(change: &FileChange) -> wire::FileStat {
    wire::FileStat { path: change.path.clone(), additions: change.additions, deletions: change.deletions }
}

fn thumbnail(image: &ImageThumbnail) -> wire::Thumbnail {
    wire::Thumbnail {
        mime_type: image.mime_type.clone(),
        data: image.data.clone(),
        width: image.width,
        height: image.height,
    }
}

fn lines(report: &[ReportLine]) -> Vec<String> {
    report.iter().map(|line| line.what.clone()).collect()
}

pub(super) fn level(level: NoticeLevel) -> wire::Level {
    match level {
        NoticeLevel::Info => wire::Level::Info,
        NoticeLevel::Warning => wire::Level::Warning,
        NoticeLevel::Error => wire::Level::Error,
    }
}

fn item(item: &Item) -> wire::Item {
    let kind = match &item.kind {
        ItemKind::User { text, images, entry, thumbnails } => wire::ItemKind::User {
            text: text.clone(),
            images: *images,
            entry: entry.clone(),
            thumbnails: thumbnails.iter().map(thumbnail).collect(),
        },
        ItemKind::Assistant { blocks, streaming, error, changed_files } => wire::ItemKind::Assistant {
            blocks: blocks
                .iter()
                .map(|block| match block {
                    Block::Text { text } => wire::Block::Text { text: text.clone() },
                    Block::Thinking { text } => wire::Block::Thinking { text: text.clone() },
                })
                .collect(),
            streaming: *streaming,
            error: error.clone(),
            files: changed_files.iter().map(stat).collect(),
        },
        ItemKind::Tool {
            call_id,
            name,
            kind,
            summary,
            arguments,
            state,
            output,
            images,
            file_change,
            started_at,
            ended_at,
        } => wire::ItemKind::Tool {
            call: call_id.clone(),
            name: name.clone(),
            kind: tool_kind(*kind),
            summary: summary.clone(),
            arguments: head(arguments, ARGUMENTS),
            state: tool_state(*state),
            output: tail(output, OUTPUT),
            thumbnails: images
                .iter()
                .filter_map(|image| match image {
                    ToolImage::Shown { thumbnail: shown } => Some(thumbnail(shown)),
                    ToolImage::NotLoaded | ToolImage::Unreadable => None,
                })
                .collect(),
            images: small(images.len()),
            file: file_change.as_ref().map(stat),
            started_at: *started_at,
            ended_at: *ended_at,
        },
        ItemKind::TurnSummary { duration_ms, tool_count, newest, .. } => {
            wire::ItemKind::Turn { duration_ms: *duration_ms, tools: *tool_count, newest: *newest }
        }
        ItemKind::Notice { level: at, text } => wire::ItemKind::Notice { level: level(*at), text: text.clone() },
        ItemKind::Compaction { summary, tokens_before } => {
            wire::ItemKind::Compaction { summary: summary.clone(), tokens_before: *tokens_before }
        }
        ItemKind::RunReport { ran, unknown, text } => {
            wire::ItemKind::Report { ran: lines(ran), unknown: lines(unknown), text: text.clone() }
        }
    };
    wire::Item { id: item.id, turn: item.turn, at: item.created_at, kind }
}

pub(super) fn whole(item: &Item) -> wire::Answer {
    let (arguments, output, diff) = match &item.kind {
        ItemKind::Tool { arguments, output, file_change, .. } => {
            (arguments.clone(), output.clone(), file_change.as_ref().map(|change| change.diff.clone()))
        }
        ItemKind::Assistant { changed_files, .. } => {
            let mut diff = String::new();
            for change in changed_files {
                diff.push_str(&change.diff);
                diff.push('\n');
            }
            (String::new(), String::new(), Some(diff).filter(|diff| !diff.is_empty()))
        }
        ItemKind::User { .. }
        | ItemKind::TurnSummary { .. }
        | ItemKind::Notice { .. }
        | ItemKind::Compaction { .. }
        | ItemKind::RunReport { .. } => (String::new(), String::new(), None),
    };
    wire::Answer::Item { arguments, output, diff }
}

fn tool_kind(kind: ToolKind) -> wire::ToolKind {
    match kind {
        ToolKind::Read => wire::ToolKind::Read,
        ToolKind::Edit => wire::ToolKind::Edit,
        ToolKind::Command => wire::ToolKind::Command,
        ToolKind::Search => wire::ToolKind::Search,
        ToolKind::Web => wire::ToolKind::Web,
        ToolKind::Agent => wire::ToolKind::Agent,
        ToolKind::Computer => wire::ToolKind::Computer,
        ToolKind::Other => wire::ToolKind::Other,
    }
}

fn tool_state(state: ToolState) -> wire::ToolState {
    match state {
        ToolState::Pending => wire::ToolState::Pending,
        ToolState::Running => wire::ToolState::Running,
        ToolState::Succeeded => wire::ToolState::Succeeded,
        ToolState::Failed => wire::ToolState::Failed,
        ToolState::Aborted => wire::ToolState::Aborted,
    }
}

fn pull(pull: &PullRequest) -> wire::Pull {
    wire::Pull { number: pull.number, title: pull.title.clone(), url: pull.url.clone(), state: pull.state.clone() }
}

fn row(row: &ThreadRow) -> wire::Row {
    wire::Row {
        id: row.id.clone(),
        project: row.project.clone(),
        title: row.title.clone(),
        shelf: match row.shelf {
            Shelf::Pinned => wire::Shelf::Pinned,
            Shelf::Active => wire::Shelf::Active,
            Shelf::Working => wire::Shelf::Working,
            Shelf::Snoozed => wire::Shelf::Snoozed,
            Shelf::Settled => wire::Shelf::Settled,
        },
        status: match row.status {
            ThreadStatus::Idle => wire::Status::Idle,
            ThreadStatus::Working => wire::Status::Working,
            ThreadStatus::Failed => wire::Status::Failed,
            ThreadStatus::Done => wire::Status::Done,
            ThreadStatus::Woke => wire::Status::Woke,
            ThreadStatus::Monitoring => wire::Status::Monitoring,
        },
        since: row.status_since,
        updated_at: row.updated_at,
        snoozed_until: row.snoozed_until,
        unread: row.unread,
        branch: row.branch.clone(),
        model: row.model.clone(),
        additions: row.additions,
        deletions: row.deletions,
        agents: row.live_agents,
        pull: row.pull_request.as_ref().map(pull),
    }
}

fn thread_info(info: &ThreadInfo) -> wire::Thread {
    wire::Thread {
        title: info.title.clone(),
        project: info.project.clone(),
        provider: info.model.as_ref().map(|model| model.provider.clone()),
        model: info.model.as_ref().map(|model| model.id.clone()),
        model_name: info.model.as_ref().and_then(|model| model.name.clone()),
        thinking_level: info.thinking_level.clone(),
        thinking_levels: info.thinking_levels.clone(),
        busy: info.busy,
        run_started_at: info.run_started_at,
        compacting: info.compacting,
        retry_attempt: info.retry_attempt,
        context_tokens: info.context.map(|context| context.tokens),
        context_window: info.context.map(|context| context.window),
        branch: info.branch.clone(),
    }
}

fn git(status: &GitStatus) -> wire::Git {
    wire::Git {
        branch: status.branch.clone(),
        upstream: status.upstream.clone(),
        ahead: status.ahead,
        behind: status.behind,
        changed_files: status.changed_files,
        has_remote: status.has_remote,
        default_branch: status.default_branch.clone(),
        pull: status.pull_request.as_ref().map(pull),
    }
}

pub(super) fn host(state: Connection) -> wire::HostState {
    match state {
        Connection::Ready => wire::HostState::Ready,
        Connection::Connecting => wire::HostState::Connecting,
        Connection::Lost { reason } => wire::HostState::Lost { reason },
    }
}

pub(super) fn projects(projects: Vec<Project>) -> Vec<wire::Project> {
    projects
        .into_iter()
        .map(|project| wire::Project { id: project.id, name: project.name, is_git: project.is_git })
        .collect()
}

pub(super) fn models(models: Vec<ModelOption>, favorites: &[ModelKey], hidden: &[ModelKey]) -> Vec<wire::Model> {
    let listed = |keys: &[ModelKey], model: &ModelOption| {
        keys.iter().any(|key| key.provider == model.provider && key.model == model.id)
    };
    models
        .into_iter()
        .filter(|model| model.configured && !listed(hidden, model))
        .map(|model| wire::Model {
            favorite: listed(favorites, &model),
            provider: model.provider,
            id: model.id,
            name: model.name,
            thinking_levels: model.thinking_levels,
        })
        .collect()
}

pub(super) fn queued(queued: Vec<QueuedMessage>) -> Vec<wire::Queued> {
    queued
        .into_iter()
        .map(|message| wire::Queued {
            id: message.id,
            text: message.text,
            steering: message.steering,
            sending: message.sending,
        })
        .collect()
}

pub(super) fn agents(agents: Vec<Subagent>) -> Vec<wire::Agent> {
    agents
        .into_iter()
        .map(|agent| wire::Agent {
            id: agent.id,
            title: agent.title,
            status: agent.status,
            running: agent.running,
            started_at: agent.started_at,
            current_tool: agent.current_tool,
            answer: agent.answer,
        })
        .collect()
}

pub(super) fn alert(kind: NotificationKind) -> wire::AlertKind {
    match kind {
        NotificationKind::TurnDone => wire::AlertKind::Done,
        NotificationKind::Failed => wire::AlertKind::Failed,
        NotificationKind::ComputerInUse => wire::AlertKind::ComputerInUse,
    }
}

pub(super) fn diff(files: Vec<FileDiff>) -> wire::Answer {
    let files = files
        .into_iter()
        .map(|file| wire::DiffFile {
            path: file.path,
            old_path: file.old_path,
            additions: file.additions,
            deletions: file.deletions,
            binary: file.binary,
            hunks: file
                .hunks
                .into_iter()
                .map(|hunk| wire::DiffHunk {
                    header: hunk.header,
                    lines: hunk
                        .lines
                        .into_iter()
                        .map(|line| wire::DiffLine {
                            kind: match line.kind {
                                DiffLineKind::Context => wire::DiffKind::Context,
                                DiffLineKind::Added => wire::DiffKind::Added,
                                DiffLineKind::Removed => wire::DiffKind::Removed,
                            },
                            old: line.old_line,
                            new: line.new_line,
                            text: line.text,
                        })
                        .collect(),
                })
                .collect(),
        })
        .collect();
    wire::Answer::Diff { files }
}

pub(super) fn hits(hits: Vec<ThreadSearchHit>) -> wire::Answer {
    let hits = hits
        .into_iter()
        .map(|hit| wire::Hit { thread: hit.thread, title: hit.title, snippet: hit.snippet, project: hit.project })
        .collect();
    wire::Answer::Search { hits }
}

pub(super) fn commands(commands: Vec<SlashCommand>) -> wire::Answer {
    let commands = commands
        .into_iter()
        .map(|command| wire::Slash {
            name: match command.kind {
                CommandKind::Command | CommandKind::Template | CommandKind::Skill => command.name,
            },
            description: command.description,
        })
        .collect();
    wire::Answer::Commands { commands }
}

pub(super) fn fleet(snapshot: LocalSnapshot) -> wire::Answer {
    let machines = snapshot
        .controllers
        .into_iter()
        .map(|machine| wire::Machine {
            name: machine.name,
            reachable: machine.reachable,
            this: machine.local,
            hardware: machine.hardware.map(|hardware| hardware.gpu_summary).filter(|summary| !summary.is_empty()),
            engines: machine
                .endpoints
                .into_iter()
                .map(|engine| wire::Engine {
                    name: engine.provider.unwrap_or(engine.address),
                    models: engine.models,
                    live: engine.state == LocalEngineState::Loaded,
                    detail: engine.error,
                })
                .collect(),
        })
        .collect();
    wire::Answer::Fleet { machines }
}
