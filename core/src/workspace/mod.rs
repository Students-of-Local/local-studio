mod api;
mod cleanup;
mod devices;
mod diff;
mod files;
mod forge;
mod git;
mod history;
mod jj;
mod kernel;
mod links;
mod local;
pub(crate) mod model;
pub(crate) mod process;
mod projects;
mod providers;
pub(crate) mod settings;
mod setup;
mod swap;
mod terminal;
mod time;
mod usage;
mod watch;
mod wire;
mod writer;

pub use self::api::terminal_preview;
pub(crate) use self::diff::parse as parse_diff;
pub use self::providers::endpoint_presets;
pub use self::time::now_ms;

use std::collections::{BTreeMap, HashMap};
use std::future::Future;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use serde::Serialize;
use tokio::runtime::Handle;
use tokio::sync::{mpsc, watch as channel};

use self::devices::Devices;
use self::links::Links;
use self::local::Local;
use self::model::{DiffScope, LocalAction, MergeMethod, PullRequest, Settings, TerminalSize, UsagePeriod};
use self::projects::ProjectFile;
use self::setup::Setups;
use self::terminal::{Launch, Message, Terminals};
use self::watch::GitWatcher;
use crate::daemon::{agent_dir, DaemonQuery};
use crate::mailbox::Mailbox;
use crate::model::{NoticeLevel, Update};
use crate::oneshot::TextGen;
use crate::studio::Command;

const PULL_REQUEST_TTL: Duration = Duration::from_secs(60);
const DASHBOARD_EVERY: Duration = Duration::from_secs(3);

type CachedPullRequest = (Instant, Option<(PullRequest, String)>);

struct Inner {
    runtime: Handle,
    mailbox: Arc<Mailbox>,
    commands: mpsc::UnboundedSender<Command>,
    data_dir: PathBuf,
    agent_dir: Option<PathBuf>,
    daemon: DaemonQuery,
    settings: channel::Sender<Settings>,
    save_lock: tokio::sync::Mutex<()>,
    keybindings: Mutex<BTreeMap<String, Option<String>>>,
    turn_files: Mutex<HashMap<String, BTreeMap<u64, Vec<String>>>>,
    projects: Mutex<Vec<String>>,
    terminals: Terminals,
    devices: Devices,
    local: Local,
    dashboard: Mutex<Option<tokio::task::AbortHandle>>,
    watcher: GitWatcher,
    watch_lock: tokio::sync::Mutex<()>,
    pull_requests: Mutex<HashMap<String, HashMap<String, CachedPullRequest>>>,
    status_reads: AtomicU64,
    status_shown: Mutex<HashMap<String, u64>>,
    providers: Mutex<providers::ProviderState>,
    providers_lock: tokio::sync::Mutex<()>,
    stopped: AtomicBool,
    project_file: Mutex<ProjectFile>,
    setups: Setups,
    links: Links,
    protected: Mutex<Option<Vec<PathBuf>>>,
    text: TextGen,
    usage: Arc<Mutex<usage::Ledger>>,
    kernel: kernel::Kernel,
}

#[derive(Clone)]
pub(crate) struct Workspace {
    inner: Arc<Inner>,
}

