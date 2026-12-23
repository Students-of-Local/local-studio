use std::path::{Path, PathBuf};

use eukhe_types::acceptance::AcceptanceState;
use eukhe_types::daemon::DaemonCommand;

use super::{now_ms, Actor, ChosenModel, NewSession, SessionExtras};
use crate::daemon;
use crate::distill::{self, Capability, DistillRequest, DistillRun, Progress};
use crate::model::{Delivery, ModelKey, NoticeLevel, PromptDraft, Update};
use crate::optimize::{self, BenchConfig, OptimizeOutcome, OptimizeTarget, OptimizerAvailability};
use crate::store::StoredProject;

const DISTILL_DIR: &str = "distill";
const OPTIMIZE_DIR: &str = "optimize";

pub(super) enum SkillRole {
    Teacher { distill: String },
    Student { distill: String },
    Optimizer { dir: PathBuf },
}

fn prompt(text: String) -> PromptDraft {
    PromptDraft { text, images: Vec::new(), files: Vec::new() }
}

fn chosen(key: &ModelKey) -> ChosenModel {
    ChosenModel { provider: Some(key.provider.clone()), model: Some(key.model.clone()), thinking: None }
}

impl Actor {
    pub(super) fn push_distills(&self) {
        let distills = self.store.distills.iter().map(DistillRun::state).collect();
        self.mailbox.push(Update::Distills { distills });
    }

    pub(super) fn settle_stored_distills(&mut self) {
        let mut changed = false;
        for run in self.store.distills.iter_mut().filter(|run| run.running()) {
            run.progress = Progress::Failed { message: "Local Studio quit during the run.".to_owned() };
            changed = true;
        }
        if changed {
            self.save();
        }
    }

    fn ensure_project(&mut self, path: &Path, name: &str) -> Result<String, String> {
        std::fs::create_dir_all(path).map_err(|error| format!("create {}: {error}", path.display()))?;
        let canonical = std::fs::canonicalize(path).map_err(|error| format!("{}: {error}", path.display()))?;
        let path = canonical.to_string_lossy().into_owned();
        if !self.store.projects.iter().any(|known| known.path == path) {
            self.store.projects.push(StoredProject { path: path.clone(), name: name.to_owned(), icon: None });
            self.projects_changed();
        }
        Ok(path)
    }

    async fn start_skill_thread(
        &mut self,
        request: &str,
        project: &str,
        cwd: &Path,
        model: ChosenModel,
        extras: SessionExtras,
        text: String,
    ) -> Result<String, String> {
        std::fs::create_dir_all(cwd).map_err(|error| format!("create {}: {error}", cwd.display()))?;
        let id = self
            .create_at(NewSession {
                draft: request,
                cwd: cwd.to_string_lossy().into_owned(),
                project: Some(project.to_owned()),
                fan_out: None,
                prompt: &text,
                chosen: model,
                extras,
            })
            .await?;
        self.send_prompt(&id, &prompt(text), Delivery::Queue).await?;
        Ok(id)
    }

    pub(super) async fn distill_skill(&mut self, request: String, distill: DistillRequest) {
        match self.begin_distill(&request, distill).await {
            Ok(id) => self.mailbox.push(Update::RequestDone { request, message: id }),
            Err(message) => self.mailbox.push(Update::RequestFailed { request, message }),
        }
        self.push_distills();
    }

    async fn begin_distill(&mut self, request: &str, distill: DistillRequest) -> Result<String, String> {
        let DistillRequest { student, teacher, task } = distill;
        if task.trim().is_empty() {
            return Err("Name the task the skill is for.".to_owned());
        }
        let root = self.data_dir.join(DISTILL_DIR);
        let project = self.ensure_project(&root, "Skill Distill")?;
        let id = distill::slug(&task, now_ms());
        let dir = Path::new(&project).join(&id);
        let brief = distill::teacher_brief(&task, &student);
        let model = chosen(&teacher);
        self.store.distills.push(DistillRun {
            id: id.clone(),
            student,
            teacher,
            task,
            dir: dir.clone(),
            skill: None,
            teacher_thread: None,
            student_threads: Vec::new(),
            plan: Vec::new(),
            progress: Progress::Writing { round: 1 },
            judged_at: None,
        });
        let started = self.start_skill_thread(request, &project, &dir, model, SessionExtras::default(), brief).await;
        let thread = match started {
            Ok(thread) => thread,
            Err(message) => {
                self.finish(&id, Progress::Failed { message: message.clone() });
                return Err(message);
            }
        };
        if let Some(run) = self.distill_mut(&id) {
            run.teacher_thread = Some(thread.clone());
        }
        self.skill_roles.insert(thread, SkillRole::Teacher { distill: id.clone() });
        self.save();
        Ok(id)
    }

