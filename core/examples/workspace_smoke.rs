use std::borrow::Cow;
use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

use anyhow::{bail, ensure, Context};
use local_studio_core::{
    Branch, ColorScheme, Delivery, Device, DiffLineKind, DiffScope, FileContent, FileDiff, FileEntry, GitStatus,
    Keybinding, LocalDashboard, LocalSnapshot, MergeMethod, NewThreadWorkspace, ProjectScript, ProjectSettings,
    ProviderStatus, PullRequestDetail, SearchHit, SendShortcut, Settings, SetupStage, SetupStageState, Shelf,
    SnapshotSound, Studio, StudioConfig, TerminalColor, TerminalFrame, TerminalKey, TerminalKeyAction, TerminalMods,
    TerminalMouse, TerminalMouseAction, TerminalMouseButton, TerminalPoint, TerminalRow, TerminalScroll,
    TerminalSelect, TerminalSize, ThreadRow, ThreadStatus, UndoOutcome, Update, UsageReport, WorktreeChoice,
    WritingStyle,
};

mod support;

use support::history;
use support::real_model::{self, thread_settings};
use support::scratch::{arguments, which, Scratch};
use support::session::{prompt, Fold};

type Harness = support::session::Session<View>;

const PNG: &[u8] = &[
    0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44, 0x52, 0x00, 0x00, 0x00,
    0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1f, 0x15, 0xc4, 0x89, 0x00, 0x00, 0x00, 0x0d, 0x49,
    0x44, 0x41, 0x54, 0x78, 0x9c, 0x63, 0x00, 0x01, 0x00, 0x00, 0x05, 0x00, 0x01, 0x0d, 0x0a, 0x2d, 0xb4, 0x00, 0x00,
    0x00, 0x00, 0x49, 0x45, 0x4e, 0x44, 0xae, 0x42, 0x60, 0x82,
];

#[derive(Default)]
struct View {
    next: u32,
    threads: Vec<ThreadRow>,
    statuses: Vec<(String, GitStatus)>,
    branches: Vec<(String, Vec<Branch>, u32)>,
    diffs: Vec<(String, Vec<FileDiff>)>,
    files: Vec<(String, Vec<FileEntry>)>,
    contents: Vec<(String, String, FileContent)>,
    hits: Vec<(String, Vec<SearchHit>)>,
    terminals: Vec<(String, String)>,
    screens: HashMap<String, Screen>,
    texts: Vec<(String, String)>,
    exited: Vec<(String, Option<i32>)>,
    local: Vec<(String, LocalSnapshot)>,
    dashboards: Vec<LocalDashboard>,
    providers: Option<Vec<ProviderStatus>>,
    settings: Option<Settings>,
    keybindings: Option<Vec<Keybinding>>,
    done: Vec<(String, String)>,
    failed: Vec<(String, String)>,
    details: Vec<(String, PullRequestDetail)>,
    devices: Vec<(String, Vec<Device>)>,
    project_scripts: Vec<(String, Vec<ProjectScript>)>,
    project_settings: Vec<(String, ProjectSettings, Settings)>,
    setups: Vec<(String, Vec<SetupStage>, bool, Option<String>)>,
    pulls: Vec<String>,
    undone: HashMap<String, UndoOutcome>,
}

impl View {
    fn failure(&self, request: &str) -> Option<&str> {
        self.failed.iter().find(|(id, _)| id == request).map(|(_, message)| message.as_str())
    }

    fn answered(&self, request: &str) -> bool {
        self.failure(request).is_some()
            || self.done.iter().any(|(id, _)| id == request)
            || self.branches.iter().any(|(id, _, _)| id == request)
            || self.diffs.iter().any(|(id, _)| id == request)
            || self.files.iter().any(|(id, _)| id == request)
            || self.contents.iter().any(|(id, _, _)| id == request)
            || self.hits.iter().any(|(id, _)| id == request)
            || self.terminals.iter().any(|(id, _)| id == request)
            || self.local.iter().any(|(id, _)| id == request)
            || self.details.iter().any(|(id, _)| id == request)
            || self.devices.iter().any(|(id, _)| id == request)
            || self.pulls.iter().any(|id| id == request)
            || self.texts.iter().any(|(id, _)| id == request)
    }

    fn screen(&self, terminal: &str) -> Option<&Screen> {
        self.screens.get(terminal)
    }

    fn terminal_shows(&self, terminal: &str, text: &str) -> bool {
        self.screen(terminal).is_some_and(|screen| screen.lines.iter().any(|line| line.contains(text)))
    }

    fn text(&self, request: &str) -> Option<&str> {
        self.texts.iter().find(|(id, _)| id == request).map(|(_, text)| text.as_str())
    }

    fn frame(&mut self, terminal: String, frame: &TerminalFrame) {
        self.screens.entry(terminal).or_default().apply(frame);
    }

    fn status(&self, project: &str) -> Option<&GitStatus> {
        self.statuses.iter().rev().find(|(id, _)| id == project).map(|(_, status)| status)
    }
}

#[derive(Default)]
struct Screen {
    cols: u16,
    rows: u16,
    lines: Vec<String>,
    reds: usize,
    frames: usize,
    has_selection: bool,
    scrollback_len: u64,
    viewport_offset: u64,
}

impl Screen {
    fn apply(&mut self, frame: &TerminalFrame) {
        if frame.full || self.cols != frame.cols || self.rows != frame.rows {
            self.lines = vec![String::new(); usize::from(frame.rows)];
            self.reds = 0;
        }
        self.cols = frame.cols;
        self.rows = frame.rows;
        for row in &frame.dirty {
            if let Some(line) = self.lines.get_mut(usize::from(row.index)) {
                write_row(line, row);
            }
            self.reds += row
                .runs
                .iter()
                .filter(|run| run.text.contains("red") && run.style.foreground == TerminalColor::Palette { index: 1 })
                .count();
        }
        self.frames += 1;
        self.has_selection = frame.has_selection;
        self.scrollback_len = frame.scrollback_len;
        self.viewport_offset = frame.viewport_offset;
    }

    fn row_of(&self, text: &str) -> Option<u16> {
        self.lines.iter().position(|line| line.trim_end() == text).and_then(|index| u16::try_from(index).ok())
    }
}

fn write_row(line: &mut String, row: &TerminalRow) {
    line.clear();
    let mut column = 0;
    for run in &row.runs {
        line.extend((column..run.column).map(|_| ' '));
        line.push_str(&run.text);
        column = run.column + run.cells;
    }
}

impl Harness {
    fn request(&mut self) -> String {
        self.view.next += 1;
        format!("r{}", self.view.next)
    }

    fn pump_find<T>(
        &mut self,
        step: &str,
        what: &'static str,
        find: impl Fn(&View) -> Option<&T>,
    ) -> anyhow::Result<&T> {
        self.pump(step, |view| find(view).is_some())?;
        find(&self.view).context(what)
    }

    fn answer(&mut self, step: &str, request: &str) -> anyhow::Result<()> {
        self.pump(step, |view| view.answered(request))?;
        self.view.failure(request).map_or(Ok(()), |message| Err(anyhow::anyhow!("{step} failed: {message}")))
    }

    fn refused(&mut self, step: &str, request: &str, needle: &str, what: &str) -> anyhow::Result<()> {
        self.pump(step, |view| view.answered(request))?;
        ensure!(self.view.failure(request).is_some_and(|message| message.contains(needle)), "{what}");
        Ok(())
    }

    fn answer_with<'a, T>(
        &'a mut self,
        step: &str,
        request: &str,
        what: &'static str,
        take: impl FnOnce(&'a mut View) -> Option<T>,
    ) -> anyhow::Result<T> {
        self.answer(step, request)?;
        take(&mut self.view).context(what)
    }
}

impl Fold for View {
    const STEP: Duration = Duration::from_secs(90);

    fn apply(&mut self, update: Update) -> anyhow::Result<()> {
        match update {
            Update::Threads { threads } => self.threads = threads,
            Update::GitStatus { project, status } => self.statuses.push((project, status)),
            Update::Branches { request, branches, total } => self.branches.push((request, branches, total)),
            Update::Diff { request, files } => self.diffs.push((request, files)),
            Update::Files { request, entries } => self.files.push((request, entries)),
            Update::FileContent { request, path, content } => self.contents.push((request, path, content)),
            Update::SearchResults { request, results } => self.hits.push((request, results)),
            Update::TerminalOpened { request, terminal } => self.terminals.push((request, terminal)),
            Update::TerminalFrame { terminal, frame } => self.frame(terminal, &frame),
            Update::TerminalText { request, text, .. } => self.texts.push((request, text)),
            Update::TerminalExited { terminal, code } => self.exited.push((terminal, code)),
            Update::Local { request, snapshot } => self.local.push((request, snapshot)),
            Update::LocalDashboard { dashboard } => self.dashboards.push(dashboard),
            Update::Providers { providers, .. } => self.providers = Some(providers),
            Update::Settings { settings } => self.settings = Some(settings),
            Update::Keybindings { bindings } => self.keybindings = Some(bindings),
            Update::PullRequestDetail { request, detail } => self.details.push((request, detail)),
            Update::Devices { request, devices } => self.devices.push((request, devices)),
            Update::PullRequests { request, .. } => self.pulls.push(request),
            Update::TurnUndone { request, outcome, .. } => {
                self.undone.insert(request, outcome);
            }
            Update::ProjectScripts { project, scripts } => self.project_scripts.push((project, scripts)),
            Update::ProjectSettings { project, settings, effective } => {
                self.project_settings.push((project, settings, effective));
            }
            Update::WorktreeSetup { thread, stages, done, error } => {
                if done {
                    println!(
                        "     setup {thread}: {:?} error {error:?}",
                        stages.iter().map(|stage| (&stage.name, stage.state, &stage.output_tail)).collect::<Vec<_>>()
                    );
                }
                self.setups.push((thread, stages, done, error));
            }
            Update::RequestDone { request, message } => {
                println!("     done {request}: {message}");
                self.done.push((request, message));
            }
            Update::RequestFailed { request, message } => {
                println!("     failed {request}: {message}");
                self.failed.push((request, message));
            }
            Update::Transcript { .. }
            | Update::ThreadStarted { .. }
            | Update::Connection { .. }
            | Update::Projects { .. }
            | Update::Usage { .. }
            | Update::Notice { .. }
            | Update::Thread { .. }
            | Update::ArchivedThreads { .. }
            | Update::ThreadSearch { .. }
            | Update::Queue { .. }
            | Update::ComposerText { .. }
            | Update::Suggestion { .. }
            | Update::Models { .. }
            | Update::DaemonDefault { .. }
            | Update::Commands { .. }
            | Update::Skills { .. }
            | Update::Subagents { .. }
            | Update::Swarms { .. }
            | Update::MessageImage { .. }
            | Update::Notification { .. }
            | Update::ComputerUse { .. }
            | Update::ComputerBar { .. }
            | Update::ComputerSwitch { .. }
            | Update::BrowserUse { .. }
            | Update::LssUse { .. }
            | Update::TurnDiff { .. }
            | Update::ProviderModels { .. }
            | Update::Daemon { .. }
            | Update::Sent { .. }
            | Update::Remote { .. }
            | Update::Release { .. }
            | Update::RemotePairing { .. }
            | Update::Kernel { .. }
            | Update::Distills { .. }
            | Update::Optimizer { .. }
            | Update::Optimization { .. } => {}
        }
        Ok(())
    }
}

fn git(dir: &Path, args: &[&str]) -> anyhow::Result<String> {
    let output = Command::new("git").arg("-C").arg(dir).args(args).env("LC_ALL", "C").output()?;
    ensure!(output.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&output.stderr));
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