impl Workspace {
    pub(crate) fn new(
        runtime: Handle,
        mailbox: Arc<Mailbox>,
        commands: mpsc::UnboundedSender<Command>,
        data_dir: PathBuf,
        daemon: DaemonQuery,
        controller_main: Option<PathBuf>,
        text: TextGen,
    ) -> Self {
        let agent_dir = agent_dir();
        let (loaded, settings_error) = settings::load_json::<Settings>(&data_dir.join("settings.json"));
        let (overrides, keybindings_error) =
            settings::load_json::<BTreeMap<String, Option<String>>>(&data_dir.join("keybindings.json"));
        let (project_file, projects_error) =
            settings::load_json::<ProjectFile>(&data_dir.join("project-workspace.json"));
        for error in [settings_error, keybindings_error, projects_error].into_iter().flatten() {
            mailbox.notice(NoticeLevel::Warning, error);
        }
        let loaded = settings::sanitize(loaded);
        mailbox.push(Update::Settings { settings: loaded.clone() });
        mailbox.push(Update::Keybindings { bindings: settings::keybindings(&overrides) });
        let (notify, notifications) = mpsc::unbounded_channel();
        let inner = Arc::new(Inner {
            local: Local::new(&data_dir, agent_dir.clone(), controller_main),
            dashboard: Mutex::new(None),
            devices: Devices::default(),
            runtime,
            mailbox,
            commands,
            data_dir,
            agent_dir,
            daemon,
            settings: channel::Sender::new(loaded),
            save_lock: tokio::sync::Mutex::new(()),
            keybindings: Mutex::new(overrides),
            turn_files: Mutex::new(HashMap::new()),
            projects: Mutex::new(Vec::new()),
            terminals: Terminals::default(),
            watcher: GitWatcher::new(notify),
            watch_lock: tokio::sync::Mutex::new(()),
            pull_requests: Mutex::new(HashMap::new()),
            status_reads: AtomicU64::new(1),
            status_shown: Mutex::new(HashMap::new()),
            providers: Mutex::new(providers::ProviderState::default()),
            providers_lock: tokio::sync::Mutex::new(()),
            stopped: AtomicBool::new(false),
            project_file: Mutex::new(project_file),
            setups: Setups::default(),
            links: Links::default(),
            protected: Mutex::new(None),
            text,
            usage: Arc::default(),
            kernel: kernel::Kernel::default(),
        });
        let workspace = Self { inner };
        let refresher = workspace.clone();
        workspace.inner.runtime.spawn(watch::debounce(notifications, move |project| refresher.git_status(project)));
        let fetcher = workspace.clone();
        workspace.inner.runtime.spawn(async move { fetcher.fetch_loop().await });
        let sweeper = workspace.clone();
        workspace.inner.runtime.spawn(async move { sweeper.cleanup_loop().await });
        workspace
    }

    pub(crate) fn settings(&self) -> channel::Receiver<Settings> {
        self.inner.settings.subscribe()
    }

    pub(crate) fn autocomplete_on(&self) -> bool {
        self.inner.settings.borrow().autocomplete
    }

    fn current_settings(&self) -> Settings {
        self.inner.settings.borrow().clone()
    }

    pub(crate) fn watch_projects(&self, projects: Vec<String>) {
        *self.inner.projects.lock().unwrap_or_else(PoisonError::into_inner) = projects;
        let workspace = self.clone();
        self.inner.runtime.spawn(async move {
            let _guard = workspace.inner.watch_lock.lock().await;
            let projects = workspace.inner.projects.lock().unwrap_or_else(PoisonError::into_inner).clone();
            for project in workspace.inner.watcher.set_projects(projects).await {
                let asked =
                    workspace.inner.status_shown.lock().unwrap_or_else(PoisonError::into_inner).contains_key(&project);
                if asked {
                    workspace.git_status(project);
                }
            }
        });
    }

    pub(crate) fn record_turn_files(&self, thread: String, turn: u64, files: Vec<String>) {
        if files.is_empty() {
            return;
        }
        self.inner
            .turn_files
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .entry(thread)
            .or_default()
            .insert(turn, files);
    }

    pub(crate) async fn create_worktree_path(
        &self,
        project: &Path,
        branch: &str,
        base: Option<&str>,
    ) -> Result<PathBuf, String> {
        git::create_worktree(project, &self.inner.data_dir.join("worktrees"), branch, base).await
    }

    pub(crate) fn shutdown(&self) {
        self.inner.stopped.store(true, Ordering::SeqCst);
        self.inner.terminals.close_all();
        self.inner.watcher.stop();
        self.inner.local.shutdown();
        self.inner.devices.shutdown_all();
        self.inner.setups.stop_all();
        self.stop_kernel_install();
    }

    fn push(&self, update: Update) {
        self.inner.mailbox.push(update);
    }

    fn error(&self, text: impl Into<String>) {
        self.inner.mailbox.notice(NoticeLevel::Error, text);
    }

