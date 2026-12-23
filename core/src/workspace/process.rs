use std::ffi::OsStr;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::pin::pin;
use std::process::Stdio;
use std::sync::LazyLock;
use std::time::{Duration, Instant};

use tokio::process::Command;

const STOP_GRACE: Duration = Duration::from_secs(5);

pub(crate) struct Output {
    pub(crate) code: Option<i32>,
    pub(crate) stdout: String,
    pub(crate) stderr: String,
}

impl Output {
    pub(crate) fn success(&self) -> bool {
        self.code == Some(0)
    }

    pub(crate) fn failure(&self) -> String {
        let text = self.stderr.trim();
        let text = if text.is_empty() { self.stdout.trim() } else { text };
        if text.is_empty() {
            return exit_text(self.code);
        }
        let mut failure = String::with_capacity(text.len());
        for line in text.lines().filter(|line| !line.trim().is_empty()).take(6) {
            if !failure.is_empty() {
                failure.push('\n');
            }
            failure.push_str(line);
        }
        failure
    }
}

pub(crate) fn exit_text(code: Option<i32>) -> String {
    format!("exited with status {}", code.map_or_else(|| "unknown".to_string(), |code| code.to_string()))
}

pub(crate) fn signal_pid_group(signal: &str, pid: u32) {
    let group = format!("-{pid}");
    let _ = std::process::Command::new("/bin/kill")
        .args([signal, "--", &group])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
}

fn signal_group(signal: &str, child: &std::process::Child) {
    signal_pid_group(signal, child.id());
}

pub(crate) fn stop_group(child: &mut std::process::Child, grace: Duration) {
    signal_group("-TERM", child);
    let deadline = Instant::now() + grace;
    while Instant::now() < deadline && !matches!(child.try_wait(), Ok(Some(_))) {
        std::thread::sleep(Duration::from_millis(50));
    }
    signal_group("-KILL", child);
    let _ = child.kill();
    let _ = child.wait();
}

pub(crate) fn own_group(command: &mut std::process::Command) {
    command.process_group(0);
    set_search_path(command);
}

pub(crate) fn set_search_path(command: &mut std::process::Command) {
    if let Ok(path) = std::env::join_paths(SEARCH_PATH.iter()) {
        command.env("PATH", path);
    }
}

static SEARCH_PATH: LazyLock<Vec<PathBuf>> = LazyLock::new(|| {
    let mut paths: Vec<PathBuf> =
        std::env::var_os("PATH").map(|value| std::env::split_paths(&value).collect()).unwrap_or_default();
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let user = std::env::var("USER").unwrap_or_default();
    let mut extra = vec![
        PathBuf::from("/opt/homebrew/bin"),
        PathBuf::from("/usr/local/bin"),
        PathBuf::from("/run/current-system/sw/bin"),
        PathBuf::from("/nix/var/nix/profiles/default/bin"),
        PathBuf::from(format!("/etc/profiles/per-user/{user}/bin")),
        PathBuf::from("/usr/bin"),
        PathBuf::from("/bin"),
    ];
    let in_home = [
        ".nix-profile/bin",
        ".bun/bin",
        ".local/bin",
        ".local/share/mise/shims",
        ".local/share/mise/installs/bun/latest/bin",
    ];
    extra.extend(home.iter().flat_map(|home| in_home.map(|dir| home.join(dir))));
    for path in extra {
        if !paths.contains(&path) {
            paths.push(path);
        }
    }
    paths
});

pub(crate) fn which(program: &str) -> Option<PathBuf> {
    SEARCH_PATH.iter().map(|dir| dir.join(program)).find(|candidate| candidate.is_file())
}

pub(crate) async fn run<I, S>(program: &str, args: I, cwd: &Path, timeout: Duration) -> Result<Output, String>
where
    I: IntoIterator<Item = S>,
    S: AsRef<OsStr>,
{
    let executable = which(program).ok_or_else(|| format!("`{program}` was not found on this Mac."))?;
    let mut command = Command::new(executable);
    command
        .args(args)
        .current_dir(cwd)
        .env("LC_ALL", "C")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_OPTIONAL_LOCKS", "0")
        .env("GH_PROMPT_DISABLED", "1")
        .env("GH_NO_UPDATE_NOTIFIER", "1")
        .env("NO_COLOR", "1")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    own_group(command.as_std_mut());
    let child = command.spawn().map_err(|error| format!("could not run {program}: {error}"))?;
    let group = child.id();
    let mut finished = pin!(child.wait_with_output());
    let Ok(output) = tokio::time::timeout(timeout, finished.as_mut()).await else {
        if let Some(group) = group {
            signal_pid_group("-TERM", group);
            let _ = tokio::time::timeout(STOP_GRACE, finished).await;
            signal_pid_group("-KILL", group);
        }
        return Err(format!("{program} timed out after {}s", timeout.as_secs()));
    };
    let output = output.map_err(|error| format!("{program} failed: {error}"))?;
    Ok(Output {
        code: output.status.code(),
        stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
    })
}

pub(crate) async fn run_ok<I, S>(program: &str, args: I, cwd: &Path, timeout: Duration) -> Result<String, String>
where
    I: IntoIterator<Item = S>,
    S: AsRef<OsStr>,
{
    let output = run(program, args, cwd, timeout).await?;
    if output.success() {
        Ok(output.stdout)
    } else {
        Err(output.failure())
    }
}
