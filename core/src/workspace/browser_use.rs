use std::fs;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use serde::Deserialize;
use serde_json::{Map, Value};
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::Command;

use super::model::{BrowserAccess, BrowserUseGrant, BrowserUseState, ComputerAccess};
use super::{process, Workspace};
use crate::model::{NoticeLevel, Update};

const CHECK_TIMEOUT: Duration = Duration::from_secs(10);
const ACTION_TIMEOUT: Duration = Duration::from_secs(15);
const INSTALL_TIMEOUT: Duration = Duration::from_mins(15);
const INSTALL_URL: &str = "https://raw.githubusercontent.com/Students-of-Local/local-studio-use/main/install.sh";

pub(crate) struct BrowserUse {
    state: Mutex<BrowserUseState>,
    install: Mutex<Option<u32>>,
}

impl Default for BrowserUse {
    fn default() -> Self {
        Self { state: Mutex::new(BrowserUseState::Checking), install: Mutex::new(None) }
    }
}

impl Workspace {
    pub(crate) fn start_browser_use(&self) {
        self.refresh_browser_use();
    }

    pub(crate) fn refresh_browser_use(&self) {
        let workspace = self.clone();
        self.inner.runtime.spawn(async move {
            workspace.set_browser_use(probe_state().await);
        });
    }

    pub(crate) fn install_browser_use(&self) {
        {
            let mut state = self.inner.browser_use.state.lock().unwrap_or_else(PoisonError::into_inner);
            if matches!(*state, BrowserUseState::Installing { .. }) {
                return;
            }
            *state = BrowserUseState::Installing { detail: Some("Downloading installer…".to_string()) };
        }
        let workspace = self.clone();
        self.inner.runtime.spawn(async move {
            workspace.run_browser_use_install().await;
        });
    }

    pub(crate) fn set_browser_access(&self, access: BrowserAccess) {
        let workspace = self.clone();
        self.inner.runtime.spawn(async move {
            let Some(program) = find_program() else {
                workspace.error("Install browser and computer use before changing permissions.");
                workspace.set_browser_use(BrowserUseState::NotInstalled);
                return;
            };
            let arg = match access {
                BrowserAccess::Ask => "ask",
                BrowserAccess::AllowAll => "allow-all",
            };
            if let Err(message) = run_program(&program, &[arg], ACTION_TIMEOUT).await {
                workspace.error(message);
            }
            workspace.set_browser_use(probe_state().await);
        });
    }

    pub(crate) fn set_computer_access(&self, access: ComputerAccess) {
        let workspace = self.clone();
        self.inner.runtime.spawn(async move {
            if let Err(message) = write_computer_access(access) {
                workspace.error(message);
            }
            workspace.set_browser_use(probe_state().await);
        });
    }

    pub(crate) fn open_browser_use_permissions(&self) {
        let workspace = self.clone();
        self.inner.runtime.spawn(async move {
            if let Err(message) = open_permissions_target().await {
                workspace.error(message);
            }
        });
    }

    pub(crate) fn stop_browser_use_install(&self) {
        if let Some(pid) = self.inner.browser_use.install.lock().unwrap_or_else(PoisonError::into_inner).take() {
            process::signal_pid_group("-TERM", pid);
        }
    }

    fn set_browser_use(&self, state: BrowserUseState) {
        state.clone_into(&mut self.inner.browser_use.state.lock().unwrap_or_else(PoisonError::into_inner));
        self.push(Update::BrowserUse { state });
    }

    async fn run_browser_use_install(&self) {
        self.push(Update::BrowserUse {
            state: BrowserUseState::Installing { detail: Some("Downloading installer…".to_string()) },
        });
        match tokio::time::timeout(INSTALL_TIMEOUT, self.execute_install()).await {
            Ok(Ok(())) => {
                if let Some(program) = find_program() {
                    if let Err(message) = run_program(&program, &["install", "--local-studio"], ACTION_TIMEOUT).await {
                        self.inner.mailbox.notice(NoticeLevel::Warning, message);
                    }
                }
                self.inner.mailbox.notice(NoticeLevel::Info, "Browser and computer use is installed.");
                self.set_browser_use(probe_state().await);
            }
            Ok(Err(message)) => self.set_browser_use(BrowserUseState::Failed { message }),
            Err(_) => self.set_browser_use(BrowserUseState::Failed { message: "Install timed out.".to_string() }),
        }
    }