    fn setting<T>(&self, read: impl FnOnce(&Settings) -> T) -> T {
        read(&self.inner.settings.borrow())
    }

    fn answer<T, W, R>(&self, request: String, work: W, reply: R)
    where
        W: Future<Output = Result<T, String>> + Send + 'static,
        T: Send + 'static,
        R: FnOnce(String, T) -> Vec<Update> + Send + 'static,
    {
        let mailbox = Arc::clone(&self.inner.mailbox);
        self.inner.runtime.spawn(async move {
            match work.await {
                Ok(value) => {
                    for update in reply(request, value) {
                        mailbox.push(update);
                    }
                }
                Err(message) => mailbox.push(Update::RequestFailed { request, message }),
            }
        });
    }

    fn answer_blocking<T, W, R>(&self, request: String, work: W, reply: R)
    where
        W: FnOnce() -> Result<T, String> + Send + 'static,
        T: Send + 'static,
        R: FnOnce(String, T) -> Update + Send + 'static,
    {
        self.answer(request, blocking(work), |request, value| vec![reply(request, value)]);
    }

    async fn read_status(&self, project: &str) -> Result<(), String> {
        let read = self.inner.status_reads.fetch_add(1, Ordering::SeqCst);
        self.inner.status_shown.lock().unwrap_or_else(PoisonError::into_inner).entry(project.to_string()).or_default();
        let _ = git::settle(Path::new(project)).await;
        let mut status = git::status(Path::new(project)).await?;
        if let (Some(branch), Some(_)) = (&status.branch, &status.upstream) {
            if let Some((pull, head)) = self.pull_request_for(project, branch).await {
                if status.ahead > 0 && pull.state.eq_ignore_ascii_case("MERGED") {
                    status.ahead = git::unpushed_since_merge(Path::new(project), &head).await.unwrap_or(status.ahead);
                }
                status.pull_request = Some(pull);
            }
        }
        self.refresh_links_for(project, PULL_REQUEST_TTL);
        let mut shown = self.inner.status_shown.lock().unwrap_or_else(PoisonError::into_inner);
        let newest = shown.entry(project.to_string()).or_default();
        if *newest < read {
            *newest = read;
            self.push(Update::GitStatus { project: project.to_string(), status });
        }
        Ok(())
    }

    async fn pull_request_for(&self, project: &str, branch: &str) -> Option<(PullRequest, String)> {
        if let Some((_, cached)) = self
            .inner
            .pull_requests
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(project)
            .and_then(|branches| branches.get(branch))
            .filter(|(at, _)| at.elapsed() < PULL_REQUEST_TTL)
        {
            return cached.clone();
        }
        let found = git::branch_pull_request(Path::new(project), branch).await;
        self.inner
            .pull_requests
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .entry(project.to_string())
            .or_default()
            .insert(branch.to_string(), (Instant::now(), found.clone()));
        found
    }

    fn forget_pull_requests(&self, project: &str) {
        self.inner.pull_requests.lock().unwrap_or_else(PoisonError::into_inner).remove(project);
        self.refresh_links_for(project, Duration::ZERO);
    }

    pub(crate) fn keep_files(&self, folder: &str) {
        let folder = PathBuf::from(folder);
        self.inner.runtime.spawn(async move { git::settle(&folder).await });
    }

    pub(crate) async fn turn(&self, folder: &str) -> Option<git::Turn> {
        git::turn(Path::new(folder)).await
    }

    pub(crate) fn files_undone(&self, folder: String, restored: Vec<String>, turn: Option<git::Turn>) {
        let workspace = self.clone();
        self.inner.runtime.spawn(async move {
            if let Some(turn) = turn {
                if let Err(message) = git::undone(Path::new(&folder), restored, turn).await {
                    workspace.error(format!("Undo left a pull open in {folder}: {message}"));
                }
            }
            workspace.git_status(folder);
        });
    }

    pub(crate) fn git_status(&self, project: String) {
        let workspace = self.clone();
        self.inner.runtime.spawn(async move {
            if let Err(message) = workspace.read_status(&project).await {
                workspace.error(format!("Git status for {project}: {message}"));
            }
        });
    }

