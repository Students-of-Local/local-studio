use std::collections::BTreeMap;
use std::fmt;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{bail, ensure, Context};
use local_studio_core::{
    Connection, DaemonLaunch, LocalController, LocalEndpoint, LocalEngineState, LocalMachineStatus, LocalSnapshot,
    Studio, StudioConfig, Update, Waker,
};
use serde::Serialize;

#[path = "support/daemon.rs"]
mod daemon;

use daemon::{stop_daemon, Signal};

const CONTROLLER_PORT: u16 = 18091;
const SLOW_FOR: Duration = Duration::from_secs(4);
const HANG_FOR: Duration = Duration::from_secs(15);
const POLL: Duration = Duration::from_secs(3);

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
struct ModelId<'a> {
    id: &'a str,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Provider<'a> {
    name: &'a str,
    base_url: &'a str,
    api: &'static str,
    api_key: &'a str,
    models: [ModelId<'a>; 1],
}

#[derive(Serialize)]
struct ModelsFile<'a> {
    providers: BTreeMap<&'a str, Provider<'a>>,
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
    delay: Arc<Mutex<Duration>>,
    alive: Arc<AtomicBool>,
    worker: Option<thread::JoinHandle<()>>,
}

fn serve(mut stream: TcpStream, model: &str, delay: Duration) -> anyhow::Result<()> {
    let mut request = Vec::new();
    let mut buffer = [0_u8; 1024];
    while !request.windows(4).any(|window| window == b"\r\n\r\n") {
        let read = stream.read(&mut buffer)?;
        let Some(chunk) = buffer.get(..read).filter(|chunk| !chunk.is_empty()) else { return Ok(()) };
        request.extend_from_slice(chunk);
    }
    let models = request.split(|&byte| byte == b' ').nth(1).is_some_and(|path| path.ends_with(b"/models"));
    thread::sleep(delay);
    let (status, body) = if models {
        (
            "200 OK",
            serde_json::to_vec(&ModelList { object: "list", data: [ModelEntry { id: model, object: "model" }] })?,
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
    fn start(host: &str, model: &str) -> anyhow::Result<Self> {
        let listener = TcpListener::bind((host, 0))?;
        listener.set_nonblocking(true)?;
        let port = listener.local_addr()?.port();
        let delay = Arc::new(Mutex::new(Duration::ZERO));
        let alive = Arc::new(AtomicBool::new(true));
        let (worker_delay, worker_alive) = (Arc::clone(&delay), Arc::clone(&alive));
        let model: Arc<str> = Arc::from(model);
        let worker = thread::spawn(move || {
            while worker_alive.load(Ordering::SeqCst) {
                if let Ok((stream, _)) = listener.accept() {
                    let _ = stream.set_nonblocking(false);
                    let delay = *worker_delay.lock().unwrap_or_else(PoisonError::into_inner);
                    let model = Arc::clone(&model);
                    thread::spawn(move || {
                        let _ = serve(stream, &model, delay);
                    });
                } else {
                    thread::sleep(Duration::from_millis(25));
                }
            }
        });
        Ok(Self { port, delay, alive, worker: Some(worker) })
    }

    fn set(&self, delay: Duration) {
        *self.delay.lock().unwrap_or_else(PoisonError::into_inner) = delay;
    }

    fn stop(&mut self) {
        self.alive.store(false, Ordering::SeqCst);
        let _ = self.worker.take().map(thread::JoinHandle::join);
    }
}

struct Harness {
    studio: Arc<Studio>,
    signal: Arc<Signal>,
    next: u32,
    started: Instant,
}

impl Harness {
    fn connected(&self) -> anyhow::Result<()> {
        let deadline = Instant::now() + Duration::from_secs(60);
        let mut last = None;
        loop {
            for update in self.studio.tick() {
                match update {
                    Update::Connection { state: Connection::Ready } => {
                        println!("ok   daemon connected");
                        return Ok(());
                    }
                    Update::Connection { state: Connection::Lost { reason } } => last = Some(reason),
                    _ => {}
                }
            }
            let Some(left) = deadline.checked_duration_since(Instant::now()) else {
                bail!("the scratch daemon never connected: {last:?}")
            };
            self.signal.wait(left.min(Duration::from_millis(250)));
        }
    }

    fn snapshot(&mut self) -> anyhow::Result<LocalSnapshot> {
        self.next += 1;
        let request = format!("local-{}", self.next);
        self.studio.local_snapshot(request.clone());
        let deadline = Instant::now() + Duration::from_secs(60);
        loop {
            for update in self.studio.tick() {
                match update {
                    Update::Local { request: id, snapshot } if id == request => return Ok(snapshot),
                    Update::RequestFailed { request: id, message } if id == request => {
                        bail!("snapshot failed: {message}")
                    }
                    _ => {}
                }
            }
            let Some(left) = deadline.checked_duration_since(Instant::now()) else { bail!("no snapshot answer") };
            self.signal.wait(left.min(Duration::from_millis(250)));
        }
    }

    fn until(
        &mut self,
        step: &str,
        limit: Duration,
        mut check: impl FnMut(&LocalSnapshot) -> anyhow::Result<bool>,
    ) -> anyhow::Result<LocalSnapshot> {
        let deadline = Instant::now() + limit;
        loop {
            let snapshot = self.snapshot()?;
            print(self.started, &snapshot);
            if check(&snapshot)? {
                println!("ok   {step}");
                return Ok(snapshot);
            }
            ensure!(Instant::now() < deadline, "timed out: {step}");
            thread::sleep(POLL);
        }
    }
}

struct Described<'a>(&'a LocalEndpoint);

impl fmt::Display for Described<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let endpoint = self.0;
        write!(
            f,
            "{} [{:?}{}] models={:?} latency={:?} confirmed=",
            endpoint.address,
            endpoint.state,
            if endpoint.stale { ", stale" } else { "" },
            endpoint.models,
            endpoint.latency_ms,
        )?;
        if let Some(at) = endpoint.confirmed_at_ms {
            write!(f, "{} ms ago", (now_ms() - at).max(0))?;
        } else {
            f.write_str("never")?;
        }
        write!(f, " error={:?}", endpoint.error)
    }
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .ok()
        .and_then(|elapsed| i64::try_from(elapsed.as_millis()).ok())
        .unwrap_or_default()
}

