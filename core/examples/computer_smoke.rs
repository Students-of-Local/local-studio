use std::collections::HashMap;
use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::time::{Duration, Instant};

use anyhow::{bail, ensure, Context};
use eukhe_client::daemon_client::DaemonClient;
use eukhe_types::daemon::DaemonCommand;
use local_studio_core::{
    ComputerAccess, ComputerUse, Connection, DaemonLaunch, Delivery, ImageThumbnail, Item, ItemKind, NotificationKind,
    PromptDraft, Studio, StudioConfig, ToolImage, ToolKind, ToolState, TranscriptOp, Update, UsagePeriod, UsageReport,
    Waker, WorktreeChoice,
};
use serde_json::{json, Map, Value};

#[path = "support/real_model.rs"]
mod real_model;

const STEP_TIMEOUT: Duration = Duration::from_secs(180);
const APP: &str = "gtk4-demo";
const SECOND_WINDOW: &str = "--run=aspect_frame";
const WINDOWS: [&str; 2] = ["GTK Demo", "Aspect Frame"];
const APP_START: Duration = Duration::from_secs(8);
const RUN_END: Duration = Duration::from_secs(4);
const OBSERVE: &str = "computer_observe";
const THUMBNAIL_EDGE: u32 = 512;
const TYPING_WINDOW: &str = "--run=textundo";
const TYPING_TITLE: &str = "Undo and Redo";
const TYPED: usize = 1500;
const STOP_BOUND: Duration = Duration::from_secs(20);
const TYPING_SHOWS: Duration = Duration::from_secs(10);
const STILL: Duration = Duration::from_secs(3);
const PROMPT: &str = "Call the computer_observe tool exactly twice and no other tool: first with the arguments {\"window\": {\"app\": \"gtk4-demo\", \"title\": \"GTK Demo\"}}, then with {\"window\": {\"app\": \"gtk4-demo\", \"title\": \"Aspect Frame\"}}. Whatever they return, do not retry; reply with only the word done.";

#[derive(Default)]
struct Signal {
    pending: Mutex<bool>,
    ready: Condvar,
}

impl Waker for Signal {
    fn wake(&self) {
        *self.pending.lock().unwrap_or_else(PoisonError::into_inner) = true;
        self.ready.notify_one();
    }
}

impl Signal {
    fn wait(&self, timeout: Duration) {
        let pending = self.pending.lock().unwrap_or_else(PoisonError::into_inner);
        let (mut pending, _) = self
            .ready
            .wait_timeout_while(pending, timeout, |pending| !*pending)
            .unwrap_or_else(PoisonError::into_inner);
        *pending = false;
    }
}

struct App(Child);

