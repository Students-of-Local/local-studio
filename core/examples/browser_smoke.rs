use std::collections::hash_map::RandomState;
use std::hash::{BuildHasher, Hasher};
use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use anyhow::{bail, ensure, Context};
use eukhe_client::daemon_client::DaemonClient;
use eukhe_types::daemon::DaemonCommand;
use local_studio_core::{
    Block, BrowserUse, Connection, DaemonLaunch, Item, ItemKind, PromptDraft, Studio, StudioConfig, ThreadRow,
    ThreadStatus, TranscriptOp, Update, UsagePeriod, UsageReport, Waker, WorktreeChoice,
};
use serde::Deserialize;

#[path = "support/daemon.rs"]
mod daemon;
#[path = "support/real_model.rs"]
mod real_model;

use daemon::{stop_daemon, Signal};

const STEP_TIMEOUT: Duration = Duration::from_secs(180);
const SERVER: &str = "browser";

struct Hit {
    path: String,
    agent: String,
}

#[derive(Clone)]
struct Stub {
    url: String,
    token: String,
    hits: Arc<Mutex<Vec<Hit>>>,
}

impl Stub {
    fn start() -> anyhow::Result<Self> {
        let listener = TcpListener::bind("127.0.0.1:0")?;
        let port = listener.local_addr()?.port();
        let token = format!("page-{:016x}", RandomState::new().build_hasher().finish());
        let stub = Self { url: format!("http://127.0.0.1:{port}/page"), token, hits: Arc::default() };
        let serving = stub.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                serving.answer(&stream);
            }
        });
        println!("     stub page {} holds token {}", stub.url, stub.token);
        Ok(stub)
    }

    fn answer(&self, stream: &TcpStream) {
        let mut reader = BufReader::new(stream);
        let mut first = String::new();
        if reader.read_line(&mut first).is_err() {
            return;
        }
        let path = first.split_whitespace().nth(1).unwrap_or_default().to_owned();
        let mut agent = String::new();
        let mut line = String::new();
        while reader.read_line(&mut line).is_ok_and(|read| read > 0) && !line.trim().is_empty() {
            if let Some((name, value)) = line.split_once(':') {
                if name.trim().eq_ignore_ascii_case("user-agent") {
                    value.trim().clone_into(&mut agent);
                }
            }
            line.clear();
        }
        println!("     stub request {path} from {agent:?}");
        let body = format!("<html><head><title>Browser smoke</title></head><body><p>{}</p></body></html>", self.token);
        let (status, body) = if path == "/page" { ("200 OK", body) } else { ("404 Not Found", String::new()) };
        let mut stream = stream;
        write!(
            stream,
            "HTTP/1.1 {status}\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        )
        .ok();
        self.hits.lock().unwrap_or_else(PoisonError::into_inner).push(Hit { path, agent });
    }

    fn pages(&self) -> usize {
        self.hits.lock().unwrap_or_else(PoisonError::into_inner).iter().filter(|hit| hit.path == "/page").count()
    }

    fn browser_read_page(&self) -> bool {
        self.hits
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
            .any(|hit| hit.path == "/page" && hit.agent.contains("Chrome"))
    }
}

#[derive(Default)]
struct View {
    connection: Option<Connection>,
    projects: Vec<String>,
    threads: Vec<ThreadRow>,
    started: Option<String>,
    items: Vec<Item>,
    browser: Option<BrowserUse>,
    done: Vec<String>,
    failed: Vec<(String, String)>,
    usage: Option<UsageReport>,
}

impl View {
    fn finished(&self) -> bool {
        let idle = self
            .started
            .as_deref()
            .and_then(|thread| self.threads.iter().find(|row| row.id == thread))
            .is_some_and(|row| !matches!(row.status, ThreadStatus::Working));
        idle && self.items.iter().any(|item| {
            matches!(&item.kind, ItemKind::Assistant { blocks, streaming: false, .. }
                if blocks.iter().any(|block| matches!(block, Block::Text { text } if !text.trim().is_empty())))
        })
    }
}

struct Harness {
    studio: Arc<Studio>,
    signal: Arc<Signal>,
    view: View,
}

impl Harness {
    fn new(config: StudioConfig) -> anyhow::Result<Self> {
        let signal = Arc::new(Signal::default());
        let studio = Studio::new(config, Arc::clone(&signal) as Arc<dyn Waker>)?;
        Ok(Self { studio, signal, view: View::default() })
    }

