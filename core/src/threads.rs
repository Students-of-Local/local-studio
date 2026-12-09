use std::path::{Path, PathBuf};
use std::sync::Arc;

use eukhe_client::saved_sessions::strip_signal_reply_rules;
use eukhe_types::daemon::agent_roster::RuntimeKind;
use serde::de::IgnoredAny;
use serde::{Deserialize, Deserializer};

use crate::model::{Project, Shelf, Subagent, ThreadRow, ThreadStatus};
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
    model: WireModel<'a>,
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
    model: WireModel<'a>,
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

    fn title(&self) -> Option<String> {
        nonblank(self.session_name.filled()).or_else(|| first_line(self.first_message.filled()))
    }
}

impl Entry<'_> {
    fn running(&self) -> bool {
        self.status.get() == Some("running")
    }
}

fn nonblank(name: Option<&str>) -> Option<String> {
    name.filter(|name| !name.trim().is_empty()).map(str::to_owned)
}

fn first_line(first: Option<&str>) -> Option<String> {
    first.map(strip_signal_reply_rules).filter(|first| !first.trim().is_empty()).map(str::to_owned)
}

fn provider_and_id(model: &WireModel<'_>) -> (Option<String>, Option<String>) {
    let (provider, id) = model.model_ref().map(|model| (model.provider, model.id)).unzip();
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
                title: nonblank(row.name.get()).or_else(|| first_line(row.first_message.get())),
                created: row.created.get().and_then(parse_rfc3339),
                provider,
                model,
                text: Arc::from(row.all_messages_text.get().unwrap_or_default()),
            }
        })
        .collect()
}

pub(crate) fn roster_row<'a>(entry: impl Deserializer<'a>) -> Option<RosterRow> {
    let entry = Entry::deserialize(entry).ok()?;
    let summary = &entry.summary;
    if summary.child() {
        return None;
    }
    let (provider, model) = provider_and_id(&summary.model);
    Some(RosterRow {
        session_id: summary.session_id.filled()?.to_owned(),
        active_session_id: summary.active_session_id.filled().map(str::to_owned),
        session_file: summary.session_file.filled().map(str::to_owned),
        cwd: summary.cwd.filled().unwrap_or_default().to_owned(),
        title: summary.title(),
        provider,
        model,
        note: summary.note.filled().map(str::to_owned),
        running: entry.running(),
        failed: entry.status_label.get() == Some("failed"),
        updated_at: summary.last_activity_at.filled().or_else(|| summary.modified.filled()).and_then(parse_rfc3339),
        monitoring: summary.has_registered_cron_job.value().unwrap_or(false)
            || summary.activity.filled() == Some("monitoring"),
        worker: summary
            .worker_instance_id
            .filled()
            .map(str::to_owned)
            .or_else(|| summary.worker_pid.value().map(|pid| pid.to_string())),
    })
}

pub(crate) fn child_row<'a>(agent_id: &str, entry: impl Deserializer<'a>) -> Option<ChildRow> {
    let entry = Entry::deserialize(entry).ok()?;
    let summary = &entry.summary;
    if !summary.child() {
        return None;
    }
    let tokens = |pick: fn(&Usage) -> Option<u64>| summary.usage.get().and_then(pick).unwrap_or(0);
    Some(ChildRow {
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
            started_at: summary.created.filled().and_then(parse_rfc3339),
            duration_ms: None,
            tokens: tokens(|usage| usage.input_tokens.value())
                .saturating_add(tokens(|usage| usage.output_tokens.value())),
            current_tool: summary.current_tool.get().and_then(|tool| tool.name.get()).map(str::to_owned),
            note: summary.note.filled().map(str::to_owned),
            model: summary.model.model_ref().map(|model| model.id),
            answer: None,
        },
    })
}

pub(crate) fn clean_title(text: &str) -> String {
    let line = text.lines().map(str::trim).find(|line| !line.is_empty()).unwrap_or_default();
    if line.chars().count() <= TITLE_LIMIT {
        return line.to_owned();
    }
    let mut cut: String = line.chars().take(TITLE_LIMIT).collect();
    cut.push('…');
    cut
}

pub(crate) fn project_for<'a>(cwd: &str, project: Option<&'a str>, projects: &'a [StoredProject]) -> Option<&'a str> {
    if let Some(project) = project.filter(|project| projects.iter().any(|known| known.path == *project)) {
        return Some(project);
    }
    let cwd = Path::new(cwd);
    projects
        .iter()
        .filter(|project| cwd.starts_with(&project.path))
        .max_by_key(|project| project.path.len())
        .map(|project| project.path.as_str())
}

