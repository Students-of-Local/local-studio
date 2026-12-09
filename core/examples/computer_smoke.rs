use std::borrow::Cow;
use std::collections::HashMap;
use std::fmt::{self, Write as _};
use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{bail, ensure, Context};
use eukhe_client::daemon_client::DaemonClient;
use eukhe_types::daemon::{DaemonCommand, DaemonSessionLifecycle};
use local_studio_core::{
    ComputerAccess, ComputerUse, Connection, DaemonLaunch, Delivery, ImageThumbnail, Item, ItemKind, NotificationKind,
    PromptDraft, Studio, StudioConfig, ToolImage, ToolKind, ToolState, TranscriptOp, Update, UsagePeriod, UsageReport,
    Waker, WorktreeChoice,
};
use serde::de::IgnoredAny;
use serde::{Deserialize, Deserializer, Serialize};

#[path = "support/daemon.rs"]
mod daemon;
#[path = "support/real_model.rs"]
mod real_model;

use daemon::{stop_daemon, Signal};

const STEP_TIMEOUT: Duration = Duration::from_secs(180);
const APP: &str = "gtk4-demo";
const SECOND_WINDOW: &str = "--run=aspect_frame";
const WINDOWS: [&str; 2] = ["GTK Demo", "Aspect Frame"];
const APP_START: Duration = Duration::from_secs(8);
const RUN_END: Duration = Duration::from_secs(4);
const OBSERVE: &str = "computer_observe";
const ACT: &str = "computer_act";
const THUMBNAIL_EDGE: u32 = 512;
const TYPING_WINDOW: &str = "--run=textundo";
const TYPING_TITLE: &str = "Undo and Redo";
const TYPED: usize = 1500;
const MIN_TYPED: usize = 1000;
const STOP_BOUND: Duration = Duration::from_secs(20);
const TYPING_SHOWS: Duration = Duration::from_secs(10);
const STILL: Duration = Duration::from_secs(3);
const PROMPT: &str = "Call the computer_observe tool exactly twice and no other tool: first with the arguments {\"window\": {\"app\": \"gtk4-demo\", \"title\": \"GTK Demo\"}}, then with {\"window\": {\"app\": \"gtk4-demo\", \"title\": \"Aspect Frame\"}}. Whatever they return, do not retry; reply with only the word done.";

struct App(Child);

impl App {
    fn start(config: &Path, args: &[&str]) -> anyhow::Result<Self> {
        let child = Command::new(APP)
            .args(args)
            .env("XDG_CONFIG_HOME", config)
            .env("GDK_BACKEND", "x11")
            .env("GSK_RENDERER", "cairo")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .with_context(|| format!("start {APP}"))?;
        Ok(Self(child))
    }
}

impl Drop for App {
    fn drop(&mut self) {
        if self.0.kill().is_ok() && self.0.wait().is_ok() {
            println!("ok   test app stopped (pid {})", self.0.id());
        }
    }
}

struct Loaded {
    request: String,
    mime_type: String,
    data: Vec<u8>,
}

#[derive(Default)]
struct Watch {
    connection: Option<Connection>,
    projects: Vec<String>,
    started: Vec<(String, String)>,
    thread: Option<String>,
    resets: usize,
    items: Vec<Item>,
    loaded: Option<Loaded>,
    failed: Vec<(String, String)>,
    usage: Option<UsageReport>,
    synced: bool,
    computer: HashMap<String, ComputerUse>,
    driven: Vec<String>,
    screens: usize,
    in_use_notes: HashMap<String, usize>,
    violation: Option<Violation>,
    access: HashMap<String, ComputerAccess>,
    done: Vec<String>,
    bars: Vec<Option<String>>,
    switch: Option<bool>,
    shown_screens: HashMap<String, Vec<Option<ImageThumbnail>>>,
}

enum Violation {
    Card { shown: Option<String>, card: Option<String> },
    Screen { shown: Option<usize>, newest: Option<usize> },
}

impl fmt::Display for Violation {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Card { shown, card } => {
                write!(f, "the thread shows computer use {shown:?} while its running computer card is {card:?}")
            }
            Self::Screen { shown, newest } => {
                f.write_str("while driving, the latest screen is ")?;
                write_bytes(f, *shown)?;
                f.write_str(" but the newest finished computer call shows ")?;
                write_bytes(f, *newest)
            }
        }
    }
}

fn write_bytes(f: &mut fmt::Formatter<'_>, bytes: Option<usize>) -> fmt::Result {
    match bytes {
        Some(bytes) => write!(f, "{bytes} bytes"),
        None => f.write_str("none"),
    }
}

#[expect(clippy::disallowed_types, reason = "the computer entry of settings.json is compared whole, as written")]
type Json = serde_json::Value;

#[expect(clippy::disallowed_types, reason = "the other settings pass through untouched")]
type OtherSettings = serde_json::Map<String, serde_json::Value>;

#[derive(Serialize, Deserialize)]
struct AgentSettings<Computer> {
    #[serde(flatten)]
    rest: OtherSettings,
    #[serde(default)]
    computer: Computer,
}

#[derive(Serialize)]
struct ComputerSettings<'a> {
    enabled: bool,
    apps: &'a [&'a str],
}

#[derive(Serialize)]
struct CreateConfig<'a> {
    cwd: &'a Path,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Created {
    active_session_id: String,
}

#[derive(Deserialize)]
struct ToolReply {
    #[serde(rename = "toolDefinition", default, deserialize_with = "present")]
    offered: bool,
}

fn present<'de, D: Deserializer<'de>>(deserializer: D) -> Result<bool, D::Error> {
    IgnoredAny::deserialize(deserializer).map(|_| true)
}

#[derive(Deserialize)]
struct Roster<'a> {
    #[serde(borrow, default)]
    roster: Vec<RosterEntry<'a>>,
}

#[derive(Deserialize)]
struct RosterEntry<'a> {
    #[serde(borrow)]
    summary: Option<Summary<'a>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Summary<'a> {
    #[serde(borrow)]
    session_id: Option<&'a str>,
    #[serde(borrow)]
    active_session_id: Option<&'a str>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SessionState {
    is_streaming: Option<bool>,
}

#[derive(Deserialize)]
struct ActArguments<'a> {
    #[serde(borrow)]
    steps: Vec<ActStep<'a>>,
}

