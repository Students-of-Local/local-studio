use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use eukhe_types::acceptance::{AcceptanceSeed, AcceptanceState, CheckSpec, CheckVerdict};
use serde::{Deserialize, Serialize};

use crate::model::ModelKey;

pub(crate) const MAX_ROUNDS: u8 = 3;
const MAX_TASKS: usize = 3;
const PLAN: &str = "plan.json";
const SKILL_DIR: &str = "skill";

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "ffi", derive(uniffi::Record))]
pub struct DistillRequest {
    pub student: ModelKey,
    pub teacher: ModelKey,
    pub task: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "ffi", derive(uniffi::Enum))]
pub enum DistillPhase {
    Writing { round: u8 },
    Trying { round: u8, task: u8, tasks: u8 },
    Capable { confirmed: Confirmed },
    NotCapable { evidence: String },
    Failed { message: String },
    Cancelled,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "ffi", derive(uniffi::Record))]
pub struct Confirmed {
    checks: u32,
}

impl Confirmed {
    #[must_use]
    pub const fn checks(self) -> u32 {
        self.checks
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "ffi", derive(uniffi::Record))]
pub struct DistillState {
    pub id: String,
    pub student: ModelKey,
    pub teacher: ModelKey,
    pub task: String,
    pub skill: Option<String>,
    pub skill_path: String,
    pub teacher_thread: Option<String>,
    pub student_threads: Vec<String>,
    pub phase: DistillPhase,
    pub judged_at: Option<i64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Capability {
    confirmed: Option<Confirmed>,
}

impl Capability {
    pub(crate) fn judged(state: &AcceptanceState) -> Self {
        let all = !state.checks.is_empty()
            && state.checks.iter().all(|check| {
                check.result.as_ref().is_some_and(|result| matches!(result.verdict, CheckVerdict::Confirmed))
            });
        let confirmed = all.then(|| Confirmed { checks: u32::try_from(state.checks.len()).unwrap_or(u32::MAX) });
        Self { confirmed }
    }

    fn and(self, other: Self) -> Self {
        let confirmed = self
            .confirmed
            .zip(other.confirmed)
            .map(|(left, right)| Confirmed { checks: left.checks.saturating_add(right.checks) });
        Self { confirmed }
    }

    fn of_round(tries: &[AcceptanceState]) -> Self {
        tries.iter().map(Self::judged).reduce(Self::and).unwrap_or(Self { confirmed: None })
    }

    pub(crate) const fn capable(self) -> bool {
        self.confirmed.is_some()
    }

