use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::ensure;
use local_studio_core::{
    Connection, Project, PromptDraft, Studio, StudioConfig, ThreadSettings, Update, UsagePeriod, UsageReport, Waker,
};

use super::daemon::Signal;

const POLL: Duration = Duration::from_millis(100);

pub(crate) trait Fold {
    const STEP: Duration;

    fn apply(&mut self, update: Update) -> anyhow::Result<()>;

    fn check(&self) -> anyhow::Result<()> {
        Ok(())
    }
}

pub(crate) struct Session<V> {
    pub(crate) studio: Arc<Studio>,
    pub(crate) view: V,
    pub(crate) projects: Vec<Project>,
    pub(crate) notices: Vec<String>,
    signal: Arc<Signal>,
    ready: bool,
    pub(crate) started: HashMap<String, String>,
    usage: Option<UsageReport>,
}

pub(crate) fn prompt(text: impl Into<String>) -> PromptDraft {
    PromptDraft { text: text.into(), images: Vec::new(), files: Vec::new() }
}

impl<V: Fold> Session<V> {
    pub(crate) fn run<T>(
        config: StudioConfig,
        view: V,
        steps: impl FnOnce(&mut Self) -> anyhow::Result<T>,
    ) -> anyhow::Result<T> {
        let signal = Arc::new(Signal::default());
        let studio = Studio::new(config, Arc::clone(&signal) as Arc<dyn Waker>)?;
        let mut session = Self {
            studio,
            view,
            projects: Vec::new(),
            notices: Vec::new(),
            signal,
            ready: false,
            started: HashMap::new(),
            usage: None,
        };
        let outcome = session
            .take("daemon connected", V::STEP, |session| session.ready.then_some(()))
            .and_then(|()| steps(&mut session));
        session.studio.shutdown();
        outcome
    }

    pub(crate) fn drain(&mut self) -> anyhow::Result<()> {
        for update in self.studio.tick() {
            match update {
                Update::Connection { state } => {
                    println!("     connection {state:?}");
                    self.ready = matches!(state, Connection::Ready);
                }
                Update::Projects { projects } => self.projects = projects,
                Update::ThreadStarted { draft, thread } => {
                    self.started.insert(draft, thread);
                }
                Update::Usage { report, .. } => self.usage = Some(report),
                Update::Notice { level, text } => {
                    println!("     notice {level:?}: {text}");
                    self.notices.push(text);
                }
                update => self.view.apply(update)?,
            }
        }
        self.view.check()
    }

    pub(crate) fn wait(&self, deadline: Instant) -> bool {
        let left = deadline.saturating_duration_since(Instant::now());
        self.signal.wait(left.min(POLL));
        !left.is_zero()
    }

    pub(crate) fn settle(&mut self, period: Duration) -> anyhow::Result<()> {
        let until = Instant::now() + period;
        while self.wait(until) {
            self.drain()?;
        }
        Ok(())
    }

    pub(crate) fn take<T>(
        &mut self,
        step: &str,
        within: Duration,
        find: impl Fn(&mut Self) -> Option<T>,
    ) -> anyhow::Result<T> {
        let begun = Instant::now();
        loop {
            self.drain()?;
            if let Some(found) = find(self) {
                println!("ok   {step} ({} ms)", begun.elapsed().as_millis());
                return Ok(found);
            }
            ensure!(self.wait(begun + within), "timed out waiting for: {step} ({} s)", within.as_secs());
        }
    }

    pub(crate) fn pump_within(
        &mut self,
        step: &str,
        within: Duration,
        done: impl Fn(&V) -> bool,
    ) -> anyhow::Result<()> {
        self.take(step, within, |session| done(&session.view).then_some(()))
    }

    pub(crate) fn pump(&mut self, step: &str, done: impl Fn(&V) -> bool) -> anyhow::Result<()> {
        self.pump_within(step, V::STEP, done)
    }

    pub(crate) fn add_project(&mut self, path: &Path) -> anyhow::Result<String> {
        let path = path.canonicalize()?.to_string_lossy().into_owned();
        self.studio.add_project(path.clone());
        self.take("project added", V::STEP, |session| {
            session.projects.iter().find(|project| project.path == path).map(|project| project.id.clone())
        })
    }

    pub(crate) fn started(&mut self, draft: &str) -> anyhow::Result<String> {
        self.take(&format!("{draft}: thread started"), V::STEP, |session| session.started.remove(draft))
    }

    pub(crate) fn start(
        &mut self,
        draft: &str,
        project: &str,
        text: impl Into<String>,
        settings: ThreadSettings,
    ) -> anyhow::Result<String> {
        self.studio.start_thread(draft.to_owned(), Some(project.to_owned()), prompt(text), settings);
        self.started(draft)
    }

    pub(crate) fn usage(&mut self) -> anyhow::Result<UsageReport> {
        self.studio.load_usage("usage".to_owned(), UsagePeriod::Day);
        self.take("usage report loaded", V::STEP, |session| session.usage.take())
    }
}
