use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{bail, ensure, Context};
use eukhe_client::daemon_client::DaemonClient;
use eukhe_types::acceptance::{AcceptanceState, CheckVerdict};
use eukhe_types::daemon::{DaemonCommand, SessionSummary};
use local_studio_core::{
    Connection, DistillPhase, DistillRequest, DistillState, Item, ItemKind, ModelKey, PromptDraft, SkillEntry, Studio,
    StudioConfig, ThreadRow, ThreadStatus, TranscriptOp, UsagePeriod, UsageReport, Waker, WorktreeChoice,
};
use serde::Deserialize;

#[path = "support/daemon.rs"]
mod daemon;
#[path = "support/real_model.rs"]
mod real_model;

use daemon::{no_rest, stop_daemon, Signal};

const STEP: Duration = Duration::from_secs(120);
const DISTILL: Duration = Duration::from_mins(20);
const CANCEL: Duration = Duration::from_secs(20);
const TASK: &str = "Write a file named greeting.txt in the current directory whose only content is the line hello.";
const SLOW_TASK: &str = "Count the lines of every file in the current directory and write the totals to counts.txt.";

#[derive(Default)]
struct Watch {
    connection: Option<Connection>,
    threads: Vec<ThreadRow>,
    projects: Vec<String>,
    distills: Vec<DistillState>,
    done: BTreeMap<String, String>,
    failed: BTreeMap<String, String>,
    usage: Option<UsageReport>,
    started: BTreeMap<String, String>,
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
#[serde(untagged)]
enum Listed {
    Bare(Vec<SessionSummary>),
    Wrapped { sessions: Vec<SessionSummary> },
}

fn apply(watch: &mut Watch, update: local_studio_core::Update) {
    use local_studio_core::Update;
    match update {
        Update::Connection { state } => watch.connection = Some(state),
        Update::Threads { threads } => watch.threads = threads,
        Update::Projects { projects } => watch.projects = projects.into_iter().map(|project| project.id).collect(),
        Update::Distills { distills } => watch.distills = distills,
        Update::Transcript { thread, op: TranscriptOp::Reset { items } } => {
            watch.transcripts.insert(thread, items);
        }
        Update::Skills { request, skills } => {
            watch.skills.insert(request, skills);
        }
        Update::RequestDone { request, message } => {
            watch.done.insert(request, message);
        }
        Update::RequestFailed { request, message } => {
            watch.failed.insert(request, message);
        }
        Update::Usage { report, .. } => watch.usage = Some(report),
        Update::ThreadStarted { draft, thread } => {
            watch.started.insert(draft, thread);
        }
        Update::Notice { level, text } => println!("     notice {level:?}: {text}"),
        Update::Transcript { .. }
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
        | Update::Optimizer { .. }
        | Update::Optimization { .. } => {}
    }
}

struct Session {
    studio: Arc<Studio>,
    signal: Arc<Signal>,
    watch: Watch,
}

impl Session {
    fn open(config: StudioConfig) -> anyhow::Result<Self> {
        let signal = Arc::new(Signal::default());
        let studio = Studio::new(config, Arc::clone(&signal) as Arc<dyn Waker>)?;
        let mut session = Self { studio, signal, watch: Watch::default() };
        session.pump("daemon connected", STEP, |watch| Ok(matches!(watch.connection, Some(Connection::Ready))))?;
        Ok(session)
    }

    fn pump(
        &mut self,
        step: &str,
        within: Duration,
        done: impl Fn(&Watch) -> anyhow::Result<bool>,
    ) -> anyhow::Result<()> {
        let deadline = Instant::now() + within;
        loop {
            for update in self.studio.tick() {
                apply(&mut self.watch, update);
            }
            if done(&self.watch)? {
                println!("ok   {step}");
                return Ok(());
            }
            let Some(left) = deadline.checked_duration_since(Instant::now()) else {
                bail!("timed out waiting for: {step}");
            };
            self.signal.wait(left.min(Duration::from_millis(100)));
        }
    }

    fn start(&mut self, request: &str, task: &str) -> anyhow::Result<String> {
        self.studio.distill_skill(
            request.to_owned(),
            DistillRequest { student: haiku(), teacher: haiku(), task: task.to_owned() },
        );
        self.pump("distill started", STEP, |watch| {
            if let Some(message) = watch.failed.get(request) {
                bail!("distill refused: {message}");
            }
            Ok(watch.done.contains_key(request))
        })?;
        self.watch.done.remove(request).context("distill id")
    }

