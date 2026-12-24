use std::ffi::OsStr;
use std::path::{Path, PathBuf};

use crate::mcp::Servers;
use crate::workspace::process;

const SERVER: &str = "browser";
const BROWSERS: [&str; 3] = ["chromium", "chromium-browser", "google-chrome"];
const SERVER_SCRIPT: &str = "../browser/node_modules/@playwright/mcp/cli.js";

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
    servers: Servers,
    executable: Option<PathBuf>,
    bun: Option<PathBuf>,
    server: Option<PathBuf>,
}

struct Launch<'a> {
    bun: &'a Path,
    server: &'a Path,
    executable: &'a Path,
}

impl Browser {
    pub(crate) fn find(servers: Servers, executable: Option<String>) -> Self {
        let executable = match executable.filter(|path| !path.is_empty()) {
            Some(path) => Some(PathBuf::from(path)).filter(|path| path.is_file()),
            None => BROWSERS.into_iter().find_map(process::which),
        };
        let server = Path::new(env!("CARGO_MANIFEST_DIR")).join(SERVER_SCRIPT);
        Self {
            servers,
            executable,
            bun: process::which("bun"),
            server: server.canonicalize().ok().filter(|path| path.is_file()),
        }
    }

    pub(crate) fn state(&self) -> Result<BrowserUse, String> {
        if self.servers.listed(SERVER)? {
            return Ok(BrowserUse::On);
        }
        Ok(self.launch().map_or_else(|missing| missing, |_| BrowserUse::Off))
    }

    pub(crate) async fn set(&self, on: bool) -> Result<(), String> {
        if on {
            let launch = self.launch().map_err(|missing| browser_use_reason(missing).unwrap_or_default())?;
            let args = [
                launch.bun.as_os_str(),
                launch.server.as_os_str(),
                OsStr::new("--headless"),
                OsStr::new("--isolated"),
                OsStr::new("--snapshot-mode"),
                OsStr::new("none"),
                OsStr::new("--executable-path"),
                launch.executable.as_os_str(),
            ];
            return self.servers.add(SERVER, &args).await;
        }
        self.servers.remove(SERVER).await
    }

    fn launch(&self) -> Result<Launch<'_>, BrowserUse> {
        if !self.servers.writable() {
            return Err(BrowserUse::NoEukhe);
        }
        Ok(Launch {
            executable: self.executable.as_deref().ok_or(BrowserUse::NoBrowser)?,
            bun: self.bun.as_deref().ok_or(BrowserUse::NoBun)?,
            server: self.server.as_deref().ok_or(BrowserUse::NoServer)?,
        })
    }
}