    fn distill_mut(&mut self, id: &str) -> Option<&mut DistillRun> {
        self.store.distills.iter_mut().find(|run| run.id == id)
    }

    fn finish(&mut self, id: &str, progress: Progress) {
        let judged = matches!(progress, Progress::Judged { .. });
        if let Some(run) = self.distill_mut(id) {
            run.progress = progress;
            if judged {
                run.judged_at = Some(now_ms());
            }
        }
        self.skill_roles.retain(|_, role| match role {
            SkillRole::Teacher { distill } | SkillRole::Student { distill } => distill != id,
            SkillRole::Optimizer { .. } => true,
        });
        self.save();
        self.push_distills();
    }

    pub(super) async fn cancel_distill(&mut self, id: &str) {
        let threads: Vec<String> = self
            .skill_roles
            .iter()
            .filter(|(_, role)| {
                matches!(role, SkillRole::Teacher { distill } | SkillRole::Student { distill } if distill == id)
            })
            .map(|(thread, _)| thread.clone())
            .collect();
        for thread in &threads {
            self.stop_run(thread).await;
        }
        if self.store.distills.iter().any(|run| run.id == id && run.running()) {
            self.finish(id, Progress::Cancelled);
        }
    }

    pub(super) async fn forget_distill(&mut self, id: &str) {
        self.cancel_distill(id).await;
        let Some(at) = self.store.distills.iter().position(|run| run.id == id) else { return };
        let run = self.store.distills.remove(at);
        if run.dir.starts_with(self.distill_root()) {
            if let Err(error) = std::fs::remove_dir_all(&run.dir) {
                self.mailbox.notice(NoticeLevel::Warning, format!("Could not remove {}: {error}", run.dir.display()));
            }
        }
        self.save();
        self.push_distills();
    }

    fn distill_root(&self) -> PathBuf {
        let root = self.data_dir.join(DISTILL_DIR);
        std::fs::canonicalize(&root).unwrap_or(root)
    }

    pub(super) async fn skill_run_ended(&mut self, thread: &str, failed: bool) {
        let Some(role) = self.skill_roles.remove(thread) else { return };
        match role {
            SkillRole::Teacher { distill } => self.teacher_ended(&distill, failed).await,
            SkillRole::Student { distill } => self.student_ended(&distill, thread, failed).await,
            SkillRole::Optimizer { dir } => {
                let outcome = if failed {
                    OptimizeOutcome::Failed { message: "The optimizer run failed.".to_owned() }
                } else {
                    optimize::outcome(&dir)
                };
                self.mailbox.push(Update::Optimization { thread: thread.to_owned(), outcome });
            }
        }
    }

    async fn teacher_ended(&mut self, id: &str, failed: bool) {
        if failed {
            self.finish(id, Progress::Failed { message: "The teacher's run failed.".to_owned() });
            return;
        }
        let Some(run) = self.store.distills.iter().find(|run| run.id == id) else { return };
        let round = match run.progress {
            Progress::Writing { round } => round,
            Progress::Trying { .. } | Progress::Judged { .. } | Progress::Failed { .. } | Progress::Cancelled => {
                return;
            }
        };
        match distill::read_written(&run.dir) {
            Ok((skill, plan)) => {
                if let Some(run) = self.distill_mut(id) {
                    run.skill = Some(skill);
                    run.plan = plan;
                }
                self.try_task(id, round, 0, Vec::new()).await;
            }
            Err(error) => {
                self.finish(id, Progress::Failed { message: error.to_string() });
            }
        }
    }

    async fn try_task(&mut self, id: &str, round: u8, task: u8, tries: Vec<AcceptanceState>) {
        let Some(run) = self.store.distills.iter().find(|run| run.id == id) else { return };
        let Some(spec) = run.plan.get(usize::from(task)) else { return };
        let extras = SessionExtras {
            skills: vec![run.skill_dir().to_string_lossy().into_owned()],
            acceptance: Some(distill::seed(spec, &run.teacher)),
        };
        let cwd = run.dir.join(format!("try-{round}-{}", task + 1));
        let model = chosen(&run.student);
        let text = spec.prompt.clone();
        let project = self.distill_root().to_string_lossy().into_owned();
        if let Some(run) = self.distill_mut(id) {
            run.progress = Progress::Trying { round, task, tries };
        }
        self.push_distills();
        match self.start_skill_thread(id, &project, &cwd, model, extras, text).await {
            Ok(thread) => {
                if let Some(run) = self.distill_mut(id) {
                    run.student_threads.push(thread.clone());
                }
                self.skill_roles.insert(thread, SkillRole::Student { distill: id.to_owned() });
                self.save();
                self.push_distills();
            }
            Err(message) => self.finish(id, Progress::Failed { message }),
        }
    }