#[derive(Deserialize)]
struct ActStep<'a> {
    #[serde(borrow)]
    text: Option<Cow<'a, str>>,
}

struct Seen<'a> {
    call: &'a str,
    kind: ToolKind,
    summary: &'a str,
    state: ToolState,
    output: &'a str,
    images: &'a [ToolImage],
}

struct Shot {
    window: &'static str,
    call: String,
    thumbnail: ImageThumbnail,
}

impl Watch {
    fn observes(&self) -> impl Iterator<Item = Seen<'_>> {
        self.items.iter().filter_map(|item| match &item.kind {
            ItemKind::Tool { call_id, name, kind, summary, state, output, images, .. } if name == OBSERVE => {
                Some(Seen { call: call_id, kind: *kind, summary, state: *state, output, images })
            }
            ItemKind::Tool { .. }
            | ItemKind::User { .. }
            | ItemKind::Assistant { .. }
            | ItemKind::TurnSummary { .. }
            | ItemKind::Notice { .. }
            | ItemKind::Compaction { .. }
            | ItemKind::RunReport { .. } => None,
        })
    }

    fn observed(&self, window: &str) -> Option<Seen<'_>> {
        let mut rows = self
            .observes()
            .filter(|seen| seen.summary.strip_prefix(APP).and_then(|rest| rest.strip_prefix(": ")) == Some(window));
        let first = rows.next()?;
        Some(if first.state == ToolState::Succeeded {
            first
        } else {
            rows.find(|seen| seen.state == ToolState::Succeeded).unwrap_or(first)
        })
    }

    fn image(&self, call: &str) -> Option<&ToolImage> {
        match self.observes().find(|seen| seen.call == call)?.images {
            [image] => Some(image),
            _ => None,
        }
    }

    fn images(&self) -> usize {
        self.items
            .iter()
            .map(|item| match &item.kind {
                ItemKind::Tool { images, .. } => images.len(),
                ItemKind::User { .. }
                | ItemKind::Assistant { .. }
                | ItemKind::TurnSummary { .. }
                | ItemKind::Notice { .. }
                | ItemKind::Compaction { .. }
                | ItemKind::RunReport { .. } => 0,
            })
            .sum()
    }

    fn replied(&self) -> bool {
        matches!(self.items.last().map(|item| &item.kind), Some(ItemKind::Assistant { streaming: false, .. }))
    }

    fn answered(&self) -> bool {
        matches!(self.items.last().map(|item| &item.kind), Some(ItemKind::Assistant { streaming: false, .. }))
            && self.items.iter().any(|item| matches!(item.kind, ItemKind::TurnSummary { .. }))
    }
}

fn apply(watch: &mut Watch, update: Update) {
    match update {
        Update::Transcript { thread, op } if watch.thread.as_deref() == Some(thread.as_str()) => match op {
            TranscriptOp::Reset { items } => {
                if watch.images() > 0 {
                    watch.resets += 1;
                }
                watch.items = items;
                watch.synced = true;
            }
            TranscriptOp::Insert { index, item } => {
                let at = usize::try_from(index).unwrap_or(usize::MAX).min(watch.items.len());
                watch.items.insert(at, item);
            }
            TranscriptOp::Update { index, item } => {
                if let Some(slot) = usize::try_from(index).ok().and_then(|at| watch.items.get_mut(at)) {
                    *slot = item;
                }
            }
        },
        Update::MessageImage { request, mime_type, data } => watch.loaded = Some(Loaded { request, mime_type, data }),
        Update::RequestFailed { request, message } => watch.failed.push((request, message)),
        Update::RequestDone { request, .. } => watch.done.push(request),
        Update::Thread { thread, info } => {
            watch.access.insert(thread, info.computer);
        }
        Update::Usage { report, .. } => watch.usage = Some(report),
        Update::Connection { state } => watch.connection = Some(state),
        Update::Projects { projects } => watch.projects = projects.into_iter().map(|project| project.id).collect(),
        Update::ThreadStarted { draft, thread } => watch.started.push((draft, thread)),
        Update::Notice { level, text } => println!("     notice {level:?}: {text}"),
        Update::ComputerUse { thread, state } => {
            if let ComputerUse::Driving { call, screen, .. } = &state {
                if !watch.driven.contains(call) {
                    watch.driven.push(call.clone());
                }
                watch.shown_screens.entry(thread.clone()).or_default().push(screen.clone());
            }
            watch.computer.insert(thread, state);
            check_computer(watch);
        }
        Update::ComputerBar { thread } => watch.bars.push(thread),
        Update::ComputerSwitch { on } => watch.switch = Some(on),
        Update::Notification { thread, kind: NotificationKind::ComputerInUse, .. } => {
            *watch.in_use_notes.entry(thread).or_default() += 1;
        }
        Update::Threads { .. }
        | Update::ArchivedThreads { .. }
        | Update::ThreadSearch { .. }
        | Update::Transcript { .. }
        | Update::Queue { .. }
        | Update::ComposerText { .. }
        | Update::Suggestion { .. }
        | Update::Models { .. }
        | Update::DaemonDefault { .. }
        | Update::Commands { .. }
        | Update::Skills { .. }
        | Update::Subagents { .. }
        | Update::Notification { .. }
        | Update::GitStatus { .. }
        | Update::Branches { .. }
        | Update::Diff { .. }
        | Update::TurnUndone { .. }
        | Update::TurnDiff { .. }
        | Update::Files { .. }
        | Update::FileContent { .. }
        | Update::SearchResults { .. }
        | Update::PullRequests { .. }
        | Update::PullRequestDetail { .. }
        | Update::Devices { .. }
        | Update::TerminalOpened { .. }
        | Update::TerminalFrame { .. }
        | Update::TerminalText { .. }
        | Update::TerminalExited { .. }
        | Update::Local { .. }
        | Update::LocalDashboard { .. }
        | Update::Providers { .. }
        | Update::ProviderModels { .. }
        | Update::Settings { .. }
        | Update::Keybindings { .. }
        | Update::ProjectScripts { .. }
        | Update::ProjectSettings { .. }
        | Update::WorktreeSetup { .. }
        | Update::Daemon { .. }
        | Update::Kernel { .. } => {}
    }
}

