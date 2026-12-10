use std::borrow::Cow;
use std::collections::HashMap;

use local_studio_core::{
    ComputerUse, Connection, DaemonMismatch, GitStatus, KernelState, Keybinding, LocalDashboard, LocalEngine,
    LocalSnapshot, ModelKey, ModelOption, Project, ProjectScript, ProjectSettings, ProviderStatus, QueuedMessage,
    Settings, SetupStage, Subagent, ThreadInfo, ThreadRow, UsagePeriod, UsageReport,
};

#[derive(Clone, Default)]
pub struct Setup {
    pub stages: Vec<SetupStage>,
    pub done: bool,
    pub error: Option<String>,
}

#[derive(Clone, Default)]
pub struct DaemonInfo {
    pub socket: String,
    pub version: Option<String>,
    pub pid: Option<u32>,
    pub mismatch: Option<DaemonMismatch>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Page {
    #[default]
    Thread,
    Local,
    Usage,
    PullRequests,
}

#[derive(Debug, Clone, Default)]
pub struct DraftSettings {
    pub model: Option<ModelKey>,
    pub thinking: Option<String>,
    pub compare: Vec<ModelKey>,
}

#[derive(Debug, Clone)]
pub struct PendingSend {
    pub request: String,
    pub thread: String,
    pub text: String,
    pub draft: String,
    pub queued: bool,
    pub images: u32,
    pub baseline: usize,
    pub queue_baseline: usize,
}

#[derive(Default)]
pub struct State {
    pub connection: Option<Connection>,
    pub projects: Vec<Project>,
    pub threads: Vec<ThreadRow>,
    pub selected: Option<String>,
    pub draft: Option<String>,
    pub draft_project: Option<String>,
    pub drafts: u64,
    pub draft_settings: DraftSettings,
    pub info: Option<ThreadInfo>,
    pub queue: Vec<QueuedMessage>,
    pub models: Vec<ModelOption>,
    pub favorites: Vec<ModelKey>,
    pub hidden: Vec<ModelKey>,
    pub daemon_model: Option<ModelKey>,
    pub daemon_thinking: Option<String>,
    pub settings: Settings,
    pub keybindings: Vec<Keybinding>,
    pub scripts: HashMap<String, Vec<ProjectScript>>,
    pub project_settings: HashMap<String, ProjectSettings>,
    pub setup: HashMap<String, Setup>,
    pub daemon: Option<DaemonInfo>,
    pub kernel: Option<KernelState>,
    pub subagents: HashMap<String, Vec<Subagent>>,
    pub effective: HashMap<String, Settings>,
    pub providers: Vec<ProviderStatus>,
    pub archived: Vec<ThreadRow>,
    pub git: HashMap<String, GitStatus>,
    pub filter: Option<String>,
    pub search: String,
    pub page: Page,
    pub local: Option<LocalSnapshot>,
    pub dashboard: Option<LocalDashboard>,
    pub engines: Vec<LocalEngine>,
    pub provider_errors: Vec<String>,
    pub provider_pending: std::collections::HashSet<String>,
    pub provider_error: Option<String>,
    pub providers_loaded: bool,
    pub usage: Option<UsageReport>,
    pub usage_period: Option<UsagePeriod>,
    pub pending: Vec<PendingSend>,
    pub computer: HashMap<String, ComputerUse>,
    pub computer_bar: Option<String>,
    pub computer_switch: Option<bool>,
}

impl State {
    pub fn driving(&self) -> Option<(&str, &ComputerUse)> {
        let thread = self.computer_bar.as_deref()?;
        self.computer.get(thread).map(|state| (thread, state))
    }

    pub fn row(&self, thread: &str) -> Option<&ThreadRow> {
        self.threads.iter().find(|row| row.id == thread).or_else(|| self.archived.iter().find(|row| row.id == thread))
    }

    pub fn project(&self, project: &str) -> Option<&Project> {
        self.projects.iter().find(|candidate| candidate.id == project)
    }

    pub fn project_name<'a>(&'a self, project: Option<&'a str>) -> Option<Cow<'a, str>> {
        let project = project?;
        Some(self.project(project).map_or_else(|| short_path(project), |project| Cow::Borrowed(project.name.as_str())))
    }