    async fn student_ended(&mut self, id: &str, thread: &str, failed: bool) {
        let Some(run) = self.store.distills.iter().find(|run| run.id == id) else { return };
        let Progress::Trying { round, task, .. } = run.progress else { return };
        let tasks = run.plan.len();
        let teacher_thread = run.teacher_thread.clone();
        if failed {
            self.finish(id, Progress::Failed { message: "The student's run failed.".to_owned() });
            return;
        }
        let state = match self.acceptance(thread).await {
            Ok(state) => state,
            Err(message) => {
                self.finish(id, Progress::Failed { message });
                return;
            }
        };
        let capable = Capability::judged(&state).capable();
        let evidence = (!capable).then(|| distill::evidence(&state));
        let Some(Progress::Trying { tries, .. }) = self.distill_mut(id).map(|run| &mut run.progress) else { return };
        let mut tries = std::mem::take(tries);
        tries.push(state);
        if capable && usize::from(task) + 1 < tasks {
            self.try_task(id, round, task + 1, tries).await;
            return;
        }
        let retry = evidence.zip(teacher_thread.filter(|_| round < distill::MAX_ROUNDS));
        let Some((evidence, teacher)) = retry else {
            self.finish(id, Progress::Judged { tries });
            return;
        };
        if let Some(run) = self.distill_mut(id) {
            run.progress = Progress::Writing { round: round + 1 };
        }
        self.skill_roles.insert(teacher.clone(), SkillRole::Teacher { distill: id.to_owned() });
        self.save();
        self.push_distills();
        let brief = prompt(distill::retry_brief(&evidence));
        if let Err(message) = self.send_prompt(&teacher, &brief, Delivery::Queue).await {
            self.finish(id, Progress::Failed { message });
        }
    }

    async fn acceptance(&mut self, thread: &str) -> Result<AcceptanceState, String> {
        let active = self.ensure_open(thread).await?;
        let value = self
            .call(DaemonCommand::GetAcceptance { id: None, active_session_id: active, rest: daemon::no_rest() })
            .await?;
        serde_json::from_value(value).map_err(|error| format!("Eukhe's acceptance could not be read: {error}"))
    }

    pub(super) async fn optimize_inference(&mut self, request: String, target: OptimizeTarget) {
        match self.begin_optimize(&request, &target).await {
            Ok(thread) => self.mailbox.push(Update::RequestDone { request, message: thread }),
            Err(message) => self.mailbox.push(Update::RequestFailed { request, message }),
        }
    }

    async fn begin_optimize(&mut self, request: &str, target: &OptimizeTarget) -> Result<String, String> {
        let skill = self.optimizer_skill.clone();
        let snapshot = self.workspace.local_now().await?;
        let controller = snapshot
            .controllers
            .iter()
            .find(|controller| {
                controller.target == target.controller || controller.id.as_deref() == Some(&target.controller)
            })
            .ok_or_else(|| format!("No controller {}.", target.controller))?;
        let endpoint = controller
            .endpoints
            .iter()
            .find(|endpoint| endpoint.port == target.port)
            .ok_or_else(|| format!("No engine on port {}.", target.port))?;
        let skill = match (optimize::availability(skill.is_some(), controller, endpoint), skill) {
            (OptimizerAvailability::Ready, Some(skill)) => skill,
            (OptimizerAvailability::NotBundled | OptimizerAvailability::Ready, _) => {
                return Err("This build carries no inference-optimisation skill.".to_owned());
            }
            (OptimizerAvailability::RemoteEngine, _) => {
                return Err("The optimizer measures only engines on this machine.".to_owned());
            }
            (OptimizerAvailability::NotLoaded, _) => return Err("That engine has no model loaded.".to_owned()),
        };
        let model = endpoint.models.first().ok_or_else(|| "That engine has no model loaded.".to_owned())?;
        let name = format!("{}-{}-{}", controller.name, endpoint.port, now_ms());
        let config = BenchConfig::new(&name, endpoint, model, target.goal)?;
        let root = self.data_dir.join(OPTIMIZE_DIR);
        let project = self.ensure_project(&root, "Inference Optimizer")?;
        let dir = Path::new(&project).join(&name);
        std::fs::create_dir_all(&dir).map_err(|error| format!("create {}: {error}", dir.display()))?;
        let bytes = serde_json::to_vec_pretty(&config).map_err(|error| error.to_string())?;
        std::fs::write(dir.join("config.json"), bytes).map_err(|error| format!("write config.json: {error}"))?;
        let brief = optimize::brief(&config, target.goal);
        let driver = target.driver.as_ref().map_or(ChosenModel { provider: None, model: None, thinking: None }, chosen);
        let extras = SessionExtras { skills: vec![skill.to_string_lossy().into_owned()], acceptance: None };
        let thread = self.start_skill_thread(request, &project, &dir, driver, extras, brief).await?;
        self.skill_roles.insert(thread.clone(), SkillRole::Optimizer { dir });
        Ok(thread)
    }
}