fn print(started: Instant, snapshot: &LocalSnapshot) {
    println!("---- t+{}s", started.elapsed().as_secs());
    for controller in &snapshot.controllers {
        print!(
            "     {} ({}) {:?}: {} | {}",
            controller.name,
            if controller.has_controller { "controller" } else { "no controller" },
            controller.status,
            controller.headline,
            controller.detail,
        );
        if let Some(elsewhere) = &controller.elsewhere {
            print!(" | link → {}", elsewhere.name);
        }
        println!();
        for endpoint in &controller.endpoints {
            println!("       {}", Described(endpoint));
        }
    }
}

fn find(snapshot: &LocalSnapshot, port: u16) -> Option<(&LocalController, &LocalEndpoint)> {
    snapshot.controllers.iter().find_map(|controller| {
        controller.endpoints.iter().find(|endpoint| endpoint.port == port).map(|endpoint| (controller, endpoint))
    })
}

fn state(snapshot: &LocalSnapshot, port: u16) -> Option<(LocalEngineState, bool)> {
    find(snapshot, port).map(|(_, endpoint)| (endpoint.state, endpoint.stale))
}

fn listening() -> Vec<u16> {
    let output = Command::new("ss").args(["-H", "-ltn"]).output().map(|output| output.stdout).unwrap_or_default();
    String::from_utf8_lossy(&output)
        .lines()
        .filter_map(|line| line.split_whitespace().nth(3)?.rsplit(':').next()?.parse().ok())
        .collect()
}

fn write_private(path: &Path, content: &[u8]) -> anyhow::Result<()> {
    std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(path)?.write_all(content)?;
    Ok(())
}

