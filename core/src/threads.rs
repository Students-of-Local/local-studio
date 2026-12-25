use std::path::{Path, PathBuf};
use std::sync::Arc;

use eukhe_client::saved_sessions::strip_signal_reply_rules;
use eukhe_types::daemon::agent_roster::RuntimeKind;
use eukhe_types::incident::timestamp_to_ms;
use serde::de::IgnoredAny;
use serde::{Deserialize, Deserializer};

use crate::model::{ModelRef, Project, Shelf, Subagent, ThreadRow, ThreadStatus};
use crate::session::{Loose, Text, WireModel};
use crate::store::{StoredProject, ThreadFlags};
use crate::workspace::model::PullRequest;

const DAY_MS: i64 = 86_400_000;
const TITLE_LIMIT: usize = 120;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SavedRow {
    pub(crate) id: String,
    pub(crate) path: String,
    pub(crate) cwd: String,
    pub(crate) title: Option<String>,
    pub(crate) created: Option<i64>,
    pub(crate) provider: Option<String>,
    pub(crate) model: Option<String>,
    pub(crate) text: Arc<str>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RosterRow {
    pub(crate) session_id: String,
    pub(crate) active_session_id: Option<String>,
    pub(crate) session_file: Option<String>,
    pub(crate) cwd: String,
    pub(crate) title: Option<String>,
    pub(crate) provider: Option<String>,
    pub(crate) model: Option<String>,
    pub(crate) note: Option<String>,
    pub(crate) running: bool,
    pub(crate) failed: bool,
    pub(crate) updated_at: Option<i64>,
    pub(crate) monitoring: bool,
    pub(crate) worker: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ChildRow {
    pub(crate) parent_session_id: Option<String>,
    pub(crate) parent_active_session_id: Option<String>,
    pub(crate) agent: Subagent,
}

pub(crate) enum Listed {
    Child(ChildRow),
    Thread(RosterRow),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct InboxPrefs {
    pub(crate) working_section: bool,
    pub(crate) auto_settle_inactive: bool,
    pub(crate) auto_settle_inactive_days: u32,
    pub(crate) auto_settle_merged: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct GitHead {
    pub(crate) branch: Option<String>,
    pub(crate) worktree: Option<String>,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct Facts {
    pub(crate) id: String,
    pub(crate) cwd: String,
    pub(crate) title: String,
    pub(crate) activity_at: i64,
    pub(crate) working: bool,
    pub(crate) run_started_at: Option<i64>,
    pub(crate) failed_at: Option<i64>,
    pub(crate) provider: Option<String>,
    pub(crate) model: Option<String>,
    pub(crate) note: Option<String>,
    pub(crate) monitoring: bool,
    pub(crate) live_agents: u32,
    pub(crate) pull_request: Option<PullRequest>,
}

#[derive(Default, Deserialize)]
struct SavedList<'a> {
    #[serde(borrow, default)]
    sessions: Vec<Loose<Saved<'a>>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Saved<'a> {
    #[serde(borrow)]
    id: &'a str,
    #[serde(borrow)]
    path: &'a str,
    #[serde(default)]
    rlm_depth: Loose<u64>,
    #[serde(default)]
    parent_session_path: Option<IgnoredAny>,
    #[serde(borrow, default)]
    name: Text<'a>,
    #[serde(borrow, default)]
    first_message: Text<'a>,
    #[serde(borrow, default)]
    cwd: Text<'a>,
    #[serde(borrow, default)]
    created: Text<'a>,
    #[serde(borrow, default)]
    all_messages_text: Text<'a>,
    #[serde(borrow, default)]
    model: Loose<WireModel<'a>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Entry<'a> {
    #[serde(borrow)]
    summary: Summary<'a>,
    #[serde(borrow, default)]
    status: Text<'a>,
    #[serde(borrow, default)]
    status_label: Text<'a>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Summary<'a> {
    #[serde(default)]
    runtime_kind: Loose<RuntimeKind>,
    #[serde(default)]
    rlm_depth: Loose<u64>,
    #[serde(borrow, default)]
    parent_session_path: Text<'a>,
    #[serde(borrow, default)]
    session_id: Text<'a>,
    #[serde(borrow, default)]
    active_session_id: Text<'a>,
    #[serde(borrow, default)]
    session_file: Text<'a>,
    #[serde(borrow, default)]
    cwd: Text<'a>,
    #[serde(borrow, default)]
    session_name: Text<'a>,
    #[serde(borrow, default)]
    first_message: Text<'a>,
    #[serde(borrow, default)]
    label: Text<'a>,
    #[serde(borrow, default)]
    note: Text<'a>,
    #[serde(borrow, default)]
    last_activity_at: Text<'a>,
    #[serde(borrow, default)]
    modified: Text<'a>,
    #[serde(borrow, default)]
    created: Text<'a>,
    #[serde(default)]
    has_registered_cron_job: Loose<bool>,
    #[serde(borrow, default)]
    activity: Text<'a>,
    #[serde(borrow, default)]
    worker_instance_id: Text<'a>,
    #[serde(default)]
    worker_pid: Loose<u64>,
    #[serde(borrow, default)]
    rlm_child_id: Text<'a>,
    #[serde(borrow, default)]
    parent_session_id: Text<'a>,
    #[serde(borrow, default)]
    parent_active_session_id: Text<'a>,
    #[serde(default)]
    usage: Loose<Usage>,
    #[serde(borrow, default)]
    current_tool: Loose<CurrentTool<'a>>,
    #[serde(borrow, default)]
    model: Loose<WireModel<'a>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Usage {
    #[serde(default)]
    input_tokens: Loose<u64>,
    #[serde(default)]
    output_tokens: Loose<u64>,
}

#[derive(Deserialize)]
struct CurrentTool<'a> {
    #[serde(borrow, default)]
    name: Text<'a>,
}

impl Summary<'_> {
    fn child(&self) -> bool {
        matches!(self.runtime_kind.get(), Some(RuntimeKind::Subagent))
            || self.rlm_depth.value().unwrap_or(0) > 0
            || self.parent_session_path.filled().is_some()
    }
}

impl Entry<'_> {
    fn running(&self) -> bool {
        let queued_only = self.summary.activity.get() == Some("idle") && self.status_label.get() != Some("queued");
        self.status.get() == Some("running") && !queued_only
    }
}

fn title(name: &Text<'_>, first_message: &Text<'_>) -> Option<String> {
    [name.get(), first_message.get().map(strip_signal_reply_rules)]
        .into_iter()
        .flatten()
        .find(|text| !text.trim().is_empty())
        .map(str::to_owned)
}

fn provider_and_id(model: &Loose<WireModel<'_>>) -> (Option<String>, Option<String>) {
    let (provider, id) = model.get().map(ModelRef::from).map(|model| (model.provider, model.id)).unzip();
    (provider.filter(|provider| !provider.is_empty()), id)
}

pub(crate) fn saved_rows<'a>(data: impl Deserializer<'a>) -> Vec<SavedRow> {
    let list = SavedList::deserialize(data).unwrap_or_default();
    list.sessions
        .iter()
        .filter_map(Loose::get)
        .filter(|row| row.rlm_depth.value().unwrap_or(0) == 0 && row.parent_session_path.is_none())
        .map(|row| {
            let (provider, model) = provider_and_id(&row.model);
            SavedRow {
                id: row.id.to_owned(),
                path: row.path.to_owned(),
                cwd: row.cwd.get().unwrap_or_default().to_owned(),
                title: title(&row.name, &row.first_message),
                created: row.created.get().and_then(timestamp_to_ms),
                provider,
                model,
                text: Arc::from(row.all_messages_text.get().unwrap_or_default()),
            }
        })
        .collect()
}

pub(crate) fn listed<'a>(agent_id: &str, entry: impl Deserializer<'a>) -> Option<Listed> {
    let entry = Entry::deserialize(entry).ok()?;
    if entry.summary.child() {
        Some(Listed::Child(child_row(agent_id, &entry)))
    } else {
        roster_row(&entry).map(Listed::Thread)
    }
}

fn roster_row(entry: &Entry<'_>) -> Option<RosterRow> {
    let summary = &entry.summary;
    let (provider, model) = provider_and_id(&summary.model);
    Some(RosterRow {
        session_id: summary.session_id.filled()?.to_owned(),
        active_session_id: summary.active_session_id.filled().map(str::to_owned),
        session_file: summary.session_file.filled().map(str::to_owned),
        cwd: summary.cwd.filled().unwrap_or_default().to_owned(),
        title: title(&summary.session_name, &summary.first_message),
        provider,
        model,
        note: summary.note.filled().map(str::to_owned),
        running: entry.running(),
        failed: entry.status_label.get() == Some("failed"),
        updated_at: summary.last_activity_at.filled().or_else(|| summary.modified.filled()).and_then(timestamp_to_ms),
        monitoring: summary.has_registered_cron_job.value().unwrap_or(false)
            || summary.activity.filled() == Some("monitoring"),
        worker: summary
            .worker_instance_id
            .filled()
            .map(str::to_owned)
            .or_else(|| summary.worker_pid.value().map(|pid| pid.to_string())),
    })
}

fn child_row(agent_id: &str, entry: &Entry<'_>) -> ChildRow {
    let summary = &entry.summary;
    let tokens = |pick: fn(&Usage) -> Option<u64>| summary.usage.get().and_then(pick).unwrap_or(0);
    ChildRow {
        parent_session_id: summary.parent_session_id.filled().map(str::to_owned),
        parent_active_session_id: summary.parent_active_session_id.filled().map(str::to_owned),
        agent: Subagent {
            id: summary.rlm_child_id.filled().unwrap_or(agent_id).to_owned(),
            title: summary
                .session_name
                .filled()
                .or_else(|| summary.label.filled())
                .or_else(|| summary.first_message.filled())
                .map_or_else(|| "Subagent".to_owned(), clean_title),
            status: entry
                .status_label
                .get()
                .or_else(|| summary.activity.filled())
                .unwrap_or(entry.status.get().unwrap_or_default())
                .to_owned(),
            running: entry.running(),
            started_at: summary.created.filled().and_then(timestamp_to_ms),
            duration_ms: None,
            tokens: tokens(|usage| usage.input_tokens.value())
                .saturating_add(tokens(|usage| usage.output_tokens.value())),
            current_tool: summary.current_tool.get().and_then(|tool| tool.name.get()).map(str::to_owned),
            note: summary.note.filled().map(str::to_owned),
            model: summary.model.get().map(|model| ModelRef::from(model).id),
            answer: None,
        },
    }
}

pub(crate) fn clean_title(text: &str) -> String {
    let line = crate::transcript::first_line(text).unwrap_or_default();
    crate::transcript::truncate(line, TITLE_LIMIT)
}

pub(crate) fn project_for<'a>(cwd: &str, project: Option<&'a str>, projects: &'a [StoredProject]) -> Option<&'a str> {
    project.filter(|project| projects.iter().any(|known| known.path == *project)).or_else(|| {
        let cwd = Path::new(cwd);
        projects
            .iter()
            .filter(|project| cwd.starts_with(&project.path))
            .max_by_key(|project| project.path.len())
            .map(|project| project.path.as_str())
    })
}

pub(crate) fn project_record(project: &StoredProject) -> Project {
    Project {
        id: project.path.clone(),
        name: project.name.clone(),
        path: project.path.clone(),
        icon: project.icon.clone(),
        is_git: is_git(&project.path),
    }
}

pub(crate) fn is_git(folder: &str) -> bool {
    git_dir(Path::new(folder)).is_some()
}

pub(crate) fn git_head(cwd: &str) -> GitHead {
    let Some((dot_git, root)) = git_dir(Path::new(cwd)) else { return GitHead::default() };
    let (git_dir, worktree) = if dot_git.is_file() {
        let Ok(text) = std::fs::read_to_string(&dot_git) else { return GitHead::default() };
        let Some(target) = text.trim().strip_prefix("gitdir:").map(str::trim) else { return GitHead::default() };
        let target = root.join(target);
        let linked = target.components().any(|part| part.as_os_str() == "worktrees");
        (target, linked.then(|| root.to_string_lossy().into_owned()))
    } else {
        (dot_git, None)
    };
    let branch = std::fs::read_to_string(git_dir.join("HEAD"))
        .ok()
        .and_then(|head| head.trim().strip_prefix("ref: refs/heads/").map(str::to_owned));
    GitHead { branch, worktree }
}

fn git_dir(start: &Path) -> Option<(PathBuf, &Path)> {
    start.ancestors().find_map(|dir| {
        let candidate = dir.join(".git");
        candidate.exists().then_some((candidate, dir))
    })
}

pub(crate) fn row(
    facts: Facts,
    flags: &ThreadFlags,
    projects: &[StoredProject],
    prefs: InboxPrefs,
    head: GitHead,
    now: i64,
) -> (ThreadRow, i64) {
    let (status, status_since) = [
        (facts.working, ThreadStatus::Working, facts.run_started_at),
        (facts.monitoring, ThreadStatus::Monitoring, None),
        (facts.failed_at.is_some(), ThreadStatus::Failed, facts.failed_at),
        (flags.woke_at.is_some(), ThreadStatus::Woke, flags.woke_at),
        (flags.unread, ThreadStatus::Done, flags.done_at),
    ]
    .into_iter()
    .find_map(|(on, status, since)| on.then_some((status, since)))
    .unwrap_or((ThreadStatus::Idle, None));
    let busy = matches!(status, ThreadStatus::Working | ThreadStatus::Monitoring);
    let snoozed = flags.snoozed_until.filter(|until| *until > now);
    let auto_settled_at = (prefs.auto_settle_inactive
        && status == ThreadStatus::Idle
        && flags.unsettled_at.is_none_or(|at| at < facts.activity_at))
    .then(|| facts.activity_at.saturating_add(i64::from(prefs.auto_settle_inactive_days).saturating_mul(DAY_MS)))
    .filter(|at| *at <= now);
    let merged_at = (prefs.auto_settle_merged
        && flags.unsettled_at.is_none()
        && facts.pull_request.as_ref().is_some_and(|pull| pull.state.eq_ignore_ascii_case("merged")))
    .then_some(facts.activity_at);
    let automatic = if flags.auto_settle_disabled { None } else { merged_at.or(auto_settled_at) };
    let settled_at = flags.settled_at.or(automatic);
    let (shelf, updated_at, key) = flags
        .pin_order
        .map(|order| (Shelf::Pinned, facts.activity_at, -order))
        .or_else(|| snoozed.map(|until| (Shelf::Snoozed, facts.activity_at, -until)))
        .or_else(|| {
            if busy {
                let started = facts.run_started_at.unwrap_or(facts.activity_at);
                prefs.working_section.then_some((Shelf::Working, facts.activity_at, started))
            } else {
                settled_at.map(|at| (Shelf::Settled, at, at))
            }
        })
        .unwrap_or((Shelf::Active, facts.activity_at, facts.activity_at));
    let project = project_for(&facts.cwd, flags.project.as_deref(), projects).map(str::to_owned);
    (
        ThreadRow {
            id: facts.id,
            project,
            title: facts.title,
            shelf,
            status,
            status_since,
            updated_at,
            snoozed_until: snoozed,
            pinned: flags.pin_order.is_some(),
            unread: flags.unread,
            branch: head.branch,
            worktree: head.worktree,
            provider: facts.provider,
            model: facts.model,
            additions: flags.additions,
            deletions: flags.deletions,
            note: facts.note,
            archived: flags.archived,
            auto_settle: !flags.auto_settle_disabled,
            live_agents: facts.live_agents,
            fan_out: flags.fan_out.clone(),
            pull_request: facts.pull_request,
        },
        key,
    )
}

pub(crate) fn arrange(mut rows: Vec<(ThreadRow, i64)>) -> Vec<ThreadRow> {
    rows.sort_by(|(left, left_key), (right, right_key)| {
        left.shelf.cmp(&right.shelf).then_with(|| right_key.cmp(left_key)).then_with(|| left.id.cmp(&right.id))
    });
    rows.into_iter().map(|(row, _)| row).collect()
}