    fn phase(tries: &[AcceptanceState]) -> DistillPhase {
        match Self::of_round(tries).confirmed {
            Some(confirmed) => DistillPhase::Capable { confirmed },
            None => DistillPhase::NotCapable {
                evidence: tries.last().map_or_else(|| "No try was judged.\n".to_owned(), evidence),
            },
        }
    }
}

pub(crate) fn evidence(state: &AcceptanceState) -> String {
    let mut out = String::new();
    for check in &state.checks {
        match &check.result {
            Some(result) if matches!(result.verdict, CheckVerdict::Confirmed) => {}
            Some(result) => {
                let _ = writeln!(out, "{}: {}", result.summary, result.evidence);
            }
            None => out.push_str("A check was never judged.\n"),
        }
    }
    if state.checks.is_empty() {
        out.push_str("The session had no checks.\n");
    }
    out
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", tag = "type")]
pub(crate) enum Progress {
    Writing { round: u8 },
    Trying { round: u8, task: u8, tries: Vec<AcceptanceState> },
    Judged { tries: Vec<AcceptanceState> },
    Failed { message: String },
    Cancelled,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct DistillRun {
    pub(crate) id: String,
    pub(crate) student: ModelKey,
    pub(crate) teacher: ModelKey,
    pub(crate) task: String,
    pub(crate) dir: PathBuf,
    #[serde(default)]
    pub(crate) skill: Option<String>,
    #[serde(default)]
    pub(crate) teacher_thread: Option<String>,
    #[serde(default)]
    pub(crate) student_threads: Vec<String>,
    #[serde(default)]
    pub(crate) plan: Vec<PlanTask>,
    pub(crate) progress: Progress,
    #[serde(default)]
    pub(crate) judged_at: Option<i64>,
}

impl DistillRun {
    pub(crate) fn skill_dir(&self) -> PathBuf {
        self.dir.join(SKILL_DIR)
    }

    pub(crate) const fn running(&self) -> bool {
        matches!(self.progress, Progress::Writing { .. } | Progress::Trying { .. })
    }

    pub(crate) fn capable(&self) -> bool {
        matches!(&self.progress, Progress::Judged { tries } if Capability::of_round(tries).capable())
    }

    pub(crate) fn state(&self) -> DistillState {
        let phase = match &self.progress {
            Progress::Writing { round } => DistillPhase::Writing { round: *round },
            Progress::Trying { round, task, .. } => DistillPhase::Trying {
                round: *round,
                task: *task,
                tasks: u8::try_from(self.plan.len()).unwrap_or(u8::MAX),
            },
            Progress::Judged { tries } => Capability::phase(tries),
            Progress::Failed { message } => DistillPhase::Failed { message: message.clone() },
            Progress::Cancelled => DistillPhase::Cancelled,
        };
        DistillState {
            id: self.id.clone(),
            student: self.student.clone(),
            teacher: self.teacher.clone(),
            task: self.task.clone(),
            skill: self.skill.clone(),
            skill_path: self.skill_dir().join("SKILL.md").to_string_lossy().into_owned(),
            teacher_thread: self.teacher_thread.clone(),
            student_threads: self.student_threads.clone(),
            phase,
            judged_at: self.judged_at,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct PlanTask {
    pub(crate) prompt: String,
    pub(crate) condition: String,
    #[serde(default)]
    pub(crate) evidence: Vec<String>,
}

#[derive(Deserialize)]
struct PlanFile {
    tasks: Vec<PlanTask>,
}

#[derive(Debug)]
pub(crate) enum DistillError {
    NoSkill(PathBuf),
    Unreadable(PathBuf, String),
    BadPlan(String),
}

impl std::fmt::Display for DistillError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NoSkill(path) => write!(formatter, "The teacher wrote no skill at {}.", path.display()),
            Self::Unreadable(path, error) => {
                write!(formatter, "The teacher wrote no skill at {}: {error}", path.display())
            }
            Self::BadPlan(error) => write!(formatter, "The teacher's {PLAN} is not usable: {error}"),
        }
    }
}

pub(crate) fn read_written(dir: &Path) -> Result<(String, Vec<PlanTask>), DistillError> {
    let skill_file = dir.join(SKILL_DIR).join("SKILL.md");
    let text = std::fs::read_to_string(&skill_file)
        .map_err(|error| DistillError::Unreadable(skill_file.clone(), error.to_string()))?;
    let Some(name) = skill_name(&text) else { return Err(DistillError::NoSkill(skill_file)) };
    let bytes = std::fs::read(dir.join(PLAN)).map_err(|error| DistillError::BadPlan(error.to_string()))?;
    let plan: PlanFile = serde_json::from_slice(&bytes).map_err(|error| DistillError::BadPlan(error.to_string()))?;
    if plan.tasks.is_empty() || plan.tasks.len() > MAX_TASKS {
        return Err(DistillError::BadPlan(format!("it must hold 1 to {MAX_TASKS} tasks")));
    }
    Ok((name.to_owned(), plan.tasks))
}

fn skill_name(text: &str) -> Option<&str> {
    let front = text.strip_prefix("---")?;
    let (front, _) = front.split_once("\n---")?;
    front.lines().find_map(|line| line.strip_prefix("name:")).map(str::trim).filter(|name| !name.is_empty())
}

pub(crate) fn seed(task: &PlanTask, teacher: &ModelKey) -> AcceptanceSeed {
    AcceptanceSeed {
        checks: vec![CheckSpec::Judge {
            condition: task.condition.clone(),
            evidence: task.evidence.clone(),
            model: Some(format!("{}/{}", teacher.provider, teacher.model)),
        }],
        max_returns: Some(1),
        intent: false,
    }
}

pub(crate) fn teacher_brief(task: &str, student: &ModelKey) -> String {
    format!(
        "$skill-creator\n\nWrite an Eukhe skill that makes the smaller model `{}/{}` capable at this task:\n\n\
         {task}\n\nWork only inside the current folder. Write the skill to `{SKILL_DIR}/SKILL.md` (with front \
         matter `name:` and `description:`) plus any files it needs under `{SKILL_DIR}/`. Then write `{PLAN}`: \
         {{\"tasks\": [{{\"prompt\": ..., \"condition\": ..., \"evidence\": [shell commands]}}]}} with 1 to \
         {MAX_TASKS} short tries of the task. Each prompt is sent to the smaller model with the skill loaded, \
         in an empty folder of its own; a judge reads the evidence commands' output there and decides whether \
         the condition holds. Do not run the tries or their evidence commands yourself, and write nothing \
         outside the current folder: no temporary folders, no `mktemp`, no other path. The harness runs the \
         tries after you finish; your work is done once both files are written.",
        student.provider, student.model
    )
}

pub(crate) fn retry_brief(evidence: &str) -> String {
    format!(
        "The smaller model, with the skill loaded, failed a try. The judge's evidence:\n\n{evidence}\n\n\
         Improve `{SKILL_DIR}/SKILL.md` (and `{PLAN}` if a try was unfair), inside the current folder only; write nothing anywhere else, not even a temporary folder."
    )
}

pub(crate) fn slug(task: &str, now: i64) -> String {
    let mut out = String::with_capacity(40);
    for word in task.split(|c: char| !c.is_ascii_alphanumeric()).filter(|word| !word.is_empty()).take(4) {
        if !out.is_empty() {
            out.push('-');
        }
        out.extend(word.chars().map(|c| c.to_ascii_lowercase()));
    }
    let _ = write!(out, "-{now}");
    out
}
