use std::collections::HashMap;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;

use semver::Version;
use serde::Deserialize;
use sigstore_verify::crypto::Sha256Hasher;
use sigstore_verify::trust_root::{SigstoreInstance, TrustedRoot};
use sigstore_verify::types::{Bundle, DerPublicKey, Sha256Hash};
use sigstore_verify::{IdentityMatcher, PublicKeyVerificationPolicy, VerificationPolicy, Verifier};
use tokio::io::AsyncWriteExt;
use tokio::process::Command;
use tokio::sync::{mpsc, watch};

use crate::mailbox::Mailbox;
use crate::model::Update;
use crate::studio::Studio;
use crate::workspace::{now_ms, process};

const RELEASES: &str = "https://github.com/Students-of-Local/local-studio/releases";
const WORKFLOW: &str =
    "https://github.com/Students-of-Local/local-studio/.github/workflows/release.yml@refs/heads/main";
const ISSUER: &str = "https://token.actions.githubusercontent.com";
const PLATFORM: &str = "linux-x64";
const FOLDER: &str = "local-studio";
const PARTS: [&str; 2] = ["local-studio", "bundle/local-studio"];
const CHECK_PERIOD: Duration = Duration::from_hours(6);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
const READ_TIMEOUT: Duration = Duration::from_mins(1);

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "ffi", derive(uniffi::Enum))]
pub enum AppUpdate {
    Checking,
    Current,
    Available { version: String },
    Downloading { version: String, percent: u8 },
    Installing { version: String },
    Installed { version: String },
    CheckFailed { message: String },
    Failed { version: String, message: String },
}

#[derive(Debug, Clone)]
pub enum ReleaseSigner {
    Workflow { identity: String },
    Key { pem: String },
}

#[derive(Debug, Clone)]
pub struct ReleaseSource {
    pub url: String,
    pub signer: ReleaseSigner,
}

impl Default for ReleaseSource {
    fn default() -> Self {
        Self { url: RELEASES.to_owned(), signer: ReleaseSigner::Workflow { identity: WORKFLOW.to_owned() } }
    }
}

pub(crate) enum Ask {
    Follow { install: PathBuf, source: ReleaseSource },
    Check,
    Install,
}

#[derive(Deserialize)]
struct Newest {
    version: Version,
}

#[derive(Deserialize)]
struct Release {
    version: Version,
    assets: HashMap<String, Asset>,
}

#[derive(Deserialize)]
struct Asset {
    url: String,
    sha256: Sha256Hash,
}

struct Follower {
    install: PathBuf,
    source: ReleaseSource,
    running: Version,
    http: reqwest::Client,
    mailbox: Arc<Mailbox>,
    engine: watch::Receiver<Option<PathBuf>>,
    found: Option<Version>,
    installed: bool,
}

impl Studio {
    pub fn follow_releases(&self, install: PathBuf, source: ReleaseSource) {
        self.updates.send(Ask::Follow { install, source }).ok();
    }

    pub fn check_for_update(&self) {
        self.updates.send(Ask::Check).ok();
    }

    pub fn install_update(&self) {
        self.updates.send(Ask::Install).ok();
    }
}

pub(crate) async fn serve(
    mut asks: mpsc::UnboundedReceiver<Ask>,
    mailbox: Arc<Mailbox>,
    engine: watch::Receiver<Option<PathBuf>>,
) {
    let (install, source) = loop {
        match asks.recv().await {
            Some(Ask::Follow { install, source }) => break (install, source),
            Some(Ask::Check | Ask::Install) => {}
            None => return,
        }
    };
    let mut follower = match Follower::new(install, source, Arc::clone(&mailbox), engine) {
        Ok(follower) => follower,
        Err(message) => return mailbox.push(Update::Release { state: AppUpdate::CheckFailed { message } }),
    };
    let mut timer = tokio::time::interval(CHECK_PERIOD);
    let mut engine_open = true;
    loop {
        tokio::select! {
            ask = asks.recv() => match ask {
                Some(Ask::Check) => follower.check().await,
                Some(Ask::Install) => follower.install().await,
                Some(Ask::Follow { .. }) => {}
                None => return,
            },
            _ = timer.tick() => follower.check().await,
            changed = follower.engine.changed(), if engine_open => {
                engine_open = changed.is_ok();
                follower.sweep().await;
            }
        }
    }
}

impl Follower {
    fn new(
        install: PathBuf,
        source: ReleaseSource,
        mailbox: Arc<Mailbox>,
        engine: watch::Receiver<Option<PathBuf>>,
    ) -> Result<Self, String> {
        let running = Version::parse(crate::VERSION)
            .map_err(|error| format!("{} is not a release version: {error}", crate::VERSION))?;
        Ok(Self { install, source, running, http: http()?, mailbox, engine, found: None, installed: false })
    }

