use std::path::Path;
use std::time::Duration;

use anyhow::{bail, ensure, Context};
use local_studio_core::{Item, ItemKind, LssUse, StudioConfig, ThreadRow, ThreadStatus, Update, WorktreeChoice};

mod support;

use support::mcp::{self, StdioEntry};
use support::scratch::{arguments, Scratch};
use support::session::Fold;
use support::{real_model, transcript};

type Session = support::session::Session<View>;

const SERVER: &str = "lss";
const FENCE: &str = "BEGIN UNTRUSTED EXTERNAL DATA";

#[derive(Default)]
struct View {
    threads: Vec<ThreadRow>,
    thread: Option<String>,
    items: Vec<Item>,
    states: Vec<LssUse>,
    done: Vec<String>,
}

impl View {
    fn finished(&self) -> bool {
        let idle = self
            .threads
            .iter()
            .any(|row| self.thread.as_ref() == Some(&row.id) && !matches!(row.status, ThreadStatus::Working));
        idle && self.items.iter().any(transcript::answered)
    }
}

impl Fold for View {
    const STEP: Duration = Duration::from_secs(300);

    fn apply(&mut self, update: Update) -> anyhow::Result<()> {
        match update {
            Update::Threads { threads } => self.threads = threads,
            Update::Transcript { thread, op } if self.thread.as_deref() == Some(thread.as_str()) => {
                transcript::fold(&mut self.items, op)?;
            }
            Update::LssUse { state } => {
                println!("     search {state:?}");
                self.states.push(state);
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
        self.view.states.clear();
        self.studio.set_lss_use(request.to_owned(), on);
        let wanted = if on { LssUse::On } else { LssUse::Off };
        self.pump(&format!("search switched to {wanted:?}"), |view| {
            view.done.iter().any(|done| done == request) && view.states.last() == Some(&wanted)
        })
    }

    fn turn(&mut self, project: &str, draft: &str, prompt: &str) -> anyhow::Result<String> {
        self.view.items.clear();
        let thread = self.start(draft, project, prompt, real_model::thread_settings(WorktreeChoice::Local))?;
        self.view.thread = Some(thread.clone());
        self.studio.select_thread(Some(thread.clone()));
        self.pump(&format!("{draft}: turn finished"), View::finished)?;
        Ok(thread)
    }
}

fn searched(items: &[Item]) -> bool {
    items.iter().any(|item| matches!(&item.kind, ItemKind::Tool { output, .. } if output.contains(FENCE)))
}

fn switched_on(session: &mut Session, scratch: &Scratch, project: &str) -> anyhow::Result<()> {
    let (before, listed) = mcp::settings(&scratch.agent, SERVER)?;
    ensure!(listed.is_none(), "precondition: the scratch settings.json already lists {SERVER}");
    session.switch("lss-on", true)?;
    ensure!(session.view.states.contains(&LssUse::Installing), "the first switch never showed the download");
    let (after, entry) = mcp::settings(&scratch.agent, SERVER)?;
    ensure!(after == before, "turning search on changed settings.json outside mcpServers.{SERVER}");
    let entry: StdioEntry = serde_json::from_value(entry.with_context(|| format!("no mcpServers.{SERVER}"))?)?;
    let program = entry
        .args
        .iter()
        .find_map(|arg| arg.strip_prefix("LSS_BIN="))
        .with_context(|| format!("mcpServers.{SERVER} names no binary: {:?}", entry.args))?;
    ensure!(Path::new(program).is_file(), "{program} is not there");
    println!("ok   settings.json differs only in mcpServers.{SERVER}, which names a binary that is there");
    let thread = session.turn(
        project,
        "draft-lss-on",
        "Call the dyn tool once with name mcp/lss/search and arguments {\"query\": \"Rust programming language\", \
         \"fast\": true}; if it fails, call it once more. Do not search any other way: no python, bash or curl. \
         Then reply with only the word done.",
    )?;
    ensure!(mcp::session_lists(&scratch.socket, &thread, SERVER)?, "the new thread has no {SERVER} connection");
    ensure!(searched(&session.view.items), "no tool output holds a fenced search answer");
    println!("ok   a new thread searched through Local Studio Search");
    Ok(())
}

fn switched_off(session: &mut Session, scratch: &Scratch, project: &str) -> anyhow::Result<()> {
    let (before, _) = mcp::settings(&scratch.agent, SERVER)?;
    session.switch("lss-off", false)?;
    let (after, entry) = mcp::settings(&scratch.agent, SERVER)?;
    ensure!(entry.is_none() && after == before, "turning search off left settings.json changed");
    let thread = session.turn(project, "draft-lss-off", "Reply with only the word done.")?;
    ensure!(!mcp::session_lists(&scratch.socket, &thread, SERVER)?, "a new thread still has the {SERVER} connection");
    println!("ok   search off: settings.json as before, a new thread has no {SERVER} connection");
    session.switch("lss-again", true)?;
    ensure!(!session.view.states.contains(&LssUse::Installing), "the second switch downloaded again");
    println!("ok   the second switch reused the download");
    Ok(())
}

fn drive(config: StudioConfig, scratch: &Scratch) -> anyhow::Result<()> {
    Session::run(config, View::default(), |session| {
        session.pump("search off", |view| view.states.last() == Some(&LssUse::Off))?;
        let project = session.add_project(&scratch.work)?;
        switched_on(session, scratch, &project)?;
        switched_off(session, scratch, &project)?;
        real_model::check_usage(&session.usage()?)
    })
}

fn main() -> anyhow::Result<()> {
    let [daemon, root] = arguments("usage: lss_smoke <eukhe> <scratch dir>")?;
    let scratch = Scratch::open(&daemon, &root)?;
    let _credentials = real_model::install(&scratch.agent)?;
    let outcome = drive(scratch.config(), &scratch);
    scratch.finish(outcome)?;
    println!("PASS lss smoke");
    Ok(())
}
