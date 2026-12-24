use std::path::Path;
use std::time::Duration;

use anyhow::{bail, ensure};
use local_studio_core::{
    Delivery, StudioConfig, ThreadRow, ThreadStatus, TranscriptOp, Update, UsageReport, WorktreeChoice,
};
use serde::Serialize;

mod support;

use support::daemon::stop_daemon;
use support::real_model;
use support::scratch::{arguments, Scratch};
use support::session::{prompt, Fold};

type Session = support::session::Session<Watch>;

const HOLD: Duration = Duration::from_secs(3);
const SLOW: &str = "Use the bash tool to run exactly this command once: `sleep 6 && echo slow-done`. After it finishes, reply with only the word done.";
const QUICK: &str = "Reply with only the word ok.";
const AGAIN: &str = "Reply with only the word again.";
const RENAMED: &str = "order-renamed";

#[derive(Default)]
struct Watch {
    threads: Vec<ThreadRow>,
    names: Vec<(String, &'static str)>,
    opened: Vec<String>,
    orders: Vec<Vec<&'static str>>,
}

impl Watch {
    fn row(&self, name: &str) -> Option<&ThreadRow> {
        self.names
            .iter()
            .find(|(_, known)| *known == name)
            .and_then(|(id, _)| self.threads.iter().find(|row| &row.id == id))
    }

    fn order(&self) -> Vec<&'static str> {
        self.threads
            .iter()
            .filter_map(|row| self.names.iter().find(|(id, _)| *id == row.id).map(|(_, name)| *name))
            .collect()
    }

    fn status(&self, name: &str) -> Option<ThreadStatus> {
        self.row(name).map(|row| row.status)
    }
}

impl Fold for Watch {
    const STEP: Duration = Duration::from_secs(120);

    fn apply(&mut self, update: Update) -> anyhow::Result<()> {
        match update {
            Update::Threads { threads } => {
                self.threads = threads;
                let order = self.order();
                if order.len() == self.names.len() && self.orders.last() != Some(&order) {
                    self.orders.push(order);
                }
            }
            Update::Transcript { thread, op: TranscriptOp::Reset { .. } } => self.opened.push(thread),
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
            | Update::Sent { .. }
            | Update::Remote { .. }
            | Update::Release { .. }
            | Update::RemotePairing { .. }
            | Update::Kernel { .. }
            | Update::Distills { .. }
            | Update::Optimizer { .. }
            | Update::Optimization { .. }
            | Update::RequestDone { .. }
            | Update::RequestFailed { .. } => {}
        }
        Ok(())
    }
}

impl Session {
    fn hold(&mut self, step: &str, expected: &[&str]) -> anyhow::Result<()> {
        let from = self.view.orders.len().saturating_sub(1);
        self.settle(HOLD)?;
        let seen = self.view.orders.get(from..).unwrap_or_default();
        ensure!(
            seen.iter().all(|order| order == expected),
            "{step}: the sidebar order changed with no new user message: expected {expected:?}, saw {seen:?}"
        );
        println!("ok   {step}: order stays {expected:?}");
        Ok(())
    }
}