fn git_each(dir: &Path, commands: &[&[&str]]) -> anyhow::Result<()> {
    commands.iter().try_for_each(|args| git(dir, args).map(drop))
}

fn write_files(dir: &Path, files: &[(&str, &str)]) -> std::io::Result<()> {
    files.iter().try_for_each(|(path, text)| std::fs::write(dir.join(path), text))
}

fn make_repo(repo: &Path) -> anyhow::Result<()> {
    std::fs::create_dir_all(repo.join("src"))?;
    write_files(
        repo,
        &[
            ("README.md", "# Smoke\n\nfirst line\nsecond line\nthird line\n"),
            ("src/main.rs", "fn main() {\n    println!(\"hello workspace\");\n}\n"),
            (".gitignore", "ignored.txt\n"),
        ],
    )?;
    std::fs::write(repo.join("logo.png"), PNG)?;
    git_each(
        repo,
        &[
            &["init", "--quiet", "-b", "main"],
            &["config", "user.name", "Local Studio Smoke"],
            &["config", "user.email", "smoke@localhost"],
            &["config", "commit.gpgsign", "false"],
            &["add", "-A"],
            &["commit", "--quiet", "-m", "Initial commit"],
            &["checkout", "--quiet", "-b", "feature"],
        ],
    )?;
    std::fs::write(repo.join("src/lib.rs"), "pub fn feature() -> u32 {\n    42\n}\n")?;
    git_each(repo, &[&["add", "-A"], &["commit", "--quiet", "-m", "Add feature"]])?;
    write_files(
        repo,
        &[
            ("README.md", "# Smoke\n\nfirst line\nsecond line changed\nthird line\n"),
            ("notes.txt", "untracked notes\n"),
            ("ignored.txt", "ignored\n"),
        ],
    )?;
    std::os::unix::fs::symlink("/etc/hosts", repo.join("escape"))?;
    Ok(())
}

const GENERATED_MARK: &str = "smokegen";

const PR_TEMPLATE: &str = "## Summary\n\n## Testing\n";

const HOLD_WATCH: &str = r#"#!/bin/sh
case "$*" in *"--absolute-git-dir --git-common-dir")
  if mv "$FAKE_GH_DIR/hold-watch" "$FAKE_GH_DIR/held-watch" 2>/dev/null; then
    while [ -e "$FAKE_GH_DIR/held-watch" ]; do sleep 0.1; done
  fi ;;
esac
"#;

const FAKE_GH: &str = r#"#!/bin/sh
case "$1 $2" in
  "pr view")
    if mv "$FAKE_GH_DIR/hold-$3" "$FAKE_GH_DIR/held-$3" 2>/dev/null; then
      while [ -e "$FAKE_GH_DIR/held-$3" ]; do sleep 0.1; done
    fi
    view="$FAKE_GH_DIR/pr-view-$3.json"; [ -f "$view" ] || view="$FAKE_GH_DIR/pr-view.json"; cat "$view" ;;
  "pr diff") cat "$FAKE_GH_DIR/pr-diff.patch" ;;
  "pr list") case "$*" in *"--head watched"*) cat "$FAKE_GH_DIR/pr-list.json" ;; *) echo "[]" ;; esac ;;
  "pr checkout") git checkout --quiet -B "pr-$3" ;;
  "pr merge") echo "$@" > "$FAKE_GH_DIR/last-merge.txt" ;;
  "pr create") printf '%s\n' "$@" > "$FAKE_GH_DIR/last-create.txt"; echo "https://github.com/smoke/repo/pull/7" ;;
  "repo view") echo '{"mergeCommitAllowed":false,"squashMergeAllowed":true,"rebaseMergeAllowed":true}' ;;
  "api "*) cat "$FAKE_GH_DIR/review-comments.json" ;;
  "repo create")
    git init --quiet --bare "$FAKE_GH_DIR/remote.git" &&
      git remote add origin "$FAKE_GH_DIR/remote.git" &&
      git push --quiet -u origin HEAD 2>/dev/null &&
      echo "https://github.com/smoke/$3" ;;
  *) echo "fake gh: unsupported $*" >&2; exit 1 ;;
esac
"#;

const PR_LIST: &str = r#"[{"number":7,"title":"Add feature","url":"https://github.com/smoke/repo/pull/7","state":"MERGED",
"headRefName":"watched","baseRefName":"main","statusCheckRollup":[]}]"#;

const LOCAL_STUDIO_JSON: &str = r#"{
  // JSONC is tolerated
  "scripts": [
    { "name": "Echo", "command": "echo setup-ran-in-$(basename \"$LOCAL_STUDIO_WORKTREE_PATH\")", "runOnWorktreeCreate": true, "async": false },
    { "name": "Hello", "command": "echo script-ran", "icon": "test" },
  ],
}
"#;

const PR_VIEW: &str = r#"{"number":7,"title":"Add feature","url":"https://github.com/smoke/repo/pull/7","state":"OPEN",
"headRefName":"feature","baseRefName":"main",
"statusCheckRollup":[{"__typename":"CheckRun","name":"build","status":"COMPLETED","conclusion":"SUCCESS","detailsUrl":"https://ci.example/1"},
{"__typename":"StatusContext","context":"lint","state":"PENDING","targetUrl":""}],
"body":"Adds the feature.\n\nDetails follow.","author":{"login":"alice"},"createdAt":"2026-11-01T10:00:00Z",
"comments":[{"author":{"login":"bob"},"body":"Looks good\nmore","createdAt":"2026-11-01T12:00:00Z"}],
"reviews":[{"author":{"login":"carol"},"state":"APPROVED","body":"","submittedAt":"2026-11-02T09:00:00Z"}],
"commits":[{"oid":"abc123","messageHeadline":"Add feature","committedDate":"2026-11-01T09:30:00Z","authors":[{"login":"alice","name":"Alice"}]}],
"mergedAt":null,"mergedBy":null,"closedAt":null}"#;

const PR_DIFF: &str = "diff --git a/src/lib.rs b/src/lib.rs
new file mode 100644
index 0000000..1111111
--- /dev/null
+++ b/src/lib.rs
@@ -0,0 +1,3 @@
+pub fn feature() -> u32 {
+    42
+}
";

const REVIEW_COMMENTS: &str = r#"[{"user":{"login":"dave"},"body":"nit: name","created_at":"2026-11-01T11:00:00Z","path":"src/lib.rs","line":2}]"#;

const FAKE_NVIDIA_SMI: &str = r"#!/bin/sh
case $1 in --query-gpu=*)
  printf '0, GPU-smoke-0, NVIDIA RTX PRO 6000 Blackwell Workstation Edition, 95000, 97887, 275.40, 275.00, 65, 100\n'
  printf '1, GPU-smoke-1, NVIDIA RTX PRO 6000 Blackwell Workstation Edition, 96000, 97887, 276.00, 275.00, 48, 100\n' ;;
esac
";

fn serve_stub_engine(listener: &TcpListener, born: Instant) {
    for mut stream in listener.incoming().flatten() {
        let mut request = Vec::new();
        let mut buffer = [0_u8; 1024];
        while !request.windows(4).any(|window| window == b"\r\n\r\n") {
            let Ok(read @ 1..) = stream.read(&mut buffer) else { break };
            request.extend_from_slice(buffer.get(..read).unwrap_or_default());
        }
        let path = request.split(|&byte| byte == b' ').nth(1).unwrap_or_default();
        let elapsed = born.elapsed().as_millis();
        let ttft_millis = elapsed / 1000 * 346;
        let (kind, body) = match path {
            b"/v1/models" => ("application/json", Cow::Borrowed(r#"{"data":[{"id":"smoke-model"}]}"#)),
            b"/metrics" => (
                "text/plain; version=0.0.4",
                Cow::Owned(format!(
                    "vllm:generation_tokens_total{{model_name=\"smoke-model\"}} {}\nvllm:prompt_tokens_total{{model_name=\"smoke-model\"}} {}\nvllm:num_requests_running 4\nvllm:num_requests_waiting 0\nvllm:kv_cache_usage_perc 0.04\nvllm:time_to_first_token_seconds_sum {}.{:03}\nvllm:time_to_first_token_seconds_count {}\n",
                    elapsed * 2 / 5,
                    elapsed * 2,
                    ttft_millis / 1000,
                    ttft_millis % 1000,
                    elapsed / 1000,
                )),
            ),
            _ => ("application/json", Cow::Borrowed("{}")),
        };
        let _ = write!(
            stream,
            "HTTP/1.1 200 OK\r\ncontent-type: {kind}\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
            body.len()
        );
    }
}

fn write_executable(path: &Path, script: &str) -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    std::fs::write(path, script)?;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755))
}

fn start_stub_engine(bin: &Path) -> anyhow::Result<u16> {
    write_executable(&bin.join("nvidia-smi"), FAKE_NVIDIA_SMI)?;
    let listener = TcpListener::bind("127.0.0.1:0")?;
    let port = listener.local_addr()?.port();
    let born = Instant::now();
    std::thread::spawn(move || serve_stub_engine(&listener, born));
    Ok(port)
}

fn install_fake_gh(root: &Path) -> anyhow::Result<PathBuf> {
    let bin = root.join("bin");
    let fixtures = root.join("fake-gh");
    for dir in [&bin, &fixtures] {
        std::fs::create_dir_all(dir)?;
    }
    write_files(
        &fixtures,
        &[
            ("pr-view.json", PR_VIEW),
            ("pr-diff.patch", PR_DIFF),
            ("review-comments.json", REVIEW_COMMENTS),
            ("pr-list.json", PR_LIST),
        ],
    )?;
    write_executable(&bin.join("gh"), FAKE_GH)?;
    let path = std::env::var_os("PATH").unwrap_or_default();
    let git = std::env::split_paths(&path).map(|dir| dir.join("git")).find(|git| git.is_file()).context("no git")?;
    write_executable(&bin.join("git"), &format!("{HOLD_WATCH}exec '{}' \"$@\"\n", git.display()))?;
    let joined = std::env::join_paths(std::iter::once(bin).chain(std::env::split_paths(&path)))?;
    std::env::set_var("PATH", joined);
    std::env::set_var("FAKE_GH_DIR", &fixtures);
    Ok(fixtures)
}

fn main() -> anyhow::Result<()> {
    let [daemon] = arguments("usage: workspace_smoke <eukhe> [scratch dir, default /tmp/ls-r2]")?;
    let base = std::env::args_os().nth(2).map_or_else(|| PathBuf::from("/tmp/ls-r2"), PathBuf::from);
    let root = base.join(format!("run-{}", std::process::id()));
    let repo = root.join("repo");
    let scratch = Scratch::open(&daemon, &root)?;
    let _credentials = real_model::install(&scratch.agent)?;
    make_repo(&repo)?;
    let repo = repo.canonicalize()?;
    let port = TcpListener::bind("127.0.0.1:0")?.local_addr()?.port();
    let fixtures = install_fake_gh(&root)?;
    let engine = start_stub_engine(&root.join("bin"))?;
    println!("     stub engine on port {engine}");
    std::env::set_var("LOCAL_STUDIO_CONTROLLER_URL", format!("http://127.0.0.1:{port}"));
    let config = StudioConfig {
        controller_main: Some(concat!(env!("CARGO_MANIFEST_DIR"), "/../controller/src/main.ts").to_owned()),
        ..scratch.config()
    };
    let outcome = drive(&config, &repo, port, &fixtures);
    scratch.finish(outcome)?;
    println!("PASS workspace smoke ({})", root.display());
    Ok(())
}

