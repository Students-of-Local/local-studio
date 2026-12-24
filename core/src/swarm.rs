use std::path::Path;

use eukhe_types::workflow::{
    WorkflowAgent, WorkflowAgentStatus, WorkflowPhase, WorkflowPhaseState, WorkflowRunSnapshot, WorkflowRunState,
};
use serde::{Deserialize, Deserializer};

use crate::model::ModelKey;

pub(crate) const COMMAND: &str = "swarm";
pub(crate) const TOOL: &str = "workflow";
pub(crate) const GUIDE: &str = include_str!("swarm.md");

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "ffi", derive(uniffi::Enum))]
pub enum SwarmState {
    Running,
    Done,
    Failed { error: String },
    Cancelled,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "ffi", derive(uniffi::Enum))]
pub enum SwarmPhaseState {
    Pending,
    Active,
    Done,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "ffi", derive(uniffi::Enum))]
pub enum SwarmAgentStatus {
    Queued,
    Running,
    Done,
    Failed,
    Cancelled,
    Reused,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "ffi", derive(uniffi::Record))]
pub struct SwarmPhase {
    pub title: String,
    pub state: SwarmPhaseState,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "ffi", derive(uniffi::Record))]
pub struct SwarmAgent {
    pub ordinal: u32,
    pub label: String,
    pub phase: Option<String>,
    pub status: SwarmAgentStatus,
    pub child: Option<String>,
    pub model: Option<String>,
    pub note: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "ffi", derive(uniffi::Record))]
pub struct SwarmRun {
    pub id: String,
    pub name: String,
    pub description: String,
    pub state: SwarmState,
    pub phases: Vec<SwarmPhase>,
    pub agents: Vec<SwarmAgent>,
    pub log: Vec<String>,
}

pub(crate) struct Child {
    pub(crate) id: String,
    pub(crate) model: Option<String>,
}

#[derive(Deserialize)]
struct Reply {
    runs: Vec<WorkflowRunSnapshot>,
}

impl From<WorkflowRunState> for SwarmState {
    fn from(state: WorkflowRunState) -> Self {
        match state {
            WorkflowRunState::Running => Self::Running,
            WorkflowRunState::Done => Self::Done,
            WorkflowRunState::Failed { error } => Self::Failed { error },
            WorkflowRunState::Cancelled => Self::Cancelled,
        }
    }
}

impl From<WorkflowPhase> for SwarmPhase {
    fn from(phase: WorkflowPhase) -> Self {
        let state = match phase.state {
            WorkflowPhaseState::Pending => SwarmPhaseState::Pending,
            WorkflowPhaseState::Active => SwarmPhaseState::Active,
            WorkflowPhaseState::Done => SwarmPhaseState::Done,
        };
        Self { title: phase.title, state }
    }
}

impl From<WorkflowAgentStatus> for SwarmAgentStatus {
    fn from(status: WorkflowAgentStatus) -> Self {
        match status {
            WorkflowAgentStatus::Queued => Self::Queued,
            WorkflowAgentStatus::Running => Self::Running,
            WorkflowAgentStatus::Done => Self::Done,
            WorkflowAgentStatus::Failed => Self::Failed,
            WorkflowAgentStatus::Cancelled => Self::Cancelled,
            WorkflowAgentStatus::Cached => Self::Reused,
        }
    }
}

fn agent(run: &str, agent: WorkflowAgent, named: impl Fn(&str) -> Option<Child>) -> SwarmAgent {
    let (child, model) = named(&format!("wf{run}-{}", agent.ordinal)).map(|child| (child.id, child.model)).unzip();
    SwarmAgent {
        ordinal: agent.ordinal,
        label: agent.label,
        phase: agent.phase,
        status: agent.status.into(),
        child,
        model: model.flatten(),
        note: agent.note,
    }
}

pub(crate) fn runs<'a>(
    data: impl Deserializer<'a>,
    named: impl Fn(&str) -> Option<Child>,
) -> Result<Vec<SwarmRun>, String> {
    let reply = Reply::deserialize(data).map_err(|error| format!("Eukhe's swarm runs could not be read: {error}"))?;
    Ok(reply
        .runs
        .into_iter()
        .map(|run| SwarmRun {
            agents: run.agents.into_iter().map(|member| agent(&run.run_id, member, &named)).collect(),
            id: run.run_id,
            name: run.name,
            description: run.description,
            state: run.state.into(),
            phases: run.phases.into_iter().map(SwarmPhase::from).collect(),
            log: run.logs,
        })
        .collect())
}

pub(crate) fn request(message: &str) -> Option<&str> {
    let rest = message.strip_prefix('/')?.strip_prefix(COMMAND)?;
    (rest.is_empty() || rest.starts_with(char::is_whitespace)).then(|| rest.trim())
}

pub(crate) fn brief(request: &str, guide: &Path, worker: &ModelKey, lead: &ModelKey) -> String {
    format!(
        "{request}\n\nRun this as a swarm: read {} and follow it.\n\n\
         ```js\nconst worker = \"{}/{}\";\nconst lead = \"{}/{}\";\n```",
        guide.display(),
        worker.provider,
        worker.model,
        lead.provider,
        lead.model,
    )
}