fn main() -> anyhow::Result<()> {
    let usage = "usage: local_smoke <eukhe> <scratch dir> <remote bind ip> <remote host name>";
    let mut args = std::env::args().skip(1);
    let daemon = PathBuf::from(args.next().context(usage)?);
    let root = PathBuf::from(args.next().context(usage)?).join(format!("run-{}", std::process::id()));
    let bind = args.next().context(usage)?;
    let remote_name = args.next().context(usage)?;
    ensure!(
        TcpStream::connect(("127.0.0.1", CONTROLLER_PORT)).is_err(),
        "something already answers on {CONTROLLER_PORT}"
    );
    let busy = listening();
    let mut local = Stub::start("127.0.0.1", "stub-local-model")?;
    let mut remote = Stub::start(&bind, "stub-remote-model")?;
    println!("ok   stubs: local 127.0.0.1:{} remote {bind}:{} ({remote_name})", local.port, remote.port);
    let agent = root.join("agent");
    let data = root.join("data");
    std::fs::create_dir_all(&agent)?;
    std::fs::create_dir_all(data.join("controller"))?;
    let stub_base = format!("http://{remote_name}:{}/v1", remote.port);
    let mut providers = BTreeMap::new();
    providers.insert(
        "stub-remote",
        Provider {
            name: "stub-remote",
            base_url: &stub_base,
            api: "openai-completions",
            api_key: "none",
            models: [ModelId { id: "stub-remote-model" }],
        },
    );
    let real =
        (std::env::var("LOCAL_SMOKE_BASE"), std::env::var("LOCAL_SMOKE_MODEL"), std::env::var("LOCAL_SMOKE_API_KEY"));
    if let (Ok(base), Ok(model), Ok(key)) = &real {
        providers.insert(
            "real-endpoint",
            Provider {
                name: "real-endpoint",
                base_url: base,
                api: "openai-completions",
                api_key: key,
                models: [ModelId { id: model }],
            },
        );
    }
    write_private(&agent.join("models.json"), &serde_json::to_vec(&ModelsFile { providers })?)?;
    write_private(&agent.join("auth.json"), b"{}")?;
    let mut exclude = busy;
    exclude.push(remote.port);
    let fleet_key = format!("local-smoke-{}", std::process::id());
    let registry_dir = root.join("registry");
    let models_dir = root.join("models");
    let controller = ControllerConfig {
        name: "smoke-box",
        fleet_key: &fleet_key,
        exclude_ports: &exclude,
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
        launch: Some(DaemonLaunch { program: daemon.to_string_lossy().into_owned() }),
        controller_main: Some(concat!(env!("CARGO_MANIFEST_DIR"), "/../controller/src/main.ts").to_owned()),
        optimizer_skill: None,
        browser_executable: None,
    };
    let signal = Arc::new(Signal::default());
    let studio = Studio::new(config, Arc::clone(&signal) as Arc<dyn Waker>)?;
    let mut harness = Harness { studio: Arc::clone(&studio), signal, next: 0, started: Instant::now() };
    let outcome = harness.connected().and_then(|()| drive(&mut harness, &mut local, &mut remote, &fleet_key));
    studio.shutdown();
    local.stop();
    remote.stop();
    let stopped = stop_daemon(&socket);
    outcome.and(stopped)?;
    println!("PASS local smoke ({})", root.display());
    Ok(())
}

