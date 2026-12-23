use std::collections::HashMap;
use std::path::Path;
use std::time::Duration;

use anyhow::{ensure, Context};
use local_studio_core::{
    Block, Item, ItemKind, StudioConfig, ThreadRow, ThreadStatus, ToolState, Update, WorktreeChoice,
};

mod support;

use support::scratch::{arguments, Scratch};
use support::session::Fold;
use support::{daemon, real_model, transcript};

type Session = support::session::Session<View>;

const MARK: &str = "durable-ok";
const PROMPT: &str =
    "Use the bash tool to run exactly this command once: `sleep 8 && echo durable-ok`. Then reply with only the word finished.";
const CLOSED_FOR: Duration = Duration::from_secs(20);

#[derive(Default)]
struct View {
    threads: Vec<ThreadRow>,
    transcripts: HashMap<String, Vec<Item>>,
}

impl View {
    fn status(&self, thread: &str) -> Option<ThreadStatus> {
        self.threads.iter().find(|row| row.id == thread).map(|row| row.status)
    }

    fn items(&self, thread: &str) -> &[Item] {
        self.transcripts.get(thread).map_or(&[], Vec::as_slice)
    }
}

impl Fold for View {
    const STEP: Duration = Duration::from_secs(120);

    fn apply(&mut self, update: Update) -> anyhow::Result<()> {
        match update {
            Update::Threads { threads } => self.threads = threads,
            Update::Transcript { thread, op } => transcript::fold(self.transcripts.entry(thread).or_default(), op)?,
            Update::RequestFailed { request, message } => println!("     request {request} failed: {message}"),
            Update::ThreadStarted { .. }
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
            | Update::MessageImage { .. }
            | Update::Notification { .. }
            | Update::ComputerUse { .. }
            | Update::ComputerBar { .. }
            | Update::ComputerSwitch { .. }
            | Update::BrowserUse { .. }
            | Update::GitStatus { .. }
            | Update::Branches { .. }
            | Update::Diff { .. }
            | Update::TurnUndone { .. }
            | Update::TurnDiff { .. }
            | Update::Files { .. }
            | Update::FileContent { .. }
            | Update::SearchResults { .. }
            | Update::PullRequests { .. }
            | Update::PullRequestDetail { .. }
            | Update::Devices { .. }
            | Update::TerminalOpened { .. }
            | Update::TerminalFrame { .. }
            | Update::TerminalText { .. }
            | Update::TerminalExited { .. }
            | Update::Local { .. }
            | Update::LocalDashboard { .. }
            | Update::Providers { .. }
            | Update::ProviderModels { .. }
            | Update::Settings { .. }
            | Update::Keybindings { .. }
            | Update::ProjectScripts { .. }
            | Update::ProjectSettings { .. }
            | Update::WorktreeSetup { .. }
            | Update::Daemon { .. }
            | Update::Kernel { .. }
            | Update::Distills { .. }
            | Update::Optimizer { .. }
            | Update::Optimization { .. }
            | Update::Sent { .. }
            | Update::Remote { .. }
            | Update::RemotePairing { .. }
            | Update::RequestDone { .. } => {}
        }
        Ok(())
    }
}

fn tool_ran(items: &[Item]) -> Option<usize> {
    items.iter().position(
        |item| matches!(&item.kind, ItemKind::Tool { state: ToolState::Succeeded, output, .. } if output.contains(MARK)),
    )
}

fn answered(items: &[Item]) -> bool {
    let Some(tool) = tool_ran(items) else { return false };
    items.iter().skip(tool + 1).any(|item| {
        matches!(&item.kind, ItemKind::Assistant { blocks, streaming: false, .. }
            if blocks.iter().any(|block| matches!(block, Block::Text { text } if !text.trim().is_empty())))
    })
}

fn quit_mid_turn(session: &mut Session, work: &Path) -> anyhow::Result<String> {
    let project = session.add_project(work)?;
    let thread =
        session.start("draft-durable", &project, PROMPT, real_model::thread_settings(WorktreeChoice::Local))?;
    session.pump("thread working", |view| view.status(&thread) == Some(ThreadStatus::Working))?;
    ensure!(
        tool_ran(session.view.items(&thread)).is_none(),
        "the tool finished before the app quit; the turn was not in flight"
    );
    Ok(thread)
}

fn drive(config: StudioConfig, socket: &Path, work: &Path) -> anyhow::Result<()> {
    let thread = Session::run(config.clone(), View::default(), |session| quit_mid_turn(session, work))?;
    println!("ok   app quit while the turn was still running");
    daemon::on_daemon(socket, async |_| Ok(())).context("the Eukhe daemon stopped when the app quit")?;
    println!("ok   the Eukhe daemon kept running after the app quit");
    std::thread::sleep(CLOSED_FOR);
    Session::run(config, View::default(), |session| {
        session.studio.select_thread(Some(thread.clone()));
        session.pump("the turn kept running while the app was closed and its answer is shown", |view| {
            answered(view.items(&thread))
                && view.status(&thread).is_some_and(|status| !matches!(status, ThreadStatus::Working))
        })?;
        let items = session.view.items(&thread);
        ensure!(
            items.iter().filter(|item| matches!(item.kind, ItemKind::User { .. })).count() == 1,
            "the reopened thread replayed its prompt"
        );
        real_model::check_usage(&session.usage()?)
    })
}

fn main() -> anyhow::Result<()> {
    let [daemon, root] = arguments("usage: durable_smoke <eukhe> <scratch dir>")?;
    let scratch = Scratch::open(&daemon, &root)?;
    let _credentials = real_model::install(&scratch.agent)?;
    let outcome = drive(scratch.config(), &scratch.socket, &scratch.work);
    scratch.finish(outcome)?;
    println!("PASS durable smoke");
    Ok(())
}