fn running_card(items: &[Item]) -> Option<&str> {
    items.iter().rev().find_map(|item| match &item.kind {
        ItemKind::Tool { call_id, name, kind: ToolKind::Computer, state: ToolState::Running, .. }
            if name == OBSERVE || name == ACT =>
        {
            Some(call_id.as_str())
        }
        _ => None,
    })
}

fn newest_screen(items: &[Item]) -> Option<&ImageThumbnail> {
    let images = items.iter().rev().find_map(|item| match &item.kind {
        ItemKind::Tool {
            kind: ToolKind::Computer, state: ToolState::Succeeded | ToolState::Failed, images, ..
        } if !images.is_empty() => Some(images),
        _ => None,
    })?;
    match images.last()? {
        ToolImage::Shown { thumbnail } => Some(thumbnail),
        ToolImage::NotLoaded | ToolImage::Unreadable => None,
    }
}

fn judge(watch: &Watch, thread: &str) -> Result<bool, Violation> {
    let card = running_card(&watch.items);
    let (shown, screen) = match watch.computer.get(thread) {
        Some(ComputerUse::Driving { call, screen, .. }) => (Some(call.as_str()), screen.as_ref()),
        Some(ComputerUse::Idle) | None => (None, None),
    };
    if card != shown {
        return Err(Violation::Card { shown: shown.map(str::to_owned), card: card.map(str::to_owned) });
    }
    if shown.is_none() {
        return Ok(false);
    }
    let newest = newest_screen(&watch.items);
    if screen != newest {
        return Err(Violation::Screen {
            shown: screen.map(|shot| shot.data.len()),
            newest: newest.map(|shot| shot.data.len()),
        });
    }
    Ok(screen.is_some())
}

fn check_computer(watch: &mut Watch) {
    let Some(thread) = watch.thread.as_deref() else { return };
    if !watch.synced || watch.violation.is_some() {
        return;
    }
    match judge(watch, thread) {
        Ok(true) => watch.screens += 1,
        Ok(false) => {}
        Err(violation) => watch.violation = Some(violation),
    }
}

struct Session {
    studio: Arc<Studio>,
    signal: Arc<Signal>,
    watch: Watch,
}

impl Session {
    fn open(config: StudioConfig) -> anyhow::Result<Self> {
        let signal = Arc::new(Signal::default());
        let studio = Studio::new(config, Arc::clone(&signal) as Arc<dyn Waker>)?;
        let mut session = Self { studio, signal, watch: Watch::default() };
        session.pump("daemon connected", |watch| matches!(watch.connection, Some(Connection::Ready)))?;
        Ok(session)
    }

    fn pump(&mut self, step: &str, done: impl Fn(&Watch) -> bool) -> anyhow::Result<()> {
        let deadline = Instant::now() + STEP_TIMEOUT;
        loop {
            for update in self.studio.tick() {
                apply(&mut self.watch, update);
            }
            check_computer(&mut self.watch);
            if let Some(violation) = &self.watch.violation {
                bail!("{violation}");
            }
            if done(&self.watch) {
                println!("ok   {step}");
                return Ok(());
            }
            let Some(left) = deadline.checked_duration_since(Instant::now()) else {
                bail!("timed out waiting for: {step}");
            };
            self.signal.wait(left.min(Duration::from_millis(100)));
        }
    }

    fn settle(&mut self, wait: Duration) {
        let deadline = Instant::now() + wait;
        while let Some(left) = deadline.checked_duration_since(Instant::now()) {
            for update in self.studio.tick() {
                apply(&mut self.watch, update);
            }
            check_computer(&mut self.watch);
            self.signal.wait(left.min(Duration::from_millis(100)));
        }
    }

    fn observe(&mut self, draft: &str) -> anyhow::Result<String> {
        self.start(draft, PROMPT.to_owned(), Watch::answered)
    }

    fn start(&mut self, draft: &str, text: String, done: fn(&Watch) -> bool) -> anyhow::Result<String> {
        self.studio.start_thread(
            draft.to_owned(),
            self.watch.projects.first().cloned(),
            PromptDraft { text, images: Vec::new(), files: Vec::new() },
            real_model::thread_settings(WorktreeChoice::Local),
        );
        self.pump("thread started", |watch| thread_of(watch, draft).is_some())?;
        let thread = take_thread(&mut self.watch, draft).context("thread id")?;
        self.show(&thread);
        self.pump("the turn ended with a reply", done)?;
        Ok(thread)
    }

    fn show(&mut self, thread: &str) {
        self.watch.thread = Some(thread.to_owned());
        self.watch.items.clear();
        self.watch.synced = false;
        self.studio.select_thread(Some(thread.to_owned()));
    }

    fn load(&mut self, request: &str, thread: &str, call: &str, index: u32) -> anyhow::Result<()> {
        self.watch.loaded = None;
        self.studio.load_tool_image(request.to_owned(), thread.to_owned(), call.to_owned(), index);
        self.pump("the image request was answered", |watch| {
            watch.loaded.as_ref().is_some_and(|loaded| loaded.request == request)
                || watch.failed.iter().any(|(known, _)| known == request)
        })
    }

    fn load_none(&mut self, request: &str, thread: &str, call: &str, index: u32, case: &str) -> anyhow::Result<()> {
        self.load(request, thread, call, index)?;
        ensure!(self.watch.loaded.is_none(), "{case}: an image was returned");
        println!("ok   {case}: no image is returned");
        Ok(())
    }

    fn load_own(&mut self, request: &str, thread: &str, shot: &Shot) -> anyhow::Result<Vec<u8>> {
        self.load(request, thread, &shot.call, 0)?;
        if let Some((_, message)) = self.watch.failed.iter().find(|(known, _)| known == request) {
            bail!("the full screenshot of {} did not load: {message}", shot.window);
        }
        let loaded = self.watch.loaded.take().context("full image")?;
        ensure!(loaded.mime_type == "image/png", "the full image is {}, not a PNG", loaded.mime_type);
        let full = image::load_from_memory_with_format(&loaded.data, image::ImageFormat::Png)
            .context("the full image does not decode as a PNG")?;
        ensure!(
            full.width().max(full.height()) > THUMBNAIL_EDGE,
            "the {} window is too small ({}x{}) to tell a thumbnail from the full image",
            shot.window,
            full.width(),
            full.height()
        );
        ensure!(
            full.thumbnail(THUMBNAIL_EDGE, THUMBNAIL_EDGE).to_rgba8() == pixels(&shot.thumbnail)?,
            "the image loaded for the {} call is not the screenshot that call's thumbnail was made from",
            shot.window
        );
        println!(
            "ok   the {} call loads its own screenshot on demand: a {}x{} PNG of {} bytes",
            shot.window,
            full.width(),
            full.height(),
            loaded.data.len()
        );
        Ok(loaded.data)
    }
}

