use std::future::Future;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use anyhow::{anyhow, Context};
use eukhe_client::daemon_build::{relation, Build, Relation};
use eukhe_client::daemon_client::{is_connect_failure, DaemonClient, DaemonClientEvent};
use eukhe_client::launcher::{ProcessLauncher, SocketTakeover};
use eukhe_types::daemon::{DaemonCommand, DaemonSessionLifecycle};
use serde::Deserialize;
use tokio::sync::mpsc::UnboundedReceiver;
use tokio::sync::watch;

use crate::mailbox::Mailbox;
use crate::model::{DaemonMismatch, NoticeLevel};
use crate::studio::DaemonLaunch;

const SHUTDOWN_WAIT: Duration = Duration::from_secs(10);
const BUNDLED_BUILD: &str = "local-studio-bundled";

pub(crate) type Connection = (DaemonClient, UnboundedReceiver<DaemonClientEvent>);

#[derive(Clone)]
pub(crate) struct DaemonQuery {
    client: watch::Receiver<Option<DaemonClient>>,
    session_dir: Option<PathBuf>,
}

impl DaemonQuery {
    pub(crate) fn new(client: watch::Receiver<Option<DaemonClient>>, session_dir: Option<PathBuf>) -> Self {
        Self { client, session_dir }
    }

    pub(crate) fn session_dir(&self) -> Option<&Path> {
        self.session_dir.as_deref()
    }

    #[expect(
        clippy::disallowed_types,
        reason = "eukhe-client answers each command with schema-free JSON that the caller reads"
    )]
    pub(crate) async fn call(&self, command: DaemonCommand) -> Result<serde_json::Value, String> {
        let client = self.client.borrow().clone();
        let Some(client) = client else {
            return Err("Not connected to the Eukhe daemon.".to_owned());
        };
        client.request_ok(command).await.map_err(|error| format!("{error:#}"))
    }
}

#[expect(clippy::disallowed_types, reason = "eukhe-types commands carry a schema-free `rest` map, always empty here")]
pub(crate) fn no_rest() -> serde_json::Map<String, serde_json::Value> {
    serde_json::Map::new()
}

pub(crate) fn socket_path(explicit: Option<&str>) -> PathBuf {
    eukhe_client::paths::resolve_daemon_socket_path(explicit.map(Path::new))
}

pub(crate) fn agent_dir() -> Option<PathBuf> {
    eukhe_types::platform::dirs::agent_dir()
}

pub(crate) fn kernel_program(launch: Option<&DaemonLaunch>) -> Option<PathBuf> {
    launch.map(|launch| PathBuf::from(&launch.program)).filter(|program| program.is_file())
}

pub(crate) async fn connect(
    socket: &Path,
    launch: Option<&DaemonLaunch>,
    bundled: Option<&str>,
    interactive: bool,
    mailbox: &Mailbox,
) -> anyhow::Result<Connection> {
    let Some(launch) = launch else {
        return DaemonClient::connect(socket).await.map_err(|error| {
            if is_connect_failure(&error) {
                error.context("no Eukhe daemon is running and none is configured to start")
            } else {
                error
            }
        });
    };
    start(launch, socket, bundled, interactive, mailbox).await?;
    DaemonClient::connect(socket).await
}

pub(crate) fn bundled_version(launch: Option<&DaemonLaunch>) -> Option<String> {
    let program = kernel_program(launch)?;
    let output = Command::new(program).arg("--version").output().ok()?;
    let text = String::from_utf8_lossy(&output.stdout);
    let version = text.lines().next()?.trim().trim_start_matches("eukhe").trim().trim_start_matches('v');
    (output.status.success() && !version.is_empty()).then(|| version.to_string())
}

pub(crate) fn mismatch(bundled: &str, daemon: Build<'_>) -> Option<DaemonMismatch> {
    if daemon.version == bundled {
        return None;
    }
    let app = Build { version: bundled, id: BUNDLED_BUILD };
    let how = match relation(app, daemon) {
        Relation::Older => "is older than",
        Relation::Newer => "is newer than",
        Relation::Same | Relation::Other => "is another build than",
    };
    Some(DaemonMismatch {
        daemon_version: daemon.version.to_owned(),
        app_version: bundled.to_owned(),
        message: format!("Eukhe daemon {} {how} this app's {bundled}", daemon.version),
        busy_sessions: 0,
    })
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Created {
    active_session_id: String,
}

#[expect(clippy::disallowed_types, reason = "eukhe-types takes a session config as untyped JSON")]
pub(crate) async fn open_unsaved(client: &DaemonClient, config: serde_json::Value) -> Result<String, String> {
    let created = client
        .request_ok(DaemonCommand::Create {
            id: None,
            session_path: None,
            continue_recent: None,
            no_session: Some(true),
            name: None,
            config: Some(config),
            runtime_metadata: None,
            lifecycle: Some(DaemonSessionLifecycle::ClientOwned),
            env: None,
            launch_env: None,
            rest: no_rest(),
        })
        .await
        .map_err(|error| format!("{error:#}"))?;
    Created::deserialize(created)
        .map(|created| created.active_session_id)
        .map_err(|_error| "The daemon opened a session without an id.".to_owned())
}

struct Takeover<'a>(&'a Mailbox);

impl SocketTakeover for Takeover<'_> {
    fn shutdown_wait(&self) -> Duration {
        SHUTDOWN_WAIT
    }

    fn stop_holder(&self, socket_path: &Path, why: &str) -> impl Future<Output = anyhow::Result<()>> + Send {
        std::future::ready(Err(anyhow!(
            "{why}. Local Studio leaves the process holding {} running; stop it, then reconnect.",
            socket_path.display()
        )))
    }

    fn tell(&self, line: &str) {
        self.0.notice(NoticeLevel::Info, line);
    }
}

async fn start(
    launch: &DaemonLaunch,
    socket: &Path,
    bundled: Option<&str>,
    interactive: bool,
    mailbox: &Mailbox,
) -> anyhow::Result<()> {
    let mut command = Command::new(&launch.program);
    command.args(["--mode", "daemon", "--daemon-socket"]).arg(socket);
    crate::workspace::process::set_search_path(&mut command);
    let stop = format!("{} shutdown --force --daemon-socket '{}'", launch.program, socket.display());
    let launcher = ProcessLauncher::new(command, socket, stop);
    let client = bundled.map_or(Build::THIS, |version| Build { version, id: BUNDLED_BUILD });
    let outcome = if interactive {
        launcher.launch_interactive(client, &Takeover(mailbox)).await
    } else {
        launcher.launch_background(client).await
    }
    .with_context(|| format!("start the Eukhe daemon {}", launch.program))?;
    if let Some(mut child) = outcome.spawned {
        std::thread::Builder::new()
            .name("eukhe-daemon-reaper".to_string())
            .spawn(move || child.wait())
            .context("watch the Eukhe daemon process")?;
    }
    Ok(())
}