    fn transcript(&mut self, thread: &str) -> anyhow::Result<Vec<Item>> {
        self.watch.transcripts.remove(thread);
        self.studio.select_thread(Some(thread.to_owned()));
        self.pump("thread opened", STEP, |watch| Ok(watch.transcripts.contains_key(thread)))?;
        self.watch.transcripts.remove(thread).context("transcript")
    }
}

fn acceptance(socket: &Path, thread: &str) -> anyhow::Result<AcceptanceState> {
    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build()?;
    runtime.block_on(async {
        let (client, _events) = DaemonClient::connect(socket).await?;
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
        let sessions = match serde_json::from_value::<Listed>(listed)? {
            Listed::Bare(sessions) | Listed::Wrapped { sessions } => sessions,
        };
        let active = sessions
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
    session.pump("distill judged", DISTILL, |watch| {
        Ok(watch.distill(id).is_some_and(|distill| settled(&distill.phase)))
    })?;
    let state = std::mem::take(&mut session.watch.distills)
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

fn cancel(session: &mut Session) -> anyhow::Result<()> {
    let id = session.start("distill-slow", SLOW_TASK)?;
    session.pump("teacher working", STEP, |watch| {
        Ok(watch
            .distill(&id)
            .and_then(|distill| distill.teacher_thread.as_deref())
            .is_some_and(|thread| watch.working(thread)))
    })?;
    session.studio.cancel_distill(id.clone());
    session.pump("cancel takes every thread off", CANCEL, |watch| {
        let Some(distill) = watch.distill(&id) else { bail!("cancelled distill vanished") };
        let threads = distill.teacher_thread.iter().chain(&distill.student_threads);
        Ok(distill.phase == DistillPhase::Cancelled && !threads.into_iter().any(|thread| watch.working(thread)))
    })
}

fn first_run(config: StudioConfig, agent: &Path, data: &Path, socket: &Path) -> anyhow::Result<DistillState> {
    let skills = tree(&agent.join("skills"))?;
    let mut session = Session::open(config)?;
    let outcome = (|| {
        let id = session.start("distill-1", TASK)?;
        let state = judged(&mut session, &id, data, socket)?;
        no_report(&mut session, &state)?;
        cancel(&mut session)?;
        ensure!(tree(&agent.join("skills"))? == skills, "agent/skills changed");
        println!("ok   contained: agent/skills unchanged");
        Ok(state)
    })();
    session.studio.shutdown();
    outcome
}

fn second_run(config: StudioConfig, before: &DistillState, work: &Path) -> anyhow::Result<()> {
    let skill = std::fs::read(&before.skill_path)?;
    let skill_dir = Path::new(&before.skill_path).parent().context("skill dir")?.to_owned();
    let mut session = Session::open(config)?;
    let outcome = (|| {
        session.pump("label survives a restart", STEP, |watch| {
            Ok(watch
                .distill(&before.id)
                .is_some_and(|distill| distill.phase == before.phase && distill.judged_at == before.judged_at))
        })?;
        ensure!(std::fs::read(&before.skill_path)? == skill, "the skill file changed across the restart");
        let known = std::mem::take(&mut session.watch.projects);
        session.studio.add_project(work.to_string_lossy().into_owned());
        session.pump("work project added", STEP, |watch| Ok(watch.projects.iter().any(|id| !known.contains(id))))?;
        let project = std::mem::take(&mut session.watch.projects)
            .into_iter()
            .find(|id| !known.contains(id))
            .context("project id")?;
        session.studio.start_thread(
            "draft-after".to_owned(),
            Some(project.clone()),
            PromptDraft { text: "Reply with only the word ok.".to_owned(), images: Vec::new(), files: Vec::new() },
            real_model::thread_settings(WorktreeChoice::Local),
        );
        session.pump("a student thread after the restart answers", STEP, |watch| {
            let Some(thread) = watch.started.get("draft-after") else { return Ok(false) };
            Ok(watch
                .threads
                .iter()
                .any(|row| &row.id == thread && matches!(row.status, ThreadStatus::Done | ThreadStatus::Idle)))
        })?;
        let thread = session.watch.started.remove("draft-after").context("thread id")?;
        session.transcript(&thread)?;
        session.studio.list_skills("skills-after".to_owned(), Some(project));
        session.pump("skills listed", STEP, |watch| Ok(watch.skills.contains_key("skills-after")))?;
        let listed = session.watch.skills.remove("skills-after").context("skills")?;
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
        session.studio.load_usage("usage-1".to_owned(), UsagePeriod::Day);
        session.pump("usage report loaded", STEP, |watch| Ok(watch.usage.is_some()))?;
        real_model::check_usage(session.watch.usage.as_ref().context("usage")?)
    })();
    session.studio.shutdown();
    outcome
}

fn main() -> anyhow::Result<()> {
    let usage = "usage: distill_smoke <eukhe> <scratch dir>";
    let mut args = std::env::args_os().skip(1);
    let daemon = PathBuf::from(args.next().context(usage)?);
    let root = PathBuf::from(args.next().context(usage)?);
    let agent = root.join("agent");
    let data = root.join("data");
    let _credentials = real_model::install(&agent)?;
    std::env::set_var("LOCAL_STUDIO_DATA_DIR", &data);
    std::env::set_var("EUKHE_CODING_AGENT_DIR", &agent);
    let socket = root.join("d.sock");
    let config = || StudioConfig {
        socket_path: Some(socket.to_string_lossy().into_owned()),
        session_dir: Some(agent.join("sessions").to_string_lossy().into_owned()),
        data_dir: None,
        controller_main: None,
        optimizer_skill: None,
        browser_executable: None,
        launch: Some(local_studio_core::DaemonLaunch { program: daemon.to_string_lossy().into_owned() }),
    };
    let work = root.join("work");
    std::fs::create_dir_all(&work)?;
    let outcome = first_run(config(), &agent, &data, &socket).and_then(|state| second_run(config(), &state, &work));
    let stopped = stop_daemon(&socket);
    outcome?;
    stopped?;
    println!("PASS distill smoke");
    Ok(())
}