    fn show(&self, state: AppUpdate) {
        self.mailbox.push(Update::Release { state });
    }

    async fn check(&mut self) {
        if self.installed {
            return;
        }
        if self.found.is_none() {
            self.show(AppUpdate::Checking);
        }
        match self.latest().await {
            Ok(version) if version > self.running => {
                self.show(AppUpdate::Available { version: version.to_string() });
                self.found = Some(version);
            }
            Ok(_) => {
                self.found = None;
                self.show(AppUpdate::Current);
            }
            Err(message) if self.found.is_none() => self.show(AppUpdate::CheckFailed { message }),
            Err(_) => {}
        }
    }

    async fn latest(&self) -> Result<Version, String> {
        let url = format!("{}/latest/download/release.json", self.source.url);
        let newest: Newest = serde_json::from_slice(&self.read(&url).await?)
            .map_err(|error| format!("Could not read {url}: {error}"))?;
        Ok(newest.version)
    }

    async fn install(&mut self) {
        let Some(version) = self.found.as_ref().filter(|_| !self.installed) else { return };
        let shown = version.to_string();
        match self.replace(version, &shown).await {
            Ok(()) => {
                self.installed = true;
                self.show(AppUpdate::Installed { version: shown });
            }
            Err(message) => self.show(AppUpdate::Failed { version: shown, message }),
        }
    }

    async fn replace(&self, version: &Version, shown: &str) -> Result<(), String> {
        self.show(AppUpdate::Downloading { version: shown.to_owned(), percent: 0 });
        let asset = self.verified(version).await?;
        let (parent, mut name) = self.stages()?;
        name.push(now_ms().to_string());
        let stage = parent.join(name);
        std::fs::create_dir(&stage).map_err(|error| format!("Could not create {}: {error}", stage.display()))?;
        let placed = self.place(&asset, &stage, shown).await;
        if placed.is_err() {
            tokio::fs::remove_dir_all(&stage).await.ok();
        }
        placed
    }

    async fn verified(&self, version: &Version) -> Result<Asset, String> {
        let base = format!("{}/download/v{version}", self.source.url);
        let listed = self.read(&format!("{base}/release.json")).await?;
        let proof = self.read(&format!("{base}/release.sigstore.json")).await?;
        let mut release = attested(&self.source.signer, &listed, &proof)?;
        if release.version != *version || release.version <= self.running {
            return Err(format!("The release says it is version {}, not {version}.", release.version));
        }
        release.assets.remove(PLATFORM).ok_or_else(|| format!("Release {version} has no {PLATFORM} download."))
    }

    async fn place(&self, asset: &Asset, stage: &Path, shown: &str) -> Result<(), String> {
        let archive = stage.join("download");
        let show = |percent| self.show(AppUpdate::Downloading { version: shown.to_owned(), percent });
        download(&self.http, &asset.url, &asset.sha256, &archive, show).await?;
        self.show(AppUpdate::Installing { version: shown.to_owned() });
        unpack(&archive, stage).await?;
        tokio::fs::remove_file(&archive).await.map_err(|error| format!("Could not clean up the download: {error}"))?;
        let fresh = stage.join(FOLDER);
        if let Some(part) = PARTS.into_iter().find(|part| !fresh.join(part).is_file()) {
            return Err(format!("The download has no {FOLDER}/{part}."));
        }
        let install = self.install.clone();
        tokio::task::spawn_blocking(move || exchange(&fresh, &install))
            .await
            .map_err(|error| format!("The install stopped: {error}"))?
    }

    async fn sweep(&mut self) {
        let Some(engine) = self.engine.borrow_and_update().clone().filter(|_| !self.installed) else { return };
        let Ok((parent, prefix)) = self.stages() else { return };
        tokio::task::spawn_blocking(move || {
            for entry in std::fs::read_dir(parent).into_iter().flatten().flatten() {
                let left = entry
                    .file_name()
                    .as_encoded_bytes()
                    .strip_prefix(prefix.as_encoded_bytes())
                    .is_some_and(|stamp| !stamp.is_empty() && stamp.iter().all(u8::is_ascii_digit));
                if left && !engine.starts_with(entry.path()) {
                    std::fs::remove_dir_all(entry.path()).ok();
                }
            }
        })
        .await
        .ok();
    }

    fn stages(&self) -> Result<(PathBuf, OsString), String> {
        let (Some(parent), Some(folder)) = (self.install.parent(), self.install.file_name()) else {
            return Err(format!("{} is not a folder Local Studio can replace.", self.install.display()));
        };
        let mut name = OsString::from(".");
        name.push(folder);
        name.push("-update-");
        Ok((parent.to_owned(), name))
    }