pub(crate) fn project_record(project: &StoredProject) -> Project {
    Project {
        id: project.path.clone(),
        name: project.name.clone(),
        path: project.path.clone(),
        icon: project.icon.clone(),
        is_git: git_dir(Path::new(&project.path)).is_some(),
    }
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
    let (status, status_since) = if facts.working {
        (ThreadStatus::Working, facts.run_started_at)
    } else if facts.monitoring {
        (ThreadStatus::Monitoring, None)
    } else if facts.failed_at.is_some() {
        (ThreadStatus::Failed, facts.failed_at)
    } else if flags.woke_at.is_some() {
        (ThreadStatus::Woke, flags.woke_at)
    } else if flags.unread {
        (ThreadStatus::Done, flags.done_at)
    } else {
        (ThreadStatus::Idle, None)
    };
    let snoozed = flags.snoozed_until.filter(|until| *until > now);
    let auto_settled_at = (prefs.auto_settle_inactive
        && !facts.working
        && status == ThreadStatus::Idle
        && !flags.auto_settle_disabled
        && flags.unsettled_at.is_none_or(|at| at < facts.activity_at))
    .then(|| facts.activity_at.saturating_add(i64::from(prefs.auto_settle_inactive_days).saturating_mul(DAY_MS)))
    .filter(|at| *at <= now);
    let merged_at = (prefs.auto_settle_merged
        && !flags.auto_settle_disabled
        && !matches!(status, ThreadStatus::Working | ThreadStatus::Monitoring)
        && flags.unsettled_at.is_none()
        && facts.pull_request.as_ref().is_some_and(|pull| pull.state.eq_ignore_ascii_case("merged")))
    .then_some(facts.activity_at);
    let settled_at = flags.settled_at.or(merged_at).or(auto_settled_at);
    let (shelf, updated_at, key) = if let Some(order) = flags.pin_order {
        (Shelf::Pinned, facts.activity_at, -order)
    } else if let Some(until) = snoozed {
        (Shelf::Snoozed, facts.activity_at, -until)
    } else if let Some(settled_at) =
        settled_at.filter(|_| !matches!(status, ThreadStatus::Working | ThreadStatus::Monitoring))
    {
        (Shelf::Settled, settled_at, settled_at)
    } else if prefs.working_section && matches!(status, ThreadStatus::Working | ThreadStatus::Monitoring) {
        (Shelf::Working, facts.activity_at, facts.run_started_at.unwrap_or(facts.activity_at))
    } else {
        (Shelf::Active, facts.activity_at, facts.activity_at)
    };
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
    let rank = |shelf: Shelf| match shelf {
        Shelf::Pinned => 0,
        Shelf::Active => 1,
        Shelf::Working => 2,
        Shelf::Snoozed => 3,
        Shelf::Settled => 4,
    };
    rows.sort_by(|(left, left_key), (right, right_key)| {
        rank(left.shelf)
            .cmp(&rank(right.shelf))
            .then_with(|| right_key.cmp(left_key))
            .then_with(|| left.id.cmp(&right.id))
    });
    rows.into_iter().map(|(row, _)| row).collect()
}

pub(crate) fn parse_rfc3339(text: &str) -> Option<i64> {
    let text = text.trim();
    let (date, time) = text.split_once(['T', 't', ' '])?;
    let mut date_parts = date.splitn(3, '-');
    let year: i64 = date_parts.next()?.parse().ok()?;
    let month: i64 = date_parts.next()?.parse().ok()?;
    let day: i64 = date_parts.next()?.parse().ok()?;
    let (clock, offset_ms) = if let Some(clock) = time.strip_suffix(['Z', 'z']) {
        (clock, 0)
    } else {
        let split = time.rfind(['+', '-'])?;
        let (clock, offset) = time.split_at(split);
        let sign = if offset.starts_with('-') { -1 } else { 1 };
        let (hours, minutes) = offset.get(1..)?.split_once(':')?;
        let minutes = hours.parse::<i64>().ok()? * 60 + minutes.parse::<i64>().ok()?;
        (clock, sign * minutes * 60_000)
    };
    let mut clock_parts = clock.splitn(3, ':');
    let hour: i64 = clock_parts.next()?.parse().ok()?;
    let minute: i64 = clock_parts.next()?.parse().ok()?;
    let seconds = clock_parts.next()?;
    let (whole, fraction) = seconds.split_once('.').unwrap_or((seconds, ""));
    let second: i64 = whole.parse().ok()?;
    let digits = fraction.get(..fraction.len().min(3))?;
    let millis = match digits.len() {
        0 => 0,
        1 => digits.parse::<i64>().ok()? * 100,
        2 => digits.parse::<i64>().ok()? * 10,
        _ => digits.parse::<i64>().ok()?,
    };
    let days = days_from_civil(year, month, day);
    Some(((days * 24 + hour) * 60 + minute) * 60_000 + second * 1000 + millis - offset_ms)
}

fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = year.div_euclid(400);
    let year_of_era = year - era * 400;
    let month_index = (month + 9) % 12;
    let day_of_year = (153 * month_index + 2) / 5 + day - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * 146_097 + day_of_era - 719_468
}