    fn pump_until(&mut self, step: &str, done: impl Fn(&View) -> bool) -> anyhow::Result<()> {
        let deadline = Instant::now() + STEP_TIMEOUT;
        loop {
            for update in self.studio.tick() {
                self.apply(update)?;
            }
            if let Some((request, message)) = self.view.failed.first() {
                bail!("request {request} failed while waiting for {step}: {message}");
            }
            if done(&self.view) {
                println!("ok   {step}");
                return Ok(());
            }
            let Some(left) = deadline.checked_duration_since(Instant::now()) else {
                bail!("timed out waiting for: {step}");
            };
            self.signal.wait(left.min(Duration::from_millis(250)));
        }
    }

    fn apply(&mut self, update: Update) -> anyhow::Result<()> {
        match update {
            Update::Connection { state } => self.view.connection = Some(state),
            Update::Projects { projects } => {
                self.view.projects = projects.into_iter().map(|project| project.id).collect();
            }
            Update::Threads { threads } => self.view.threads = threads,
            Update::ThreadStarted { thread, .. } => {
                self.studio.select_thread(Some(thread.clone()));
                self.view.started = Some(thread);
            }
            Update::Transcript { thread, op } if self.view.started.as_deref() == Some(thread.as_str()) => {
                apply_op(&mut self.view.items, op)?;
            }
            Update::BrowserUse { state } => {
                println!("     browser use {state:?}");
                self.view.browser = Some(state);
            }
            Update::RequestDone { request, message } => {
                println!("     request {request} done: {message}");
                self.view.done.push(request);
            }
            Update::RequestFailed { request, message } => self.view.failed.push((request, message)),
            Update::Notice { level, text } => println!("     notice {level:?}: {text}"),
            Update::Usage { report, .. } => self.view.usage = Some(report),
            _ => {}
        }
        Ok(())
    }

    fn switch(&mut self, request: &str, on: bool) -> anyhow::Result<()> {
        self.studio.set_browser_use(request.to_owned(), on);
        let wanted = if on { BrowserUse::On } else { BrowserUse::Off };
        self.pump_until(&format!("browser use switched to {wanted:?}"), |view| {
            view.done.iter().any(|done| done == request) && view.browser == Some(wanted)
        })
    }

    fn turn(&mut self, project: &str, draft: &str, prompt: String) -> anyhow::Result<String> {
        self.view.started = None;
        self.view.items.clear();
        self.studio.start_thread(
            draft.to_owned(),
            Some(project.to_owned()),
            PromptDraft { text: prompt, images: Vec::new(), files: Vec::new() },
            real_model::thread_settings(WorktreeChoice::Local),
        );
        self.pump_until(&format!("{draft}: turn finished"), View::finished)?;
        self.view.started.clone().context("thread id")
    }
}

fn apply_op(items: &mut Vec<Item>, op: TranscriptOp) -> anyhow::Result<()> {
    match op {
        TranscriptOp::Reset { items: fresh } => *items = fresh,
        TranscriptOp::Insert { index, item } => {
            let index = usize::try_from(index)?;
            ensure!(index <= items.len(), "insert at {index} past {} items", items.len());
            items.insert(index, item);
        }
        TranscriptOp::Update { index, item } => {
            let index = usize::try_from(index)?;
            let count = items.len();
            let slot = items.get_mut(index).with_context(|| format!("update at {index} past {count} items"))?;
            *slot = item;
        }
    }
    Ok(())
}

#[derive(Deserialize)]
struct Roster<'a> {
    #[serde(borrow, default)]
    roster: Vec<RosterEntry<'a>>,
}

#[derive(Deserialize)]
struct RosterEntry<'a> {
    #[serde(borrow)]
    summary: Option<Summary<'a>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Summary<'a> {
    #[serde(borrow)]
    session_id: Option<&'a str>,
    #[serde(borrow)]
    active_session_id: Option<&'a str>,
}

#[derive(Deserialize)]
struct Connections<'a> {
    #[serde(borrow, default)]
    connections: Vec<McpConnection<'a>>,
}

#[derive(Deserialize)]
struct McpConnection<'a> {
    server: &'a str,
}

fn session_has_browser(socket: &Path, thread: &str) -> anyhow::Result<bool> {
    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build()?;
    runtime.block_on(async {
        let (client, _events) = DaemonClient::connect(socket).await?;
        let listed = async {
            let data = client.request_ok(DaemonCommand::RosterSubscribe { id: None, rest: daemon::no_rest() }).await?;
            let roster = Roster::deserialize(&data)?;
            let active = roster
                .roster
                .iter()
                .filter_map(|entry| entry.summary.as_ref())
                .find(|summary| summary.session_id == Some(thread))
                .and_then(|summary| summary.active_session_id)
                .context("the roster names no active session for the thread")?;
            let data = client
                .request_ok(DaemonCommand::GetMcpConnections {
                    id: None,
                    active_session_id: active.to_owned(),
                    rest: daemon::no_rest(),
                })
                .await?;
            let connections = Connections::deserialize(&data)?;
            anyhow::Ok(connections.connections.iter().any(|connection| connection.server == SERVER))
        }
        .await;
        client.close();
        listed
    })
}

