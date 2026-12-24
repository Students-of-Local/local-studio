use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::time::Duration;

use sigstore_verify::types::Sha256Hash;

use crate::mcp::Servers;
use crate::updates;
use crate::workspace::process;

const SERVER: &str = "lss";
const FOLDER: &str = "lss-0.3.0";
const RELEASE: &str = "https://github.com/Students-of-Local/magnus/releases/download/v0.3.0";
const SCRIPT: &str = "node_modules/@local-studio/search/dist/cli.js";
const MANIFEST: &str = include_str!("../../lss/package.json");
const LOCKFILE: &str = include_str!("../../lss/bun.lock");
const INSTALL_TIMEOUT: Duration = Duration::from_mins(5);

struct Build {
    name: &'static str,
    sha256: &'static str,
}

const BUILD: Option<Build> = if cfg!(all(target_os = "linux", target_arch = "x86_64")) {
    Some(Build {
        name: "magnus-0.3.0-linux-x86_64",
        sha256: "94c6913d0126f351c9b5a88b3756b7e87f905c52e84aebf8bce3227ee97a1625",
    })
} else if cfg!(all(target_os = "linux", target_arch = "aarch64")) {
    Some(Build {
        name: "magnus-0.3.0-linux-aarch64",
        sha256: "c31198818aa367097b8152a94a82b35feea7a18ff1ac2050fde7cdec88a40cdc",
    })
} else {
    None
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "ffi", derive(uniffi::Enum))]
pub enum LssUse {
    Off,
    Installing,
    On,
    NoBuild,
    NoBun,
    NoEukhe,
}

#[cfg_attr(feature = "ffi", uniffi::export)]
#[must_use]
pub fn lss_use_reason(state: LssUse) -> Option<String> {
    let reason = match state {
        LssUse::Off | LssUse::On => return None,
        LssUse::Installing => "Downloading Local Studio Search…",
        LssUse::NoBuild => "Local Studio Search has no build for this machine.",
        LssUse::NoBun => "bun is not installed, so Local Studio cannot start the search server.",
        LssUse::NoEukhe => "This Local Studio has no bundled eukhe binary to add the search server with.",
    };
    Some(reason.to_owned())
}

pub(crate) struct Lss {
    servers: Servers,
    folder: PathBuf,
    bun: Option<PathBuf>,
    env: Option<PathBuf>,
}

impl Lss {
    pub(crate) fn find(servers: Servers, data_dir: &Path) -> Self {
        Self { servers, folder: data_dir.join(FOLDER), bun: process::which("bun"), env: process::which("env") }
    }

    pub(crate) fn state(&self) -> Result<LssUse, String> {
        if self.servers.listed(SERVER)? {
            return Ok(LssUse::On);
        }
        Ok(if BUILD.is_none() {
            LssUse::NoBuild
        } else if self.bun.is_none() || self.env.is_none() {
            LssUse::NoBun
        } else if !self.servers.writable() {
            LssUse::NoEukhe
        } else {
            LssUse::Off
        })
    }

    pub(crate) fn installed(&self) -> bool {
        self.program().is_some_and(|program| program.is_file()) && self.folder.join(SCRIPT).is_file()
    }

    pub(crate) fn folder(&self) -> PathBuf {
        self.folder.clone()
    }

    fn program(&self) -> Option<PathBuf> {
        BUILD.map(|build| self.folder.join(build.name).join("lss"))
    }

    pub(crate) async fn add(&self) -> Result<(), String> {
        let (Some(program), Some(bun), Some(env)) = (self.program(), &self.bun, &self.env) else {
            return Err(self.state().ok().and_then(lss_use_reason).unwrap_or_default());
        };
        let mut binary = OsString::from("LSS_BIN=");
        binary.push(program);
        let script = self.folder.join(SCRIPT);
        let command = [env.as_os_str(), &binary, bun.as_os_str(), script.as_os_str(), OsStr::new("--compact")];
        self.servers.add(SERVER, &command).await
    }

    pub(crate) async fn remove(&self) -> Result<(), String> {
        self.servers.remove(SERVER).await
    }
}

pub(crate) async fn install(folder: &Path) -> Result<(), String> {
    let build = BUILD.ok_or_else(|| lss_use_reason(LssUse::NoBuild).unwrap_or_default())?;
    let stage = folder.with_extension("new");
    let failed = |error: std::io::Error| format!("Could not write {}: {error}", stage.display());
    if stage.exists() {
        tokio::fs::remove_dir_all(&stage).await.map_err(failed)?;
    }
    tokio::fs::create_dir_all(&stage).await.map_err(failed)?;
    tokio::fs::write(stage.join("package.json"), MANIFEST).await.map_err(failed)?;
    tokio::fs::write(stage.join("bun.lock"), LOCKFILE).await.map_err(failed)?;
    let wanted: Sha256Hash = build.sha256.parse().map_err(|error| format!("{}: {error}", build.name))?;
    let archive = stage.join("download");
    let url = format!("{RELEASE}/{}.tar.gz", build.name);
    updates::download(&updates::http()?, &url, &wanted, &archive, |_percent| {}).await?;
    updates::unpack(&archive, &stage).await?;
    tokio::fs::remove_file(&archive).await.map_err(failed)?;
    process::run_ok("bun", ["install", "--frozen-lockfile", "--production"], &stage, INSTALL_TIMEOUT).await?;
    if folder.exists() {
        tokio::fs::remove_dir_all(folder).await.map_err(failed)?;
    }
    tokio::fs::rename(&stage, folder).await.map_err(failed)
}
