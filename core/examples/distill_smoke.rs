use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{bail, ensure, Context};
use eukhe_types::acceptance::{AcceptanceState, CheckVerdict};
use eukhe_types::daemon::{DaemonCommand, SessionSummary};
use local_studio_core::{
    DistillPhase, DistillRequest, DistillState, Item, ItemKind, ModelKey, SkillEntry, StudioConfig, ThreadRow,
    ThreadStatus, TranscriptOp, Update, WorktreeChoice,
};
use serde::Deserialize;

mod support;

use support::daemon::no_rest;
use support::scratch::{arguments, Scratch};
use support::session::Fold;
use support::{daemon, real_model};

type Session = support::session::Session<Watch>;

const DISTILL: Duration = Duration::from_mins(20);
const CANCEL: Duration = Duration::from_secs(20);
const TASK: &str = "Write a file named greeting.txt in the current directory whose only content is the line hello.";
const SLOW_TASK: &str = "Count the lines of every file in the current directory and write the totals to counts.txt.";

#[derive(Default)]
struct Watch {
    threads: Vec<ThreadRow>,
    distills: Vec<DistillState>,
    answers: BTreeMap<String, Result<String, String>>,
    transcripts: BTreeMap<String, Vec<Item>>,
    skills: BTreeMap<String, Vec<SkillEntry>>,
}

impl Watch {
    fn distill(&self, id: &str) -> Option<&DistillState> {
        self.distills.iter().find(|distill| distill.id == id)
    }

    fn working(&self, thread: &str) -> bool {
        self.threads.iter().any(|row| row.id == thread && row.status == ThreadStatus::Working)
    }
}

#[derive(Deserialize)]
struct Listed {
    sessions: Vec<SessionSummary>,
}

impl Fold for Watch {
    const STEP: Duration = Duration::from_secs(120);

    fn apply(&mut self, update: Update) -> anyhow::Result<()> {
        match update {
            Update::Threads { threads } => self.threads = threads,
            Update::Distills { distills } => self.distills = distills,
            Update::Transcript { thread, op: TranscriptOp::Reset { items } } => {
                self.transcripts.insert(thread, items);
            }
            Update::Skills { request, skills } => {
                self.skills.insert(request, skills);
            }
            Update::RequestDone { request, message } => {
                self.answers.insert(request, Ok(message));
            }
            Update::RequestFailed { request, message } => {
                self.answers.insert(request, Err(message));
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
            | Update::Optimizer { .. }
            | Update::Optimization { .. } => {}
        }
        Ok(())
    }
}

impl Session {
    fn distill(&mut self, request: &str, task: &str) -> anyhow::Result<String> {
        self.studio.distill_skill(
            request.to_owned(),
            DistillRequest { student: haiku(), teacher: haiku(), task: task.to_owned() },
        );
        self.take("distill answered", Watch::STEP, |session| session.view.answers.remove(request))?
            .map_err(|message| anyhow::anyhow!("distill refused: {:?}", Some(message)))
    }