fn refused(fleet_key: &str, body: &str, named: &str) -> anyhow::Result<()> {
    let started = Instant::now();
    let mut stream = loop {
        match TcpStream::connect(("127.0.0.1", CONTROLLER_PORT)) {
            Ok(stream) => break stream,
            Err(error) if started.elapsed() > Duration::from_secs(60) => bail!("controller never listened: {error}"),
            Err(_) => thread::sleep(Duration::from_millis(250)),
        }
    };
    stream.set_read_timeout(Some(Duration::from_secs(30)))?;
    write!(
        stream,
        "POST /api/recipes/smoke-recipe/run HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: Bearer {fleet_key}\r\n\
         Content-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    )?;
    let mut answer = String::new();
    stream.read_to_string(&mut answer)?;
    let status = answer.split_whitespace().nth(1);
    ensure!(
        status == Some("400") && answer.contains("FORBIDDEN_ARG") && answer.contains(named),
        "a load with {body} is refused with 400 FORBIDDEN_ARG naming {named}, got: {answer}"
    );
    println!("ok   forbidden engine arg refused: 400 FORBIDDEN_ARG for {named}");
    Ok(())
}

fn forbidden_args(fleet_key: &str) -> anyhow::Result<()> {
    refused(fleet_key, r#"{"args":["--max-model-len=4096","--enforce-eager"]}"#, "--enforce-eager")?;
    refused(fleet_key, r#"{"args":["--cuda-graph-max-bs","0"],"dryRun":true}"#, "--cuda-graph-max-bs 0")
}

fn drive(harness: &mut Harness, local: &mut Stub, remote: &mut Stub, fleet_key: &str) -> anyhow::Result<()> {
    let (lp, rp) = (local.port, remote.port);
    let loaded = |snapshot: &LocalSnapshot, port| state(snapshot, port) == Some((LocalEngineState::Loaded, false));
    harness.until("both engines loaded", Duration::from_secs(90), |snapshot| {
        Ok(loaded(snapshot, lp) && loaded(snapshot, rp))
    })?;
    forbidden_args(fleet_key)?;
    let snapshot = harness.snapshot()?;
    let (machine, _) = find(&snapshot, rp).context("remote engine")?;
    ensure!(
        !machine.has_controller && machine.note.is_some(),
        "the remote engine sits on a machine without a controller"
    );
    println!("ok   remote machine {} explains telemetry: {:?}", machine.name, machine.note);
    if std::env::var("LOCAL_SMOKE_BASE").is_ok() {
        let (machine, real) = snapshot
            .controllers
            .iter()
            .flat_map(|controller| controller.endpoints.iter().map(move |endpoint| (controller, endpoint)))
            .find(|(_, endpoint)| endpoint.provider.as_deref() == Some("real-endpoint"))
            .context("the real custom endpoint")?;
        println!("ok   real endpoint on {}: {}", machine.name, Described(real));
        ensure!(real.state == LocalEngineState::Loaded, "the real endpoint is loaded");
    }
    local.set(SLOW_FOR);
    remote.set(SLOW_FOR);
    let started = Instant::now();
    harness.until("a slow engine (4 s per /v1/models) stays loaded for 45 s", Duration::from_secs(60), |snapshot| {
        for port in [lp, rp] {
            let (current, _) = state(snapshot, port).context("engine vanished while slow")?;
            ensure!(current == LocalEngineState::Loaded, "port {port} left 'loaded' while slow: {current:?}");
        }
        let remote_latency = find(snapshot, rp).and_then(|(_, endpoint)| endpoint.latency_ms).unwrap_or(0);
        Ok(started.elapsed() > Duration::from_secs(45) && remote_latency >= 3500)
    })?;
    local.set(HANG_FOR);
    remote.set(HANG_FOR);
    let mut stale = [false; 2];
    harness.until(
        "an engine that stops answering turns stale, then unreachable",
        Duration::from_secs(180),
        |snapshot| {
            for (port, seen) in [lp, rp].into_iter().zip(stale.iter_mut()) {
                let current = state(snapshot, port);
                ensure!(current.is_some(), "port {port} vanished instead of turning unreachable");
                *seen |= current == Some((LocalEngineState::Loaded, true));
            }
            Ok(state(snapshot, lp).map(|(state, _)| state) == Some(LocalEngineState::Unreachable)
                && state(snapshot, rp).map(|(state, _)| state) == Some(LocalEngineState::Unreachable))
        },
    )?;
    ensure!(stale == [true; 2], "both engines showed 'loaded, stale' before 'unreachable'");
    local.set(Duration::ZERO);
    remote.set(Duration::ZERO);
    harness.until("both engines recover", Duration::from_secs(90), |snapshot| {
        Ok(loaded(snapshot, lp) && loaded(snapshot, rp))
    })?;
    local.stop();
    harness.until(
        "the local engine goes away: no model loaded, link to the remote one",
        Duration::from_secs(60),
        |snapshot| {
            let Some(own) =
                snapshot.controllers.iter().find(|controller| controller.has_controller && controller.local)
            else {
                bail!("the local controller is missing")
            };
            Ok(state(snapshot, lp).is_none()
                && own.status == LocalMachineStatus::NoModel
                && own.headline.contains(&own.name)
                && own.elsewhere.is_some())
        },
    )?;
    remote.stop();
    harness.until("the remote engine goes away: unreachable with the error", Duration::from_secs(90), |snapshot| {
        Ok(find(snapshot, rp).is_some_and(|(machine, endpoint)| {
            endpoint.state == LocalEngineState::Unreachable
                && endpoint.error.is_some()
                && (machine.status == LocalMachineStatus::EngineUnreachable
                    || machine.status == LocalMachineStatus::Serving)
        }))
    })?;
    Ok(())
}