impl App {
    fn start(args: &[&str]) -> anyhow::Result<Self> {
        let child = Command::new(APP)
            .args(args)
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
    violation: Option<String>,
    access: HashMap<String, ComputerAccess>,
    done: Vec<String>,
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
    fn observes(&self) -> Vec<Seen<'_>> {
        self.items
            .iter()
            .filter_map(|item| match &item.kind {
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
            .collect()
    }

    fn observed(&self, window: &str) -> Option<Seen<'_>> {
        let summary = format!("{APP}: {window}");
        let mut rows = self.observes().into_iter().filter(|seen| seen.summary == summary);
        let first = rows.next()?;
        Some(if first.state == ToolState::Succeeded {
            first
        } else {
            rows.find(|seen| seen.state == ToolState::Succeeded).unwrap_or(first)
        })
    }

    fn image(&self, call: &str) -> Option<&ToolImage> {
        match self.observes().into_iter().find(|seen| seen.call == call)?.images {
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
            if let ComputerUse::Driving { call, .. } = &state {
                if !watch.driven.contains(call) {
                    watch.driven.push(call.clone());
                }
            }
            watch.computer.insert(thread, state);
        }
        Update::Notification { thread, kind: NotificationKind::ComputerInUse, .. } => {
            *watch.in_use_notes.entry(thread).or_default() += 1;
        }
        Update::Threads { .. }
        | Update::ArchivedThreads { .. }
        | Update::ThreadSearch { .. }
        | Update::Transcript { .. }
        | Update::Queue { .. }
        | Update::ComposerText { .. }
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
        ItemKind::Tool {
            call_id, kind: ToolKind::Computer, state: ToolState::Pending | ToolState::Running, ..
        } => Some(call_id.as_str()),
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

fn check_computer(watch: &mut Watch) {
    let Some(thread) = watch.thread.clone() else { return };
    if !watch.synced || watch.violation.is_some() {
        return;
    }
    let card = running_card(&watch.items);
    let (shown, screen) = match watch.computer.get(&thread) {
        Some(ComputerUse::Driving { call, screen, .. }) => (Some(call.as_str()), screen.as_ref()),
        Some(ComputerUse::Idle) | None => (None, None),
    };
    if card != shown {
        watch.violation =
            Some(format!("the thread shows computer use {shown:?} while its running computer card is {card:?}"));
        return;
    }
    if shown.is_none() {
        return;
    }
    let newest = newest_screen(&watch.items);
    if screen != newest {
        watch.violation = Some(format!(
            "while driving, the latest screen is {} but the newest finished computer call shows {}",
            screen.map_or("none".to_string(), |shot| format!("{} bytes", shot.data.len())),
            newest.map_or("none".to_string(), |shot| format!("{} bytes", shot.data.len()))
        ));
        return;
    }
    if screen.is_some() {
        watch.screens += 1;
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
        self.studio.start_thread(
            draft.to_string(),
            self.watch.projects.first().cloned(),
            PromptDraft { text: PROMPT.to_string(), images: Vec::new(), files: Vec::new() },
            real_model::thread_settings(WorktreeChoice::Local),
        );
        self.pump("thread started", |watch| watch.started.iter().any(|(known, _)| known == draft))?;
        let thread = self
            .watch
            .started
            .iter()
            .find(|(known, _)| known == draft)
            .map(|(_, thread)| thread.clone())
            .context("thread id")?;
        self.show(&thread);
        self.pump("the turn ended with a reply", Watch::answered)?;
        Ok(thread)
    }

    fn start(&mut self, draft: &str, text: &str) -> anyhow::Result<String> {
        self.studio.start_thread(
            draft.to_string(),
            self.watch.projects.first().cloned(),
            PromptDraft { text: text.to_string(), images: Vec::new(), files: Vec::new() },
            real_model::thread_settings(WorktreeChoice::Local),
        );
        self.pump("thread started", |watch| watch.started.iter().any(|(known, _)| known == draft))?;
        let thread = self
            .watch
            .started
            .iter()
            .find(|(known, _)| known == draft)
            .map(|(_, thread)| thread.clone())
            .context("thread id")?;
        self.show(&thread);
        self.pump("the turn ended with a reply", Watch::answered)?;
        Ok(thread)
    }

    fn show(&mut self, thread: &str) {
        self.watch.thread = Some(thread.to_string());
        self.watch.items.clear();
        self.watch.synced = false;
        self.studio.select_thread(Some(thread.to_string()));
    }

    fn load(&mut self, request: &str, thread: &str, call: &str, index: u32) -> anyhow::Result<()> {
        self.watch.loaded = None;
        self.studio.load_tool_image(request.to_string(), thread.to_string(), call.to_string(), index);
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
                count += String::from_utf8_lossy(&std::fs::read(&path)?).matches("\"image/png\"").count();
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
    let mut settings: Value = serde_json::from_slice(&std::fs::read(&path)?)?;
    settings
        .as_object_mut()
        .context("settings.json is not an object")?
        .insert("computer".to_string(), json!({ "enabled": enabled, "apps": apps }));
    let mut file = std::fs::OpenOptions::new().write(true).truncate(true).mode(0o600).open(&path)?;
    file.write_all(serde_json::to_string(&settings)?.as_bytes())?;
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
                name: OBSERVE.to_string(),
                rest: Map::default(),
            })
            .await?;
        client.close();
        Ok(if data.get("toolDefinition").is_some() { ComputerAccess::Offered } else { ComputerAccess::NotOffered })
    })
}

