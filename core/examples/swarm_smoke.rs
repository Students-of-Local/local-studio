use std::collections::HashMap;
use std::path::Path;
use std::time::Duration;

use anyhow::{ensure, Context};
use eukhe_types::daemon::DaemonCommand;
use eukhe_types::workflow::{WorkflowRunSnapshot, WorkflowRunState};
use local_studio_core::{
    Item, ItemKind, Settings, StudioConfig, SwarmAgentStatus, SwarmRun, SwarmState, ThreadRow, ThreadStatus,
    TranscriptOp, Update, WorktreeChoice,
};
use serde::Deserialize;

mod support;

use support::scratch::{arguments, Scratch};
use support::session::{prompt, Fold};
use support::{daemon, live, real_model, transcript};

type Session = support::session::Session<View>;

const STOP: Duration = Duration::from_secs(20);
const SETTLE: Duration = Duration::from_secs(7);
const MISSING: &str = "no-such-model";
const SUM: &str =
    "/swarm This needs a swarm of two workers. Worker one reads alpha.txt in the current folder and reports \
    the number in it. Worker two does the same with beta.txt. Then tell me the sum of the two numbers. Start the \
    swarm even though the work is trivial.";
const SLOW: &str = "/swarm This needs a swarm of two workers that each write one file. The job of worker one has the \
    scope one.txt, the job of worker two the scope two.txt. Each worker first runs the shell command `sleep 120` \
    with bash and then writes the word done into its file. Start the swarm even though the work is trivial.";

#[derive(Default)]
struct View {
    threads: Vec<ThreadRow>,
    thread: Option<String>,
    opened: bool,
    items: Vec<Item>,
    swarms: Vec<SwarmRun>,
    settings: Option<Settings>,
    models: usize,
    refused: HashMap<String, String>,
}

impl View {
    fn idle(&self) -> bool {
        self.threads
            .iter()
            .any(|row| self.thread.as_ref() == Some(&row.id) && !matches!(row.status, ThreadStatus::Working))
    }

    fn answered_after(&self, run: &str) -> bool {
        let job = format!("job:workflow-{run} ");
        let reported = |item: &Item| matches!(&item.kind, ItemKind::Notice { text, .. } if text.contains(&job));
        let end = self.items.iter().rposition(reported);
        self.idle() && end.is_some_and(|end| self.items.iter().skip(end).any(transcript::answered))
    }
}

impl Fold for View {
    const STEP: Duration = Duration::from_secs(300);

    fn apply(&mut self, update: Update) -> anyhow::Result<()> {
        match update {
            Update::Threads { threads } => self.threads = threads,
            Update::Settings { settings } => self.settings = Some(settings),
            Update::Models { models, .. } => self.models = models.iter().filter(|model| model.configured).count(),
            Update::Transcript { thread, op } if self.thread.as_deref() == Some(thread.as_str()) => {
                self.opened |= matches!(op, TranscriptOp::Reset { .. });
                transcript::fold(&mut self.items, op)?;
            }
            Update::Swarms { thread, runs } if self.thread.as_deref() == Some(thread.as_str()) => {
                for run in &runs {
                    let agents: Vec<_> = run.agents.iter().map(|agent| (&agent.label, agent.status)).collect();
                    println!("     swarm {} {:?} {agents:?}", run.id, run.state);
                }
                self.swarms = runs;
            }
            Update::RequestFailed { request, message } => {
                println!("     request {request} failed: {message}");
                self.refused.insert(request, message);
            }
            _ => {}
        }
        Ok(())
    }
}

#[derive(Deserialize)]
struct Activity {
    runs: Vec<WorkflowRunSnapshot>,
}

fn daemon_runs(socket: &Path, thread: &str) -> anyhow::Result<Vec<WorkflowRunSnapshot>> {
    let activity: Activity = live::ask(socket, thread, |active| DaemonCommand::WorkflowActivity {
        id: None,
        active_session_id: active,
        rest: daemon::no_rest(),
    })?;
    Ok(activity.runs)
}