fn pixels(thumbnail: &ImageThumbnail) -> anyhow::Result<image::RgbaImage> {
    let small = image::load_from_memory(&thumbnail.data).context("the thumbnail does not decode")?;
    ensure!(
        (small.width(), small.height()) == (thumbnail.width, thumbnail.height)
            && thumbnail.width.max(thumbnail.height) == THUMBNAIL_EDGE,
        "the transcript carries a {}x{} image, not a {THUMBNAIL_EDGE}-pixel thumbnail",
        small.width(),
        small.height()
    );
    Ok(small.to_rgba8())
}

fn session_images(sessions: &Path) -> anyhow::Result<usize> {
    let mut count = 0;
    let mut pending = vec![sessions.to_path_buf()];
    while let Some(dir) = pending.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else { continue };
        for entry in entries {
            let path = entry?.path();
            if path.is_dir() {
                pending.push(path);
            } else {
                let needle = b"\"image/png\"";
                count += std::fs::read(&path)?.windows(needle.len()).filter(|window| window == needle).count();
            }
        }
    }
    Ok(count)
}

fn allow(agent_dir: &Path, apps: &[&str]) -> anyhow::Result<()> {
    write_computer(agent_dir, true, apps)
}

fn write_computer(agent_dir: &Path, enabled: bool, apps: &[&str]) -> anyhow::Result<()> {
    let path = agent_dir.join("settings.json");
    let read: AgentSettings<Option<IgnoredAny>> = serde_json::from_slice(&std::fs::read(&path)?)?;
    let settings = AgentSettings { rest: read.rest, computer: ComputerSettings { enabled, apps } };
    let mut file = std::fs::OpenOptions::new().write(true).truncate(true).mode(0o600).open(&path)?;
    file.write_all(&serde_json::to_vec(&settings)?)?;
    println!("     scratch settings.json: computer.enabled {enabled}, computer.apps {apps:?}");
    Ok(())
}

fn tool_offered(socket: &Path, thread: &str) -> anyhow::Result<ComputerAccess> {
    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build()?;
    runtime.block_on(async {
        let (client, _events) = DaemonClient::connect(socket).await?;
        let active = live_session(&client, thread).await?;
        let data = client
            .request_ok(DaemonCommand::GetToolDefinition {
                id: None,
                active_session_id: active,
                name: OBSERVE.to_owned(),
                rest: daemon::no_rest(),
            })
            .await?;
        client.close();
        let offered = Option::<ToolReply>::deserialize(&data)?.is_some_and(|reply| reply.offered);
        Ok(if offered { ComputerAccess::Offered } else { ComputerAccess::NotOffered })
    })
}

fn daemon_switch(socket: &Path, work: &Path) -> anyhow::Result<bool> {
    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build()?;
    runtime.block_on(async {
        let (client, _events) = DaemonClient::connect(socket).await?;
        let created = client
            .request_ok(DaemonCommand::Create {
                id: None,
                session_path: None,
                continue_recent: None,
                no_session: Some(true),
                name: None,
                config: Some(serde_json::to_value(CreateConfig { cwd: work })?),
                runtime_metadata: None,
                lifecycle: Some(DaemonSessionLifecycle::ClientOwned),
                env: None,
                launch_env: None,
                rest: daemon::no_rest(),
            })
            .await?;
        let active = Created::deserialize(&created).context("no session id")?.active_session_id;
        let data = client
            .request_ok(DaemonCommand::GetToolDefinition {
                id: None,
                active_session_id: active.clone(),
                name: OBSERVE.to_owned(),
                rest: daemon::no_rest(),
            })
            .await?;
        client.request_ok(DaemonCommand::Kill { id: None, active_session_id: active, rest: daemon::no_rest() }).await?;
        client.close();
        Ok(Option::<ToolReply>::deserialize(&data)?.is_some_and(|reply| reply.offered))
    })
}

fn computer_entry(agent_dir: &Path) -> anyhow::Result<Json> {
    let settings: AgentSettings<Json> = serde_json::from_slice(&std::fs::read(agent_dir.join("settings.json"))?)?;
    Ok(settings.computer)
}

fn flip(session: &mut Session, request: &str, on: bool) -> anyhow::Result<()> {
    session.studio.set_computer_use(request.to_owned(), on);
    session.pump("the switch was answered", |watch| {
        watch.done.iter().any(|known| known == request) || watch.failed.iter().any(|(known, _)| known == request)
    })?;
    if let Some((_, message)) = session.watch.failed.iter().find(|(known, _)| known == request) {
        bail!("turning computer use {on} failed: {message}");
    }
    ensure!(session.watch.switch == Some(on), "after turning it {on} the switch shows {:?}", session.watch.switch);
    Ok(())
}