    async fn fetch_loop(&self) {
        loop {
            let interval = u64::from(self.setting(|settings| settings.git_fetch_interval_seconds));
            tokio::time::sleep(Duration::from_secs(if interval == 0 { 30 } else { interval.max(10) })).await;
            if self.inner.stopped.load(Ordering::SeqCst) {
                return;
            }
            let (interval, auto_pull) =
                self.setting(|settings| (settings.git_fetch_interval_seconds, settings.auto_pull));
            if interval == 0 {
                continue;
            }
            let projects = self.inner.projects.lock().unwrap_or_else(PoisonError::into_inner).clone();
            for project in projects {
                if self.inner.stopped.load(Ordering::SeqCst) {
                    return;
                }
                if git::fetch(Path::new(&project), auto_pull).await {
                    self.git_status(project);
                }
            }
        }
    }

    async fn status_done(&self, project: &str, message: String) -> Result<String, String> {
        self.read_status(project).await?;
        Ok(message)
    }

    pub(crate) fn list_branches(&self, request: String, project: String, query: String, limit: u32) {
        self.answer(
            request,
            async move { git::branches(Path::new(&project), &query, limit).await },
            |request, (branches, total)| vec![Update::Branches { request, branches, total }],
        );
    }

    pub(crate) fn create_worktree(&self, request: String, project: String, branch: String, base: Option<String>) {
        let workspace = self.clone();
        self.answer(
            request,
            async move {
                let path = workspace.create_worktree_path(Path::new(&project), &branch, base.as_deref()).await?;
                let path = path.to_string_lossy().into_owned();
                workspace.status_done(&path, path.clone()).await
            },
            done,
        );
    }

    fn turn_paths(
        &self,
        project: &str,
        thread: &str,
        pick: impl FnOnce(&BTreeMap<u64, Vec<String>>) -> Option<&Vec<String>>,
    ) -> Vec<String> {
        let root = cleanup::canonical(Path::new(project));
        let turns = self.inner.turn_files.lock().unwrap_or_else(PoisonError::into_inner);
        let files = turns.get(thread).and_then(pick);
        files
            .into_iter()
            .flatten()
            .filter_map(|file| {
                let path = Path::new(file);
                let relative = if path.is_absolute() {
                    path.strip_prefix(&root).or_else(|_| path.strip_prefix(project)).ok()?
                } else {
                    path
                };
                let relative = relative.to_string_lossy();
                (!relative.is_empty()).then(|| format!(":(literal){relative}"))
            })
            .collect()
    }

    pub(crate) fn load_diff(&self, request: String, project: String, scope: DiffScope) {
        let workspace = self.clone();
        self.answer(
            request,
            async move {
                let whitespace = workspace.setting(|settings| settings.hide_whitespace);
                let root = Path::new(&project);
                match scope {
                    DiffScope::WorkingTree => git::diff_against(root, None, None, whitespace).await,
                    DiffScope::Uncommitted => git::diff_against(root, None, None, false).await,
                    DiffScope::Branch { base } => {
                        let base = git::merge_base(root, base.as_deref()).await?;
                        git::diff_against(root, Some(&base), None, whitespace).await
                    }
                    DiffScope::LatestTurn { thread } => {
                        let paths = workspace.turn_paths(&project, &thread, |turns| turns.values().next_back());
                        git::diff_against(root, None, Some(&paths), whitespace).await
                    }
                    DiffScope::Turn { thread, turn } => {
                        let paths = workspace.turn_paths(&project, &thread, |turns| turns.get(&turn));
                        git::diff_against(root, None, Some(&paths), whitespace).await
                    }
                }
            },
            |request, files| vec![Update::Diff { request, files }],
        );
    }

