#![cfg_attr(feature = "ffi", allow(unsafe_code))]

mod autocomplete;
mod computer;
mod daemon;
mod highlight;
mod images;
mod model;
mod oneshot;
mod scratch;
mod search;
mod session;
mod skills;
mod store;
mod studio;
mod threads;
mod transcript;
mod workspace;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
pub const GUIDE: &str = include_str!("../../docs/guide.md");

pub use autocomplete::ghost_text;
pub use highlight::{highlight, highlight_lines, CodeSegment, SyntaxKind};
pub use model::{
    Block, CommandKind, ComputerAccess, ComputerUse, Connection, ContextUsage, DaemonMismatch, Delivery, FileChange,
    ImageAttachment, ImageThumbnail, Item, ItemKind, ModelKey, ModelOption, ModelRef, NoticeLevel, NotificationKind,
    Project, PromptDraft, QueuedMessage, ReportLine, Shelf, SkillEntry, SkillSource, SlashCommand, Subagent,
    Suggestion, ThreadInfo, ThreadRow, ThreadSearchHit, ThreadSettings, ThreadStatus, ToolImage, ToolKind, ToolState,
    TranscriptOp, TurnDiffOutcome, UndoOutcome, Update, WorktreeChoice,
};
pub use scratch::{check_scratch_agent, stored_keys_empty};
pub use studio::{DaemonLaunch, Studio, StudioConfig, StudioError, Waker};
pub use workspace::model::*;
pub use workspace::{endpoint_presets, terminal_preview};

#[cfg(feature = "ffi")]
uniffi::setup_scaffolding!("local_studio_core");