    async fn read(&self, url: &str) -> Result<Vec<u8>, String> {
        let body = get(&self.http, url).await?.bytes().await;
        body.map(Vec::from).map_err(|error| format!("Could not read {url}: {error}"))
    }
}

pub(crate) fn http() -> Result<reqwest::Client, String> {
    reqwest::Client::builder()
        .user_agent(concat!("local-studio/", env!("CARGO_PKG_VERSION")))
        .connect_timeout(CONNECT_TIMEOUT)
        .read_timeout(READ_TIMEOUT)
        .build()
        .map_err(|error| format!("Could not start the HTTP client: {error}"))
}

async fn get(http: &reqwest::Client, url: &str) -> Result<reqwest::Response, String> {
    let answer = http.get(url).send().await.map_err(|error| format!("Could not reach {url}: {error}"))?;
    if answer.status().is_success() {
        return Ok(answer);
    }
    Err(format!("{url} answered {}.", answer.status()))
}

pub(crate) async fn download(
    http: &reqwest::Client,
    url: &str,
    sha256: &Sha256Hash,
    archive: &Path,
    show: impl Fn(u8),
) -> Result<(), String> {
    let failed = |error: std::io::Error| format!("Could not write {}: {error}", archive.display());
    let mut answer = get(http, url).await?;
    let total = answer.content_length().unwrap_or(0).max(1);
    let mut file = tokio::fs::File::create(archive).await.map_err(failed)?;
    let mut hasher = Sha256Hasher::new();
    let (mut held, mut percent) = (0_u64, 0_u8);
    while let Some(chunk) = answer.chunk().await.map_err(|error| format!("The download of {url} stopped: {error}"))? {
        hasher.update(&chunk);
        file.write_all(&chunk).await.map_err(failed)?;
        held = held.saturating_add(u64::try_from(chunk.len()).unwrap_or(u64::MAX));
        let reached = u8::try_from(held.saturating_mul(100) / total).unwrap_or(100).min(100);
        if reached != percent {
            percent = reached;
            show(percent);
        }
    }
    file.flush().await.map_err(failed)?;
    let hash = hasher.finalize();
    if hash == *sha256 {
        return Ok(());
    }
    Err(format!("The download does not match its release: its sha256 is {hash}, not {sha256}."))
}

fn attested(signer: &ReleaseSigner, listed: &[u8], proof: &[u8]) -> Result<Release, String> {
    let refused = |error: &dyn std::fmt::Display| format!("The release is not signed by Local Studio: {error}");
    let bundle: Bundle = serde_json::from_slice(proof).map_err(|error| refused(&error))?;
    let root = TrustedRoot::from_embedded(SigstoreInstance::PublicGood).map_err(|error| refused(&error))?;
    let verifier = Verifier::new(&root).map_err(|error| refused(&error))?;
    match signer {
        ReleaseSigner::Workflow { identity } => {
            let policy = VerificationPolicy::new(IdentityMatcher::Uri(identity.clone()), ISSUER);
            verifier.verify(listed, &bundle, &policy)
        }
        ReleaseSigner::Key { pem } => {
            let key = DerPublicKey::from_pem(pem).map_err(|error| refused(&error))?;
            verifier.verify(listed, &bundle, &PublicKeyVerificationPolicy::new(key).skip_tlog_unsafe())
        }
    }
    .map_err(|error| refused(&error))?;
    serde_json::from_slice(listed).map_err(|error| format!("The release list cannot be read: {error}"))
}

pub(crate) async fn unpack(archive: &Path, stage: &Path) -> Result<(), String> {
    let mut command = Command::new("tar");
    command.arg("-xzf").arg(archive).arg("-C").arg(stage).stdin(Stdio::null()).kill_on_drop(true);
    process::set_search_path(command.as_std_mut());
    let output = command.output().await.map_err(|error| format!("Could not run tar: {error}"))?;
    if output.status.success() {
        return Ok(());
    }
    Err(format!("Could not unpack the download: {}", String::from_utf8_lossy(&output.stderr).trim()))
}

#[cfg(target_os = "linux")]
fn exchange(fresh: &Path, install: &Path) -> Result<(), String> {
    use rustix::fs::{renameat_with, syncfs, RenameFlags, CWD};

    let failed = |error: &dyn std::fmt::Display| format!("Could not replace {}: {error}", install.display());
    let held = std::fs::File::open(fresh).map_err(|error| failed(&error))?;
    syncfs(&held).map_err(|error| failed(&error))?;
    renameat_with(CWD, fresh, CWD, install, RenameFlags::EXCHANGE).map_err(|error| failed(&error))
}

#[cfg(not(target_os = "linux"))]
fn exchange(_fresh: &Path, install: &Path) -> Result<(), String> {
    Err(format!("Could not replace {}: Local Studio updates itself only on Linux.", install.display()))
}