fn drive(config: &StudioConfig, repo: &Path, port: u16, fixtures: &Path) -> anyhow::Result<()> {
    Harness::run(config.clone(), View::default(), |harness| first_run(harness, repo, port, fixtures))?;
    ensure!(
        TcpStream::connect(("127.0.0.1", port)).is_err(),
        "the Local controller on port {port} is still running after shutdown"
    );
    println!("ok   controller stopped with the studio");
    Harness::run(config.clone(), View::default(), |harness| second_run(harness, &repo.to_string_lossy()))
}

fn first_run(harness: &mut Harness, repo: &Path, port: u16, fixtures: &Path) -> anyhow::Result<()> {
    let project = git_basics(harness, repo)?;
    for step in [diffs_and_worktree, files, terminal_and_commit] {
        step(harness, &project)?;
    }
    forge(harness, &project, fixtures)?;
    missing_upstream(harness, fixtures)?;
    late_watch(harness, fixtures)?;
    worktree_history(harness, fixtures)?;
    devices(harness)?;
    for step in [settings_providers_usage, project_scripts_and_settings, worktree_setup, worktree_status] {
        step(harness, &project)?;
    }
    for step in [thread_links_and_forge, text_generation_and_cleanup] {
        step(harness, &project, fixtures)?;
    }
    sweep_spares_a_start(harness, &project)?;
    cleanup_on_delete(harness)?;
    worktree_default_without_git(harness, &repo.with_file_name("plain"))?;
    local(harness, port)
}

fn project_scripts_and_settings(harness: &mut Harness, project: &str) -> anyhow::Result<()> {
    std::fs::write(Path::new(project).join("local-studio.json"), LOCAL_STUDIO_JSON)?;
    let request = harness.request();
    harness.studio.import_project_scripts(request.clone(), project.to_owned());
    harness.answer("import scripts from local-studio.json (JSONC)", &request)?;
    harness.pump("imported scripts pushed", |view| {
        view.project_scripts
            .iter()
            .rev()
            .find(|(owner, _)| *owner == project)
            .is_some_and(|(_, scripts)| scripts.len() == 2)
    })?;
    let mut scripts = harness.view.project_scripts.pop().map(|(_, scripts)| scripts).unwrap_or_default();
    println!("     scripts {:?}", scripts.iter().map(|script| (&script.id, &script.command)).collect::<Vec<_>>());
    let count = scripts.len();
    let [echo, hello] = scripts.as_mut_slice() else { bail!("{count} scripts imported, expected two") };
    ensure!(echo.id == "echo" && echo.run_on_worktree_setup && echo.wait_for_setup, "setup script flags imported");
    ensure!(hello.id == "hello" && hello.icon.as_deref() == Some("test"), "second script imported");
    hello.keybinding = Some("CMD+SHIFT+1".to_owned());
    harness.studio.set_project_scripts(project.to_owned(), scripts);
    harness.pump("scripts edited", |view| {
        view.project_scripts.last().is_some_and(|(_, scripts)| {
            scripts.get(1).is_some_and(|script| script.keybinding.as_deref() == Some("cmd+shift+1"))
        })
    })?;
    let request = harness.request();
    harness.studio.run_project_script(request.clone(), project.to_owned(), "hello".to_string());
    let (_, terminal) = harness
        .answer_with("project script runs in a new terminal", &request, "terminal", |view| view.terminals.pop())?;
    harness.pump("script output streamed", |view| view.terminal_shows(&terminal, "script-ran"))?;
    harness.studio.close_terminal(&terminal);

    let overrides = ProjectSettings {
        default_model: Some(real_model::MODEL.to_string()),
        new_thread_workspace: Some(NewThreadWorkspace::Worktree),
        new_worktrees_start_from_origin: Some(false),
        ..ProjectSettings::default()
    };
    harness.studio.update_project_settings(project.to_owned(), overrides);
    harness.pump("project overrides change the effective settings only for the project", |view| {
        view.project_settings.iter().rev().find(|(owner, _, _)| *owner == project).is_some_and(
            |(_, settings, effective)| {
                settings.default_model.as_deref() == Some(real_model::MODEL)
                    && effective.default_model.as_deref() == Some(real_model::MODEL)
                    && effective.new_thread_workspace == NewThreadWorkspace::Worktree
                    && !effective.new_worktrees_start_from_origin
            },
        ) && view.settings.as_ref().is_some_and(|global| global.new_thread_workspace == NewThreadWorkspace::Local)
    })
}

type SetupStop = fn(&Studio, &str);

fn slow_setup(harness: &mut Harness, project: &str, on: bool) -> anyhow::Result<()> {
    let mut scripts = std::mem::take(&mut harness.view.project_scripts)
        .into_iter()
        .rev()
        .find_map(|(owner, scripts)| (owner == project).then_some(scripts))
        .context("no scripts were shown for the project")?;
    scripts.retain(|script| script.id != "slow");
    if on {
        scripts.push(ProjectScript {
            id: "slow".to_string(),
            name: "Slow".to_string(),
            command: "echo slow-started; sleep 60".to_string(),
            icon: None,
            keybinding: None,
            run_on_worktree_setup: true,
            wait_for_setup: true,
        });
    }
    harness.studio.set_project_scripts(project.to_owned(), scripts);
    harness.pump("slow setup script saved or removed", |view| {
        view.project_scripts.last().is_some_and(|(_, scripts)| scripts.iter().any(|script| script.id == "slow") == on)
    })
}

fn slow_start(harness: &mut Harness, project: &str, draft: &str, branch: &str) -> anyhow::Result<PathBuf> {
    harness.studio.start_thread(
        draft.to_string(),
        Some(project.to_owned()),
        prompt("Reply with only the word local."),
        thread_settings(WorktreeChoice::NewWorktree { branch: branch.to_string(), base: Some("main".into()) }),
    );
    harness.pump("slow setup script running", |view| {
        view.setups.iter().any(|(owner, stages, _, _)| {
            owner == draft && stages.iter().any(|stage| stage.output_tail.contains("slow-started"))
        })
    })?;
    Ok(Path::new(&std::env::var("LOCAL_STUDIO_DATA_DIR")?).join("worktrees/repo").join(branch.replace('/', "-")))
}

fn worktree_setup(harness: &mut Harness, project: &str) -> anyhow::Result<()> {
    harness.studio.start_thread(
        "setup-draft".to_string(),
        Some(project.to_owned()),
        prompt("Reply with only the word hello."),
        thread_settings(WorktreeChoice::NewWorktree { branch: "smoke/setup".to_string(), base: Some("main".into()) }),
    );
    harness.pump("worktree setup ran the local-studio.json setup script before the thread", |view| {
        view.setups.iter().any(|(draft, stages, done, error)| {
            draft == "setup-draft"
                && *done
                && error.is_none()
                && stages.iter().all(|stage| stage.state == SetupStageState::Done)
                && stages.iter().any(|stage| stage.output_tail.contains("setup-ran-in-smoke-setup"))
        })
    })?;
    harness.started("setup-draft")?;

    slow_setup(harness, project, true)?;
    let stops: [(&str, &str, SetupStop, &str, bool); 2] = [
        ("cancel-draft", "smoke/cancel", Studio::cancel_worktree_setup, "setup cancelled", true),
        ("local-draft", "smoke/local", Studio::skip_worktree_setup, "work locally skips the setup", false),
    ];
    for (draft, branch, stop, step, cancel) in stops {
        let worktree = slow_start(harness, project, draft, branch)?;
        stop(&harness.studio, draft);
        harness.pump(step, |view| {
            view.setups.iter().any(|(owner, _, done, error)| {
                owner == draft && *done && (error.as_deref().is_some_and(|text| text.contains("cancelled")) == cancel)
            })
        })?;
        ensure!(!worktree.exists(), "{} should be removed", worktree.display());
    }
    harness.started("local-draft")?;
    ensure!(!harness.started.contains_key("cancel-draft"), "cancelled draft never started");
    slow_setup(harness, project, false)
}

fn worktree_status(harness: &mut Harness, project: &str) -> anyhow::Result<()> {
    let thread = harness.start(
        "status-draft",
        project,
        "Use the bash tool to run exactly `echo made > made.txt`, then reply with only the word done.",
        thread_settings(WorktreeChoice::NewWorktree { branch: "smoke/status".to_owned(), base: None }),
    )?;
    harness.pump("the status of the thread's own worktree counts the file its bash step wrote", |view| {
        view.threads
            .iter()
            .find(|row| row.id == thread)
            .and_then(|row| row.worktree.as_deref())
            .and_then(|worktree| view.status(worktree))
            .is_some_and(|status| status.branch.as_deref() == Some("smoke/status") && status.changed_files == 1)
    })
}

fn thread_links_and_forge(harness: &mut Harness, project: &str, fixtures: &Path) -> anyhow::Result<()> {
    harness.pump("thread rows carry their branch PR and merged PRs auto-settle", |view| {
        view.threads.iter().any(|row| {
            row.branch.as_deref() == Some("watched")
                && row.pull_request.as_ref().is_some_and(|pull| pull.number == 7 && pull.state == "MERGED")
                && row.shelf == Shelf::Settled
        })
    })?;
    ensure!(
        harness.view.threads.iter().all(|row| row.branch.as_deref() == Some("watched") || row.pull_request.is_none()),
        "only threads on the PR's head branch carry it"
    );

    let request = harness.request();
    harness.studio.checkout_pull_request(request.clone(), project.to_owned(), 7);
    let (_, worktree) =
        harness.answer_with("PR checked out into its own worktree", &request, "pr worktree", |view| view.done.pop())?;
    ensure!(worktree.contains("pr-7-feature"), "worktree named after the PR");
    harness.pump("PR worktree on the PR branch", |view| {
        view.status(&worktree).is_some_and(|status| status.branch.as_deref() == Some("pr-7"))
    })?;

    let request = harness.request();
    harness.studio.merge_pull_request(request.clone(), project.to_owned(), 7, None);
    harness.answer("merge with the repository default method", &request)?;
    let merged = std::fs::read_to_string(fixtures.join("last-merge.txt"))?;
    ensure!(merged.contains("--squash"), "repository default resolved to squash: {merged}");
    let request = harness.request();
    harness.studio.merge_pull_request(request.clone(), project.to_owned(), 7, Some(MergeMethod::Rebase));
    harness.answer("merge with an explicit method", &request)?;
    ensure!(std::fs::read_to_string(fixtures.join("last-merge.txt"))?.contains("--rebase"), "rebase");

    let parent = fixtures.join("clones");
    let request = harness.request();
    harness.studio.clone_project(
        request.clone(),
        fixtures.join("remote.git").to_string_lossy().into_owned(),
        parent.to_string_lossy().into_owned(),
    );
    let (_, checkout) =
        harness.answer_with("clone a repository into a new project", &request, "clone path", |view| view.done.pop())?;
    ensure!(Path::new(&checkout).join(".git").is_dir(), "cloned");
    harness.take("cloned folder added as a project", View::STEP, |harness| {
        harness.projects.iter().any(|project| project.id == checkout).then_some(())
    })
}

