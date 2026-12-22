use std::collections::HashMap;
use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use serde::de::IgnoredAny;
use serde::Deserialize;
use tokio::process::Command;

use crate::daemon;
use crate::studio::DaemonLaunch;
use crate::workspace::process;

const SERVER: &str = "browser";
const BROWSERS: [&str; 3] = ["chromium", "chromium-browser", "google-chrome"];
const SERVER_SCRIPT: &str = "../browser/node_modules/@playwright/mcp/cli.js";
const EUKHE_TIMEOUT: Duration = Duration::from_secs(30);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "ffi", derive(uniffi::Enum))]
pub enum BrowserUse {
    Off,
    On,
    NoBrowser,
    NoBun,
    NoServer,
    NoEukhe,
}

#[cfg_attr(feature = "ffi", uniffi::export)]
#[must_use]
pub fn browser_use_reason(state: BrowserUse) -> Option<String> {
    let reason = match state {
        BrowserUse::Off | BrowserUse::On => return None,
        BrowserUse::NoBrowser => "No Chromium or Google Chrome was found on PATH.",
        BrowserUse::NoBun => "bun is not installed, so Local Studio cannot start the browser server.",
        BrowserUse::NoServer => "The browser server is not installed: run bun install in its browser folder.",
        BrowserUse::NoEukhe => "This Local Studio has no bundled eukhe binary to add the browser server with.",
    };
    Some(reason.to_owned())
}

pub(crate) struct Browser {
    eukhe: Option<PathBuf>,
    settings: Option<PathBuf>,
    executable: Option<PathBuf>,
    bun: Option<PathBuf>,
    server: Option<PathBuf>,
}

struct Launch<'a> {
    eukhe: &'a Path,
    bun: &'a Path,
    server: &'a Path,
    executable: &'a Path,
}

#[expect(clippy::zero_sized_map_values, reason = "only the server names are read")]
#[derive(Deserialize)]
struct AgentSettings {
    #[serde(default, rename = "mcpServers")]
    mcp_servers: HashMap<String, IgnoredAny>,
}

impl Browser {
    pub(crate) fn find(launch: Option<&DaemonLaunch>, executable: Option<String>) -> Self {
        let executable = match executable.filter(|path| !path.is_empty()) {
            Some(path) => Some(PathBuf::from(path)).filter(|path| path.is_file()),
            None => BROWSERS.into_iter().find_map(process::which),
        };
        let server = Path::new(env!("CARGO_MANIFEST_DIR")).join(SERVER_SCRIPT);
        Self {
            eukhe: daemon::kernel_program(launch),
            settings: daemon::agent_dir().map(|dir| dir.join("settings.json")),
            executable,
            bun: process::which("bun"),
            server: server.canonicalize().ok().filter(|path| path.is_file()),
        }
    }

    pub(crate) fn state(&self) -> Result<BrowserUse, String> {
        if self.listed()? {
            return Ok(BrowserUse::On);
        }
        Ok(self.launch().map_or_else(|missing| missing, |_| BrowserUse::Off))
    }

    pub(crate) async fn set(&self, on: bool) -> Result<(), String> {
        if on {
            let launch = self.launch().map_err(|missing| browser_use_reason(missing).unwrap_or_default())?;
            let args = [
                OsStr::new("mcp"),
                OsStr::new("add"),
                OsStr::new(SERVER),
                OsStr::new("--force"),
                OsStr::new("--"),
                launch.bun.as_os_str(),
                launch.server.as_os_str(),
                OsStr::new("--headless"),
                OsStr::new("--isolated"),
                OsStr::new("--snapshot-mode"),
                OsStr::new("none"),
                OsStr::new("--executable-path"),
                launch.executable.as_os_str(),
            ];
            return eukhe(launch.eukhe, &args).await;
        }
        if !self.listed()? {
            return Ok(());
        }
        let program =
            self.eukhe.as_deref().ok_or_else(|| browser_use_reason(BrowserUse::NoEukhe).unwrap_or_default())?;
        eukhe(program, &[OsStr::new("mcp"), OsStr::new("remove"), OsStr::new(SERVER)]).await
    }

    fn listed(&self) -> Result<bool, String> {
        let Some(path) = self.settings.as_deref() else { return Ok(false) };
        let text = match std::fs::read(path) {
            Ok(text) => text,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(false),
            Err(error) => return Err(format!("Could not read {}: {error}", path.display())),
        };
        let settings: AgentSettings =
            serde_json::from_slice(&text).map_err(|error| format!("Could not read {}: {error}", path.display()))?;
        Ok(settings.mcp_servers.contains_key(SERVER))
    }

    fn launch(&self) -> Result<Launch<'_>, BrowserUse> {
        Ok(Launch {
            eukhe: self.eukhe.as_deref().ok_or(BrowserUse::NoEukhe)?,
            executable: self.executable.as_deref().ok_or(BrowserUse::NoBrowser)?,
            bun: self.bun.as_deref().ok_or(BrowserUse::NoBun)?,
            server: self.server.as_deref().ok_or(BrowserUse::NoServer)?,
        })
    }
}

async fn eukhe(program: &Path, args: &[&OsStr]) -> Result<(), String> {
    let mut command = Command::new(program);
    command
        .args(args)
        .env("NO_COLOR", "1")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    if let Some(path) = process::joined_path() {
        command.env("PATH", path);
    }
    let output = tokio::time::timeout(EUKHE_TIMEOUT, command.output())
        .await
        .map_err(|_elapsed| format!("{} did not answer within {} s.", program.display(), EUKHE_TIMEOUT.as_secs()))?
        .map_err(|error| format!("Could not run {}: {error}", program.display()))?;
    if output.status.success() {
        return Ok(());
    }
    let stderr = String::from_utf8_lossy(&output.stderr);
    let text = stderr.trim();
    Err(if text.is_empty() { format!("{} exited with {}.", program.display(), output.status) } else { text.to_owned() })
}