    async fn execute_install(&self) -> Result<(), String> {
        let script = format!("curl -fsSL {INSTALL_URL} | sh");
        let mut child = command(Path::new("sh"), &["-c", &script])
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .process_group(0)
            .spawn()
            .map_err(|error| format!("Could not start installer: {error}"))?;
        *self.inner.browser_use.install.lock().unwrap_or_else(PoisonError::into_inner) = child.id();
        let (stdout, stderr) = (child.stdout.take(), child.stderr.take());
        let mut errors = Vec::new();
        tokio::join!(
            read_lines(stdout, |text| self.set_browser_use(BrowserUseState::Installing { detail: Some(text) })),
            read_lines(stderr, |text| errors.push(text)),
        );
        let status = child.wait().await;
        self.inner.browser_use.install.lock().unwrap_or_else(PoisonError::into_inner).take();
        let status = status.map_err(|error| format!("Installer stopped: {error}"))?;
        if status.success() {
            Ok(())
        } else {
            Err(format_failure(&errors, status.code()))
        }
    }
}

async fn read_lines<R: tokio::io::AsyncRead + Unpin>(stream: Option<R>, mut on_line: impl FnMut(String)) {
    let Some(stream) = stream else { return };
    let mut lines = BufReader::new(stream).lines();
    while let Ok(Some(line)) = lines.next_line().await {
        let text = line.trim();
        if !text.is_empty() {
            on_line(text.to_string());
        }
    }
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct StatusOutput {
    connected: bool,
    extension_version: Option<String>,
    mode: Option<String>,
    permission_mode: Option<String>,
    computer: Option<ComputerOutput>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct ComputerOutput {
    answered: bool,
    grants: Vec<GrantOutput>,
}

#[derive(Deserialize)]
struct GrantOutput {
    name: String,
    ok: bool,
    #[serde(default)]
    text: String,
}

async fn probe_state() -> BrowserUseState {
    let Some(program) = find_program() else {
        return BrowserUseState::NotInstalled;
    };
    let computer_access = read_computer_access();
    let extension_dir = release_path("extension").map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
    let status = tokio::time::timeout(CHECK_TIMEOUT, command(&program, &["status", "--json"]).output())
        .await
        .ok()
        .and_then(Result::ok)
        .and_then(|out| serde_json::from_slice::<StatusOutput>(&out.stdout).ok())
        .unwrap_or_default();
    let mode = status.mode.as_deref().or(status.permission_mode.as_deref()).unwrap_or("ask");
    let browser_access =
        if matches!(mode, "allow_all" | "yolo") { BrowserAccess::AllowAll } else { BrowserAccess::Ask };
    let computer = status.computer.unwrap_or_default();
    let grants =
        computer.grants.into_iter().map(|g| BrowserUseGrant { name: g.name, ok: g.ok, text: g.text }).collect();
    BrowserUseState::Ready {
        version: status.extension_version.unwrap_or_default(),
        connected: status.connected,
        browser_access,
        computer_access,
        computer_ready: computer.answered,
        extension_dir,
        grants,
    }
}

async fn run_program(program: &Path, args: &[&str], timeout: Duration) -> Result<(), String> {
    let output = tokio::time::timeout(timeout, command(program, args).output())
        .await
        .map_err(|_| format!("{} timed out.", program.display()))?
        .map_err(|error| format!("Could not run {}: {error}", program.display()))?;
    if output.status.success() {
        return Ok(());
    }
    let stderr = String::from_utf8_lossy(&output.stderr);
    let stdout = String::from_utf8_lossy(&output.stdout);
    let lines: Vec<String> =
        stderr.lines().chain(stdout.lines()).map(str::trim).filter(|l| !l.is_empty()).map(str::to_string).collect();
    Err(format_failure(&lines, output.status.code()))
}

async fn open_permissions_target() -> Result<(), String> {
    #[cfg(target_os = "macos")]
    let (program, target) = (
        Path::new("/usr/bin/open"),
        "x-apple.systempreferences:com.apple.preference.security?Privacy_Accessibility".to_string(),
    );
    #[cfg(not(target_os = "macos"))]
    let (program, target) = {
        let dir = release_path("extension").ok_or_else(|| "Could not find home directory.".to_string())?;
        (Path::new("xdg-open"), dir.to_string_lossy().into_owned())
    };
    run_program(program, &[&target], ACTION_TIMEOUT).await
}

fn find_program() -> Option<PathBuf> {
    let local = home_dir().map(|home| home.join(".local/bin/local-studio-browser"));
    [local, release_path("release/local-studio-browser")]
        .into_iter()
        .flatten()
        .find(|candidate| candidate.is_file())
        .or_else(|| process::which("local-studio-browser"))
}

fn home_dir() -> Option<PathBuf> {
    std::env::var_os("HOME").filter(|value| !value.is_empty()).map(PathBuf::from)
}

fn release_path(leaf: &str) -> Option<PathBuf> {
    let home = home_dir()?;
    #[cfg(target_os = "macos")]
    let base = home.join("Library/Application Support/Local Studio Browser");
    #[cfg(not(target_os = "macos"))]
    let base = std::env::var_os("XDG_DATA_HOME")
        .filter(|value| !value.is_empty())
        .map_or_else(|| home.join(".local/share"), PathBuf::from)
        .join("local-studio-browser");
    Some(base.join(leaf))
}

fn read_computer_access() -> ComputerAccess {
    let Some(path) = release_path("hands.json") else { return ComputerAccess::Default };
    let Ok(raw) = fs::read_to_string(path) else { return ComputerAccess::Default };
    let Ok(value) = serde_json::from_str::<Value>(&raw) else { return ComputerAccess::Default };
    match value.get("access").and_then(Value::as_str) {
        Some("read_only") => ComputerAccess::ReadOnly,
        Some("full") => ComputerAccess::Full,
        _ => ComputerAccess::Default,
    }
}

fn write_computer_access(access: ComputerAccess) -> Result<(), String> {
    let path = release_path("hands.json").ok_or_else(|| "Could not find home directory.".to_string())?;
    let mut map = match fs::read_to_string(&path) {
        Ok(raw) => serde_json::from_str::<Map<String, Value>>(&raw).unwrap_or_default(),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Map::new(),
        Err(error) => return Err(format!("Could not read {}: {error}", path.display())),
    };
    let value = match access {
        ComputerAccess::ReadOnly => "read_only",
        ComputerAccess::Default => "default",
        ComputerAccess::Full => "full",
    };
    map.insert("access".to_string(), Value::String(value.to_string()));
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|error| format!("Could not create {}: {error}", parent.display()))?;
    }
    let tmp = path.with_extension(format!("json.tmp-{}", std::process::id()));
    let encoded =
        serde_json::to_string_pretty(&Value::Object(map)).map_err(|error| format!("Encode failed: {error}"))?;
    fs::write(&tmp, format!("{encoded}\n")).map_err(|error| format!("Write failed: {error}"))?;
    fs::rename(&tmp, &path).map_err(|error| format!("Save failed: {error}"))
}

fn command(program: &Path, args: &[&str]) -> Command {
    let mut cmd = Command::new(program);
    cmd.args(args).stdin(Stdio::null()).env("NO_COLOR", "1").kill_on_drop(true);
    if let Some(path) = process::joined_path() {
        cmd.env("PATH", path);
    }
    cmd
}

fn format_failure(lines: &[String], code: Option<i32>) -> String {
    let text = lines.iter().rev().take(6).rev().cloned().collect::<Vec<_>>().join("\n");
    if text.is_empty() {
        format!("exited with status {}", code.map_or_else(|| "unknown".to_string(), |c| c.to_string()))
    } else {
        text
    }
}
