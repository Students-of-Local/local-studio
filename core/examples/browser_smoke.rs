use std::collections::hash_map::RandomState;
use std::hash::{BuildHasher, Hasher};
use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::path::Path;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use anyhow::{bail, ensure, Context};
use eukhe_types::daemon::DaemonCommand;
use local_studio_core::{
    Block, BrowserUse, Item, ItemKind, StudioConfig, ThreadRow, ThreadStatus, Update, WorktreeChoice,
};
use serde::Deserialize;

mod support;

use support::scratch::{arguments, Scratch};
use support::session::Fold;
use support::{daemon, live, real_model, transcript};

type Session = support::session::Session<View>;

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
    threads: Vec<ThreadRow>,
    thread: Option<String>,
    items: Vec<Item>,
    browser: Option<BrowserUse>,
    done: Vec<String>,
}

impl View {
    fn finished(&self) -> bool {
        let idle = self
            .threads
            .iter()
            .any(|row| self.thread.as_ref() == Some(&row.id) && !matches!(row.status, ThreadStatus::Working));
        idle && self.items.iter().any(|item| {
            matches!(&item.kind, ItemKind::Assistant { blocks, streaming: false, .. }
                if blocks.iter().any(|block| matches!(block, Block::Text { text } if !text.trim().is_empty())))
        })
    }
}

impl Fold for View {
    const STEP: Duration = Duration::from_secs(180);

    fn apply(&mut self, update: Update) -> anyhow::Result<()> {
        match update {
            Update::Threads { threads } => self.threads = threads,
            Update::Transcript { thread, op } if self.thread.as_deref() == Some(thread.as_str()) => {
                transcript::fold(&mut self.items, op)?;
            }
            Update::BrowserUse { state } => {
                println!("     browser use {state:?}");
                self.browser = Some(state);
            }
            Update::RequestDone { request, message } => {
                println!("     request {request} done: {message}");
                self.done.push(request);
            }
            Update::RequestFailed { request, message } => bail!("request {request} failed: {message}"),
            _ => {}
        }
        Ok(())
    }
}

impl Session {
    fn switch(&mut self, request: &str, on: bool) -> anyhow::Result<()> {
        self.studio.set_browser_use(request.to_owned(), on);
        let wanted = if on { BrowserUse::On } else { BrowserUse::Off };
        self.pump(&format!("browser use switched to {wanted:?}"), |view| {
            view.done.iter().any(|done| done == request) && view.browser == Some(wanted)
        })
    }

    fn turn(&mut self, project: &str, draft: &str, prompt: String) -> anyhow::Result<String> {
        self.view.items.clear();
        let thread = self.start(draft, project, prompt, real_model::thread_settings(WorktreeChoice::Local))?;
        self.view.thread = Some(thread.clone());
        self.studio.select_thread(Some(thread.clone()));
        self.pump(&format!("{draft}: turn finished"), View::finished)?;
        Ok(thread)
    }
}

#[derive(Deserialize)]
struct Connections {
    #[serde(default)]
    connections: Vec<McpConnection>,
}

#[derive(Deserialize)]
struct McpConnection {
    server: String,
}

fn session_has_browser(socket: &Path, thread: &str) -> anyhow::Result<bool> {
    let listed: Connections = live::ask(socket, thread, |active| DaemonCommand::GetMcpConnections {
        id: None,
        active_session_id: active,
        rest: daemon::no_rest(),
    })?;
    Ok(listed.connections.iter().any(|connection| connection.server == SERVER))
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
    session: &mut Session,
    socket: &Path,
    agent_dir: &Path,
    project: &str,
    stub: &Stub,
    chromium: &Path,
    work: &Path,
) -> anyhow::Result<()> {
    let (before, listed) = settings(agent_dir)?;
    ensure!(listed.is_none(), "precondition: the scratch settings.json already lists a browser server");
    session.switch("browser-on", true)?;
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
    let thread = session.turn(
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
    ensure!(tool_output_holds(&session.view.items, &stub.token), "no tool output holds the page's token");
    println!("ok   the page's token reached the thread through a tool");
    ensure!(mcp_call_shown(&session.view.items), "neither the transcript nor the run report shows the browser call");
    println!("ok   the transcript shows the browser MCP call");
    ensure!(!snapshot_written(work)?, "the browser server wrote a page snapshot file into the project");
    println!("ok   no page snapshot file in the project");
    Ok(())
}

fn switched_off(
    session: &mut Session,
    socket: &Path,
    agent_dir: &Path,
    project: &str,
    stub: &Stub,
) -> anyhow::Result<()> {
    let (before, _) = settings(agent_dir)?;
    session.switch("browser-off", false)?;
    let (after, entry) = settings(agent_dir)?;
    ensure!(entry.is_none() && after == before, "turning browser use off left settings.json changed");
    println!("ok   settings.json is as before browser use was turned on");
    let served = stub.pages();
    let url = &stub.url;
    let thread = session.turn(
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

fn drive(config: StudioConfig, scratch: &Scratch, chromium: &Path) -> anyhow::Result<()> {
    let stub = Stub::start()?;
    Session::run(config, View::default(), |session| {
        session.pump("browser use off", |view| view.browser == Some(BrowserUse::Off))?;
        let project = session.add_project(&scratch.work)?;
        switched_on(session, &scratch.socket, &scratch.agent, &project, &stub, chromium, &scratch.work)?;
        switched_off(session, &scratch.socket, &scratch.agent, &project, &stub)?;
        real_model::check_usage(&session.usage()?)
    })
}

fn main() -> anyhow::Result<()> {
    let [daemon, root, chromium] = arguments("usage: browser_smoke <eukhe> <scratch dir> <chromium>")?;
    ensure!(chromium.is_file(), "{} is not a browser executable", chromium.display());
    let scratch = Scratch::open(&daemon, &root)?;
    let tmp = root.join("tmp");
    std::fs::create_dir_all(&tmp)?;
    std::env::set_var("TMPDIR", &tmp);
    let _credentials = real_model::install(&scratch.agent)?;
    let config = StudioConfig { browser_executable: Some(chromium.to_string_lossy().into_owned()), ..scratch.config() };
    let outcome = drive(config, &scratch, &chromium);
    scratch.finish(outcome)?;
    println!("PASS browser smoke");
    Ok(())
}
