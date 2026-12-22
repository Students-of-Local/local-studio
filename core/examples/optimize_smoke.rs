use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{bail, ensure, Context};
use local_studio_core::{
    Connection, Item, ItemKind, LocalEngineState, LocalSnapshot, ModelKey, OptimizeGoal, OptimizeTarget, SkillEntry,
    Studio, StudioConfig, ThreadRow, ThreadStatus, TranscriptOp, Update, UsagePeriod, UsageReport, Waker,
};
use serde::{Deserialize, Serialize};

#[path = "support/daemon.rs"]
mod daemon;
#[path = "support/real_model.rs"]
#[expect(dead_code, reason = "the optimizer starts its own thread")]
mod real_model;

use daemon::{stop_daemon, Signal};

const CONTROLLER_PORT: u16 = 18091;
const STEP: Duration = Duration::from_secs(120);
const STOP: Duration = Duration::from_secs(20);
const MODEL: &str = "stub-optimize-model";

#[derive(Serialize)]
struct ModelEntry<'a> {
    id: &'a str,
    object: &'static str,
}

#[derive(Serialize)]
struct ModelList<'a> {
    object: &'static str,
    data: [ModelEntry<'a>; 1],
}

#[derive(Serialize)]
struct Registry<'a> {
    url: &'static str,
    dir: &'a Path,
    #[serde(rename = "ref")]
    reference: &'static str,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ControllerConfig<'a> {
    name: &'static str,
    fleet_key: &'a str,
    exclude_ports: &'a [u16],
    registry: Registry<'a>,
    models_dir: &'a Path,
}

struct Stub {
    port: u16,
    alive: Arc<AtomicBool>,
    worker: Option<thread::JoinHandle<()>>,
}