    pub(crate) fn commit(&self, request: String, project: String, message: Option<String>) {
        let workspace = self.clone();
        self.answer(
            request,
            async move {
                let style = workspace.setting(|settings| settings.writing_style);
                git::resolved(Path::new(&project)).await?;
                let message = match message.filter(|text| !text.trim().is_empty()) {
                    Some(message) => Some(message),
                    None => workspace.generated_commit_message(Path::new(&project)).await,
                };
                let done = git::commit(Path::new(&project), message.as_deref(), style).await?;
                workspace.status_done(&project, done).await
            },
            done,
        );
    }

    pub(crate) fn push_branch(&self, request: String, project: String) {
        let workspace = self.clone();
        self.answer(
            request,
            async move {
                let done = git::push(Path::new(&project)).await?;
                workspace.forget_pull_requests(&project);
                workspace.status_done(&project, done).await
            },
            done,
        );
    }

    pub(crate) fn create_pull_request(
        &self,
        request: String,
        project: String,
        title: String,
        body: String,
        draft: bool,
    ) {
        let workspace = self.clone();
        self.answer(
            request,
            async move {
                let (title, body) = workspace.pull_request_text(Path::new(&project), &title, &body).await;
                let pull = git::create_pull_request(Path::new(&project), &title, &body, draft).await?;
                workspace.forget_pull_requests(&project);
                workspace.read_status(&project).await?;
                Ok(pull)
            },
            |request, pull| vec![Update::PullRequests { request, pulls: vec![pull] }],
        );
    }

    pub(crate) fn checkout_pull_request(&self, request: String, project: String, number: u64) {
        let workspace = self.clone();
        self.answer(
            request,
            async move {
                let root = workspace.inner.data_dir.join("worktrees");
                let path = git::checkout_pull_request(Path::new(&project), &root, number).await?;
                let path = path.to_string_lossy().into_owned();
                workspace.status_done(&path, path.clone()).await
            },
            done,
        );
    }

    pub(crate) fn clone_project(&self, request: String, url: String, parent_dir: String) {
        let workspace = self.clone();
        self.answer(
            request,
            async move {
                let path = git::clone_project(&url, Path::new(&parent_dir)).await?;
                let path = path.to_string_lossy().into_owned();
                workspace.inner.commands.send(Command::AddProject { path: path.clone() }).ok();
                Ok(path)
            },
            |request, message| vec![Update::RequestDone { request, message }],
        );
    }

    pub(crate) fn merge_pull_request(
        &self,
        request: String,
        project: String,
        number: u64,
        method: Option<MergeMethod>,
    ) {
        let workspace = self.clone();
        self.answer(
            request,
            async move {
                let method = method.unwrap_or_else(|| workspace.setting(|settings| settings.merge_method));
                let done = git::merge_pull_request(Path::new(&project), number, method).await?;
                workspace.forget_pull_requests(&project);
                workspace.status_done(&project, done).await
            },
            done,
        );
    }

    pub(crate) fn load_pull_request(&self, request: String, project: String, number: u64) {
        self.answer(
            request,
            async move { forge::pull_request_detail(Path::new(&project), number).await },
            |request, detail| vec![Update::PullRequestDetail { request, detail }],
        );
    }

    pub(crate) fn pull(&self, request: String, project: String) {
        let workspace = self.clone();
        self.answer(
            request,
            async move {
                let pulled = git::pull(Path::new(&project)).await;
                let read = workspace.read_status(&project).await;
                pulled.and_then(|message| read.map(|()| message))
            },
            done,
        );
    }

    pub(crate) fn publish_repository(&self, request: String, project: String, name: String, private: bool) {
        let workspace = self.clone();
        self.answer(
            request,
            async move {
                let done = git::publish_repository(Path::new(&project), &name, private).await?;
                workspace.forget_pull_requests(&project);
                workspace.status_done(&project, done).await
            },
            done,
        );
    }

    pub(crate) fn list_devices(&self, request: String) {
        let workspace = self.clone();
        self.answer(
            request,
            async move {
                let (devices, missing) = workspace.inner.devices.list().await;
                if devices.is_empty() && !missing.is_empty() {
                    workspace.inner.mailbox.notice(NoticeLevel::Info, missing.join(" "));
                }
                Ok(devices)
            },
            |request, devices| vec![Update::Devices { request, devices }],
        );
    }