fn text_generation_and_cleanup(harness: &mut Harness, project: &str, fixtures: &Path) -> anyhow::Result<()> {
    git_each(
        Path::new(project),
        &[&["fetch", "--quiet", "origin"], &["reset", "--quiet", "--hard", "origin/watched"]],
    )?;
    let mut settings = harness.view.settings.take().context("settings")?;
    settings.text_generation_provider = Some(real_model::PROVIDER.to_string());
    settings.text_generation_model = Some(real_model::MODEL.to_string());
    settings.writing_style = WritingStyle::Custom;
    settings.writing_instructions =
        format!("Begin the commit subject or pull request title with the word {GENERATED_MARK}.");
    settings.worktree_cleanup_unchanged = true;
    harness.studio.update_settings(settings);
    harness.pump("text model and cleanup rule saved", |view| {
        view.settings.as_ref().is_some_and(|settings| settings.worktree_cleanup_unchanged)
    })?;
    std::fs::write(Path::new(project).join("GENERATED.md"), "generated\n")?;
    let request = harness.request();
    harness.studio.commit(request.clone(), project.to_owned(), None);
    harness.answer("commit message from the text generation model", &request)?;
    let subject = git(Path::new(project), &["log", "-1", "--format=%s"])?;
    ensure!(
        contains_ignoring_case(&subject, GENERATED_MARK),
        "the commit subject did not come from the model following the writing instructions: {subject}"
    );
    println!("     generated subject {:?}", subject.trim());

    std::fs::create_dir_all(Path::new(project).join(".github"))?;
    std::fs::write(Path::new(project).join(".github/pull_request_template.md"), PR_TEMPLATE)?;
    let request = harness.request();
    harness.studio.create_pull_request(request.clone(), project.to_owned(), String::new(), String::new(), false);
    harness.answer("PR title and body from the text model with the template", &request)?;
    let created = std::fs::read_to_string(fixtures.join("last-create.txt"))?;
    let body = created.split_once("--body\n").map(|(_, body)| body.trim()).context("gh got no --body")?;
    ensure!(
        body.contains("## Summary") && body != PR_TEMPLATE.trim(),
        "the PR body is not the model's filled-in template: {created}"
    );
    println!("     generated PR text {:?}", created.lines().skip_while(|line| *line != "--title").nth(1));

    let request = harness.request();
    harness.studio.cleanup_worktrees(request.clone());
    harness.answer("worktree retention sweep", &request)?;
    let message = harness.view.done.pop().map(|(_, message)| message).unwrap_or_default();
    ensure!(message.contains("smoke-worktree"), "the unchanged smoke/worktree is removed: {message}");
    ensure!(!message.contains("smoke-setup"), "worktrees of open threads are protected: {message}");
    Ok(())
}

fn sweep_spares_a_start(harness: &mut Harness, project: &str) -> anyhow::Result<()> {
    slow_setup(harness, project, true)?;
    let worktree = slow_start(harness, project, "swept-draft", "smoke/swept")?;
    let request = harness.request();
    harness.studio.cleanup_worktrees(request.clone());
    harness.answer("worktree retention sweep during a setup", &request)?;
    ensure!(worktree.is_dir(), "the sweep removed {} while its thread was being started", worktree.display());
    harness.studio.cancel_worktree_setup("swept-draft");
    harness.pump("the setup kept by the sweep cancelled", |view| {
        view.setups.iter().any(|(owner, _, done, _)| owner == "swept-draft" && *done)
    })?;
    slow_setup(harness, project, false)
}

fn cleanup_on_delete(harness: &mut Harness) -> anyhow::Result<()> {
    let mut settings = harness.view.settings.take().context("settings")?;
    settings.worktree_cleanup_on_delete = true;
    harness.studio.update_settings(settings);
    harness.pump("worktree cleanup on delete saved", |view| {
        view.settings.as_ref().is_some_and(|settings| settings.worktree_cleanup_on_delete)
    })?;
    let mut delete = |name: &str| -> anyhow::Result<PathBuf> {
        let (thread, worktree) = harness
            .view
            .threads
            .iter()
            .find_map(|row| {
                let worktree = Path::new(row.worktree.as_deref()?);
                worktree.ends_with(name).then(|| (row.id.clone(), worktree.to_owned()))
            })
            .with_context(|| format!("no open thread in {name}"))?;
        harness.studio.delete_thread(thread.clone());
        harness
            .pump(&format!("the thread in {name} deleted"), |view| view.threads.iter().all(|row| row.id != thread))?;
        Ok(worktree)
    };
    let changed = delete("smoke-status")?;
    let clean = delete("smoke-setup")?;
    harness.take("the deleted thread's clean worktree removed", View::STEP, |_| (!clean.exists()).then_some(()))?;
    harness.take("the deleted thread's changed worktree reported as kept", View::STEP, |harness| {
        harness.notices.iter().any(|text| text.contains("Worktree kept") && text.contains("smoke-status")).then_some(())
    })?;
    ensure!(changed.join("made.txt").is_file(), "{} lost its uncommitted file", changed.display());
    Ok(())
}

fn forge(harness: &mut Harness, project: &str, fixtures: &Path) -> anyhow::Result<()> {
    let request = harness.request();
    harness.studio.publish_repository(request.clone(), project.to_owned(), "smoke-repo".to_string(), true);
    harness.answer("publish repository through gh repo create", &request)?;
    ensure!(git(Path::new(project), &["remote"])?.trim() == "origin", "origin added");
    harness.pump("published branch tracks origin and reports a remote", |view| {
        view.status(project)
            .is_some_and(|status| status.upstream.as_deref() == Some("origin/watched") && status.has_remote)
    })?;
    let request = harness.request();
    harness.studio.publish_repository(request.clone(), project.to_owned(), "smoke-repo".to_string(), true);
    harness.refused("second publish refused", &request, "origin", "refused")?;

    let clone = fixtures.join("clone");
    git(fixtures, &["clone", "--quiet", "--branch", "watched", "remote.git", "clone"])?;
    std::fs::write(clone.join("REMOTE.md"), "from the remote\n")?;
    git_each(
        &clone,
        &[
            &["config", "user.name", "Remote Smoke"],
            &["config", "user.email", "remote@localhost"],
            &["add", "-A"],
            &["commit", "--quiet", "-m", "Remote change"],
            &["push", "--quiet", "origin", "watched"],
        ],
    )?;
    let request = harness.request();
    harness.studio.pull(request.clone(), project.to_owned());
    harness.answer("fast-forward pull", &request)?;
    ensure!(Path::new(project).join("REMOTE.md").is_file(), "pulled file present");
    ensure!(
        harness.view.done.last().is_some_and(|(_, message)| message.contains("Fast-forwarded watched by 1 commit")),
        "ff message"
    );

    std::fs::write(clone.join("REMOTE.md"), "remote again\n")?;
    git_each(&clone, &[&["commit", "--quiet", "-am", "Remote again"], &["push", "--quiet", "origin", "watched"]])?;
    std::fs::write(Path::new(project).join("LOCAL.md"), "local work\n")?;
    git_each(Path::new(project), &[&["add", "LOCAL.md"], &["commit", "--quiet", "-m", "Local change"]])?;
    let request = harness.request();
    harness.studio.pull(request.clone(), project.to_owned());
    harness.refused("diverged pull refused", &request, "diverged", "divergence reported")?;

    let request = harness.request();
    harness.studio.load_pull_request(request.clone(), project.to_owned(), 7);
    let (_, detail) =
        harness.answer_with("pull request detail from recorded gh output", &request, "detail", |view| {
            view.details.pop()
        })?;
    println!(
        "     pr #{} {} checks {:?} files {:?} comments {:?} timeline {:?}",
        detail.pull.number,
        detail.pull.checks,
        detail.checks.iter().map(|check| (&check.name, &check.state)).collect::<Vec<_>>(),
        detail.files.iter().map(|file| (&file.path, file.additions)).collect::<Vec<_>>(),
        detail.comments.iter().map(|comment| (&comment.author, &comment.path, comment.line)).collect::<Vec<_>>(),
        detail.timeline.iter().map(|event| event.kind.as_str()).collect::<Vec<_>>()
    );
    ensure!(
        detail.pull.number == 7 && detail.pull.checks == "pending" && detail.author.as_deref() == Some("alice"),
        "pull"
    );
    ensure!(detail.body.starts_with("Adds the feature."), "body");
    ensure!(
        matches!(detail.checks.as_slice(), [first, second] if first.state == "success" && second.state == "pending"),
        "checks"
    );
    ensure!(matches!(detail.files.as_slice(), [file] if file.path == "src/lib.rs" && file.additions == 3), "files");
    ensure!(
        matches!(detail.comments.as_slice(), [first, _] if first.author == "dave"
            && first.path.as_deref() == Some("src/lib.rs")
            && first.line == Some(2)),
        "comments sorted with the review comment first"
    );
    ensure!(
        detail.timeline.iter().map(|event| event.kind.as_str()).eq(["commit", "opened", "comment", "review"]),
        "timeline order"
    );
    Ok(())
}