fn switched(config: StudioConfig, socket: &Path, agent_dir: &Path, work: &Path) -> anyhow::Result<()> {
    write_computer(agent_dir, false, &[APP])?;
    let settings = std::fs::read(agent_dir.join("settings.json"))?;
    let mut session = Session::open(config)?;
    let outcome = (|| {
        session.studio.add_project(work.to_string_lossy().into_owned());
        session.pump("project added", |watch| watch.projects.len() == 1)?;
        let before = session.start("draft-switch-off", "Reply with only the word ok.")?;
        session.pump("the thread opened with computer use off reports its access", |watch| {
            watch.access.get(&before).is_some_and(|access| *access != ComputerAccess::Unknown)
        })?;
        let shown = session.watch.access[&before];
        ensure!(
            shown == ComputerAccess::NotOffered && tool_offered(socket, &before)? == ComputerAccess::NotOffered,
            "with computer use off, the thread shows {shown:?}"
        );
        session.studio.set_computer_use("switch-on".to_string(), true);
        session.pump("the switch was answered", |watch| {
            watch.done.iter().any(|known| known == "switch-on")
                || watch.failed.iter().any(|(known, _)| known == "switch-on")
        })?;
        if let Some((_, message)) = session.watch.failed.iter().find(|(known, _)| known == "switch-on") {
            bail!("turning computer use on failed: {message}");
        }
        let cfg = std::fs::read_to_string(agent_dir.join("config.cfg")).context("read config.cfg")?;
        ensure!(cfg.contains("computer.enabled"), "the switch left no computer.enabled line in config.cfg");
        ensure!(std::fs::read(agent_dir.join("settings.json"))? == settings, "the switch rewrote settings.json");
        session.show(&before);
        session.settle(RUN_END);
        let daemon = tool_offered(socket, &before)?;
        ensure!(
            session.watch.access.get(&before) == Some(&daemon),
            "after the switch the earlier thread shows {:?} while the daemon says {daemon:?}",
            session.watch.access.get(&before)
        );
        let after = session.start("draft-switch-on", &format!("Call the computer_observe tool exactly once and no other tool, with the arguments {{\"window\": {{\"app\": \"{APP}\", \"title\": \"{}\"}}}}. Whatever it returns, do not retry; reply with only the word done.", WINDOWS[0]))?;
        ensure!(
            session.watch.access.get(&after) == Some(&ComputerAccess::Offered)
                && tool_offered(socket, &after)? == ComputerAccess::Offered,
            "a thread opened after the switch shows {:?}",
            session.watch.access.get(&after)
        );
        ensure!(
            newest_screen(&session.watch.items).is_some(),
            "a thread opened after the switch made no computer_observe call that shows a screenshot"
        );
        println!(
            "ok   the switch wrote config.cfg only; the thread opened before shows {daemon:?} like the daemon, the one opened after is offered the tools and observes"
        );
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
        let thread = session.observe("draft-refused")?;
        let calls = session.watch.observes();
        let seen = calls.first().context("the model made no computer_observe call")?;
        println!("     refused call says: {}", seen.output.lines().next().unwrap_or_default());
        for seen in &calls {
            ensure!(seen.kind == ToolKind::Computer, "computer_observe is shown as {:?}", seen.kind);
            ensure!(seen.state == ToolState::Failed, "observing an app that is not allowed ended {:?}", seen.state);
            ensure!(!seen.output.trim().is_empty(), "the refusal has no text");
        }
        let call = seen.call.to_string();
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
            shots.push(Shot { window, call: seen.call.to_string(), thumbnail: thumbnail.clone() });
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
            shots.iter().all(|shot| watch.observes().iter().any(|seen| seen.call == shot.call))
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
    let roster = client.request_ok(DaemonCommand::RosterSubscribe { id: None, rest: Map::default() }).await?;
    roster
        .get("roster")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|entry| entry.get("summary"))
        .find(|summary| summary.get("sessionId").and_then(Value::as_str) == Some(thread))
        .and_then(|summary| summary.get("activeSessionId"))
        .and_then(Value::as_str)
        .map(str::to_string)
        .context("the daemon lists no live session for the thread")
}

fn daemon_streaming(socket: &Path, thread: &str) -> anyhow::Result<bool> {
    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build()?;
    runtime.block_on(async {
        let (client, _events) = DaemonClient::connect(socket).await?;
        let active = live_session(&client, thread).await?;
        let state = client
            .request_ok(DaemonCommand::GetState { id: None, active_session_id: active, rest: Map::default() })
            .await?;
        client.close();
        state.get("isStreaming").and_then(Value::as_bool).context("the daemon state has no isStreaming")
    })
}

fn stopped(config: StudioConfig, socket: &Path) -> anyhow::Result<()> {
    let _app = App::start(&[TYPING_WINDOW])?;
    std::thread::sleep(APP_START);
    let mut session = Session::open(config)?;
    let outcome = (|| {
        session.pump("project listed", |watch| watch.projects.len() == 1)?;
        let look = format!("Call the computer_observe tool exactly once and no other tool, with the arguments {{\"window\": {{\"app\": \"{APP}\", \"title\": \"{TYPING_TITLE}\"}}}}. Whatever it returns, do not retry; reply with only the word done.");
        let draft = "draft-stopped";
        session.studio.start_thread(
            draft.to_string(),
            session.watch.projects.first().cloned(),
            PromptDraft { text: look, images: Vec::new(), files: Vec::new() },
            real_model::thread_settings(WorktreeChoice::Local),
        );
        session.pump("thread started", |watch| watch.started.iter().any(|(known, _)| known == draft))?;
        let thread = session
            .watch
            .started
            .iter()
            .find(|(known, _)| known == draft)
            .map(|(_, thread)| thread.clone())
            .context("thread id")?;
        session.show(&thread);
        session.pump("the observe turn ended with a reply", Watch::answered)?;
        let looked = newest_screen(&session.watch.items).cloned().context("the observe call shows no screenshot")?;
        let text: String = "0123456789".repeat(TYPED / 10);
        let act = format!("Call the computer_act tool exactly once and no other tool, with the arguments {{\"window\": {{\"app\": \"{APP}\", \"title\": \"{TYPING_TITLE}\"}}, \"steps\": [{{\"type\": \"type\", \"text\": \"{text}\"}}], \"observe_after\": false}}. Copy the text exactly. Whatever it returns, do not retry; reply with only the word done.");
        let screens = session.watch.screens;
        session.studio.send(
            "send-act".to_string(),
            thread.clone(),
            PromptDraft { text: act, images: Vec::new(), files: Vec::new() },
            Delivery::Default,
        );
        session.pump("the computer_act call runs and the thread shows computer use", |watch| {
            let running = watch.items.iter().rev().find_map(|item| match &item.kind {
                ItemKind::Tool { call_id, name, state: ToolState::Running, .. } if name == "computer_act" => {
                    Some(call_id.as_str())
                }
                _ => None,
            });
            matches!((running, watch.computer.get(&thread)), (Some(card), Some(ComputerUse::Driving { call, .. })) if call == card)
        })?;
        ensure!(
            session.watch.screens > screens,
            "while computer_act ran, the latest screen was never the observe call's screenshot"
        );
        let Some(ComputerUse::Driving { screen: Some(screen), .. }) = session.watch.computer.get(&thread) else {
            bail!("the driving state carries no latest screen");
        };
        ensure!(*screen == looked, "the latest screen is not the thread's own observe screenshot");
        println!("ok   while typing, the thread shows computer use with its own newest screenshot");
        let first = capture()?;
        let deadline = Instant::now() + TYPING_SHOWS;
        loop {
            session.settle(Duration::from_millis(500));
            ensure!(
                matches!(session.watch.computer.get(&thread), Some(ComputerUse::Driving { .. })),
                "computer_act ended before the window showed any typing: nothing to stop"
            );
            if capture()? != first {
                break;
            }
            ensure!(Instant::now() < deadline, "the {TYPING_TITLE} window did not change while computer_act typed");
        }
        println!("ok   the {TYPING_TITLE} window changes while computer_act types");
        session.studio.abort(thread.clone());
        let stop = Instant::now();
        let deadline = stop + STOP_BOUND;
        loop {
            session.settle(Duration::from_millis(250));
            if let Some(violation) = &session.watch.violation {
                bail!("{violation}");
            }
            let idle = matches!(session.watch.computer.get(&thread), Some(ComputerUse::Idle));
            if idle && running_card(&session.watch.items).is_none() && !daemon_streaming(socket, &thread)? {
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
        let before = capture()?;
        session.settle(STILL);
        ensure!(capture()? == before, "the {TYPING_TITLE} window kept changing after Stop");
        println!("ok   the {TYPING_TITLE} window stays still for {} s after Stop", STILL.as_secs());
        let notes = session.watch.in_use_notes.get(&thread).copied().unwrap_or(0);
        ensure!(notes == 2, "two runs that used the computer raised {notes} computer-in-use notification(s), not 2");
        Ok(())
    })();
    session.studio.shutdown();
    outcome
}

fn stop_daemon(socket: &Path) -> anyhow::Result<()> {
    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build()?;
    runtime.block_on(async {
        let (client, _events) = DaemonClient::connect(socket).await?;
        client
            .request_ok(DaemonCommand::Shutdown { id: None, force: Some(true), if_idle: None, rest: Map::default() })
            .await?;
        println!("ok   daemon stopped");
        anyhow::Ok(())
    })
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
    let mut apps = [App::start(&[])?, App::start(&[SECOND_WINDOW])?];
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
        stopped(config(), &socket)?;
        switched(config(), &socket, &agent_dir, &work)
    })();
    let stopped = stop_daemon(&socket);
    outcome?;
    stopped?;
    println!("PASS computer smoke");
    Ok(())
}