impl Session {
    fn choose_worker(&mut self, model: &str) -> anyhow::Result<()> {
        let mut settings = self.view.settings.clone().context("the core sent no settings")?;
        settings.swarm_worker_provider = Some(real_model::PROVIDER.to_owned());
        settings.swarm_worker_model = Some(model.to_owned());
        self.studio.update_settings(settings);
        self.pump(&format!("worker model {model} saved"), |view| {
            view.settings.as_ref().is_some_and(|settings| settings.swarm_worker_model.as_deref() == Some(model))
        })
    }

    fn watch(&mut self, thread: &str) -> anyhow::Result<()> {
        self.view.thread = Some(thread.to_owned());
        self.view.opened = false;
        self.view.items.clear();
        self.view.swarms.clear();
        self.studio.select_thread(Some(thread.to_owned()));
        self.pump("thread opened", |view| view.opened)
    }

    fn ask(&mut self, draft: &str, project: &str, text: &str) -> anyhow::Result<String> {
        self.studio.start_thread(
            draft.to_owned(),
            Some(project.to_owned()),
            prompt(text),
            real_model::thread_settings(WorktreeChoice::Local),
        );
        let thread = self.started(draft)?;
        self.watch(&thread)?;
        Ok(thread)
    }

    fn refused(&mut self, draft: &str, project: &str, text: &str, reason: &str) -> anyhow::Result<()> {
        self.ask(draft, project, text)?;
        let message =
            self.take(&format!("{draft}: refused"), View::STEP, |session| session.view.refused.remove(draft))?;
        ensure!(message.contains(reason), "{draft} was refused with {message:?}, which does not say {reason:?}");
        ensure!(self.view.items.is_empty(), "{draft} was refused, yet its thread holds a message");
        Ok(())
    }
}

fn refusals(session: &mut Session, project: &str) -> anyhow::Result<()> {
    session.pump("models listed", |view| view.models > 0)?;
    session.refused("draft-no-worker", project, SUM, "Choose a swarm worker model")?;
    session.choose_worker(MISSING)?;
    session.refused("draft-missing-worker", project, SUM, &format!("{}/{MISSING}", real_model::PROVIDER))?;
    session.choose_worker(real_model::MODEL)?;
    session.refused("draft-no-request", project, "/swarm", "Write what the swarm should do")
}

fn finished(session: &mut Session, project: &str, socket: &Path) -> anyhow::Result<(String, Vec<SwarmRun>)> {
    let thread = session.ask("draft-sum", project, SUM)?;
    session.pump("the swarm shows", |view| !view.swarms.is_empty())?;
    session.pump("the swarm ended", |view| view.swarms.iter().all(|run| run.state != SwarmState::Running))?;
    session.pump("the lead answered after the swarm's report", |view| {
        view.swarms.iter().all(|run| view.answered_after(&run.id))
    })?;
    let runs = session.view.swarms.clone();
    let done = runs.iter().find(|run| run.state == SwarmState::Done).context("no swarm run ended as done")?;
    ensure!(done.agents.len() >= 2, "the swarm ran {} agents", done.agents.len());
    let model = format!("{}/{}", real_model::PROVIDER, real_model::MODEL);
    for agent in &done.agents {
        ensure!(agent.status == SwarmAgentStatus::Done, "agent {} ended {:?}", agent.label, agent.status);
        ensure!(agent.child.is_some(), "agent {} names no child session", agent.label);
        ensure!(agent.model.as_deref() == Some(model.as_str()), "agent {} ran on {:?}", agent.label, agent.model);
    }
    let known = daemon_runs(socket, &thread)?;
    ensure!(known.len() == runs.len(), "the daemon lists {} runs, the app {}", known.len(), runs.len());
    for (ours, theirs) in runs.iter().zip(&known) {
        let same = ours.id == theirs.run_id
            && ours.agents.len() == theirs.agents.len()
            && (ours.state == SwarmState::Done) == (theirs.state == WorkflowRunState::Done);
        ensure!(same, "the app shows {ours:?}, the daemon {theirs:?}");
    }
    println!("ok   the app shows the runs the daemon lists, each agent done on the worker model");
    Ok((thread, runs))
}

