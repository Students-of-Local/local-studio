use std::borrow::Cow;
use std::collections::HashMap;

use local_studio_core::{
    AppUpdate, BrowserUse, Connection, DaemonMismatch, GitStatus, ImageThumbnail, KernelState, Keybinding,
    LocalDashboard, LocalEngine, LocalSnapshot, ModelKey, ModelOption, Project, ProjectScript, ProjectSettings,
    ProviderStatus, QueuedMessage, RemoteState, Settings, SetupStage, Subagent, ThreadInfo, ThreadRow, UsageReport,
};

use crate::composer::ComposerDraft;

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

pub struct Starting {
    pub typed: ComposerDraft,
    pub thread: Option<String>,
}

#[derive(Debug, Clone)]
pub struct PendingSend {
    pub request: String,
    pub thread: String,
    pub text: String,
    pub draft: ComposerDraft,
    pub queued: bool,
    pub sent_at: i64,
    pub queue_baseline: usize,
}

pub struct Driving {
    pub label: String,
    pub since: i64,
    pub screen: Option<ImageThumbnail>,
}

#[derive(Default)]
pub struct State {
    pub connection: Option<Connection>,
    pub projects: Vec<Project>,
    pub threads: Vec<ThreadRow>,
    pub selected: Option<String>,
    pub draft: Option<String>,
    pub awaited: Option<String>,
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
    pub effective: HashMap<String, Settings>,
    pub setup: HashMap<String, Setup>,
    pub daemon: Option<DaemonInfo>,
    pub kernel: Option<KernelState>,
    pub subagents: HashMap<String, Vec<Subagent>>,
    pub swarms: HashMap<String, Vec<local_studio_core::SwarmRun>>,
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
    pub pending: Vec<PendingSend>,
    pub composers: HashMap<Option<String>, ComposerDraft>,
    pub starting: HashMap<String, Starting>,
    pub computer: HashMap<String, Driving>,
    pub computer_bar: Option<String>,
    pub computer_switch: Option<bool>,
    pub browser_use: Option<BrowserUse>,
    pub lss_use: Option<local_studio_core::LssUse>,
    pub app_update: Option<AppUpdate>,
    pub remote: Option<RemoteState>,
    pub distills: Vec<local_studio_core::DistillState>,
    pub optimizer_bundled: bool,
    pub optimizer_runs: Vec<crate::skills::OptimizerRun>,
    pub optimize_pending: HashMap<String, (String, u16)>,
}

impl State {
    pub fn driving(&self) -> Option<(&str, &Driving)> {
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

    pub fn thread_project(&self) -> Option<&str> {
        self.selected.as_deref().map_or(self.draft_project.as_deref(), |selected| {
            self.info
                .as_ref()
                .and_then(|info| info.project.as_deref())
                .or_else(|| self.row(selected).and_then(|row| row.project.as_deref()))
        })
    }

    pub fn current_project(&self) -> Option<&str> {
        self.thread_project()
            .or(self.filter.as_deref())
            .or_else(|| self.threads.iter().find_map(|row| row.project.as_deref()))
            .or_else(|| self.projects.first().map(|project| project.id.as_str()))
    }

    pub fn git_status(&self) -> Option<&GitStatus> {
        self.workspace_dir().and_then(|dir| self.git.get(dir))
    }

    pub fn pull_request(&self) -> Option<&local_studio_core::PullRequest> {
        self.git_status().and_then(|status| status.pull_request.as_ref())
    }

    pub fn workspace_dir(&self) -> Option<&str> {
        self.info
            .as_ref()
            .and_then(|info| {
                info.worktree
                    .as_deref()
                    .filter(|path| !path.is_empty())
                    .or_else(|| Some(info.cwd.as_str()).filter(|cwd| !cwd.is_empty()))
            })
            .or_else(|| self.selected.as_deref().and_then(|thread| self.row(thread)?.worktree.as_deref()))
            .or_else(|| self.current_project())
    }

    pub fn model_option(&self, key: &ModelKey) -> Option<&ModelOption> {
        self.models.iter().find(|model| same_model(key, model))
    }

    pub fn draft_defaults(&self) -> &Settings {
        self.current_project()
            .filter(|project| self.project_settings.get(*project).is_some_and(|own| *own != ProjectSettings::default()))
            .and_then(|project| self.effective.get(project))
            .unwrap_or(&self.settings)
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
            .or_else(|| {
                let defaults = self.draft_defaults();
                defaults
                    .default_provider
                    .as_ref()
                    .zip(defaults.default_model.as_ref())
                    .map(|(provider, model)| Cow::Owned(ModelKey { provider: provider.clone(), model: model.clone() }))
            })
            .or_else(|| self.daemon_model.as_ref().map(Cow::Borrowed))
    }

    pub fn thinking_levels(&self) -> &[String] {
        self.info
            .as_ref()
            .map(|info| info.thinking_levels.as_slice())
            .filter(|levels| !levels.is_empty())
            .or_else(|| {
                self.active_model()
                    .and_then(|key| self.model_option(&key))
                    .map(|model| model.thinking_levels.as_slice())
            })
            .unwrap_or_default()
    }

    pub fn active_thinking(&self) -> Option<&str> {
        if self.selected.is_some() {
            return self.info.as_ref().map(|info| info.thinking_level.as_str()).filter(|level| !level.is_empty());
        }
        let set = self.draft_settings.thinking.as_ref().or(self.draft_defaults().default_thinking_level.as_ref());
        set.map(String::as_str).or_else(|| {
            let levels = self.thinking_levels();
            self.daemon_thinking
                .as_deref()
                .filter(|level| levels.iter().any(|known| known == level))
                .or_else(|| levels.first().map(String::as_str))
        })
    }

    pub fn run_start(&self, thread: &str, reported: Option<i64>) -> Option<i64> {
        let reported = reported?;
        let shown = self.info.as_ref().filter(|info| info.thread == thread).and_then(|info| info.run_started_at);
        Some(shown.filter(|&start| start <= reported && reported - start < START_SKEW).unwrap_or(reported))
    }
}

pub fn same_model(key: &ModelKey, model: &ModelOption) -> bool {
    key.provider == model.provider && key.model == model.id
}

pub fn short_path(path: &str) -> Cow<'_, str> {
    std::path::Path::new(path).file_name().map_or(Cow::Borrowed(path), |name| name.to_string_lossy())
}

pub fn initials(name: &str) -> String {
    name.chars().find(|ch| ch.is_alphanumeric()).map(|ch| ch.to_uppercase().collect()).unwrap_or_default()
}

const START_SKEW: i64 = 2_000;

pub fn continued(mut info: ThreadInfo, earlier: Option<i64>) -> ThreadInfo {
    if !info.busy {
        return info;
    }
    info.run_started_at = match (info.run_started_at, earlier) {
        (Some(start), Some(earlier)) if start > earlier && start - earlier < START_SKEW => Some(earlier),
        (None, Some(earlier)) => Some(earlier),
        (None, None) => Some(crate::format::now_ms()),
        (start, _) => start,
    };
    info
}