    fn transcript(&mut self, thread: &str) -> anyhow::Result<Vec<Item>> {
        self.view.transcripts.remove(thread);
        self.studio.select_thread(Some(thread.to_owned()));
        self.take("thread opened", Watch::STEP, |session| session.view.transcripts.remove(thread))
    }
}

fn acceptance(socket: &Path, thread: &str) -> anyhow::Result<AcceptanceState> {
    daemon::on_daemon(socket, async |client| {
        let listed = client
            .request_ok(DaemonCommand::List {
                id: None,
                all: None,
                cwd: None,
                session_dir: None,
                include_client_owned: Some(true),
                rest: no_rest(),
            })
            .await?;
        let listed: Listed = serde_json::from_value(listed)?;
        let active = listed
            .sessions
            .into_iter()
            .find(|summary| summary.session_id == thread)
            .and_then(|summary| summary.active_session_id)
            .with_context(|| format!("the daemon holds no live session for {thread}"))?;
        let state = client
            .request_ok(DaemonCommand::GetAcceptance { id: None, active_session_id: active, rest: no_rest() })
            .await?;
        Ok(serde_json::from_value(state)?)
    })
}

fn confirmed(state: &AcceptanceState) -> bool {
    !state.checks.is_empty()
        && state
            .checks
            .iter()
            .all(|check| check.result.as_ref().is_some_and(|result| matches!(result.verdict, CheckVerdict::Confirmed)))
}

fn no_report(session: &mut Session, state: &DistillState) -> anyhow::Result<()> {
    for thread in state.teacher_thread.iter().chain(&state.student_threads) {
        let items = session.transcript(thread)?;
        ensure!(
            !items.iter().any(|item| matches!(item.kind, ItemKind::RunReport { .. })),
            "distill thread {thread} wrote outside its folder (a run report)"
        );
    }
    println!("ok   no distill turn has a run report");
    Ok(())
}

fn haiku() -> ModelKey {
    ModelKey { provider: real_model::PROVIDER.to_owned(), model: real_model::MODEL.to_owned() }
}

fn settled(phase: &DistillPhase) -> bool {
    !matches!(phase, DistillPhase::Writing { .. } | DistillPhase::Trying { .. })
}

fn tree(dir: &Path) -> anyhow::Result<BTreeMap<PathBuf, Vec<u8>>> {
    let mut files = BTreeMap::new();
    let Ok(entries) = std::fs::read_dir(dir) else { return Ok(files) };
    for entry in entries {
        let path = entry?.path();
        if path.is_dir() {
            files.extend(tree(&path)?);
        } else {
            let bytes = std::fs::read(&path)?;
            files.insert(path, bytes);
        }
    }
    Ok(files)
}

fn judged(session: &mut Session, id: &str, data: &Path, socket: &Path) -> anyhow::Result<DistillState> {
    session.pump_within("distill judged", DISTILL, |watch| {
        watch.distill(id).is_some_and(|distill| settled(&distill.phase))
    })?;
    let state = std::mem::take(&mut session.view.distills)
        .into_iter()
        .find(|distill| distill.id == id)
        .context("distill row")?;
    println!("     phase {:?}", state.phase);
    match &state.phase {
        DistillPhase::Capable { .. } => {}
        DistillPhase::NotCapable { evidence } => {
            ensure!(!evidence.is_empty(), "Not capable carries the judge's evidence");
        }
        DistillPhase::Failed { message } => bail!("distill failed: {message}"),
        DistillPhase::Cancelled | DistillPhase::Writing { .. } | DistillPhase::Trying { .. } => {
            bail!("distill ended {:?}", state.phase)
        }
    }
    ensure!(state.judged_at.is_some(), "a judged distill records when");
    ensure!(!state.student_threads.is_empty(), "the student ran at least one try");
    let skill = Path::new(&state.skill_path);
    ensure!(skill.is_file(), "the skill file {} exists", skill.display());
    let dir = data.join("distill").join(id);
    ensure!(skill.starts_with(&dir), "the skill lives in {}", dir.display());
    let last = state.student_threads.last().context("last try")?;
    session.transcript(last)?;
    let verdicts = acceptance(socket, last)?;
    ensure!(
        confirmed(&verdicts) == matches!(state.phase, DistillPhase::Capable { .. }),
        "the label {:?} disagrees with Eukhe's acceptance of the last try: {:?}",
        state.phase,
        verdicts.checks
    );
    println!("ok   the label equals Eukhe's get_acceptance of the last try");
    Ok(state)
}

fn teacher_working(session: &mut Session, request: &str) -> anyhow::Result<(String, String)> {
    let id = session.distill(request, SLOW_TASK)?;
    let teacher = session.take("teacher working", Watch::STEP, |session| {
        let watch = &session.view;
        let teacher = watch.distill(&id)?.teacher_thread.as_ref()?;
        watch.working(teacher).then(|| teacher.clone())
    })?;
    Ok((id, teacher))
}

fn delete_teacher(session: &mut Session) -> anyhow::Result<()> {
    let (id, teacher) = teacher_working(session, "distill-deleted")?;
    session.studio.delete_thread(teacher);
    session.pump_within("a distill whose teacher thread is deleted ends as Failed", CANCEL, |watch| {
        watch.distill(&id).is_some_and(|distill| matches!(distill.phase, DistillPhase::Failed { .. }))
    })
}

fn cancel(session: &mut Session) -> anyhow::Result<()> {
    let (id, _) = teacher_working(session, "distill-slow")?;
    session.studio.cancel_distill(id.clone());
    session.pump_within("cancel takes every thread off", CANCEL, |watch| {
        watch.distill(&id).is_some_and(|distill| {
            let mut threads = distill.teacher_thread.iter().chain(&distill.student_threads);
            distill.phase == DistillPhase::Cancelled && !threads.any(|thread| watch.working(thread))
        })
    })
}

fn first_run(config: StudioConfig, agent: &Path, data: &Path, socket: &Path) -> anyhow::Result<DistillState> {
    let skills = tree(&agent.join("skills"))?;
    Session::run(config, Watch::default(), |session| {
        let id = session.distill("distill-1", TASK)?;
        let state = judged(session, &id, data, socket)?;
        no_report(session, &state)?;
        cancel(session)?;
        delete_teacher(session)?;
        ensure!(tree(&agent.join("skills"))? == skills, "agent/skills changed");
        println!("ok   contained: agent/skills unchanged");
        Ok(state)
    })
}

fn second_run(config: StudioConfig, before: &DistillState, work: &Path) -> anyhow::Result<()> {
    let skill = std::fs::read(&before.skill_path)?;
    let skill_dir = Path::new(&before.skill_path).parent().context("skill dir")?.to_owned();
    Session::run(config, Watch::default(), |session| {
        session.pump("label survives a restart", |watch| {
            watch
                .distill(&before.id)
                .is_some_and(|distill| distill.phase == before.phase && distill.judged_at == before.judged_at)
        })?;
        ensure!(std::fs::read(&before.skill_path)? == skill, "the skill file changed across the restart");
        let project = session.add_project(work)?;
        let thread = session.start(
            "draft-after",
            &project,
            "Reply with only the word ok.",
            real_model::thread_settings(WorktreeChoice::Local),
        )?;
        session.pump("a student thread after the restart answers", |watch| {
            watch
                .threads
                .iter()
                .any(|row| row.id == thread && matches!(row.status, ThreadStatus::Done | ThreadStatus::Idle))
        })?;
        session.transcript(&thread)?;
        session.studio.list_skills("skills-after".to_owned(), Some(project));
        let listed =
            session.take("skills listed", Watch::STEP, |session| session.view.skills.remove("skills-after"))?;
        ensure!(
            listed.iter().any(|entry| {
                let path = Path::new(&entry.path);
                path == skill_dir || path.parent() == Some(skill_dir.as_path())
            }),
            "the student thread after the restart lists no skill from {}: {:?}",
            skill_dir.display(),
            listed.iter().map(|entry| entry.path.as_str()).collect::<Vec<_>>()
        );
        println!("ok   the student thread after the restart has the skill loaded");
        real_model::check_usage(&session.usage()?)
    })
}

fn main() -> anyhow::Result<()> {
    let [daemon, root] = arguments("usage: distill_smoke <eukhe> <scratch dir>")?;
    let scratch = Scratch::open(&daemon, &root)?;
    let _credentials = real_model::install(&scratch.agent)?;
    let outcome = first_run(scratch.config(), &scratch.agent, &root.join("data"), &scratch.socket)
        .and_then(|state| second_run(scratch.config(), &state, &scratch.work));
    scratch.finish(outcome)?;
    println!("PASS distill smoke");
    Ok(())
}