    pub fn current_project(&self) -> Option<&str> {
        if let Some(selected) = &self.selected {
            if let Some(project) = self.info.as_ref().and_then(|info| info.project.as_deref()) {
                return Some(project);
            }
            if let Some(project) = self.row(selected).and_then(|row| row.project.as_deref()) {
                return Some(project);
            }
        }
        if self.selected.is_none() && self.draft_project.is_some() {
            return self.draft_project.as_deref();
        }
        self.filter
            .as_deref()
            .or_else(|| self.threads.iter().find_map(|row| row.project.as_deref()))
            .or_else(|| self.projects.first().map(|project| project.id.as_str()))
    }

    pub fn workspace_dir(&self) -> Option<&str> {
        if self.selected.is_some() {
            if let Some(info) = &self.info {
                if let Some(worktree) = info.worktree.as_deref().filter(|path| !path.is_empty()) {
                    return Some(worktree);
                }
                if !info.cwd.is_empty() {
                    return Some(&info.cwd);
                }
            }
        }
        self.current_project()
    }

    pub fn model_option(&self, key: &ModelKey) -> Option<&ModelOption> {
        self.models.iter().find(|model| model.provider == key.provider && model.id == key.model)
    }

    pub fn active_model(&self) -> Option<Cow<'_, ModelKey>> {
        if self.selected.is_some() {
            return self
                .info
                .as_ref()
                .and_then(|info| info.model.as_ref())
                .map(|model| Cow::Owned(ModelKey { provider: model.provider.clone(), model: model.id.clone() }));
        }
        self.draft_settings
            .model
            .as_ref()
            .map(Cow::Borrowed)
            .or_else(|| match (&self.settings.default_provider, &self.settings.default_model) {
                (Some(provider), Some(model)) => {
                    Some(Cow::Owned(ModelKey { provider: provider.clone(), model: model.clone() }))
                }
                _ => None,
            })
            .or_else(|| self.daemon_model.as_ref().map(Cow::Borrowed))
    }

    pub fn thinking_levels(&self) -> &[String] {
        if self.selected.is_some() {
            if let Some(info) = &self.info {
                if !info.thinking_levels.is_empty() {
                    return &info.thinking_levels;
                }
            }
        }
        self.active_model()
            .and_then(|key| self.model_option(&key))
            .map_or(&[], |model| model.thinking_levels.as_slice())
    }

    pub fn active_thinking(&self) -> Option<&str> {
        if self.selected.is_some() {
            return self.info.as_ref().map(|info| info.thinking_level.as_str()).filter(|level| !level.is_empty());
        }
        if let Some(level) = self.draft_settings.thinking.as_deref().or(self.settings.default_thinking_level.as_deref())
        {
            return Some(level);
        }
        let levels = self.thinking_levels();
        self.daemon_thinking
            .as_deref()
            .filter(|level| levels.iter().any(|known| known == level))
            .or_else(|| levels.first().map(String::as_str))
    }

    pub fn run_start(&self, thread: &str, reported: Option<i64>) -> Option<i64> {
        let reported = reported?;
        let shown = self
            .info
            .as_ref()
            .filter(|info| info.busy && info.thread == thread && self.selected.as_deref() == Some(thread))
            .and_then(|info| info.run_started_at);
        match shown {
            Some(start) if start <= reported && reported - start < START_SKEW => Some(start),
            _ => Some(reported),
        }
    }
}

pub fn short_path(path: &str) -> Cow<'_, str> {
    std::path::Path::new(path).file_name().map_or(Cow::Borrowed(path), |name| name.to_string_lossy())
}

pub fn initials(name: &str) -> String {
    name.chars().find(|ch| ch.is_alphanumeric()).map(|ch| ch.to_uppercase().collect()).unwrap_or_default()
}

const START_SKEW: i64 = 2_000;

pub fn continued(mut info: ThreadInfo, previous: Option<&ThreadInfo>) -> ThreadInfo {
    if !info.busy {
        return info;
    }
    let earlier = previous
        .filter(|previous| previous.thread == info.thread && previous.busy)
        .and_then(|previous| previous.run_started_at);
    info.run_started_at = match (info.run_started_at, earlier) {
        (Some(start), Some(earlier)) if start > earlier && start - earlier < START_SKEW => Some(earlier),
        (None, Some(earlier)) => Some(earlier),
        (None, None) => Some(crate::format::now_ms()),
        (start, _) => start,
    };
    info
}
