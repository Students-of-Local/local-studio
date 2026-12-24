use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;
use std::time::Duration;

use anyhow::Context;
use local_studio_core::{DaemonLaunch, StudioConfig};
use serde::Serialize;

use super::daemon::stop_daemon;

pub(crate) fn arguments<const COUNT: usize>(usage: &'static str) -> anyhow::Result<[PathBuf; COUNT]> {
    let given: Vec<PathBuf> = std::env::args_os().skip(1).take(COUNT).map(PathBuf::from).collect();
    given.try_into().ok().context(usage)
}

pub(crate) fn which(program: &str) -> bool {
    std::process::Command::new("/usr/bin/which").arg(program).output().is_ok_and(|output| output.status.success())
        || std::env::var_os("HOME").is_some_and(|home| Path::new(&home).join(".bun/bin").join(program).is_file())
}

pub(crate) struct Scratch {
    pub(crate) agent: PathBuf,
    pub(crate) work: PathBuf,
    pub(crate) socket: PathBuf,
    daemon: PathBuf,
}

impl Scratch {
    pub(crate) fn open(daemon: &Path, root: &Path) -> anyhow::Result<Self> {
        let (agent, work, data) = (root.join("agent"), root.join("work"), root.join("data"));
        for dir in [&agent, &work, &data] {
            std::fs::create_dir_all(dir)?;
        }
        std::env::set_var("LOCAL_STUDIO_DATA_DIR", data);
        std::env::set_var("EUKHE_CODING_AGENT_DIR", &agent);
        std::env::set_var("PYTHONDONTWRITEBYTECODE", "1");
        Ok(Self { agent, work, socket: root.join("d.sock"), daemon: daemon.to_owned() })
    }

    pub(crate) fn config(&self) -> StudioConfig {
        StudioConfig {
            socket_path: Some(self.socket.to_string_lossy().into_owned()),
            session_dir: Some(self.agent.join("sessions").to_string_lossy().into_owned()),
            data_dir: None,
            controller_main: None,
            optimizer_skill: None,
            browser_executable: None,
            launch: Some(DaemonLaunch { program: self.daemon.to_string_lossy().into_owned() }),
        }
    }

    #[expect(clippy::disallowed_types, reason = "the other settings pass through untouched")]
    pub(crate) fn settings(&self, changes: impl Serialize) -> anyhow::Result<()> {
        type Settings = serde_json::Map<String, serde_json::Value>;
        let path = self.agent.join("settings.json");
        let mut settings: Settings = serde_json::from_slice(&std::fs::read(&path)?)?;
        settings.extend(serde_json::from_value::<Settings>(serde_json::to_value(changes)?)?);
        std::fs::write(&path, serde_json::to_vec_pretty(&settings)?)?;
        Ok(())
    }

    pub(crate) fn finish(&self, outcome: anyhow::Result<()>) -> anyhow::Result<()> {
        let stopped = stop_daemon(&self.socket);
        outcome.and(stopped)
    }
}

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

pub(crate) struct Stub {
    pub(crate) port: u16,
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
    pub(crate) fn start(host: &str, model: &str) -> anyhow::Result<Self> {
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

    pub(crate) fn set(&self, delay: Duration) {
        *self.delay.lock().unwrap_or_else(PoisonError::into_inner) = delay;
    }

    pub(crate) fn stop(&mut self) {
        self.alive.store(false, Ordering::SeqCst);
        let _ = self.worker.take().map(thread::JoinHandle::join);
    }
}