fn named(names: Vec<(String, &'static str)>) -> Watch {
    Watch { names, ..Watch::default() }
}

fn settled(watch: &Watch, name: &str) -> bool {
    watch.status(name).is_some_and(|status| matches!(status, ThreadStatus::Done | ThreadStatus::Idle))
}

fn first_run(config: StudioConfig, work: &Path) -> anyhow::Result<Vec<(String, &'static str)>> {
    Session::run(config, Watch::default(), |session| {
        let project = session.add_project(work)?;
        let settings = || real_model::thread_settings(WorktreeChoice::Local);
        let slow = session.start("draft-slow", &project, SLOW, settings())?;
        session.view.names.push((slow, "slow"));
        session.pump("slow thread working", |watch| watch.status("slow") == Some(ThreadStatus::Working))?;
        std::thread::sleep(Duration::from_secs(1));
        let quick = session.start("draft-quick", &project, QUICK, settings())?;
        session.view.names.push((quick, "quick"));
        session.pump("quick thread answered before the slow one", |watch| {
            settled(watch, "quick") && watch.status("slow") == Some(ThreadStatus::Working)
        })?;
        session.pump("slow thread answered after its tool step", |watch| settled(watch, "slow"))?;
        session.hold("both answered", &["quick", "slow"])?;
        Ok(std::mem::take(&mut session.view.names))
    })
}

fn second_run(config: StudioConfig, names: Vec<(String, &'static str)>) -> anyhow::Result<Vec<(String, &'static str)>> {
    Session::run(config, named(names), |session| {
        session.pump("both threads listed after a restart", |watch| watch.order().len() == 2)?;
        session.hold("restart with both threads unloaded", &["quick", "slow"])?;
        let [(slow, _), (quick, _)] = session.view.names.as_slice() else {
            bail!("expected the slow and quick threads, have {}", session.view.names.len())
        };
        let (slow, quick) = (slow.clone(), quick.clone());
        session.studio.rename_thread(slow.clone(), RENAMED.to_string());
        session.pump("slow thread renamed", |watch| watch.row("slow").is_some_and(|row| row.title == RENAMED))?;
        session.hold("title write", &["quick", "slow"])?;
        session.studio.select_thread(Some(slow.clone()));
        session.pump("slow thread opened", |watch| watch.opened.contains(&slow))?;
        session.hold("slow thread opened (attach)", &["quick", "slow"])?;
        session.studio.select_thread(Some(quick));
        session.pump("quick thread opened", |watch| {
            watch.row("quick").is_some_and(|row| watch.opened.contains(&row.id))
        })?;
        session.hold("quick thread opened, slow detached", &["quick", "slow"])?;
        session.studio.select_thread(None);
        session.hold("selection cleared", &["quick", "slow"])?;
        session.studio.send("send-again".to_string(), slow, prompt(AGAIN), Delivery::Queue);
        session
            .pump("new user message in the slow thread", |watch| watch.status("slow") == Some(ThreadStatus::Working))?;
        session.pump("slow thread answered again and moved to the top", |watch| {
            settled(watch, "slow") && watch.order() == ["slow", "quick"]
        })?;
        session.hold("after the new user message", &["slow", "quick"])?;
        Ok(std::mem::take(&mut session.view.names))
    })
}

fn third_run(config: StudioConfig, names: Vec<(String, &'static str)>) -> anyhow::Result<UsageReport> {
    Session::run(config, named(names), |session| {
        session.pump("both threads listed after a second restart", |watch| watch.order().len() == 2)?;
        session.hold("restart keeps the last user message order", &["slow", "quick"])?;
        let report = session.usage()?;
        real_model::check_usage(&report)?;
        Ok(report)
    })
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct KeepOneSession {
    session_archive_max_sessions: u32,
}

fn archived_run(scratch: &Scratch, before: &UsageReport) -> anyhow::Result<()> {
    stop_daemon(&scratch.socket)?;
    scratch.settings(KeepOneSession { session_archive_max_sessions: 1 })?;
    let archive = scratch.agent.join("sessions-archive");
    Session::run(StudioConfig { session_dir: None, ..scratch.config() }, Watch::default(), |session| {
        session.take("Eukhe archived the older thread", Watch::STEP, |_| {
            std::fs::read_dir(&archive).is_ok_and(|mut entries| entries.next().is_some()).then_some(())
        })?;
        let after = session.usage()?;
        ensure!(
            after.sessions == before.sessions
                && after.requests == before.requests
                && after.lifetime.total == before.lifetime.total
                && (after.lifetime_cost_usd - before.lifetime_cost_usd).abs() < 1e-9,
            "an archived thread's spend left usage: {} threads and {} tokens before, {} and {} after",
            before.sessions,
            before.lifetime.total,
            after.sessions,
            after.lifetime.total
        );
        println!("ok   usage keeps the spend of an archived thread");
        Ok(())
    })
}

fn main() -> anyhow::Result<()> {
    let [daemon, root] = arguments("usage: order_smoke <eukhe> <scratch dir>")?;
    let scratch = Scratch::open(&daemon, &root)?;
    let _credentials = real_model::install(&scratch.agent)?;
    let outcome = first_run(scratch.config(), &scratch.work)
        .and_then(|names| second_run(scratch.config(), names))
        .and_then(|names| third_run(scratch.config(), names))
        .and_then(|report| archived_run(&scratch, &report));
    scratch.finish(outcome)?;
    println!("PASS order smoke");
    Ok(())
}
