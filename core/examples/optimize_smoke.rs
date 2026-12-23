use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{ensure, Context};
use local_studio_core::{
    Item, ItemKind, LocalEngineState, LocalSnapshot, ModelKey, OptimizeGoal, OptimizeTarget, SkillEntry, StudioConfig,
    ThreadRow, ThreadStatus, Update,
};
use serde::{Deserialize, Serialize};

mod support;

use support::scratch::{arguments, Scratch};
use support::session::Fold;
use support::{real_model, transcript};

type Session = support::session::Session<Watch>;

const CONTROLLER_PORT: u16 = 18091;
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
    threads: Vec<ThreadRow>,
    bundled: Option<bool>,
    local: Option<LocalSnapshot>,
    done: BTreeMap<String, String>,
    failed: BTreeMap<String, String>,
    transcripts: BTreeMap<String, Vec<Item>>,
    skills: BTreeMap<String, Vec<SkillEntry>>,
}

impl Watch {
    fn row(&self, thread: &str) -> Option<&ThreadRow> {
        self.threads.iter().find(|row| row.id == thread)
    }
}

impl Fold for Watch {
    const STEP: Duration = Duration::from_secs(120);

    fn apply(&mut self, update: Update) -> anyhow::Result<()> {
        match update {
            Update::Threads { threads } => self.threads = threads,
            Update::Optimizer { bundled } => self.bundled = Some(bundled),
            Update::Local { snapshot, .. } => self.local = Some(snapshot),
            Update::RequestDone { request, message } => {
                self.done.insert(request, message);
            }
            Update::RequestFailed { request, message } => {
                self.failed.insert(request, message);
            }
            Update::Transcript { thread, op } => transcript::fold(self.transcripts.entry(thread).or_default(), op)?,
            Update::Skills { request, skills } => {
                self.skills.insert(request, skills);
            }
            Update::ThreadStarted { .. }
            | Update::Connection { .. }
            | Update::Projects { .. }
            | Update::Usage { .. }
            | Update::Notice { .. }
            | Update::Thread { .. }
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
            | Update::Sent { .. }
            | Update::Remote { .. }
            | Update::RemotePairing { .. }
            | Update::Kernel { .. }
            | Update::Distills { .. }
            | Update::Optimization { .. } => {}
        }
        Ok(())
    }
}

impl Session {
    fn loaded(&mut self, port: u16) -> anyhow::Result<String> {
        let deadline = Instant::now() + Duration::from_secs(90);
        let mut next = 0_u32;
        loop {
            next += 1;
            self.view.local = None;
            self.studio.local_snapshot(format!("local-{next}"));
            let snapshot = self.take("local snapshot", Watch::STEP, |session| session.view.local.take())?;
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
    session.pump("optimize answered", |watch| {
        watch.done.contains_key("optimize-1") || watch.failed.contains_key("optimize-1")
    })?;
    let refused = session.view.failed.get("optimize-1");
    let thread = session.view.done.remove("optimize-1").with_context(|| format!("optimize refused: {refused:?}"))?;
    session.pump("optimize thread on the driver model", |watch| {
        watch.row(&thread).is_some_and(|row| row.model.as_deref() == Some(real_model::MODEL))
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
    session.pump("optimize thread opened", |watch| watch.transcripts.contains_key(&thread))?;
    let items = session.view.transcripts.get(&thread).context("transcript")?;
    let first = items.iter().find_map(|item| match &item.kind {
        ItemKind::User { text, .. } => Some(text.as_str()),
        _ => None,
    });
    ensure!(
        first.is_some_and(|text| text.contains(&address) && text.contains(MODEL)),
        "the first prompt names {address} and {MODEL}: {first:?}"
    );
    println!("ok   the first prompt names the endpoint and its model");
    let project = session.view.row(&thread).and_then(|row| row.project.clone()).context("optimize project")?;
    session.studio.list_skills("skills-optimize".to_owned(), Some(project));
    let listed = session.take("skills listed", Watch::STEP, |session| session.view.skills.remove("skills-optimize"))?;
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
    session.pump("optimize thread working", |watch| {
        watch.row(thread).is_some_and(|row| row.status == ThreadStatus::Working)
    })?;
    session.pump("the optimize thread's first reply arrives", |watch| {
        watch.transcripts.get(thread).is_some_and(|items| {
            items.iter().any(|item| matches!(item.kind, ItemKind::Assistant { streaming: false, error: None, .. }))
        })
    })?;
    session.studio.abort(thread.to_owned());
    session.pump_within("Stop takes the optimize thread off", STOP, |watch| {
        watch.row(thread).is_some_and(|row| row.status != ThreadStatus::Working)
    })?;
    ensure!(stub.answers()?, "the engine still answers after the run");
    println!("ok   the engine was not stopped");
    Ok(())
}

fn run(config: StudioConfig, data: &Path, stub: &Stub, skill: &Path, fleet_key: &str) -> anyhow::Result<()> {
    Session::run(config, Watch::default(), |session| {
        session.pump("optimizer bundled", |watch| watch.bundled == Some(true))?;
        let controller = session.loaded(stub.port)?;
        let before = jobs(fleet_key)?;
        let thread = started(session, controller, stub.port, data, skill)?;
        stopped(session, &thread, stub)?;
        let after = jobs(fleet_key)?;
        ensure!(before == after, "the controller's jobs changed: {before:?} then {after:?}");
        println!("ok   the controller's job list is unchanged");
        real_model::check_usage(&session.usage()?)
    })
}

fn write_private(path: &Path, content: &[u8]) -> anyhow::Result<()> {
    let mut file = std::fs::OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(path)?;
    file.write_all(content)?;
    Ok(())
}

fn main() -> anyhow::Result<()> {
    let [daemon, root, skill] =
        arguments("usage: optimize_smoke <eukhe> <scratch dir> <inference-optimisation skill dir>")?;
    ensure!(skill.join("SKILL.md").is_file(), "{} holds no SKILL.md", skill.display());
    ensure!(
        TcpStream::connect(("127.0.0.1", CONTROLLER_PORT)).is_err(),
        "something already answers on {CONTROLLER_PORT}"
    );
    let scratch = Scratch::open(&daemon, &root)?;
    let data = root.join("data");
    std::fs::create_dir_all(data.join("controller"))?;
    let _credentials = real_model::install(&scratch.agent)?;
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
    std::env::set_var("LOCAL_STUDIO_CONTROLLER_URL", format!("http://127.0.0.1:{CONTROLLER_PORT}"));
    let config = StudioConfig {
        controller_main: Some(concat!(env!("CARGO_MANIFEST_DIR"), "/../controller/src/main.ts").to_owned()),
        optimizer_skill: Some(skill.to_string_lossy().into_owned()),
        ..scratch.config()
    };
    let outcome = run(config, &data, &stub, &skill, &fleet_key);
    stub.stop();
    scratch.finish(outcome)?;
    println!("PASS optimize smoke");
    Ok(())
}