fn switched(config: StudioConfig, socket: &Path, agent_dir: &Path, work: &Path) -> anyhow::Result<()> {
    write_computer(agent_dir, false, &[APP])?;
    let mut session = Session::open(config)?;
    let outcome = (|| {
        session.studio.add_project(work.to_string_lossy().into_owned());
        session.pump("project added", |watch| watch.projects.len() == 1)?;
        session.pump("the switch shows its state", |watch| watch.switch.is_some())?;
        ensure!(
            session.watch.switch == Some(false) && !daemon_switch(socket, work)?,
            "with computer use off in settings.json the switch shows {:?}",
            session.watch.switch
        );
        let before = session.start("draft-switch-off", "Reply with only the word ok.".to_owned(), Watch::replied)?;
        session.pump("the thread opened with computer use off reports its access", |watch| {
            watch.access.get(&before).is_some_and(|access| *access != ComputerAccess::Unknown)
        })?;
        let shown = session.watch.access.get(&before).copied().context("the thread reports no access")?;
        ensure!(
            shown == ComputerAccess::NotOffered && tool_offered(socket, &before)? == ComputerAccess::NotOffered,
            "with computer use off, the thread shows {shown:?}"
        );
        let settings = computer_entry(agent_dir)?;
        flip(&mut session, "switch-on", true)?;
        ensure!(daemon_switch(socket, work)?, "the switch showed on but a session opened now gets no computer tools");
        ensure!(computer_entry(agent_dir)? == settings, "the switch changed computer in settings.json");
        let cfg = std::fs::read_to_string(agent_dir.join("config.cfg")).context("read config.cfg")?;
        ensure!(
            cfg.lines().any(|line| line.trim() == "set computer.enabled true"),
            "after turning it on, config.cfg does not set computer.enabled true"
        );
        session.show(&before);
        session.settle(RUN_END);
        ensure!(
            session.watch.access.get(&before) == Some(&ComputerAccess::NotOffered)
                && tool_offered(socket, &before)? == ComputerAccess::NotOffered,
            "after turning it on, the thread opened before shows {:?}; it has no computer tools",
            session.watch.access.get(&before)
        );
        let after = session.start("draft-switch-on", observe_prompt(&WINDOWS[..1])?, Watch::answered)?;
        ensure!(
            session.watch.access.get(&after) == Some(&ComputerAccess::Offered)
                && tool_offered(socket, &after)? == ComputerAccess::Offered,
            "a thread opened after turning it on shows {:?}",
            session.watch.access.get(&after)
        );
        let observed = shown_shots(&session.watch.items).count();
        ensure!(
            observed > 0,
            "a thread opened after turning it on made no computer_observe call that shows a screenshot"
        );
        println!("ok   turning it on: the switch and a new session agree, settings.json untouched, the thread opened before stays without the tools, the one opened after has them and observes");
        flip(&mut session, "switch-off", false)?;
        ensure!(
            !daemon_switch(socket, work)?,
            "the switch showed off but a session opened now gets the computer tools"
        );
        session.pump("the open thread shows it can no longer use the computer", |watch| {
            watch.access.get(&after) == Some(&ComputerAccess::NotOffered)
        })?;
        let calls = session.watch.observes().count();
        session.studio.send(
            "send-off".to_owned(),
            after.clone(),
            PromptDraft { text: observe_prompt(&WINDOWS[..1])?, images: Vec::new(), files: Vec::new() },
            Delivery::Default,
        );
        session.pump("the turn after turning it off ended with a reply", |watch| {
            watch.observes().count() > calls && Watch::answered(watch)
        })?;
        ensure!(
            session.watch.observes().skip(calls).all(|seen| seen.state == ToolState::Failed),
            "after turning it off, a computer_observe call in the open thread was not refused"
        );
        ensure!(shown_shots(&session.watch.items).count() == observed, "after turning it off, a new screenshot shows");
        println!(
            "ok   turning it off: the switch and a new session agree, and the open thread that still lists the tools ({:?} by the daemon) shows NotOffered, as Eukhe refuses its call",
            tool_offered(socket, &after)?
        );
        flip(&mut session, "switch-on-again", true)?;
        ensure!(daemon_switch(socket, work)?, "turned on again, a session opened now gets no computer tools");
        Ok(())
    })();
    session.studio.shutdown();
    outcome
}

fn refused(config: StudioConfig, work: &Path, sessions: &Path) -> anyhow::Result<(String, String)> {
    let mut session = Session::open(config)?;
    let outcome = (|| {
        session.studio.add_project(work.to_string_lossy().into_owned());
        session.pump("project added", |watch| watch.projects.len() == 1)?;
        session.pump("the switch shows its state", |watch| watch.switch.is_some())?;
        ensure!(session.watch.switch == Some(true), "with computer use on in settings.json the switch shows off");
        let thread = session.observe("draft-refused")?;
        let seen = session.watch.observes().next().context("the model made no computer_observe call")?;
        println!("     refused call says: {}", seen.output.lines().next().unwrap_or_default());
        for seen in session.watch.observes() {
            ensure!(seen.kind == ToolKind::Computer, "computer_observe is shown as {:?}", seen.kind);
            ensure!(seen.state == ToolState::Failed, "observing an app that is not allowed ended {:?}", seen.state);
            ensure!(!seen.output.trim().is_empty(), "the refusal has no text");
        }
        let call = seen.call.to_owned();
        let notes = session.watch.in_use_notes.get(&thread).copied().unwrap_or(0);
        ensure!(
            notes == 0,
            "a run whose computer calls were all refused raised {notes} computer-in-use notification(s)"
        );
        ensure!(session.watch.images() == 0, "a refused call shows {} image(s)", session.watch.images());
        let stored = session_images(sessions)?;
        ensure!(stored == 0, "the session files hold {stored} image(s) after a refused call");
        session.load_none("image-refused", &thread, &call, 0, "a refused call")?;
        Ok((thread, call))
    })();
    session.studio.shutdown();
    outcome
}

fn allowed(config: StudioConfig, sessions: &Path, other: &(String, String)) -> anyhow::Result<(String, Vec<Shot>)> {
    let mut session = Session::open(config)?;
    let outcome = (|| {
        session.pump("project listed", |watch| watch.projects.len() == 1)?;
        let thread = session.observe("draft-allowed")?;
        session.settle(RUN_END);
        driving_followed(&session.watch, &thread)?;
        println!(
            "     the core sent the whole transcript again {} time(s) by {} s after the turn; the thumbnails must survive each",
            session.watch.resets,
            RUN_END.as_secs()
        );
        let mut shots = Vec::new();
        for window in WINDOWS {
            let seen = session
                .watch
                .observed(window)
                .with_context(|| format!("no computer_observe row names the {window} window"))?;
            ensure!(seen.kind == ToolKind::Computer, "computer_observe is shown as {:?}", seen.kind);
            ensure!(seen.state == ToolState::Succeeded, "observing {window} failed: {}", seen.output);
            ensure!(!seen.output.contains("[image]"), "the output still stands in for the image with text");
            let [ToolImage::Shown { thumbnail }] = seen.images else {
                let states: Vec<&str> = seen
                    .images
                    .iter()
                    .map(|image| match image {
                        ToolImage::Shown { .. } => "shown",
                        ToolImage::NotLoaded => "not loaded",
                        ToolImage::Unreadable => "unreadable",
                    })
                    .collect();
                bail!("the {window} row does not show exactly one thumbnail after the turn: {states:?}");
            };
            pixels(thumbnail)?;
            println!(
                "ok   {window} observed: a {}x{} thumbnail of {} bytes in the transcript",
                thumbnail.width,
                thumbnail.height,
                thumbnail.data.len()
            );
            shots.push(Shot { window, call: seen.call.to_owned(), thumbnail: thumbnail.clone() });
        }
        let [first, second] = shots.as_slice() else { bail!("expected one screenshot per test window") };
        ensure!(first.call != second.call, "both rows carry the same call id");
        ensure!(session_images(sessions)? > 0, "the session files hold no image: the refused check proves nothing");
        let one = session.load_own("image-live-1", &thread, first)?;
        let two = session.load_own("image-live-2", &thread, second)?;
        ensure!(one != two, "the two screenshots are the same bytes: loading each call's own image proves nothing");
        session.load_none("image-index", &thread, &first.call, 1, "an index past the call's one image")?;
        session.load_none("image-thread", &other.0, &first.call, 0, "a call id asked of another thread")?;
        session.load_none("image-call", &thread, &other.1, 0, "another thread's call id")?;
        session.studio.load_usage("usage-1".to_string(), UsagePeriod::Day);
        session.pump("usage report loaded", |watch| watch.usage.is_some())?;
        real_model::check_usage(session.watch.usage.as_ref().context("usage")?)?;
        Ok((thread, shots))
    })();
    session.studio.shutdown();
    outcome
}