fn cancelled(session: &mut Session, project: &str, draft: &str) -> anyhow::Result<(String, String)> {
    let thread = session.ask(draft, project, SLOW)?;
    let run = session.take("a worker of the slow swarm runs", View::STEP, |session| {
        let working = |run: &&SwarmRun| run.agents.iter().any(|agent| agent.status == SwarmAgentStatus::Running);
        session.view.swarms.iter().find(working).map(|run| run.id.clone())
    })?;
    session.studio.cancel_swarm(thread.clone(), run.clone());
    session.pump_within("Stop ended the swarm", STOP, |view| {
        view.swarms.iter().any(|known| {
            let live = |status| matches!(status, SwarmAgentStatus::Queued | SwarmAgentStatus::Running);
            known.id == run
                && known.state == SwarmState::Cancelled
                && !known.agents.iter().any(|agent| live(agent.status))
        })
    })?;
    Ok((thread, run))
}

fn stopped(session: &mut Session, project: &str, socket: &Path) -> anyhow::Result<()> {
    let (thread, run) = cancelled(session, project, "draft-slow")?;
    let known = daemon_runs(socket, &thread)?;
    let ended = known.iter().any(|known| known.run_id == run && known.state == WorkflowRunState::Cancelled);
    ensure!(ended, "the daemon does not list run {run} as cancelled");
    println!("ok   the daemon lists the run as cancelled");
    session.pump("the lead answered that the swarm was stopped", |view| view.answered_after(&run))?;
    let runs = daemon_runs(socket, &thread)?.len();
    ensure!(runs == known.len(), "the lead started another swarm after Stop: {runs} runs");
    Ok(())
}

fn stopped_twice(session: &mut Session, project: &str, socket: &Path) -> anyhow::Result<()> {
    let (thread, _) = cancelled(session, project, "draft-slow-again")?;
    let (known, before) = (session.view.swarms.len(), session.notices.len());
    session.studio.abort(thread.clone());
    session.settle(SETTLE)?;
    session.pump_within("Stop on the thread right after Stop on its swarm holds", STOP, View::idle)?;
    let killed = session.notices.iter().skip(before).find(|text| text.contains("did not stop within"));
    ensure!(killed.is_none(), "Stop had to end the session worker: {killed:?}");
    let runs = daemon_runs(socket, &thread)?.len();
    ensure!(runs == known, "the lead started another swarm after Stop: {runs} runs");
    Ok(())
}

fn drive(config: impl Fn() -> StudioConfig, scratch: &Scratch) -> anyhow::Result<()> {
    std::fs::write(scratch.work.join("alpha.txt"), "17\n")?;
    std::fs::write(scratch.work.join("beta.txt"), "25\n")?;
    let (thread, runs) = Session::run(config(), View::default(), |session| {
        let project = session.add_project(&scratch.work)?;
        refusals(session, &project)?;
        let kept = finished(session, &project, &scratch.socket)?;
        stopped(session, &project, &scratch.socket)?;
        stopped_twice(session, &project, &scratch.socket)?;
        Ok(kept)
    })?;
    Session::run(config(), View::default(), |session| {
        session.watch(&thread)?;
        session.pump("the reopened thread shows the same swarm", |view| view.swarms == runs)?;
        real_model::check_usage(&session.usage()?)
    })
}

fn main() -> anyhow::Result<()> {
    let [daemon, root] = arguments("usage: swarm_smoke <eukhe> <scratch dir>")?;
    let scratch = Scratch::open(&daemon, &root)?;
    let _credentials = real_model::install(&scratch.agent)?;
    let outcome = drive(|| scratch.config(), &scratch);
    scratch.finish(outcome)?;
    println!("PASS swarm smoke");
    Ok(())
}
