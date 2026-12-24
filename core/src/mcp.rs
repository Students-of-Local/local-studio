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

const EUKHE_TIMEOUT: Duration = Duration::from_secs(30);
const NO_EUKHE: &str = "This Local Studio has no bundled eukhe binary to change its MCP servers with.";

pub(crate) struct Servers {
    eukhe: Option<PathBuf>,
    settings: Option<PathBuf>,
}

#[expect(clippy::zero_sized_map_values, reason = "only the server names are read")]
#[derive(Deserialize)]
struct AgentSettings {
    #[serde(default, rename = "mcpServers")]
    mcp_servers: HashMap<String, IgnoredAny>,
}

impl Servers {
    pub(crate) fn find(launch: Option<&DaemonLaunch>) -> Self {
        Self {
            eukhe: daemon::kernel_program(launch),
            settings: daemon::agent_dir().map(|dir| dir.join("settings.json")),
        }
    }

    pub(crate) const fn writable(&self) -> bool {
        self.eukhe.is_some()
    }

    pub(crate) fn listed(&self, server: &str) -> Result<bool, String> {
        let Some(path) = self.settings.as_deref() else { return Ok(false) };
        let text = match std::fs::read(path) {
            Ok(text) => text,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(false),
            Err(error) => return Err(format!("Could not read {}: {error}", path.display())),
        };
        let settings: AgentSettings =
            serde_json::from_slice(&text).map_err(|error| format!("Could not read {}: {error}", path.display()))?;
        Ok(settings.mcp_servers.contains_key(server))
    }

    pub(crate) async fn add(&self, server: &str, command: &[&OsStr]) -> Result<(), String> {
        let head = ["mcp", "add", server, "--force", "--"].map(OsStr::new);
        self.eukhe(head.into_iter().chain(command.iter().copied())).await
    }

    pub(crate) async fn remove(&self, server: &str) -> Result<(), String> {
        if !self.listed(server)? {
            return Ok(());
        }
        self.eukhe(["mcp", "remove", server].map(OsStr::new)).await
    }

    async fn eukhe<'a>(&self, args: impl IntoIterator<Item = &'a OsStr>) -> Result<(), String> {
        let program: &Path = self.eukhe.as_deref().ok_or(NO_EUKHE)?;
        let mut command = Command::new(program);
        command
            .args(args)
            .env("NO_COLOR", "1")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        process::set_search_path(command.as_std_mut());
        let output = tokio::time::timeout(EUKHE_TIMEOUT, command.output())
            .await
            .map_err(|_elapsed| format!("{} did not answer within {} s.", program.display(), EUKHE_TIMEOUT.as_secs()))?
            .map_err(|error| format!("Could not run {}: {error}", program.display()))?;
        if output.status.success() {
            return Ok(());
        }
        let stderr = String::from_utf8_lossy(&output.stderr);
        let text = stderr.trim();
        Err(if text.is_empty() {
            format!("{} exited with {}.", program.display(), output.status)
        } else {
            text.to_owned()
        })
    }
}