    pub(crate) fn boot_device(&self, request: String, device: String) {
        let workspace = self.clone();
        self.answer(request, async move { workspace.inner.devices.boot(&device).await }, |request, message| {
            vec![Update::RequestDone { request, message }]
        });
    }

    pub(crate) fn shutdown_device(&self, request: String, device: String) {
        let workspace = self.clone();
        self.answer(request, async move { workspace.inner.devices.shutdown(&device).await }, |request, message| {
            vec![Update::RequestDone { request, message }]
        });
    }

    pub(crate) fn list_pull_requests(&self, request: String, project: String) {
        self.answer(request, async move { git::list_pull_requests(Path::new(&project)).await }, |request, pulls| {
            vec![Update::PullRequests { request, pulls }]
        });
    }

    pub(crate) fn list_directory(&self, request: String, project: String, relative: String) {
        self.answer_blocking(
            request,
            move || files::list_directory(&project, &relative),
            |request, entries| Update::Files { request, entries },
        );
    }

    pub(crate) fn read_file(&self, request: String, project: String, relative: String) {
        self.answer_blocking(
            request,
            move || files::read_file(&project, &relative),
            |request, (path, content)| Update::FileContent { request, path, content },
        );
    }

    pub(crate) fn search_files(&self, request: String, project: String, query: String, limit: u32) {
        self.answer_blocking(
            request,
            move || files::search_files(&project, &query, limit),
            |request, results| Update::SearchResults { request, results },
        );
    }

    pub(crate) fn search_text(&self, request: String, project: String, query: String, limit: u32) {
        self.answer_blocking(
            request,
            move || files::search_text(&project, &query, limit),
            |request, results| Update::SearchResults { request, results },
        );
    }

    pub(crate) fn open_terminal(&self, request: String, project: String, cols: u16, rows: u16) {
        let workspace = self.clone();
        let scrollback = self.setting(|settings| settings.terminal_scrollback);
        self.inner.runtime.spawn_blocking(move || workspace.start_terminal(request, &project, cols, rows, scrollback));
    }

    fn start_terminal(&self, request: String, project: &str, cols: u16, rows: u16, scrollback: u32) -> Option<String> {
        let inner = &self.inner;
        let opened = files::root(project).and_then(|root| {
            let launch = Launch { cwd: &root, cols, rows, scrollback };
            inner.terminals.open(&inner.mailbox, request.clone(), &launch)
        });
        opened.map_err(|message| self.push(Update::RequestFailed { request, message })).ok()
    }

    pub(crate) fn write_terminal(&self, terminal: &str, data: Vec<u8>) {
        self.terminal(terminal, Message::Write(data));
    }

    pub(crate) fn resize_terminal(&self, terminal: &str, size: TerminalSize) {
        self.terminal(terminal, Message::Resize(size));
    }

    pub(crate) fn terminal(&self, terminal: &str, message: Message) {
        if let Err((_, reason)) = self.inner.terminals.send(terminal, message) {
            self.error(reason);
        }
    }

    pub(crate) fn terminal_request(&self, terminal: &str, message: Message) {
        if let Err((Message::SelectionText(request) | Message::RecentOutput(request, _), reason)) =
            self.inner.terminals.send(terminal, message)
        {
            self.push(Update::RequestFailed { request, message: reason });
        }
    }

    pub(crate) fn close_terminal(&self, terminal: &str) {
        if let Err(message) = self.inner.terminals.close(terminal) {
            self.error(message);
        }
    }

    pub(crate) fn load_usage(&self, request: String, period: UsagePeriod) {
        let daemon = self.inner.daemon.clone();
        let ledger = Arc::clone(&self.inner.usage);
        let archive = self
            .inner
            .agent_dir
            .as_ref()
            .filter(|_| daemon.session_dir().is_none())
            .map(|dir| dir.join(usage::ARCHIVE));
        self.answer(
            request,
            async move { usage::load(&daemon, ledger, archive, period, time::now_ms()).await },
            |request, report| vec![Update::Usage { request, report }],
        );
    }