fn serve(mut stream: TcpStream) -> anyhow::Result<()> {
    let mut request = Vec::new();
    let mut buffer = [0_u8; 1024];
    while !request.windows(4).any(|window| window == b"\r\n\r\n") {
        let read = stream.read(&mut buffer)?;
        let Some(chunk) = buffer.get(..read).filter(|chunk| !chunk.is_empty()) else { return Ok(()) };
        request.extend_from_slice(chunk);
    }
    let models = request.split(|&byte| byte == b' ').nth(1).is_some_and(|path| path.ends_with(b"/models"));
    let (status, body) = if models {
        (
            "200 OK",
            serde_json::to_vec(&ModelList { object: "list", data: [ModelEntry { id: MODEL, object: "model" }] })?,
        )
    } else {
        ("404 Not Found", br#"{"error":"not found"}"#.to_vec())
    };
    write!(
        stream,
        "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    )?;
    stream.write_all(&body)?;
    Ok(())
}

impl Stub {
    fn start() -> anyhow::Result<Self> {
        let listener = TcpListener::bind(("127.0.0.1", 0))?;
        listener.set_nonblocking(true)?;
        let port = listener.local_addr()?.port();
        let alive = Arc::new(AtomicBool::new(true));
        let worker_alive = Arc::clone(&alive);
        let worker = thread::spawn(move || {
            while worker_alive.load(Ordering::SeqCst) {
                match listener.accept() {
                    Ok((stream, _)) => {
                        let _ = stream.set_nonblocking(false);
                        thread::spawn(move || {
                            let _ = serve(stream);
                        });
                    }
                    Err(_) => thread::sleep(Duration::from_millis(25)),
                }
            }
        });
        Ok(Self { port, alive, worker: Some(worker) })
    }

    fn answers(&self) -> anyhow::Result<bool> {
        let mut stream = TcpStream::connect(("127.0.0.1", self.port))?;
        stream.set_read_timeout(Some(Duration::from_secs(10)))?;
        stream.write_all(b"GET /v1/models HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n")?;
        let mut answer = String::new();
        stream.read_to_string(&mut answer)?;
        Ok(answer.starts_with("HTTP/1.1 200") && answer.contains(MODEL))
    }

    fn stop(&mut self) {
        self.alive.store(false, Ordering::SeqCst);
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

#[derive(Default)]
struct Watch {
    connection: Option<Connection>,
    threads: Vec<ThreadRow>,
    bundled: Option<bool>,
    local: Option<LocalSnapshot>,
    done: BTreeMap<String, String>,
    failed: BTreeMap<String, String>,
    usage: Option<UsageReport>,
    transcripts: BTreeMap<String, Vec<Item>>,
    skills: BTreeMap<String, Vec<SkillEntry>>,
}

impl Watch {
    fn row(&self, thread: &str) -> Option<&ThreadRow> {
        self.threads.iter().find(|row| row.id == thread)
    }
}

fn apply(watch: &mut Watch, update: Update) {
    match update {
        Update::Connection { state } => watch.connection = Some(state),
        Update::Threads { threads } => watch.threads = threads,
        Update::Optimizer { bundled } => watch.bundled = Some(bundled),
        Update::Local { snapshot, .. } => watch.local = Some(snapshot),
        Update::RequestDone { request, message } => {
            watch.done.insert(request, message);
        }
        Update::RequestFailed { request, message } => {
            watch.failed.insert(request, message);
        }
        Update::Usage { report, .. } => watch.usage = Some(report),
        Update::Notice { level, text } => println!("     notice {level:?}: {text}"),
        Update::Transcript { thread, op: TranscriptOp::Reset { items } } => {
            watch.transcripts.insert(thread, items);
        }
        Update::Transcript { thread, op: TranscriptOp::Insert { index, item } } => {
            let items = watch.transcripts.entry(thread).or_default();
            let at = usize::try_from(index).map_or(items.len(), |index| index.min(items.len()));
            items.insert(at, item);
        }
        Update::Transcript { thread, op: TranscriptOp::Update { index, item } } => {
            let items = watch.transcripts.entry(thread).or_default();
            match usize::try_from(index).ok().and_then(|index| items.get_mut(index)) {
                Some(slot) => *slot = item,
                None => items.push(item),
            }
        }
        Update::Skills { request, skills } => {
            watch.skills.insert(request, skills);
        }
        Update::Thread { .. }
        | Update::ArchivedThreads { .. }
        | Update::ThreadSearch { .. }
        | Update::Queue { .. }
        | Update::ComposerText { .. }
        | Update::Suggestion { .. }
        | Update::Models { .. }
        | Update::DaemonDefault { .. }
        | Update::Commands { .. }
        | Update::Subagents { .. }
        | Update::MessageImage { .. }
        | Update::Notification { .. }
        | Update::ComputerUse { .. }
        | Update::ComputerBar { .. }
        | Update::ComputerSwitch { .. }
        | Update::BrowserUse { .. }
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
        | Update::LocalDashboard { .. }
        | Update::Providers { .. }
        | Update::ProviderModels { .. }
        | Update::Settings { .. }
        | Update::Keybindings { .. }
        | Update::ProjectScripts { .. }
        | Update::ProjectSettings { .. }
        | Update::WorktreeSetup { .. }
        | Update::Daemon { .. }
        | Update::Kernel { .. }
        | Update::Projects { .. }
        | Update::ThreadStarted { .. }
        | Update::Distills { .. }
        | Update::Optimization { .. } => {}
    }
}

struct Session {
    studio: Arc<Studio>,
    signal: Arc<Signal>,
    watch: Watch,
}

impl Session {
    fn pump(
        &mut self,
        step: &str,
        within: Duration,
        done: impl Fn(&Watch) -> anyhow::Result<bool>,
    ) -> anyhow::Result<()> {
        let deadline = Instant::now() + within;
        loop {
            for update in self.studio.tick() {
                apply(&mut self.watch, update);
            }
            if done(&self.watch)? {
                println!("ok   {step}");
                return Ok(());
            }
            let Some(left) = deadline.checked_duration_since(Instant::now()) else {
                bail!("timed out waiting for: {step}");
            };
            self.signal.wait(left.min(Duration::from_millis(100)));
        }
    }

    fn loaded(&mut self, port: u16) -> anyhow::Result<String> {
        let deadline = Instant::now() + Duration::from_secs(90);
        let mut next = 0_u32;
        loop {
            next += 1;
            self.watch.local = None;
            self.studio.local_snapshot(format!("local-{next}"));
            self.pump("local snapshot", STEP, |watch| Ok(watch.local.is_some()))?;
            let snapshot = self.watch.local.as_ref().context("snapshot")?;
            let found = snapshot
                .controllers
                .iter()
                .filter(|controller| controller.local && controller.has_controller)
                .find_map(|controller| {
                    controller
                        .endpoints
                        .iter()
                        .any(|endpoint| endpoint.port == port && endpoint.state == LocalEngineState::Loaded)
                        .then(|| controller.target.clone())
                });
            if let Some(target) = found {
                println!("ok   stub engine loaded on this machine's controller");
                return Ok(target);
            }
            ensure!(Instant::now() < deadline, "the stub engine never showed Loaded");
            thread::sleep(Duration::from_secs(3));
        }
    }
}

#[derive(Deserialize, PartialEq, Debug)]
struct Job {
    id: String,
}

#[derive(Deserialize)]
struct ControllerSnapshot {
    jobs: Vec<Job>,
}

fn jobs(fleet_key: &str) -> anyhow::Result<Vec<Job>> {
    let mut stream = TcpStream::connect(("127.0.0.1", CONTROLLER_PORT))?;
    stream.set_read_timeout(Some(Duration::from_secs(30)))?;
    write!(
        stream,
        "GET /api/snapshot HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: Bearer {fleet_key}\r\nConnection: close\r\n\r\n"
    )?;
    let mut answer = String::new();
    stream.read_to_string(&mut answer)?;
    let (head, body) = answer.split_once("\r\n\r\n").context("no HTTP body")?;
    ensure!(head.starts_with("HTTP/1.1 200"), "controller snapshot: {head}");
    Ok(serde_json::from_str::<ControllerSnapshot>(body)?.jobs)
}

fn started(session: &mut Session, controller: String, port: u16, data: &Path, skill: &Path) -> anyhow::Result<String> {
    let driver = ModelKey { provider: real_model::PROVIDER.to_owned(), model: real_model::MODEL.to_owned() };
    session.studio.optimize_inference(
        "optimize-1".to_owned(),
        OptimizeTarget { controller, port, driver: Some(driver), goal: OptimizeGoal::SingleUserDecode },
    );
    session.pump("optimize started", STEP, |watch| {
        if let Some(message) = watch.failed.get("optimize-1") {
            bail!("optimize refused: {message}");
        }
        Ok(watch.done.contains_key("optimize-1"))
    })?;
    let thread = session.watch.done.remove("optimize-1").context("optimize thread")?;
    session.pump("optimize thread on the driver model", STEP, |watch| {
        Ok(watch.row(&thread).is_some_and(|row| row.model.as_deref() == Some(real_model::MODEL)))
    })?;
    let mut configs = Vec::new();
    for entry in std::fs::read_dir(data.join("optimize"))? {
        let path = entry?.path().join("config.json");
        if path.is_file() {
            configs.push(std::fs::read_to_string(path)?);
        }
    }
    let address = format!("127.0.0.1:{port}");
    ensure!(
        matches!(configs.as_slice(), [config] if config.contains(&address) && config.contains(MODEL)),
        "one config.json names the endpoint {address} and model {MODEL}: {configs:?}"
    );
    println!("ok   config.json names the endpoint and its model");
    session.studio.select_thread(Some(thread.clone()));
    session.pump("optimize thread opened", STEP, |watch| Ok(watch.transcripts.contains_key(&thread)))?;
    let items = session.watch.transcripts.get(&thread).context("transcript")?;
    let first = items.iter().find_map(|item| match &item.kind {
        ItemKind::User { text, .. } => Some(text.as_str()),
        _ => None,
    });
    ensure!(
        first.is_some_and(|text| text.contains(&address) && text.contains(MODEL)),
        "the first prompt names {address} and {MODEL}: {first:?}"
    );
    println!("ok   the first prompt names the endpoint and its model");
    let project = session.watch.row(&thread).and_then(|row| row.project.clone()).context("optimize project")?;
    session.studio.list_skills("skills-optimize".to_owned(), Some(project));
    session.pump("skills listed", STEP, |watch| Ok(watch.skills.contains_key("skills-optimize")))?;
    let listed = session.watch.skills.remove("skills-optimize").context("skills")?;
    let skill = std::fs::canonicalize(skill)?;
    ensure!(
        listed.iter().any(|entry| std::fs::canonicalize(&entry.path).is_ok_and(|path| path.starts_with(&skill))),
        "the optimize session lists no skill from {}: {:?}",
        skill.display(),
        listed.iter().map(|entry| entry.path.as_str()).collect::<Vec<_>>()
    );
    println!("ok   the optimize session has the pinned skill loaded");
    Ok(thread)
}

fn stopped(session: &mut Session, thread: &str, stub: &Stub) -> anyhow::Result<()> {
    session.pump("optimize thread working", STEP, |watch| {
        Ok(watch.row(thread).is_some_and(|row| row.status == ThreadStatus::Working))
    })?;
    session.pump("the optimize thread's first reply arrives", STEP, |watch| {
        Ok(watch.transcripts.get(thread).is_some_and(|items| {
            items.iter().any(|item| matches!(item.kind, ItemKind::Assistant { streaming: false, error: None, .. }))
        }))
    })?;
    session.studio.abort(thread.to_owned());
    session.pump("Stop takes the optimize thread off", STOP, |watch| {
        Ok(watch.row(thread).is_some_and(|row| row.status != ThreadStatus::Working))
    })?;
    ensure!(stub.answers()?, "the engine still answers after the run");
    println!("ok   the engine was not stopped");
    Ok(())
}

fn run(config: StudioConfig, data: &Path, stub: &Stub, skill: &Path, fleet_key: &str) -> anyhow::Result<()> {
    let signal = Arc::new(Signal::default());
    let studio = Studio::new(config, Arc::clone(&signal) as Arc<dyn Waker>)?;
    let mut session = Session { studio, signal, watch: Watch::default() };
    let outcome = (|| {
        session.pump("daemon connected", STEP, |watch| Ok(matches!(watch.connection, Some(Connection::Ready))))?;
        session.pump("optimizer bundled", STEP, |watch| Ok(watch.bundled == Some(true)))?;
        let controller = session.loaded(stub.port)?;
        let before = jobs(fleet_key)?;
        let thread = started(&mut session, controller, stub.port, data, skill)?;
        stopped(&mut session, &thread, stub)?;
        let after = jobs(fleet_key)?;
        ensure!(before == after, "the controller's jobs changed: {before:?} then {after:?}");
        println!("ok   the controller's job list is unchanged");
        session.studio.load_usage("usage-1".to_owned(), UsagePeriod::Day);
        session.pump("usage report loaded", STEP, |watch| Ok(watch.usage.is_some()))?;
        real_model::check_usage(session.watch.usage.as_ref().context("usage")?)
    })();
    session.studio.shutdown();
    outcome
}

fn write_private(path: &Path, content: &[u8]) -> anyhow::Result<()> {
    let mut file = std::fs::OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(path)?;
    file.write_all(content)?;
    Ok(())
}

fn main() -> anyhow::Result<()> {
    let usage = "usage: optimize_smoke <eukhe> <scratch dir> <inference-optimisation skill dir>";
    let mut args = std::env::args_os().skip(1);
    let daemon = PathBuf::from(args.next().context(usage)?);
    let root = PathBuf::from(args.next().context(usage)?);
    let skill = PathBuf::from(args.next().context(usage)?);
    ensure!(skill.join("SKILL.md").is_file(), "{} holds no SKILL.md", skill.display());
    ensure!(
        TcpStream::connect(("127.0.0.1", CONTROLLER_PORT)).is_err(),
        "something already answers on {CONTROLLER_PORT}"
    );
    let agent = root.join("agent");
    let data = root.join("data");
    std::fs::create_dir_all(data.join("controller"))?;
    let _credentials = real_model::install(&agent)?;
    let mut stub = Stub::start()?;
    let fleet_key = format!("optimize-smoke-{}", std::process::id());
    let registry_dir = root.join("registry");
    let models_dir = root.join("models");
    let controller = ControllerConfig {
        name: "optimize-box",
        fleet_key: &fleet_key,
        exclude_ports: &[],
        registry: Registry { url: "", dir: &registry_dir, reference: "none" },
        models_dir: &models_dir,
    };
    write_private(&data.join("controller/config.json"), &serde_json::to_vec(&controller)?)?;
    std::env::set_var("LOCAL_STUDIO_DATA_DIR", &data);
    std::env::set_var("EUKHE_CODING_AGENT_DIR", &agent);
    std::env::set_var("LOCAL_STUDIO_CONTROLLER_URL", format!("http://127.0.0.1:{CONTROLLER_PORT}"));
    let socket = root.join("d.sock");
    let config = StudioConfig {
        socket_path: Some(socket.to_string_lossy().into_owned()),
        session_dir: Some(agent.join("sessions").to_string_lossy().into_owned()),
        data_dir: None,
        launch: Some(local_studio_core::DaemonLaunch { program: daemon.to_string_lossy().into_owned() }),
        controller_main: Some(concat!(env!("CARGO_MANIFEST_DIR"), "/../controller/src/main.ts").to_owned()),
        optimizer_skill: Some(skill.to_string_lossy().into_owned()),
        browser_executable: None,
    };
    let outcome = run(config, &data, &stub, &skill, &fleet_key);
    stub.stop();
    let stopped = stop_daemon(&socket);
    outcome?;
    stopped?;
    println!("PASS optimize smoke");
    Ok(())
}