#[derive(Deserialize)]
struct StdioEntry {
    args: Vec<String>,
}

#[expect(
    clippy::disallowed_types,
    reason = "the scratch settings.json is compared whole, whatever keys the copied login holds"
)]
fn settings(agent_dir: &Path) -> anyhow::Result<(serde_json::Value, Option<serde_json::Value>)> {
    let path = agent_dir.join("settings.json");
    let text = std::fs::read(&path).with_context(|| format!("read {}", path.display()))?;
    let mut rest: serde_json::Value = serde_json::from_slice(&text)?;
    let mut browser = None;
    if let serde_json::Value::Object(top) = &mut rest {
        let empty = match top.get_mut("mcpServers") {
            Some(serde_json::Value::Object(servers)) => {
                browser = servers.remove(SERVER);
                servers.is_empty()
            }
            _ => false,
        };
        if empty {
            top.remove("mcpServers");
        }
    }
    Ok((rest, browser))
}

fn tool_output_holds(items: &[Item], token: &str) -> bool {
    items.iter().any(|item| matches!(&item.kind, ItemKind::Tool { output, .. } if output.contains(token)))
}

fn mcp_call_shown(items: &[Item]) -> bool {
    items.iter().any(|item| match &item.kind {
        ItemKind::Tool { arguments, .. } => arguments.contains("browser_navigate"),
        ItemKind::RunReport { ran, unknown, .. } => ran.iter().chain(unknown).any(|line| line.what.contains(SERVER)),
        ItemKind::User { .. }
        | ItemKind::Assistant { .. }
        | ItemKind::TurnSummary { .. }
        | ItemKind::Notice { .. }
        | ItemKind::Compaction { .. } => false,
    })
}

fn snapshot_written(work: &Path) -> anyhow::Result<bool> {
    let dir = work.join(".playwright-mcp");
    if !dir.exists() {
        return Ok(false);
    }
    for entry in std::fs::read_dir(&dir)? {
        if entry?.path().extension().is_some_and(|ext| ext == "yml") {
            return Ok(true);
        }
    }
    Ok(false)
}

fn switched_on(
    harness: &mut Harness,
    socket: &Path,
    agent_dir: &Path,
    project: &str,
    stub: &Stub,
    chromium: &Path,
    work: &Path,
) -> anyhow::Result<()> {
    let (before, listed) = settings(agent_dir)?;
    ensure!(listed.is_none(), "precondition: the scratch settings.json already lists a browser server");
    harness.switch("browser-on", true)?;
    let (after, entry) = settings(agent_dir)?;
    ensure!(after == before, "turning browser use on changed settings.json outside mcpServers.browser");
    let entry: StdioEntry = serde_json::from_value(entry.context("settings.json lists no mcpServers.browser")?)?;
    let chromium = chromium.to_string_lossy();
    ensure!(
        entry.args.iter().any(|arg| *arg == chromium) && entry.args.iter().any(|arg| arg == "--headless"),
        "mcpServers.browser does not start the given browser headless: {:?}",
        entry.args
    );
    println!("ok   settings.json differs only in mcpServers.browser");
    let url = &stub.url;
    let thread = harness.turn(
        project,
        "draft-browser-on",
        format!(
            "Read the web page at {url} with the browser MCP server, one tool call at a time, never two in \
             parallel. First call the dyn tool with name mcp/browser/browser_navigate and arguments \
             {{\"url\": \"{url}\"}} and wait for its result; if it fails, call it once more. Only after a \
             navigate call succeeded, call the dyn tool with name mcp/browser/browser_snapshot and arguments {{}}; \
             if it fails, call it once more. Do not fetch the page any other way: no python, bash or curl. Then \
             reply with only the word done."
        ),
    )?;
    ensure!(session_has_browser(socket, &thread)?, "the thread opened after the switch has no browser connection");
    println!("ok   the thread opened after the switch lists the browser connection");
    ensure!(stub.browser_read_page(), "the stub logged no request for the page from Chrome");
    println!("ok   the stub served the page to Chrome");
    ensure!(tool_output_holds(&harness.view.items, &stub.token), "no tool output holds the page's token");
    println!("ok   the page's token reached the thread through a tool");
    ensure!(mcp_call_shown(&harness.view.items), "neither the transcript nor the run report shows the browser call");
    println!("ok   the transcript shows the browser MCP call");
    ensure!(!snapshot_written(work)?, "the browser server wrote a page snapshot file into the project");
    println!("ok   no page snapshot file in the project");
    Ok(())
}