fn reopened(config: StudioConfig, thread: &str, shots: &[Shot]) -> anyhow::Result<()> {
    let mut session = Session::open(config)?;
    let outcome = (|| {
        let [first, second] = shots else { bail!("expected one screenshot per test window") };
        session.show(thread);
        session.pump("reopened thread shows both observe calls", |watch| {
            shots.iter().all(|shot| watch.observes().any(|seen| seen.call == shot.call))
        })?;
        for shot in shots {
            ensure!(
                matches!(session.watch.image(&shot.call), Some(ToolImage::NotLoaded)),
                "after a reopen the {} screenshot is not marked as not loaded",
                shot.window
            );
        }
        println!("ok   reopened: the daemon left both screenshots out and both items say not loaded");
        session.load_own("image-reopened-2", thread, second)?;
        session.pump("the loaded item shows the thumbnail it had before the restart", |watch| {
            matches!(watch.image(&second.call), Some(ToolImage::Shown { thumbnail }) if *thumbnail == second.thumbnail)
        })?;
        ensure!(
            matches!(session.watch.image(&first.call), Some(ToolImage::NotLoaded)),
            "loading one call's screenshot changed the other call's row"
        );
        println!("ok   the other call's screenshot is still marked not loaded");
        session.load_own("image-reopened-1", thread, first)?;
        session.pump("the other item shows its own thumbnail after its load", |watch| {
            matches!(watch.image(&first.call), Some(ToolImage::Shown { thumbnail }) if *thumbnail == first.thumbnail)
        })
    })();
    session.studio.shutdown();
    outcome
}

fn driving_followed(watch: &Watch, thread: &str) -> anyhow::Result<()> {
    if let Some(violation) = &watch.violation {
        bail!("{violation}");
    }
    ensure!(!watch.driven.is_empty(), "no computer call was ever shown as using the computer");
    for call in &watch.driven {
        ensure!(
            watch.items.iter().any(
                |item| matches!(&item.kind, ItemKind::Tool { call_id, kind: ToolKind::Computer, .. } if call_id == call)
            ),
            "the thread was shown using the computer for {call}, which is no computer call of this thread"
        );
    }
    ensure!(
        matches!(watch.computer.get(thread), Some(ComputerUse::Idle)),
        "the run ended but the thread still shows computer use: {:?}",
        watch.computer.get(thread).map(|state| matches!(state, ComputerUse::Driving { .. }))
    );
    let notes = watch.in_use_notes.get(thread).copied().unwrap_or(0);
    ensure!(notes == 1, "one run that used the computer raised {notes} computer-in-use notification(s), not 1");
    println!(
        "ok   computer use was shown exactly while a computer call ran ({} call(s)), with one notification, and ended Idle",
        watch.driven.len()
    );
    Ok(())
}

fn capture() -> anyhow::Result<Vec<u8>> {
    let output = Command::new("xwd").args(["-silent", "-name", TYPING_TITLE]).output().context("run xwd")?;
    ensure!(output.status.success(), "xwd failed: {}", String::from_utf8_lossy(&output.stderr));
    Ok(output.stdout)
}

async fn live_session(client: &DaemonClient, thread: &str) -> anyhow::Result<String> {
    let roster = client.request_ok(DaemonCommand::RosterSubscribe { id: None, rest: daemon::no_rest() }).await?;
    Roster::deserialize(&roster)?
        .roster
        .iter()
        .filter_map(|entry| entry.summary.as_ref())
        .find(|summary| summary.session_id == Some(thread))
        .and_then(|summary| summary.active_session_id)
        .map(str::to_owned)
        .context("the daemon lists no live session for the thread")
}

fn daemon_streaming(socket: &Path, thread: &str) -> anyhow::Result<bool> {
    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build()?;
    runtime.block_on(async {
        let (client, _events) = DaemonClient::connect(socket).await?;
        let active = live_session(&client, thread).await?;
        let state = client
            .request_ok(DaemonCommand::GetState { id: None, active_session_id: active, rest: daemon::no_rest() })
            .await?;
        client.close();
        SessionState::deserialize(&state)?.is_streaming.context("the daemon state has no isStreaming")
    })
}

fn thread_of<'a>(watch: &'a Watch, draft: &str) -> Option<&'a str> {
    watch.started.iter().find(|(known, _)| known == draft).map(|(_, thread)| thread.as_str())
}

fn take_thread(watch: &mut Watch, draft: &str) -> Option<String> {
    let index = watch.started.iter().position(|(known, _)| known == draft)?;
    Some(watch.started.swap_remove(index).1)
}

fn observe_prompt(windows: &[&str]) -> Result<String, fmt::Error> {
    let mut prompt = String::new();
    write!(
        prompt,
        "Call the computer_observe tool exactly {} time(s), one after the other, and no other tool, with these arguments in this order: ",
        windows.len()
    )?;
    for (index, title) in windows.iter().enumerate() {
        if index > 0 {
            prompt.push_str(", then ");
        }
        write!(prompt, "{{\"window\": {{\"app\": \"{APP}\", \"title\": \"{title}\"}}}}")?;
    }
    prompt.push_str(". Whatever they return, do not retry; reply with only the word done.");
    Ok(prompt)
}

