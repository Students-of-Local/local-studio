use std::path::PathBuf;
use std::sync::{mpsc, Arc};
use std::time::Duration;

use anyhow::{bail, Context};
use local_studio_core::{Connection, DaemonLaunch, Studio, StudioConfig, Update, Waker};
use tokio::signal::unix::{signal, SignalKind};

const USAGE: &str = "usage: local-studio-host [--pair] [--project <folder>]... [--tunnel <https url>]

Serves this machine's Local Studio threads to paired phones until it is stopped.
  --pair      print a pairing link and its QR code (valid for 10 minutes, for one phone)
  --project   add a folder as a project
  --tunnel    the https address of your own Cloudflare Tunnel to this machine's port 18092
Data lives in $LOCAL_STUDIO_DATA_DIR, else where the desktop app keeps it: run only one of the two on
one data folder. The Eukhe daemon is started from $EUKHE_BIN, else `eukhe` on PATH.";
const REQUEST: &str = "host";

struct Wake(mpsc::Sender<Event>);

impl Waker for Wake {
    fn wake(&self) {
        self.0.send(Event::Updates).ok();
    }
}

enum Event {
    Updates,
    Stop,
}

struct Options {
    pair: bool,
    projects: Vec<PathBuf>,
    tunnel: Option<String>,
}

fn options() -> anyhow::Result<Option<Options>> {
    let mut args = std::env::args().skip(1);
    let mut options = Options { pair: false, projects: Vec::new(), tunnel: None };
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--pair" => options.pair = true,
            "--project" => options.projects.push(args.next().context("--project needs a folder")?.into()),
            "--tunnel" => options.tunnel = Some(args.next().context("--tunnel needs an https url")?),
            "--help" | "-h" => return Ok(None),
            other => bail!("unknown argument {other}\n{USAGE}"),
        }
    }
    Ok(Some(options))
}

fn show_link(link: &str) -> anyhow::Result<()> {
    let code = qrcode::QrCode::with_error_correction_level(link, qrcode::EcLevel::L)?;
    println!("{}", code.render::<qrcode::render::unicode::Dense1x2>().build());
    println!("{link}");
    Ok(())
}

fn stop_on_signal(events: mpsc::Sender<Event>) -> anyhow::Result<()> {
    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build()?;
    std::thread::Builder::new().name("signals".to_owned()).spawn(move || {
        runtime.block_on(async {
            let (Ok(mut interrupt), Ok(mut terminate)) =
                (signal(SignalKind::interrupt()), signal(SignalKind::terminate()))
            else {
                return;
            };
            tokio::select! {
                _ = interrupt.recv() => {}
                _ = terminate.recv() => {}
            }
        });
        events.send(Event::Stop).ok();
    })?;
    Ok(())
}

fn main() -> anyhow::Result<()> {
    let Some(options) = options()? else {
        println!("{USAGE}");
        return Ok(());
    };
    let program = std::env::var("EUKHE_BIN").ok().filter(|path| !path.is_empty()).unwrap_or_else(|| "eukhe".to_owned());
    let config = StudioConfig {
        socket_path: None,
        session_dir: None,
        data_dir: None,
        launch: Some(DaemonLaunch { program }),
        controller_main: None,
        optimizer_skill: None,
        browser_executable: None,
    };
    let (events, inbox) = mpsc::channel();
    stop_on_signal(events.clone())?;
    let studio = Studio::new(config, Arc::new(Wake(events)))?;
    for project in options.projects {
        studio.add_project(project.canonicalize()?.to_string_lossy().into_owned());
    }
    if let Some(url) = options.tunnel {
        let tunnel = local_studio_core::RemoteTunnel { url, access_id: String::new(), access_secret: String::new() };
        studio.set_remote_tunnel(REQUEST.to_owned(), Some(tunnel));
    }
    studio.set_remote_access(REQUEST.to_owned(), true);
    let mut wants_link = options.pair;
    let mut routes = Vec::new();
    while let Ok(event) = inbox.recv_timeout(Duration::from_secs(3600)).or_else(|error| match error {
        mpsc::RecvTimeoutError::Timeout => Ok(Event::Updates),
        mpsc::RecvTimeoutError::Disconnected => Err(error),
    }) {
        if matches!(event, Event::Stop) {
            break;
        }
        for update in studio.tick() {
            match update {
                Update::Connection { state: Connection::Ready } => println!("connected to the Eukhe daemon"),
                Update::Connection { state: Connection::Lost { reason } } => eprintln!("lost the daemon: {reason}"),
                Update::Remote { state } => {
                    if let Some(error) = state.error {
                        eprintln!("{error}");
                    } else if state.on && state.routes != routes {
                        println!("reachable at {}", state.routes.join(", "));
                        routes = state.routes;
                    }
                    if state.on && std::mem::take(&mut wants_link) {
                        studio.pair_device(REQUEST.to_owned());
                    }
                }
                Update::RemotePairing { pairing, .. } => show_link(&pairing.link)?,
                Update::RequestFailed { message, .. } => eprintln!("{message}"),
                Update::Notice { level, text } => eprintln!("{level:?}: {text}"),
                _ => {}
            }
        }
    }
    studio.shutdown();
    Ok(())
}
