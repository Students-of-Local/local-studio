mod autocomplete;
mod browser;
mod computer;
mod daemon;
mod distill;
mod highlight;
mod images;
mod lss;
mod mailbox;
mod mcp;
mod model;
mod oneshot;
mod optimize;
mod remote;
mod scratch;
mod search;
mod session;
mod skills;
mod store;
mod studio;
mod swarm;
mod threads;
mod transcript;
mod updates;
mod workspace;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
pub const GUIDE: &str = include_str!("../../docs/guide.md");

pub use autocomplete::ghost_text;
pub use browser::{browser_use_reason, BrowserUse};
pub use distill::{Confirmed, DistillPhase, DistillRequest, DistillState};
pub use eukhe_types::calendar::{civil_from_days, parse_date_days};
pub use highlight::{highlight, highlight_lines, CodeSegment, SyntaxKind};
pub use lss::{lss_use_reason, LssUse};
pub use model::{
    Block, CommandKind, ComputerAccess, ComputerUse, Connection, ContextUsage, DaemonMismatch, Delivery, FileChange,
    ImageAttachment, ImageThumbnail, Item, ItemKind, ModelKey, ModelOption, ModelRef, NoticeLevel, NotificationKind,
    Project, PromptDraft, QueuedMessage, ReportLine, Shelf, SkillEntry, SkillSource, SlashCommand, Subagent,
    Suggestion, ThreadInfo, ThreadRow, ThreadSearchHit, ThreadSettings, ThreadStatus, ToolImage, ToolKind, ToolState,
    TranscriptOp, TurnDiffOutcome, UndoOutcome, Update, WorktreeChoice,
};
pub use optimize::{optimizer_availability, OptimizeGoal, OptimizeOutcome, OptimizeTarget, OptimizerAvailability};
pub use remote::{Pairing, RemoteDevice, RemoteState, RemoteTunnel};
pub use scratch::{check_scratch_agent, stored_keys_empty};
pub use studio::{DaemonLaunch, Studio, StudioConfig, StudioError, Waker};
pub use swarm::{SwarmAgent, SwarmAgentStatus, SwarmPhase, SwarmPhaseState, SwarmRun, SwarmState};
pub use updates::{AppUpdate, ReleaseSigner, ReleaseSource};
pub use workspace::model::*;
pub use workspace::{endpoint_presets, now_ms, terminal_preview};

#[cfg(feature = "ffi")]
uniffi::setup_scaffolding!("local_studio_core");