    pub(crate) fn local_snapshot(&self, request: String) {
        let workspace = self.clone();
        self.answer(
            request,
            async move {
                let snapshot = workspace.inner.local.snapshot(&workspace.current_settings()).await?;
                workspace.fleet_seen(snapshot.controllers.clone());
                Ok(snapshot)
            },
            |request, snapshot| vec![Update::Local { request, snapshot }],
        );
    }

    pub(crate) async fn local_now(&self) -> Result<model::LocalSnapshot, String> {
        self.inner.local.snapshot(&self.current_settings()).await
    }

    pub(crate) fn local_action(&self, request: String, action: LocalAction) {
        let workspace = self.clone();
        self.answer(
            request,
            async move {
                let snapshot = workspace.inner.local.act(&workspace.current_settings(), action).await?;
                workspace.fleet_seen(snapshot.controllers.clone());
                Ok(snapshot)
            },
            |request, snapshot| vec![Update::Local { request, snapshot }],
        );
    }

    pub(crate) fn watch_local_dashboard(&self, controller: Option<String>) {
        let mut slot = self.inner.dashboard.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(previous) = slot.take() {
            previous.abort();
        }
        let Some(controller) = controller else { return };
        let workspace = self.clone();
        let task = self.inner.runtime.spawn(async move {
            let mut watch = local::dashboard::DashboardWatch::new(controller);
            while !workspace.inner.stopped.load(Ordering::SeqCst) {
                let dashboard = workspace.inner.local.dashboard(&workspace.current_settings(), &mut watch).await;
                workspace.push(Update::LocalDashboard { dashboard });
                tokio::time::sleep(DASHBOARD_EVERY).await;
            }
        });
        *slot = Some(task.abort_handle());
    }

    pub(crate) fn update_settings(&self, settings: Settings) {
        let workspace = self.clone();
        self.inner.runtime.spawn(async move {
            let settings = settings::sanitize(settings);
            let _guard = workspace.inner.save_lock.lock().await;
            workspace.save("settings.json", settings.clone()).await;
            workspace.inner.settings.send_replace(settings.clone());
            workspace.push(Update::Settings { settings });
            workspace.push_overridden_projects();
        });
    }

    async fn save<T: Serialize + Send + 'static>(&self, file: &'static str, value: T) {
        let dir = self.inner.data_dir.clone();
        if let Err(message) = blocking(move || settings::save_json(&dir, file, &value)).await {
            self.error(message);
        }
    }

    pub(crate) fn set_keybinding(&self, command: String, shortcut: Option<&str>) {
        let Some(default) = settings::default_shortcut(&command) else {
            self.error(format!("Unknown command {command}."));
            return;
        };
        let shortcut = match shortcut.map(settings::normalize_shortcut).transpose() {
            Ok(shortcut) => shortcut,
            Err(message) => {
                self.error(message);
                return;
            }
        };
        let overrides = {
            let mut overrides = self.inner.keybindings.lock().unwrap_or_else(PoisonError::into_inner);
            if shortcut.as_deref() == Some(default) {
                overrides.remove(&command);
            } else {
                overrides.insert(command, shortcut);
            }
            overrides.clone()
        };
        self.push(Update::Keybindings { bindings: settings::keybindings(&overrides) });
        let workspace = self.clone();
        self.inner.runtime.spawn(async move {
            let _guard = workspace.inner.save_lock.lock().await;
            workspace.save("keybindings.json", overrides).await;
        });
    }
}

fn nonblank(text: Option<String>) -> Option<String> {
    text.map(trimmed).filter(|text| !text.is_empty())
}

fn trimmed(mut text: String) -> String {
    text.truncate(text.trim_end().len());
    let start = text.len() - text.trim_start().len();
    text.drain(..start);
    text
}

async fn blocking<T: Send + 'static>(work: impl FnOnce() -> Result<T, String> + Send + 'static) -> Result<T, String> {
    tokio::task::spawn_blocking(work).await.map_err(|error| error.to_string())?
}

fn done(request: String, message: String) -> Vec<Update> {
    vec![Update::RequestDone { request, message }]
}