fn switched_off(
    harness: &mut Harness,
    socket: &Path,
    agent_dir: &Path,
    project: &str,
    stub: &Stub,
) -> anyhow::Result<()> {
    let (before, _) = settings(agent_dir)?;
    harness.switch("browser-off", false)?;
    let (after, entry) = settings(agent_dir)?;
    ensure!(entry.is_none() && after == before, "turning browser use off left settings.json changed");
    println!("ok   settings.json is as before browser use was turned on");
    let served = stub.pages();
    let url = &stub.url;
    let thread = harness.turn(
        project,
        "draft-browser-off",
        format!(
            "Call the dyn tool with no arguments to list its tools. If it lists mcp/browser/browser_navigate, \
             call it with arguments {{\"url\": \"{url}\"}}; if not, do nothing more. Do not fetch the page any \
             other way: no python, bash or curl. Then reply with only the word done."
        ),
    )?;
    ensure!(
        !session_has_browser(socket, &thread)?,
        "a thread opened after the switch went off has a browser connection"
    );
    println!("ok   the thread opened after the switch went off lists no browser connection");
    ensure!(stub.pages() == served, "the stub served {} requests with browser use off", stub.pages() - served);
    println!("ok   no page was fetched with browser use off");
    Ok(())
}

fn drive(config: StudioConfig, socket: &Path, agent_dir: &Path, work: &Path, chromium: &Path) -> anyhow::Result<()> {
    let stub = Stub::start()?;
    let mut harness = Harness::new(config)?;
    let outcome = steps(&mut harness, socket, agent_dir, work, &stub, chromium);
    harness.studio.shutdown();
    outcome
}

fn steps(
    harness: &mut Harness,
    socket: &Path,
    agent_dir: &Path,
    work: &Path,
    stub: &Stub,
    chromium: &Path,
) -> anyhow::Result<()> {
    harness.pump_until("daemon launched and connected, browser use off", |view| {
        matches!(view.connection, Some(Connection::Ready)) && view.browser == Some(BrowserUse::Off)
    })?;
    harness.studio.add_project(work.to_string_lossy().into_owned());
    harness.pump_until("project added", |view| view.projects.len() == 1)?;
    let project = harness.view.projects.pop().context("project id")?;
    switched_on(harness, socket, agent_dir, &project, stub, chromium, work)?;
    switched_off(harness, socket, agent_dir, &project, stub)?;
    harness.studio.load_usage("usage-1".to_owned(), UsagePeriod::Day);
    harness.pump_until("usage report loaded", |view| view.usage.is_some())?;
    real_model::check_usage(harness.view.usage.as_ref().context("usage")?)
}

fn main() -> anyhow::Result<()> {
    let usage = "usage: browser_smoke <eukhe> <scratch dir> <chromium>";
    let mut args = std::env::args_os().skip(1);
    let daemon = PathBuf::from(args.next().context(usage)?);
    let root = PathBuf::from(args.next().context(usage)?);
    let chromium = PathBuf::from(args.next().context(usage)?);
    ensure!(chromium.is_file(), "{} is not a browser executable", chromium.display());
    let agent_dir = root.join("agent");
    let work = root.join("work");
    let tmp = root.join("tmp");
    std::fs::create_dir_all(&work)?;
    std::fs::create_dir_all(&tmp)?;
    let _credentials = real_model::install(&agent_dir)?;
    std::env::set_var("LOCAL_STUDIO_DATA_DIR", root.join("data"));
    std::env::set_var("EUKHE_CODING_AGENT_DIR", &agent_dir);
    std::env::set_var("TMPDIR", &tmp);
    let socket = root.join("d.sock");
    let config = StudioConfig {
        socket_path: Some(socket.to_string_lossy().into_owned()),
        session_dir: Some(agent_dir.join("sessions").to_string_lossy().into_owned()),
        data_dir: None,
        controller_main: None,
        optimizer_skill: None,
        browser_executable: Some(chromium.to_string_lossy().into_owned()),
        launch: Some(DaemonLaunch { program: daemon.to_string_lossy().into_owned() }),
    };
    let outcome = drive(config, &socket, &agent_dir, &work, &chromium);
    let stopped = stop_daemon(&socket);
    outcome?;
    stopped?;
    println!("PASS browser smoke");
    Ok(())
}