fn missing_upstream(harness: &mut Harness, fixtures: &Path) -> anyhow::Result<()> {
    let (remote, clone) = (fixtures.join("empty.git"), fixtures.join("fresh"));
    git_each(
        fixtures,
        &[
            &["init", "--quiet", "--bare", "-b", "fresh", "empty.git"],
            &["clone", "--quiet", "empty.git", "fresh"],
            &["-C", "fresh", "config", "user.name", "Local Studio Smoke"],
            &["-C", "fresh", "config", "user.email", "smoke@localhost"],
            &["-C", "fresh", "commit", "--quiet", "--allow-empty", "-m", "First"],
        ],
    )?;
    let path = clone.to_string_lossy().into_owned();
    let ahead = |view: &View, count: u32| {
        view.status(&path).is_some_and(|status| status.upstream.is_some() && status.ahead == count)
    };
    let push = |harness: &mut Harness| {
        let request = harness.request();
        harness.studio.push(request.clone(), path.clone());
        harness.answer("branch pushed", &request)?;
        harness.pump("a pushed branch is not ahead", |view| ahead(view, 0))
    };
    let delete_on_remote = || {
        git(&remote, &["update-ref", "-d", "refs/heads/fresh"])?;
        git(&clone, &["fetch", "--quiet", "--prune"])
    };
    harness.studio.git_status(path.clone());
    harness.pump("the first commit in a clone of an empty repository is ahead", |view| ahead(view, 1))?;
    push(harness)?;
    delete_on_remote()?;
    harness.studio.git_status(path.clone());
    harness.pump("a branch deleted on the remote is ahead by the commits no remote has", |view| ahead(view, 1))?;
    let head = git(&clone, &["rev-parse", "HEAD"])?;
    let merged = format!(r#"{{"number":8,"state":"MERGED","headRefName":"fresh","headRefOid":"{}"}}"#, head.trim());
    std::fs::write(fixtures.join("pr-view-fresh.json"), merged)?;
    push(harness)?;
    delete_on_remote()?;
    git(&clone, &["commit", "--quiet", "--allow-empty", "-m", "Second"])?;
    harness.studio.git_status(path.clone());
    harness.pump("only the commit made after the merge is ahead", |view| ahead(view, 1))?;
    late_status(harness, fixtures, &clone)
}

fn late_status(harness: &mut Harness, fixtures: &Path, clone: &Path) -> anyhow::Result<()> {
    let path = clone.to_string_lossy().into_owned();
    git_each(clone, &[&["checkout", "--quiet", "-b", "late"], &["push", "--quiet", "-u", "origin", "late"]])?;
    std::fs::write(fixtures.join("hold-late"), "")?;
    let held = fixtures.join("held-late");
    harness.studio.git_status(path.clone());
    harness.take("an old status read waits for gh", View::STEP, |_| held.exists().then_some(()))?;
    git(clone, &["commit", "--quiet", "--allow-empty", "-m", "Third"])?;
    let newest = |view: &View| {
        view.status(&path).is_some_and(|status| status.branch.as_deref() == Some("late") && status.ahead == 1)
    };
    harness.studio.git_status(path.clone());
    harness.pump("a newer status read shows the commit", newest)?;
    std::fs::remove_file(&held)?;
    harness.settle(Duration::from_secs(3))?;
    ensure!(newest(&harness.view), "the old status read replaced the newer one: {:?}", harness.view.status(&path));
    println!("ok   the old status read, finished last, changes nothing");
    Ok(())
}

fn late_watch(harness: &mut Harness, fixtures: &Path) -> anyhow::Result<()> {
    let repo = fixtures.join("late-watch");
    git_each(
        fixtures,
        &[
            &["init", "--quiet", "-b", "before", "late-watch"],
            &["-C", "late-watch", "config", "user.name", "Local Studio Smoke"],
            &["-C", "late-watch", "config", "user.email", "smoke@localhost"],
            &["-C", "late-watch", "commit", "--quiet", "--allow-empty", "-m", "First"],
        ],
    )?;
    std::fs::write(fixtures.join("hold-watch"), "")?;
    let project = harness.add_project(&repo)?;
    let held = fixtures.join("held-watch");
    harness.take("the watch on a new project waits for git", View::STEP, |_| held.exists().then_some(()))?;
    let on = |view: &View, branch: &str| {
        view.status(&project).is_some_and(|status| status.branch.as_deref() == Some(branch))
    };
    harness.studio.git_status(project.clone());
    harness.pump("status read before the watch started", |view| on(view, "before"))?;
    git(&repo, &["checkout", "--quiet", "-b", "after"])?;
    std::fs::remove_file(&held)?;
    harness.pump("a checkout made before the watch started is shown", |view| on(view, "after"))
}

fn worktree_history(harness: &mut Harness, fixtures: &Path) -> anyhow::Result<()> {
    let team = fixtures.join("team");
    git_each(
        fixtures,
        &[
            &["init", "--quiet", "--bare", "-b", "main", "team.git"],
            &["clone", "--quiet", "team.git", "team"],
            &["-C", "team", "config", "user.name", "Local Studio Smoke"],
            &["-C", "team", "config", "user.email", "smoke@localhost"],
        ],
    )?;
    publish(&team, &[("poem.txt", "one\ntwo\nthree\n"), ("kept.txt", "kept\n")], "First")?;
    let request = harness.request();
    harness.studio.create_worktree(
        request.clone(),
        team.to_string_lossy().into_owned(),
        "smoke/history".to_owned(),
        Some("origin/main".to_owned()),
    );
    let (_, path) =
        harness.answer_with("worktree with a history of its own", &request, "path", |view| view.done.pop())?;
    let worktree = Path::new(&path);
    ensure!(worktree.join(".jj").is_dir(), "the worktree keeps no jj history");
    ensure!(git(worktree, &["status", "--porcelain"])?.is_empty(), "the jj history shows as a change");
    ensure!(history::is_first(worktree, &history::newest(worktree)?)?, "a first jj undo would empty the worktree");

    write_files(worktree, &[("poem.txt", "one\nmine\nthree\n")])?;
    git_each(worktree, &[&["commit", "--quiet", "-am", "Mine"]])?;
    write_files(worktree, &[("half.txt", "half done\n")])?;
    let shows = |view: &View, ahead: u32, changed: u32| {
        view.status(&path).is_some_and(|status| {
            status.branch.as_deref() == Some("smoke/history")
                && status.ahead == ahead
                && status.changed_files == changed
        })
    };
    harness.studio.git_status(path.clone());
    harness.pump("one commit and one new file", |view| shows(view, 1, 1))?;
    let head = git(worktree, &["rev-parse", "HEAD"])?;
    let before = history::newest(worktree)?;
    git_each(worktree, &[&["reset", "--quiet", "--hard", "HEAD~1"], &["clean", "--quiet", "-fd"]])?;
    std::fs::remove_file(worktree.join("kept.txt"))?;
    harness.studio.git_status(path.clone());
    harness.pump("the commit, the new file and an old file are gone", |view| shows(view, 0, 1))?;
    history::restore(worktree, &before)?;
    harness.studio.git_status(path.clone());
    harness.pump("one jj restore brings back the branch and the uncommitted file", |view| shows(view, 1, 1))?;
    ensure!(git(worktree, &["rev-parse", "HEAD"])? == head, "the branch is on another commit");
    ensure!(std::fs::read_to_string(worktree.join("half.txt"))? == "half done\n", "the new file came back changed");
    ensure!(worktree.join("kept.txt").is_file(), "the old file did not come back");
    let refs = git(&team, &["for-each-ref", "--format=%(refname)"])?;
    ensure!(
        refs.split_terminator('\n').eq(["refs/heads/main", "refs/heads/smoke/history", "refs/remotes/origin/main"]),
        "the user's repository got other refs: {refs}"
    );
    worktree_pulls(harness, &team, &path)
}

fn publish(team: &Path, files: &[(&str, &str)], message: &str) -> anyhow::Result<()> {
    write_files(team, files)?;
    git_each(team, &[&["add", "-A"], &["commit", "--quiet", "-m", message], &["push", "--quiet", "origin", "main"]])
}

fn worktree_pulls(harness: &mut Harness, team: &Path, path: &str) -> anyhow::Result<()> {
    let worktree = Path::new(path);
    publish(team, &[("poem.txt", "one\ntheirs\nthree\n"), ("theirs.txt", "new\n")], "Theirs")?;
    let request = harness.request();
    harness.studio.pull(request.clone(), path.to_owned());
    let conflict = "with conflicts in poem.txt";
    harness.refused("a conflicting pull is carried out and names the file", &request, conflict, "no conflict named")?;
    let poem = std::fs::read_to_string(worktree.join("poem.txt"))?;
    ensure!(poem.contains("<<<<<<< smoke/history\nmine\n") && poem.contains("theirs\n>>>>>>> origin/main"), "{poem}");
    ensure!(worktree.join("theirs.txt").is_file() && worktree.join("half.txt").is_file(), "the pull lost a file");
    let request = harness.request();
    harness.studio.commit(request.clone(), path.to_owned(), Some("Joined".to_owned()));
    let refusal = "Resolve the conflicts in poem.txt";
    harness.refused("a commit with conflict markers left is refused", &request, refusal, "markers committed")?;
    write_files(worktree, &[("poem.txt", "one\nboth\nthree\n")])?;
    let request = harness.request();
    harness.studio.commit(request.clone(), path.to_owned(), Some("Joined".to_owned()));
    harness.answer("the resolved pull is committed", &request)?;
    let parents = git(worktree, &["log", "-1", "--format=%P"])?;
    ensure!(parents.split_whitespace().count() == 2, "the pull became no merge commit: {parents}");

    publish(team, &[("more.txt", "more\n")], "More")?;
    write_files(worktree, &[("half.txt", "still open\n")])?;
    let request = harness.request();
    harness.studio.pull(request.clone(), path.to_owned());
    harness.answer("a pull over uncommitted work", &request)?;
    let merged = "Merged 1 commit from origin/main into smoke/history.";
    ensure!(harness.view.done.last().is_some_and(|(_, message)| message == merged), "{:?}", harness.view.done.last());
    ensure!(std::fs::read_to_string(worktree.join("half.txt"))? == "still open\n", "uncommitted work was lost");
    ensure!(git(worktree, &["status", "--porcelain"])?.trim() == "M half.txt", "the pull left other changes");
    git_each(worktree, &[&["commit", "--quiet", "-am", "Done"]])?;
    second_checkout(harness, team, path)?;

    publish(team, &[("poem.txt", "one\ntheirs again\nthree\n")], "Theirs again")?;
    let clash = |harness: &mut Harness, step: &str| {
        let request = harness.request();
        harness.studio.pull(request.clone(), path.to_owned());
        harness.refused(step, &request, conflict, "no conflict named")
    };
    let open = || git(worktree, &["rev-parse", "--verify", "--quiet", "MERGE_HEAD"]).is_ok();
    let before = history::newest(worktree)?;
    clash(harness, "a second conflicting pull")?;
    ensure!(open(), "git shows no merge to finish");
    history::restore(worktree, &before)?;
    harness.studio.git_status(path.to_owned());
    harness.take("going back to before the pull ends git's merge too", View::STEP, |_| (!open()).then_some(()))?;
    clash(harness, "the same pull again")?;
    git_each(worktree, &[&["merge", "--quit"], &["checkout", "--quiet", "--force"]])?;
    clash(harness, "a pull after git gave the last one up")?;
    write_files(worktree, &[("poem.txt", "one\nsettled\nthree\n")])?;
    git_each(worktree, &[&["commit", "--quiet", "-am", "Settled"]])?;
    worktree_undo(harness, team, path)?;
    worktree_refusals(harness, team, path)?;
    let checkout = git(team, &["status", "--porcelain", "--branch"])?;
    ensure!(checkout.trim() == "## main...origin/main", "the user's checkout moved: {checkout}");
    Ok(())
}

fn second_checkout(harness: &mut Harness, team: &Path, path: &str) -> anyhow::Result<()> {
    let worktree = Path::new(path);
    let eukhe = std::env::args_os().nth(1).context("no eukhe")?;
    let home = team.with_file_name("eukhe-home");
    let workspace = |args: &[&str]| {
        let mut command = Command::new(&eukhe);
        command.arg("workspace").args(args).current_dir(worktree);
        let ran = command.env("HOME", &home).env("EUKHE_CODING_AGENT_DIR", home.join("agent")).output()?;
        ensure!(ran.status.success(), "eukhe workspace {args:?}: {}", String::from_utf8_lossy(&ran.stderr));
        Ok(())
    };
    let head = git(worktree, &["rev-parse", "HEAD"])?;
    let uncommitted = |harness: &mut Harness, step: &str, files: u32| {
        harness.view.statuses.clear();
        harness.studio.git_status(path.to_owned());
        harness.pump(step, |view| view.status(path).is_some_and(|status| status.changed_files == files))?;
        ensure!(git(worktree, &["rev-parse", "HEAD"])? == head, "{step}: the branch got a commit nobody made");
        Ok(())
    };
    let name = worktree.file_name().context("no worktree name")?.to_string_lossy();
    let side = worktree.with_file_name(format!("{name}-side"));
    write_files(worktree, &[("half.txt", "with a second agent\n")])?;
    workspace(&["add", "side"])?;
    uncommitted(harness, "a second agent's checkout leaves the work uncommitted", 1)?;
    write_files(&side, &[("side.txt", "side\n")])?;
    workspace(&["merge", "side"])?;
    uncommitted(harness, "the second agent's work arrives uncommitted", 2)?;
    publish(team, &[("late.txt", "late\n")], "Late")?;
    let request = harness.request();
    harness.studio.pull(request.clone(), path.to_owned());
    harness.answer("a pull over the second agent's work", &request)?;
    workspace(&["remove", "side"])?;
    let request = harness.request();
    harness.studio.commit(request.clone(), path.to_owned(), Some("Both agents".to_owned()));
    harness.answer("the work of both agents is committed", &request)?;
    let files = git(worktree, &["show", "--format=%P", "--name-only", "HEAD"])?;
    ensure!(files.split_whitespace().skip(1).eq(["half.txt", "side.txt"]), "another commit: {files}");
    ensure!(!side.exists() && worktree.join("late.txt").is_file(), "the second checkout or the pull was lost");
    Ok(())
}

fn worktree_undo(harness: &mut Harness, team: &Path, path: &str) -> anyhow::Result<()> {
    let worktree = Path::new(path);
    let poem = || std::fs::read_to_string(worktree.join("poem.txt"));
    let open = || git(worktree, &["rev-parse", "--verify", "--quiet", "MERGE_HEAD"]).is_ok();
    let write = |line: &str| {
        let command = format!("{{ echo one; echo {line}; echo three; }} > poem.txt");
        prompt(format!(
            "Use the bash tool to run exactly this command once: `{command}`. Then reply with only the word done."
        ))
    };
    let landed = |harness: &mut Harness, thread: &str, line: &str| {
        let text = format!("one\n{line}\nthree\n");
        harness.take(&format!("the agent wrote {line}"), View::STEP, |harness| {
            let rested = harness.view.threads.iter().any(|row| row.id == thread && row.status != ThreadStatus::Working);
            (rested && poem().is_ok_and(|poem| poem == text)).then_some(())
        })
    };
    let undo = |harness: &mut Harness, thread: &str, step: &str| -> anyhow::Result<()> {
        let request = harness.request();
        harness.studio.undo_turn(request.clone(), thread.to_owned());
        let outcome = harness.take(step, View::STEP, |harness| harness.view.undone.remove(&request))?;
        ensure!(matches!(outcome, UndoOutcome::Restored { .. }), "{step}: {outcome:?}");
        Ok(())
    };
    publish(team, &[("poem.txt", "one\nupstream\nthree\n")], "Upstream")?;
    write_files(worktree, &[("poem.txt", "one\nearlier\nthree\n")])?;
    let project = harness.add_project(team)?;
    let settings = thread_settings(WorktreeChoice::Existing { path: path.to_owned() });
    harness.studio.start_thread("undo".to_owned(), Some(project), write("agent"), settings);
    let thread = harness.started("undo")?;
    landed(harness, &thread, "agent")?;
    let request = harness.request();
    harness.studio.pull(request.clone(), path.to_owned());
    harness.refused("a pull over the agent's work", &request, "with conflicts in poem.txt", "no conflict named")?;
    let marked = poem()?;
    let next = harness.request();
    harness.studio.send(next, thread.clone(), write("both"), Delivery::Queue);
    landed(harness, &thread, "both")?;

    undo(harness, &thread, "Undo of the prompt that resolved the pull")?;
    ensure!(poem()? == marked, "the conflict did not come back: {}", poem()?);
    let request = harness.request();
    harness.studio.commit(request.clone(), path.to_owned(), Some("Marked".to_owned()));
    let refusal = "Resolve the conflicts in poem.txt";
    harness.refused("the conflicts are open again", &request, refusal, "markers committed")?;
    ensure!(open(), "Undo ended a pull that is still in the files");

    undo(harness, &thread, "Undo of the prompt before the pull")?;
    harness.take("Undo to before the pull ends git's merge", View::STEP, |_| (!open()).then_some(()))?;
    ensure!(poem()? == "one\nearlier\nthree\n", "Undo left another poem: {}", poem()?);
    let request = harness.request();
    harness.studio.commit(request.clone(), path.to_owned(), Some("Earlier".to_owned()));
    harness.answer("the work from before the pull is committed", &request)?;
    let parents = git(worktree, &["log", "-1", "--format=%P"])?;
    ensure!(parents.split_whitespace().count() == 1, "a merge without upstream's change was committed: {parents}");
    Ok(())
}

fn worktree_refusals(harness: &mut Harness, team: &Path, path: &str) -> anyhow::Result<()> {
    let worktree = Path::new(path);
    let refuse = |harness: &mut Harness, step: &str, refusal: &str| {
        let request = harness.request();
        harness.studio.pull(request.clone(), path.to_owned());
        harness.refused(step, &request, refusal, "the pull went ahead")
    };
    publish(team, &[("local.txt", "theirs\n")], "Local")?;
    write_files(team, &[(".git/info/exclude", "local.txt\n")])?;
    write_files(worktree, &[("local.txt", "mine\n")])?;
    refuse(harness, "a pull that would replace an ignored file", "in no commit: local.txt")?;
    ensure!(std::fs::read_to_string(worktree.join("local.txt"))? == "mine\n", "the ignored file was replaced");
    std::fs::remove_file(worktree.join("local.txt"))?;

    std::fs::remove_file(team.join("poem.txt"))?;
    std::os::unix::fs::symlink("theirs.txt", team.join("poem.txt"))?;
    publish(team, &[], "Link")?;
    write_files(worktree, &[("poem.txt", "one\nmine\nthree\n")])?;
    refuse(harness, "a pull that would replace an edited file with a link", "in no commit: poem.txt")?;
    ensure!(std::fs::read_to_string(worktree.join("poem.txt"))? == "one\nmine\nthree\n", "the edit was replaced");
    git_each(worktree, &[&["checkout", "--quiet", "--", "poem.txt"]])?;

    git_each(worktree, &[&["checkout", "--quiet", "-b", "smoke/side"]])?;
    write_files(worktree, &[("poem.txt", "one\nside\nthree\n")])?;
    git_each(worktree, &[&["commit", "--quiet", "-am", "Side"], &["checkout", "--quiet", "smoke/history"]])?;
    write_files(worktree, &[("poem.txt", "one\nother\nthree\n")])?;
    git_each(worktree, &[&["commit", "--quiet", "-am", "Other"]])?;
    ensure!(git(worktree, &["merge", "--quiet", "smoke/side"]).is_err(), "the merge has no conflict");
    refuse(harness, "a pull during a merge of the user's own", "Git has a merge")?;
    git_each(worktree, &[&["rev-parse", "--verify", "--quiet", "MERGE_HEAD"], &["merge", "--abort"]])?;

    std::fs::remove_file(worktree.join(".jj/local-studio"))?;
    let before = history::newest(worktree)?;
    git_each(worktree, &[&["commit", "--quiet", "--allow-empty", "-m", "Not ours"]])?;
    let ahead = git(worktree, &["rev-list", "--count", "@{upstream}..HEAD"])?.trim().parse::<u32>()?;
    harness.studio.git_status(path.to_owned());
    harness.pump("a worktree with somebody else's jj repository", |view| {
        view.status(path).is_some_and(|status| status.ahead == ahead)
    })?;
    ensure!(history::newest(worktree)? == before, "a jj repository that is not ours was changed");
    Ok(())
}

fn devices(harness: &mut Harness) -> anyhow::Result<()> {
    let request = harness.request();
    harness.studio.list_devices(request.clone());
    harness.answer("device listing", &request)?;
    let devices = harness.view.devices.last().map_or(&[][..], |(_, devices)| devices.as_slice());
    println!(
        "     devices {:?}",
        devices.iter().map(|device| (&device.name, device.platform, &device.state)).take(6).collect::<Vec<_>>()
    );
    let request = harness.request();
    harness.studio.boot_device(request.clone(), "not-a-device".to_string());
    harness.refused("unknown device refused", &request, "Unknown device", "unknown")
}

fn git_basics(harness: &mut Harness, repo: &Path) -> anyhow::Result<String> {
    harness.pump("settings and keybindings pushed on start", |view| {
        view.settings.is_some() && view.keybindings.is_some()
    })?;
    let project = harness.add_project(repo)?;

    harness.studio.git_status(project.clone());
    let status = harness.pump_find("git status", "no status", |view| view.status(&project))?;
    println!("     status {status:?}");
    ensure!(status.is_repo && status.branch.as_deref() == Some("feature") && status.dirty, "unexpected status");
    ensure!(status.default_branch.as_deref() == Some("main"), "default branch should be main");
    ensure!(status.changed_files == 3, "README.md, notes.txt and the escape symlink should be changed");
    ensure!(!status.has_remote, "a fresh repo has no remote");

    let request = harness.request();
    harness.studio.list_branches(request.clone(), project.clone(), String::new(), 10);
    let (_, branches, total) =
        harness.answer_with("branch listing", &request, "no branches", |view| view.branches.last())?;
    println!("     branches {:?} total {total}", branches.iter().map(|branch| &branch.name).collect::<Vec<_>>());
    ensure!(branches.first().is_some_and(|branch| branch.name == "feature" && branch.current), "current first");
    ensure!(branches.iter().any(|branch| branch.name == "main" && !branch.current), "main listed");
    let request = harness.request();
    harness.studio.list_branches(request.clone(), project.clone(), "MAI".to_string(), 10);
    let (_, branches, _) = harness.answer_with("branch query", &request, "no branches", |view| view.branches.last())?;
    ensure!(matches!(branches.as_slice(), [branch] if branch.name == "main"), "query filters branches");
    Ok(project)
}

fn diffs_and_worktree(harness: &mut Harness, project: &str) -> anyhow::Result<()> {
    let request = harness.request();
    harness.studio.load_diff(request.clone(), project.to_owned(), DiffScope::WorkingTree);
    harness.answer("working-tree diff", &request)?;
    let files = harness.view.diffs.last().map_or(&[][..], |(_, files)| files.as_slice());
    for file in files {
        println!(
            "     diff {} {} +{} -{} hunks {}",
            file.status,
            file.path,
            file.additions,
            file.deletions,
            file.hunks.len()
        );
    }
    let readme = files.iter().find(|file| file.path == "README.md").context("README.md diff")?;
    ensure!(readme.status == "modified" && readme.additions == 1 && readme.deletions == 1, "README stats");
    let hunk = readme.hunks.first().context("README.md diff has no hunk")?;
    let added = hunk.lines.iter().find(|line| line.kind == DiffLineKind::Added).context("added line")?;
    ensure!(
        added.new_line == Some(4) && added.old_line.is_none() && added.text == "second line changed",
        "line numbers"
    );
    let removed = hunk.lines.iter().find(|line| line.kind == DiffLineKind::Removed).context("removed")?;
    ensure!(removed.old_line == Some(4) && removed.text == "second line", "removed line numbers");
    ensure!(
        files.iter().any(|file| file.path == "notes.txt" && file.status == "added" && file.additions == 1),
        "untracked file shows as added"
    );
    ensure!(!files.iter().any(|file| file.path == "ignored.txt"), "ignored file excluded");

    let source = Path::new(project).join("src/main.rs");
    let text = std::fs::read_to_string(&source)?;
    std::fs::write(&source, text.replace("    println!", "        println!"))?;
    for (step, scope, listed) in [
        ("working-tree diff leaves out a whitespace-only change", DiffScope::WorkingTree, false),
        ("uncommitted diff lists a whitespace-only change", DiffScope::Uncommitted, true),
    ] {
        let request = harness.request();
        harness.studio.load_diff(request.clone(), project.to_owned(), scope);
        harness.answer(step, &request)?;
        let files = harness.view.diffs.last().map_or(&[][..], |(_, files)| files.as_slice());
        ensure!(files.iter().any(|file| file.path == "src/main.rs") == listed, "{step}");
    }
    std::fs::write(&source, text)?;

    let request = harness.request();
    harness.studio.load_diff(request.clone(), project.to_owned(), DiffScope::Branch { base: Some("main".to_string()) });
    harness.answer("branch diff against main", &request)?;
    let files = harness.view.diffs.last().map_or(&[][..], |(_, files)| files.as_slice());
    ensure!(files.iter().any(|file| file.path == "src/lib.rs" && file.status == "added"), "branch diff has lib.rs");
    ensure!(files.iter().any(|file| file.path == "README.md"), "branch diff includes uncommitted work");

    let request = harness.request();
    harness.studio.load_diff(request.clone(), project.to_owned(), DiffScope::LatestTurn { thread: "unknown".into() });
    harness.answer("latest-turn diff without turns", &request)?;
    ensure!(harness.view.diffs.last().is_some_and(|(_, files)| files.is_empty()), "no turns → empty diff");

    let request = harness.request();
    harness.studio.create_worktree(
        request.clone(),
        project.to_owned(),
        "smoke/worktree".to_string(),
        Some("main".into()),
    );
    let (_, worktree) = harness.answer_with("worktree created", &request, "worktree path", |view| view.done.pop())?;
    ensure!(Path::new(&worktree).join("README.md").is_file(), "worktree checked out");
    harness.pump("worktree status", |view| {
        view.status(&worktree).is_some_and(|status| status.branch.as_deref() == Some("smoke/worktree"))
    })
}

fn files(harness: &mut Harness, project: &str) -> anyhow::Result<()> {
    let request = harness.request();
    harness.studio.list_directory(request.clone(), project.to_owned(), String::new());
    harness.answer("directory listing", &request)?;
    let entries = harness.view.files.last().map_or(&[][..], |(_, entries)| entries.as_slice());
    println!("     entries {:?}", entries.iter().map(|entry| &entry.relative).collect::<Vec<_>>());
    ensure!(entries.first().is_some_and(|entry| entry.directory && entry.name == "src"), "folders first");
    ensure!(entries.iter().any(|entry| entry.name == "README.md" && entry.size > 0), "README listed");
    ensure!(!entries.iter().any(|entry| entry.name == "ignored.txt" || entry.name == ".git"), "ignored hidden");

    let request = harness.request();
    harness.studio.read_file(request.clone(), project.to_owned(), "src/main.rs".to_string());
    let (_, path, content) = harness.answer_with("read text file", &request, "content", |view| view.contents.last())?;
    ensure!(
        path == "src/main.rs"
            && matches!(content, FileContent::Text { text, language } if text.contains("hello workspace") && language.as_deref() == Some("rust")),
        "text content"
    );
    let request = harness.request();
    harness.studio.read_file(request.clone(), project.to_owned(), "logo.png".to_string());
    harness.answer("read image file", &request)?;
    ensure!(
        harness.view.contents.last().is_some_and(|(_, _, content)| matches!(content, FileContent::Image { mime_type, data } if mime_type == "image/png" && data.len() == PNG.len())),
        "image content"
    );
    for (step, relative) in [
        ("traversal rejected", "../../../../etc/hosts"),
        ("symlink escape rejected", "escape"),
        ("absolute rejected", "/etc/hosts"),
    ] {
        let request = harness.request();
        harness.studio.read_file(request.clone(), project.to_owned(), relative.to_string());
        harness.pump(step, |view| view.answered(&request))?;
        let message = harness.view.failure(&request).context("traversal must fail")?;
        ensure!(message.contains("outside the project"), "unexpected message {message}");
    }
    let request = harness.request();
    harness.studio.list_directory(request.clone(), project.to_owned(), "..".to_string());
    harness.pump("listing the parent rejected", |view| view.answered(&request))?;
    ensure!(harness.view.failure(&request).is_some(), "parent listing must fail");

    let request = harness.request();
    harness.studio.search_files(request.clone(), project.to_owned(), "mainrs".to_string(), 5);
    harness.answer("fuzzy file search", &request)?;
    let hits = harness.view.hits.last().map_or(&[][..], |(_, hits)| hits.as_slice());
    println!("     file hits {:?}", hits.iter().map(|hit| &hit.relative).collect::<Vec<_>>());
    ensure!(hits.first().is_some_and(|hit| hit.relative == "src/main.rs"), "src/main.rs ranks first");
    let request = harness.request();
    harness.studio.search_text(request.clone(), project.to_owned(), "hello".to_string(), 10);
    harness.answer("text search", &request)?;
    let hits = harness.view.hits.last().map_or(&[][..], |(_, hits)| hits.as_slice());
    println!("     text hits {hits:?}");
    ensure!(
        hits.iter()
            .any(|hit| hit.relative == "src/main.rs" && hit.line == Some(2) && hit.preview.contains("hello workspace")),
        "text hit with line"
    );
    Ok(())
}

const ENTER: u32 = 36;
const KEY_C: u32 = if cfg!(target_os = "macos") { 0x08 } else { 54 };

fn cell_size(cols: u16, rows: u16) -> TerminalSize {
    TerminalSize { cols, rows, cell_width: 16, cell_height: 32 }
}

fn click(harness: &Harness, terminal: &str, action: TerminalMouseAction, column: u16, row: u16) {
    let mouse = TerminalMouse {
        action,
        button: Some(TerminalMouseButton::Left),
        x: f64::from(column) * 16.0 + 4.0,
        y: f64::from(row) * 32.0 + 8.0,
        mods: TerminalMods::default(),
    };
    harness.studio.terminal_mouse(terminal, mouse);
}

fn terminal(harness: &mut Harness, project: &str) -> anyhow::Result<()> {
    let request = harness.request();
    harness.studio.open_terminal(request.clone(), project.to_owned(), 100, 30);
    let (_, terminal) = harness.answer_with("terminal opened", &request, "terminal id", |view| view.terminals.pop())?;
    harness.pump("first terminal frame is a full screen", |view| {
        view.screen(&terminal).is_some_and(|screen| screen.cols == 100 && screen.rows == 30)
    })?;
    harness.studio.resize_terminal(&terminal, cell_size(120, 40));
    harness.pump("resize yields a 120x40 frame", |view| {
        view.screen(&terminal).is_some_and(|screen| screen.cols == 120 && screen.rows == 40)
    })?;
    harness.studio.write_terminal(&terminal, b"echo hi-from-$((40+2)); printf '\\033[31mred\\033[0m\\n'".to_vec());
    let enter = TerminalKey {
        action: TerminalKeyAction::Press,
        code: ENTER,
        mods: TerminalMods::default(),
        text: None,
        unshifted: 0,
        composing: false,
    };
    harness.studio.terminal_key(&terminal, enter);
    harness.pump("echo through the PTY shows in a frame", |view| {
        view.screen(&terminal).is_some_and(|screen| screen.row_of("hi-from-42").is_some())
    })?;
    let screen = harness.pump_find("SGR colour arrives as a palette run", "screen", |view| {
        view.screen(&terminal).filter(|screen| screen.reds > 0 && screen.row_of("red").is_some())
    })?;
    let row = screen.row_of("hi-from-42").context("echo row")?;
    println!("     {} frames, echo on row {row}", screen.frames);

    harness.studio.terminal_select(&terminal, TerminalSelect::Line { at: TerminalPoint { column: 0, row } });
    harness.pump("line selection marks the frame", |view| {
        view.screen(&terminal).is_some_and(|screen| screen.has_selection)
    })?;
    let request = harness.request();
    harness.studio.terminal_selection_text(request.clone(), &terminal);
    harness.answer("selection text", &request)?;
    let selected = harness.view.text(&request).unwrap_or_default();
    ensure!(selected == "hi-from-42", "line selection text was {selected:?}");

    harness.studio.terminal_select(&terminal, TerminalSelect::Clear);
    for action in [
        TerminalMouseAction::Press,
        TerminalMouseAction::Release,
        TerminalMouseAction::Press,
        TerminalMouseAction::Release,
    ] {
        click(harness, &terminal, action, 1, row);
    }
    harness.pump("double click selects a word", |view| {
        view.screen(&terminal).is_some_and(|screen| screen.has_selection)
    })?;
    let request = harness.request();
    harness.studio.terminal_selection_text(request.clone(), &terminal);
    harness.answer("word text", &request)?;
    let word = harness.view.text(&request).unwrap_or_default();
    ensure!(!word.is_empty() && "hi-from-42".contains(word), "double click selected {word:?}");
    println!("     double click selected {word:?}");

    let request = harness.request();
    harness.studio.terminal_recent_output(request.clone(), &terminal, 20);
    harness.answer("recent output", &request)?;
    let recent = harness.view.text(&request).unwrap_or_default();
    ensure!(recent.contains("hi-from-42") && recent.contains("red"), "recent output was {recent:?}");
    reflow_and_scroll(harness, &terminal)?;
    harness.studio.close_terminal(&terminal);
    harness.pump("terminal exited after close", |view| view.exited.iter().any(|(exited, _)| *exited == terminal))
}

fn reflow_and_scroll(harness: &mut Harness, terminal: &str) -> anyhow::Result<()> {
    harness.studio.write_terminal(terminal, b"printf 'cat-%s\\n' ready; cat\n".to_vec());
    harness.pump("cat holds the foreground so the shell cannot redraw", |view| {
        view.screen(terminal).is_some_and(|screen| screen.row_of("cat-ready").is_some())
    })?;
    harness.studio.resize_terminal(terminal, cell_size(6, 40));
    harness.pump("narrow resize reflows the echo", |view| {
        view.screen(terminal).is_some_and(|screen| {
            screen.cols == 6
                && screen
                    .lines
                    .windows(2)
                    .any(|pair| matches!(pair, [first, second] if first == "hi-fro" && second.trim_end() == "m-42"))
        })
    })?;
    harness.studio.resize_terminal(terminal, cell_size(120, 40));
    harness
        .pump("widening restores the width", |view| view.screen(terminal).is_some_and(|screen| screen.cols == 120))?;
    let top = TerminalScroll { lines: -10_000, x: 0.0, y: 0.0, mods: TerminalMods::default() };
    harness.studio.terminal_scroll(terminal, top);
    harness.pump("widening reflows the echo back onto one row", |view| {
        view.screen(terminal).is_some_and(|screen| screen.row_of("hi-from-42").is_some())
    })?;
    let bottom = TerminalScroll { lines: 10_000, x: 0.0, y: 0.0, mods: TerminalMods::default() };
    harness.studio.terminal_scroll(terminal, bottom);
    let interrupt = TerminalKey {
        action: TerminalKeyAction::Press,
        code: KEY_C,
        mods: TerminalMods { control: true, ..TerminalMods::default() },
        text: Some("c".to_owned()),
        unshifted: u32::from('c'),
        composing: false,
    };
    harness.studio.terminal_key(terminal, interrupt);
    harness.pump("ctrl+c through the key encoder ends cat", |view| {
        view.screen(terminal).is_some_and(|screen| screen.lines.iter().any(|line| line.trim_end() == "^C"))
    })?;

    harness.studio.write_terminal(terminal, b"seq 1 300\n".to_vec());
    harness.pump("long output fills the scrollback", |view| {
        view.screen(terminal).is_some_and(|screen| screen.row_of("300").is_some() && screen.scrollback_len > 200)
    })?;
    let scroll = TerminalScroll { lines: -10, x: 0.0, y: 0.0, mods: TerminalMods::default() };
    harness.studio.terminal_scroll(terminal, scroll);
    harness.pump("scrolling moves the viewport into history", |view| {
        view.screen(terminal).is_some_and(|screen| {
            screen.viewport_offset + 10 == screen.scrollback_len && screen.row_of("300").is_none()
        })
    })
}

fn terminal_and_commit(harness: &mut Harness, project: &str) -> anyhow::Result<()> {
    terminal(harness, project)?;

    let request = harness.request();
    harness.studio.commit(request.clone(), project.to_owned(), None);
    harness.answer("commit with generated message", &request)?;
    let subject = git(Path::new(project), &["log", "-1", "--format=%s"])?;
    println!("     committed: {}", subject.trim());
    ensure!(subject.contains("README.md") && subject.contains("notes.txt"), "generated message names files");
    harness.pump("clean after commit", |view| view.status(project).is_some_and(|status| !status.dirty))?;
    git(Path::new(project), &["checkout", "--quiet", "-b", "watched"])?;
    harness.pump("watcher pushed git status after an outside checkout", |view| {
        view.status(project).is_some_and(|status| status.branch.as_deref() == Some("watched"))
    })?;

    let request = harness.request();
    harness.studio.push(request.clone(), project.to_owned());
    harness.refused("push without a remote answers", &request, "no remote", "push must fail")
}

fn settings_providers_usage(harness: &mut Harness, project: &str) -> anyhow::Result<()> {
    let mut settings = harness.view.settings.take().context("settings")?;
    settings.color_scheme = ColorScheme::Dark;
    settings.send_shortcut = SendShortcut::ModEnter;
    settings.working_section = true;
    settings.code_font_size = 15;
    ensure!(!settings.onboarding_completed, "onboarding starts incomplete");
    settings.onboarding_completed = true;
    r#"[{"name":"Smoke"}]"#.clone_into(&mut settings.custom_themes);
    settings.glass_opacity = 250;
    settings.snapshot_sound = SnapshotSound::CameraShutter;
    settings.fleet_key = String::new();
    harness.studio.update_settings(settings);
    harness.pump("settings saved", |view| {
        view.settings.as_ref().is_some_and(|settings| settings.color_scheme == ColorScheme::Dark)
    })?;
    harness.studio.set_keybinding("sidebar.toggle".to_string(), Some("Shift+Cmd+B".to_string()));
    harness.studio.set_keybinding("terminal.toggle".to_string(), None);
    harness.pump("keybindings updated", |view| {
        view.keybindings.as_ref().is_some_and(|bindings| {
            bindings.iter().any(|binding| {
                binding.command == "sidebar.toggle" && binding.shortcut.as_deref() == Some("cmd+shift+b")
            }) && bindings.iter().any(|binding| binding.command == "terminal.toggle" && binding.shortcut.is_none())
        })
    })?;

    harness.studio.load_providers();
    harness.pump("providers derived from the model catalog", |view| {
        view.providers.as_ref().is_some_and(|providers| !providers.is_empty())
    })?;
    println!("     providers {:?}", harness.view.providers);

    let thread = harness.start(
        "usage-draft",
        project,
        "Use the bash tool to run exactly this command once: `echo usage-ok`. Then reply with only the word done.",
        thread_settings(WorktreeChoice::Local),
    )?;
    harness.pump("thread finished", |view| {
        view.threads
            .iter()
            .any(|row| row.id == thread && matches!(row.status, ThreadStatus::Done | ThreadStatus::Failed))
    })?;
    let finished = harness.view.threads.iter().find(|row| row.id == thread).map(|row| row.status);
    ensure!(finished != Some(ThreadStatus::Failed), "the usage turn failed; the real model did not answer");
    let report = harness.usage()?;
    println!(
        "     usage requests {} sessions {} tokens {} (in {} cached {} out {}) cost {:.4} models {:?} lifetime {} since {:?} busiest {:?} active {} limits {:?}",
        report.requests,
        report.sessions,
        report.total_tokens,
        report.input_tokens,
        report.cache_read_tokens,
        report.output_tokens,
        report.cost_usd,
        report.by_model,
        report.lifetime.total,
        report.lifetime.since_day,
        report.lifetime.busiest_day,
        report.lifetime.active_days,
        report.limits
    );
    ensure!(report.requests >= 1 && !report.by_model.is_empty() && report.series.len() == 24, "usage covers the run");
    real_model::check_usage(&report)?;
    usage_consistent(&report)?;

    let request = harness.request();
    harness.studio.load_diff(request.clone(), project.to_owned(), DiffScope::LatestTurn { thread: thread.clone() });
    harness.answer("latest-turn diff after a turn", &request)?;

    harness.studio.fork_thread(thread.clone());
    harness.started(&format!("fork:{thread}"))?;
    let forked = harness.usage()?;
    ensure!(
        forked.sessions == report.sessions + 1,
        "usage counts {} threads after a fork, {} before it",
        forked.sessions,
        report.sessions
    );
    ensure!(
        forked.requests == report.requests
            && forked.total_tokens == report.total_tokens
            && (forked.cost_usd - report.cost_usd).abs() < 1e-9,
        "a fork counts its copied past again: {} requests, {} tokens before it, {} and {} after",
        report.requests,
        report.total_tokens,
        forked.requests,
        forked.total_tokens
    );
    println!("ok   a fork adds a session and no spend to usage");
    Ok(())
}

fn usage_consistent(report: &UsageReport) -> anyhow::Result<()> {
    let lifetime = &report.lifetime;
    ensure!(lifetime.daily.len() == 378 && report.daily_cost_usd.len() == 378, "the per-day arrays cover 378 days");
    ensure!(lifetime.read + lifetime.written == lifetime.total, "lifetime read plus written is the lifetime total");
    ensure!(lifetime.daily.iter().sum::<u64>() == lifetime.total, "the per-day tokens sum to the lifetime total");
    ensure!(
        lifetime.total == report.total_tokens
            && lifetime.read == report.input_tokens
            && lifetime.written == report.output_tokens
            && lifetime.last_week == lifetime.total,
        "a fresh agent dir's lifetime equals its last 24 hours"
    );
    ensure!(
        report.series.iter().map(|bucket| bucket.tokens).sum::<u64>() == report.total_tokens,
        "the hourly series sums to the period total"
    );
    let daily_cost: f64 = report.daily_cost_usd.iter().sum();
    ensure!(
        (daily_cost - report.lifetime_cost_usd).abs() < 1e-9
            && (report.lifetime_cost_usd - report.cost_usd).abs() < 1e-9,
        "the per-day cost sums to the lifetime cost"
    );
    ensure!(
        lifetime.since_day.is_some() && lifetime.busiest_day.is_some() && (1..=2).contains(&lifetime.active_days),
        "the first session, busiest day and active days are known"
    );
    ensure!(
        report.sessions >= 1 && report.cache_read_tokens <= report.input_tokens,
        "sessions and cache reads are counted"
    );
    println!("ok   usage lifetime totals and per-day arrays agree");
    Ok(())
}

fn worktree_default_without_git(harness: &mut Harness, folder: &Path) -> anyhow::Result<()> {
    let mut settings = harness.view.settings.take().context("settings")?;
    settings.new_thread_workspace = NewThreadWorkspace::Worktree;
    harness.studio.update_settings(settings);
    harness.pump("new threads default to a new worktree", |view| {
        view.settings.as_ref().is_some_and(|settings| settings.new_thread_workspace == NewThreadWorkspace::Worktree)
    })?;
    std::fs::create_dir_all(folder)?;
    let plain = harness.add_project(folder)?;
    let thread = harness.start(
        "plain-draft",
        &plain,
        "Reply with only the word local.",
        thread_settings(WorktreeChoice::Default),
    )?;
    harness.pump("the thread is listed in its project's folder, with no worktree", |view| {
        view.threads
            .iter()
            .any(|row| row.id == thread && row.project.as_deref() == Some(plain.as_str()) && row.worktree.is_none())
    })
}

fn local(harness: &mut Harness, port: u16) -> anyhow::Result<()> {
    if which("bun") {
        let request = harness.request();
        harness.studio.local_snapshot(request.clone());
        let (_, snapshot) =
            harness.answer_with("Local snapshot from a controller the core started", &request, "snapshot", |view| {
                view.local.last()
            })?;
        println!(
            "     local controllers {:?} usage requests {} registry {:?}",
            snapshot
                .controllers
                .iter()
                .map(|controller| (&controller.name, controller.local, controller.reachable))
                .collect::<Vec<_>>(),
            snapshot.usage.requests,
            snapshot.registry.as_ref().map(|registry| (&registry.error, registry.models.len()))
        );
        ensure!(
            snapshot.controllers.iter().any(|controller| controller.local && controller.reachable),
            "self controller"
        );
        ensure!(TcpStream::connect(("127.0.0.1", port)).is_ok(), "controller listens on the temp port");
        let request = harness.request();
        harness.studio.local_action(
            request.clone(),
            local_studio_core::LocalAction::Rename { controller: String::new(), name: "smoke-box".to_string() },
        );
        harness.answer("Local rename action", &request)?;
        ensure!(
            harness.view.local.last().is_some_and(|(_, snapshot)| snapshot
                .controllers
                .iter()
                .any(|controller| controller.name == "smoke-box")),
            "rename reflected"
        );
        local_dashboard(harness)
    } else {
        println!("skip Local snapshot: bun is not installed");
        Ok(())
    }
}

fn local_dashboard(harness: &mut Harness) -> anyhow::Result<()> {
    harness.studio.watch_local_dashboard(Some(String::new()));
    harness.pump("live dashboard from the stub engine's /metrics and the fake nvidia-smi", |view| {
        view.dashboards.last().is_some_and(|dashboard| {
            dashboard.error.is_none()
                && dashboard.decode_tps.is_some_and(|tps| (tps - 400.0).abs() < 60.0)
                && dashboard.running == Some(4)
                && dashboard.kv_percent.is_some_and(|kv| (kv - 4.0).abs() < 0.01)
                && dashboard.first_token_ms.is_some_and(|ms| (ms - 346.0).abs() < 1.0)
                && dashboard.gpus.len() == 2
                && dashboard.power_watts.is_some_and(|watts| (watts - 551.4).abs() < 0.01)
                && dashboard
                    .engines
                    .iter()
                    .any(|engine| engine.models == ["smoke-model"] && engine.loaded_at_ms.is_some())
        })
    })?;
    harness.studio.watch_local_dashboard(Some(String::new()));
    let dashboard =
        harness.pump_find("dashboard history: 24 h decode series and today's tokens", "dashboard", |view| {
            view.dashboards.last().filter(|dashboard| {
                dashboard.decode_series.len() == 288
                    && dashboard.tokens.daily.last().is_some_and(|today| *today > 0)
                    && dashboard.tokens.read > dashboard.tokens.written
                    && dashboard.tokens.active_days == 1
            })
        })?;
    println!(
        "     dashboard decode {:?} tok/s, per request {:?}, first token {:?} ms (best {:?}), in flight {:?} (peak {:?}), kv {:?}% (peak {:?}), {} × {}, {} of {} bytes, {:?} W of {:?} W, tokens {} ({} read, {} written) since {:?}",
        dashboard.decode_tps,
        dashboard.per_request_tps,
        dashboard.first_token_ms,
        dashboard.first_token_best_ms,
        dashboard.running,
        dashboard.running_peak,
        dashboard.kv_percent,
        dashboard.kv_peak_percent,
        dashboard.gpus.len(),
        dashboard.gpu_name,
        dashboard.memory_used_bytes,
        dashboard.memory_total_bytes,
        dashboard.power_watts,
        dashboard.power_limit_watts,
        dashboard.tokens.total,
        dashboard.tokens.read,
        dashboard.tokens.written,
        dashboard.tokens.since_day,
    );
    harness.studio.watch_local_dashboard(None);
    Ok(())
}

fn second_run(harness: &mut Harness, project: &str) -> anyhow::Result<()> {
    harness.studio.load_project_settings(project.to_owned());
    harness.pump("project scripts and overrides persisted", |view| {
        view.project_scripts.iter().any(|(owner, scripts)| owner == project && scripts.len() == 2)
            && view.project_settings.iter().any(|(owner, settings, effective)| {
                owner == project
                    && settings.default_model.as_deref() == Some(real_model::MODEL)
                    && effective.new_thread_workspace == NewThreadWorkspace::Worktree
            })
    })?;
    harness.pump("persisted settings and keybindings reload", |view| {
        view.settings.as_ref().is_some_and(|settings| {
            settings.color_scheme == ColorScheme::Dark
                && settings.send_shortcut == SendShortcut::ModEnter
                && settings.working_section
                && settings.code_font_size == 15
                && settings.onboarding_completed
                && settings.custom_themes == r#"[{"name":"Smoke"}]"#
                && settings.glass_opacity == 100
                && settings.snapshot_sound == SnapshotSound::CameraShutter
                && !settings.snapshot_enabled
        }) && view.keybindings.as_ref().is_some_and(|bindings| {
            bindings.iter().any(|binding| {
                binding.command == "sidebar.toggle" && binding.shortcut.as_deref() == Some("cmd+shift+b")
            })
        })
    })?;
    real_model::check_usage(&harness.usage()?)
}

fn contains_ignoring_case(text: &str, needle: &str) -> bool {
    text.as_bytes().windows(needle.len()).any(|window| window.eq_ignore_ascii_case(needle.as_bytes()))
}