fn shown_shots(items: &[Item]) -> impl Iterator<Item = &ImageThumbnail> {
    items.iter().filter_map(|item| match &item.kind {
        ItemKind::Tool { name, state: ToolState::Succeeded, images, .. } if name == OBSERVE => {
            match images.as_slice() {
                [ToolImage::Shown { thumbnail }] => Some(thumbnail),
                _ => None,
            }
        }
        _ => None,
    })
}

fn typed_len(items: &[Item]) -> Option<usize> {
    items.iter().rev().find_map(|item| match &item.kind {
        ItemKind::Tool { name, state: ToolState::Running, arguments, .. } if name == ACT => {
            let arguments: ActArguments<'_> = serde_json::from_str(arguments).ok()?;
            Some(arguments.steps.iter().filter_map(|step| step.text.as_deref()).map(str::len).sum())
        }
        _ => None,
    })
}

fn driving(watch: &Watch, thread: &str) -> bool {
    matches!(watch.computer.get(thread), Some(ComputerUse::Driving { .. }))
}

fn other_thread(
    session: &mut Session,
    thread: &str,
    project: Option<String>,
    newest: &ImageThumbnail,
) -> anyhow::Result<String> {
    let other_draft = "draft-other";
    session.studio.start_thread(
        other_draft.to_owned(),
        project,
        PromptDraft { text: observe_prompt(&WINDOWS[1..])?, images: Vec::new(), files: Vec::new() },
        real_model::thread_settings(WorktreeChoice::Local),
    );
    session.pump("a second thread started while the first types", |watch| thread_of(watch, other_draft).is_some())?;
    let other = take_thread(&mut session.watch, other_draft).context("thread id")?;
    session.pump("the second thread used the computer and stopped", |watch| {
        watch.shown_screens.contains_key(&other) && matches!(watch.computer.get(&other), Some(ComputerUse::Idle))
    })?;
    ensure!(driving(&session.watch, thread), "computer_act ended before the second thread's call did: nothing to stop");
    ensure!(
        session.watch.shown_screens.get(&other).is_some_and(|shown| shown.iter().all(Option::is_none)),
        "the second thread, with no screenshot of its own yet, showed a latest screen while the first thread had two"
    );
    ensure!(
        session
            .watch
            .shown_screens
            .get(thread)
            .is_some_and(|shown| shown.iter().all(|shown| shown.as_ref() == Some(newest))),
        "while another thread observed, the typing thread showed a screen other than its own newest"
    );
    ensure!(
        session.watch.bars.iter().all(|bar| bar.as_deref() == Some(thread)),
        "while the selected thread drove the computer, the bar named {:?}",
        session.watch.bars
    );
    println!("ok   a second thread's computer call left the selected thread's bar and screen alone and showed no screen of its own");
    session.show(&other);
    session.pump("the second thread answered", Watch::answered)?;
    let mut theirs = shown_shots(&session.watch.items);
    ensure!(
        matches!((theirs.next(), theirs.next()), (Some(shot), None) if shot != newest),
        "the second thread does not show one screenshot of its own window"
    );
    ensure!(driving(&session.watch, thread), "computer_act ended before the second thread was opened: nothing to stop");
    ensure!(
        session.watch.bars.last().and_then(Option::as_deref) == Some(thread),
        "with an idle thread selected, the bar does not name the thread that drives: {:?}",
        session.watch.bars.last()
    );
    println!("ok   with the other thread selected, the bar names the thread that still drives the computer");
    Ok(other)
}

fn stop_typing(session: &mut Session, socket: &Path, thread: &str) -> anyhow::Result<()> {
    let first = capture()?;
    let deadline = Instant::now() + TYPING_SHOWS;
    loop {
        session.settle(Duration::from_millis(500));
        ensure!(
            driving(&session.watch, thread),
            "computer_act ended before the window showed any typing: nothing to stop"
        );
        if capture()? != first {
            break;
        }
        ensure!(Instant::now() < deadline, "the {TYPING_TITLE} window did not change while computer_act typed");
    }
    println!("ok   the {TYPING_TITLE} window changes while computer_act types");
    session.studio.abort(thread.to_owned());
    let stop = Instant::now();
    let deadline = stop + STOP_BOUND;
    loop {
        session.settle(Duration::from_millis(250));
        if let Some(violation) = &session.watch.violation {
            bail!("{violation}");
        }
        let idle = matches!(session.watch.computer.get(thread), Some(ComputerUse::Idle));
        if idle && running_card(&session.watch.items).is_none() && !daemon_streaming(socket, thread)? {
            break;
        }
        ensure!(
            Instant::now() < deadline,
            "Stop did not take the thread off the computer within {} s (shown idle: {idle})",
            STOP_BOUND.as_secs()
        );
    }
    println!(
            "ok   Stop took the thread off the computer in {:.1} s: Idle, no running computer card, the daemon not streaming",
            stop.elapsed().as_secs_f64()
        );
    ensure!(session.watch.bars.last() == Some(&None), "after Stop the bar still names {:?}", session.watch.bars.last());
    let before = capture()?;
    let mut last = capture()?;
    let mut changed = None;
    let mut still_since = Instant::now();
    while still_since.elapsed() < STILL && stop.elapsed() < STOP_BOUND * 3 {
        session.settle(Duration::from_millis(250));
        let frame = capture()?;
        if frame != last {
            changed = Some(stop.elapsed());
            still_since = Instant::now();
            last = frame;
        }
    }
    if last != before || changed.is_some() {
        let frames = PathBuf::from(std::env::var_os("LOCAL_STUDIO_DATA_DIR").context("data dir")?);
        std::fs::write(frames.join("before.xwd"), &before)?;
        std::fs::write(frames.join("last.xwd"), &last)?;
        bail!(
            "the {TYPING_TITLE} window kept changing after Stop, last {:.1} s after it (frames in {})",
            changed.unwrap_or_default().as_secs_f64(),
            frames.display()
        );
    }
    println!("ok   the {TYPING_TITLE} window stays still for {} s after Stop", STILL.as_secs());
    Ok(())
}

fn stopped(config: StudioConfig, socket: &Path, gtk: &Path) -> anyhow::Result<()> {
    let _app = App::start(gtk, &[TYPING_WINDOW])?;
    std::thread::sleep(APP_START);
    let mut session = Session::open(config)?;
    let outcome = (|| {
        session.pump("project listed", |watch| watch.projects.len() == 1)?;
        let project = session.watch.projects.first().cloned();
        let draft = "draft-stopped";
        session.studio.start_thread(
            draft.to_owned(),
            project.clone(),
            PromptDraft { text: observe_prompt(&[TYPING_TITLE, WINDOWS[0]])?, images: Vec::new(), files: Vec::new() },
            real_model::thread_settings(WorktreeChoice::Local),
        );
        session.pump("thread started", |watch| thread_of(watch, draft).is_some())?;
        let thread = take_thread(&mut session.watch, draft).context("thread id")?;
        session.show(&thread);
        session.pump("the observe turn ended with a reply", Watch::answered)?;
        let shots: Vec<&ImageThumbnail> = shown_shots(&session.watch.items).collect();
        let (Some(&oldest), Some(&newest)) = (shots.first(), shots.last()) else {
            bail!("the observe turn shows no screenshot");
        };
        ensure!(
            shots.len() >= 2 && oldest != newest,
            "the observe turn shows {} distinct screenshot(s), so newest and oldest cannot be told apart",
            if shots.len() >= 2 && oldest != newest { 2 } else { 1 }
        );
        let newest = newest.clone();
        let oldest = oldest.clone();
        let text: String = "0123456789".repeat(TYPED / 10);
        let act = format!("Call the computer_act tool exactly once and no other tool, with the arguments {{\"window\": {{\"app\": \"{APP}\", \"title\": \"{TYPING_TITLE}\"}}, \"steps\": [{{\"type\": \"type\", \"text\": \"{text}\"}}], \"observe_after\": false}}. Copy the text exactly. Whatever it returns, do not retry; reply with only the word done.");
        session.watch.shown_screens.clear();
        session.watch.bars.clear();
        session.studio.send(
            "send-act".to_owned(),
            thread.clone(),
            PromptDraft { text: act, images: Vec::new(), files: Vec::new() },
            Delivery::Default,
        );
        session.pump("the computer_act call runs and the thread shows computer use", |watch| {
            let running = watch.items.iter().rev().find_map(|item| match &item.kind {
                ItemKind::Tool { call_id, name, state: ToolState::Running, .. } if name == ACT => Some(call_id.as_str()),
                _ => None,
            });
            matches!((running, watch.computer.get(&thread)), (Some(card), Some(ComputerUse::Driving { call, .. })) if call == card)
        })?;
        let typed = typed_len(&session.watch.items).unwrap_or(0);
        ensure!(
            typed >= MIN_TYPED,
            "precondition, not the app: the model typed {typed} characters, under {MIN_TYPED}, too few to stop mid-way; run again"
        );
        let Some(ComputerUse::Driving { screen: Some(screen), .. }) = session.watch.computer.get(&thread) else {
            bail!("the driving state carries no latest screen");
        };
        ensure!(*screen != oldest, "while typing, the thread shows its oldest screenshot, not its newest");
        ensure!(*screen == newest, "while typing, the latest screen is not the thread's own newest screenshot");
        println!(
            "ok   while typing ({typed} characters), the thread shows computer use with its own newest screenshot"
        );

        let other = other_thread(&mut session, &thread, project, &newest)?;
        session.show(&thread);
        session
            .pump("the typing thread is shown again", |watch| watch.synced && running_card(&watch.items).is_some())?;
        stop_typing(&mut session, socket, &thread)?;
        let notes = session.watch.in_use_notes.get(&thread).copied().unwrap_or(0);
        ensure!(notes == 2, "two runs that used the computer raised {notes} computer-in-use notification(s), not 2");
        let notes = session.watch.in_use_notes.get(&other).copied().unwrap_or(0);
        ensure!(notes == 1, "the second thread's run raised {notes} computer-in-use notification(s), not 1");
        Ok(())
    })();
    session.studio.shutdown();
    outcome
}

fn main() -> anyhow::Result<()> {
    let usage = "usage: computer_smoke <eukhe> <scratch dir> (inside an X11 session with a D-Bus session bus)";
    let mut args = std::env::args_os().skip(1);
    let daemon = PathBuf::from(args.next().context(usage)?);
    let root = PathBuf::from(args.next().context(usage)?);
    ensure!(std::env::var_os("DISPLAY").is_some_and(|display| !display.is_empty()), "DISPLAY is not set. {usage}");
    let agent_dir = root.join("agent");
    let sessions = agent_dir.join("sessions");
    let work = root.join("work");
    std::fs::create_dir_all(&work)?;
    let _credentials = real_model::install(&agent_dir)?;
    std::env::set_var("LOCAL_STUDIO_DATA_DIR", root.join("data"));
    std::env::set_var("EUKHE_CODING_AGENT_DIR", &agent_dir);
    let gtk = root.join("config");
    std::fs::create_dir_all(gtk.join("gtk-4.0"))?;
    std::fs::write(
        gtk.join("gtk-4.0/settings.ini"),
        "[Settings]\ngtk-cursor-blink=false\ngtk-overlay-scrolling=false\n",
    )?;
    let mut apps = [App::start(&gtk, &[])?, App::start(&gtk, &[SECOND_WINDOW])?];
    std::thread::sleep(APP_START);
    for app in &mut apps {
        ensure!(app.0.try_wait()?.is_none(), "{APP} exited before the check began");
        println!("     test app {APP} running (pid {})", app.0.id());
    }
    let socket = root.join("d.sock");
    let config = || StudioConfig {
        socket_path: Some(socket.to_string_lossy().into_owned()),
        session_dir: Some(sessions.to_string_lossy().into_owned()),
        data_dir: None,
        controller_main: None,
        launch: Some(DaemonLaunch { program: daemon.to_string_lossy().into_owned() }),
    };
    let outcome = (|| {
        allow(&agent_dir, &[])?;
        let other = refused(config(), &work, &sessions)?;
        allow(&agent_dir, &[APP])?;
        let (thread, shots) = allowed(config(), &sessions, &other)?;
        reopened(config(), &thread, &shots)?;
        switched(config(), &socket, &agent_dir, &work)?;
        stopped(config(), &socket, &gtk)
    })();
    let stopped = stop_daemon(&socket);
    outcome?;
    stopped?;
    println!("PASS computer smoke");
    Ok(())
}
