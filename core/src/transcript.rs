use std::borrow::Cow;
use std::collections::BTreeSet;

use crate::session::{Loose, Text};
use eukhe_types::ai::{
    AssistantContentBlock, AssistantMessage, ImageContent, StopReason, ToolCall, ToolResultMessage, UserContent,
    UserContentBlock,
};
use eukhe_types::daemon::{SessionEvent, StreamUpdate};
use eukhe_types::effects::{run_report_text, treated_not_run, RanEffect, RunReport, UnknownEffect};
use eukhe_types::session::AgentMessage;
use serde::{Deserialize, Deserializer, Serialize};

use crate::computer::{self, Tool};
use crate::images;
use crate::model::{
    Block, FileChange, ImageThumbnail, Item, ItemKind, NoticeLevel, ReportLine, ToolImage, ToolKind, ToolState,
    TranscriptOp,
};

const NO_REPLY: &str = "The turn ended without a reply.";
const ABORTED: &str = "Operation aborted";
const SUMMARY_LIMIT: usize = 160;
const SEARCH_TEXT_CHARS: usize = 64 * 1024;

struct SearchText {
    text: String,
    room: usize,
}

impl SearchText {
    fn after(text: &str) -> Self {
        Self { text: text.to_owned(), room: SEARCH_TEXT_CHARS.saturating_sub(text.chars().count()) }
    }

    fn push(&mut self, part: &str) {
        if part.is_empty() || self.room == 0 {
            return;
        }
        if !self.text.is_empty() {
            self.text.push(' ');
            self.room -= 1;
        }
        self.text.extend(part.chars().take(self.room));
        self.room = self.room.saturating_sub(part.chars().count());
    }
}

pub(crate) fn search_text_with(text: &str, sent: &str) -> String {
    let mut search = SearchText::after(text);
    search.push(sent);
    search.text
}

#[derive(Default, Deserialize)]
pub(crate) struct Args<'a> {
    #[serde(borrow, default)]
    script: Text<'a>,
    #[serde(borrow, default)]
    path: Text<'a>,
    #[serde(borrow, default)]
    input: Text<'a>,
    #[serde(borrow, default)]
    pattern: Text<'a>,
    #[serde(borrow, default)]
    code: Text<'a>,
    #[serde(borrow, default)]
    i: Text<'a>,
    #[serde(borrow, flatten)]
    pub(crate) named: computer::Window<'a>,
    #[serde(borrow, default)]
    pub(crate) window: Loose<computer::Window<'a>>,
}

impl<'a> Args<'a> {
    fn read(args: impl Deserializer<'a>) -> Self {
        Self::deserialize(args).unwrap_or_default()
    }

    fn parse(arguments: &'a str) -> Self {
        serde_json::from_str(arguments).unwrap_or_default()
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Ledger {
    #[serde(default)]
    ran_effects: Loose<Vec<RanEffect>>,
    #[serde(default)]
    unknown_effects: Loose<Vec<UnknownEffect>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SettledTurn {
    pub(crate) turn: u64,
    pub(crate) files: Vec<String>,
    pub(crate) additions: u32,
    pub(crate) deletions: u32,
}

#[derive(Debug, Default)]
struct OpenTurn {
    started_at: Option<i64>,
    last_at: Option<i64>,
    files: Vec<FileChange>,
    absolute: Vec<String>,
}

#[derive(Debug, Default)]
pub(crate) struct Transcript {
    items: Vec<Item>,
    next_id: u64,
    streaming: Option<usize>,
    run_answered: bool,
    run_failure_shown: bool,
    turn: u64,
    open: Option<OpenTurn>,
    settled: Vec<SettledTurn>,
    ran: Vec<RanEffect>,
    unknown: Vec<UnknownEffect>,
}

struct AssistantParts<'a> {
    blocks: Vec<Block>,
    calls: Vec<&'a ToolCall>,
    error: Option<String>,
}

impl Transcript {
    pub(crate) fn reset(&mut self, messages: &[AgentMessage], run_open: bool) -> TranscriptOp {
        self.items.clear();
        self.streaming = None;
        self.run_answered = false;
        self.run_failure_shown = false;
        self.turn = 0;
        self.open = None;
        let ordered = ordered_for_display(messages);
        for &message in &ordered {
            match message {
                AgentMessage::User(user) => {
                    self.user(&user.content, millis(user.timestamp));
                }
                AgentMessage::Assistant(assistant) => {
                    let at = millis(assistant.timestamp);
                    self.touch(at);
                    self.touch(answered_at(assistant));
                    let parts = assistant_parts(assistant);
                    if !parts.blocks.is_empty() || parts.error.is_some() {
                        self.push(
                            ItemKind::Assistant {
                                blocks: parts.blocks,
                                streaming: false,
                                error: parts.error,
                                changed_files: Vec::new(),
                            },
                            Some(at),
                        );
                    }
                    for call in parts.calls {
                        self.upsert_call(call, at);
                    }
                }
                AgentMessage::ToolResult(result) => {
                    self.tool_result(result);
                }
                AgentMessage::Custom(custom) => {
                    if custom.display {
                        let (text, _) = user_parts(&custom.content);
                        if !text.trim().is_empty() {
                            self.push(ItemKind::Notice { level: custom_level(custom), text }, None);
                        }
                    }
                }
                AgentMessage::CompactionSummary(summary) => {
                    self.push(
                        ItemKind::Compaction { summary: summary.summary.clone(), tokens_before: summary.tokens_before },
                        None,
                    );
                }
                AgentMessage::BashExecution(_) | AgentMessage::BranchSummary(_) => {}
            }
        }
        if run_open {
            if let Some(AgentMessage::Assistant(last)) = ordered.last().copied() {
                self.adopt_partial(last);
            }
        } else {
            self.settle();
        }
        for report in self.ledger_reports() {
            self.report(&report, run_open, None);
        }
        TranscriptOp::Reset { items: self.items.clone() }
    }

    pub(crate) fn ledger<'a>(&mut self, state: impl Deserializer<'a>) {
        let Ok(ledger) = Ledger::deserialize(state) else { return };
        if let Some(ran) = ledger.ran_effects.into_value() {
            self.ran = ran;
        }
        if let Some(unknown) = ledger.unknown_effects.into_value() {
            self.unknown = unknown;
        }
    }

    fn ledger_reports(&self) -> Vec<RunReport> {
        let runs: BTreeSet<u64> = self
            .ran
            .iter()
            .map(|effect| effect.run)
            .chain(self.unknown.iter().filter_map(|effect| effect.settled_run))
            .collect();
        runs.into_iter()
            .map(|run| RunReport {
                ran: self.ran.iter().filter(|effect| effect.run == run).cloned().collect(),
                unknown: treated_not_run(&self.unknown, run).cloned().collect(),
            })
            .filter(|report| !report.ran.is_empty() || !report.unknown.is_empty())
            .collect()
    }

    fn report(&mut self, report: &RunReport, run_open: bool, otherwise: Option<u64>) -> Vec<TranscriptOp> {
        let at = report.ran.iter().map(|effect| millis(effect.at_ms)).max();
        let Some(turn) = report
            .ran
            .iter()
            .filter_map(|effect| self.turn_of_call(call_of(effect)).or_else(|| self.turn_at(millis(effect.at_ms))))
            .chain(
                report
                    .unknown
                    .iter()
                    .filter_map(|effect| self.turn_of_call(&effect.id).or_else(|| self.turn_at(settled_at(effect)?))),
            )
            .max()
            .or(otherwise)
        else {
            return Vec::new();
        };
        let ran: Vec<ReportLine> = report
            .ran
            .iter()
            .map(|effect| ReportLine { id: effect.id.clone(), what: effect.command.clone() })
            .collect();
        let unknown: Vec<ReportLine> = report
            .unknown
            .iter()
            .map(|effect| ReportLine { id: effect.id.clone(), what: effect.what.clone() })
            .collect();
        let Some(text) = run_report_text(report) else { return Vec::new() };
        let shown = self.items.iter().any(
            |item| matches!(&item.kind, ItemKind::RunReport { ran: lines, unknown: steps, .. } if *lines == ran && *steps == unknown),
        );
        if shown || (run_open && turn == self.turn) {
            return Vec::new();
        }
        let index = self.items.iter().position(|item| item.turn > turn).unwrap_or(self.items.len());
        vec![self.place(index, turn, ItemKind::RunReport { ran, unknown, text }, at)]
    }

    fn turn_at(&self, at: i64) -> Option<u64> {
        self.items
            .iter()
            .rev()
            .find(|item| {
                matches!(item.kind, ItemKind::User { .. }) && item.created_at.is_some_and(|created| created <= at)
            })
            .map(|item| item.turn)
    }

    fn turn_of_call(&self, call: &str) -> Option<u64> {
        self.items
            .iter()
            .rev()
            .find(|item| matches!(&item.kind, ItemKind::Tool { call_id, .. } if call_id == call))
            .map(|item| item.turn)
    }

    fn retire(&mut self) -> Vec<TranscriptOp> {
        self.modify_where(
            |kind| matches!(kind, ItemKind::TurnSummary { newest: true, .. }),
            |kind| {
                if let ItemKind::TurnSummary { newest, .. } = kind {
                    *newest = false;
                }
            },
        )
    }

    fn modify_where(&mut self, pick: impl Fn(&ItemKind) -> bool, change: impl Fn(&mut ItemKind)) -> Vec<TranscriptOp> {
        let mut ops = Vec::new();
        for index in 0..self.items.len() {
            if self.items.get(index).is_some_and(|item| pick(&item.kind)) {
                ops.extend(self.modify(index, &change));
            }
        }
        ops
    }

    pub(crate) fn items(&self) -> &[Item] {
        &self.items
    }

    pub(crate) fn take_settled(&mut self) -> Vec<SettledTurn> {
        std::mem::take(&mut self.settled)
    }

    pub(crate) fn last_user_at(&self) -> Option<i64> {
        self.items.iter().rev().find(|item| matches!(item.kind, ItemKind::User { .. })).and_then(|item| item.created_at)
    }

    pub(crate) fn first_user_text(&self) -> Option<&str> {
        self.items.iter().find_map(|item| match &item.kind {
            ItemKind::User { text, .. } if !text.trim().is_empty() => Some(text.as_str()),
            ItemKind::User { .. }
            | ItemKind::Assistant { .. }
            | ItemKind::Tool { .. }
            | ItemKind::TurnSummary { .. }
            | ItemKind::Notice { .. }
            | ItemKind::Compaction { .. }
            | ItemKind::RunReport { .. } => None,
        })
    }

    pub(crate) fn search_text(&self) -> String {
        let mut text = SearchText::after("");
        for item in &self.items {
            match &item.kind {
                ItemKind::User { text: part, .. } => text.push(part),
                ItemKind::Assistant { blocks, .. } => {
                    for block in blocks {
                        match block {
                            Block::Text { text: part } => text.push(part),
                            Block::Thinking { .. } => {}
                        }
                    }
                }
                ItemKind::Tool { .. }
                | ItemKind::TurnSummary { .. }
                | ItemKind::Notice { .. }
                | ItemKind::Compaction { .. }
                | ItemKind::RunReport { .. } => {}
            }
        }
        text.text
    }

    pub(crate) fn last_answer(&self) -> Option<&str> {
        self.items.iter().rev().find_map(|item| match &item.kind {
            ItemKind::Assistant { blocks, .. } => blocks.iter().rev().find_map(|block| match block {
                Block::Text { text } => Some(text.as_str()),
                Block::Thinking { .. } => None,
            }),
            ItemKind::User { .. }
            | ItemKind::Tool { .. }
            | ItemKind::TurnSummary { .. }
            | ItemKind::Notice { .. }
            | ItemKind::Compaction { .. }
            | ItemKind::RunReport { .. } => None,
        })
    }

    pub(crate) fn set_entries(&mut self, entries: Vec<(String, String)>) -> Vec<TranscriptOp> {
        let users: Vec<usize> = self
            .items
            .iter()
            .enumerate()
            .filter(|(_, item)| matches!(item.kind, ItemKind::User { .. }))
            .map(|(index, _)| index)
            .collect();
        let mut ops = Vec::new();
        for (index, (entry, text)) in users.into_iter().rev().zip(entries.into_iter().rev()) {
            let matches = self.items.get(index).is_some_and(
                |item| matches!(&item.kind, ItemKind::User { text: shown, .. } if shown.trim() == text.trim()),
            );
            if !matches {
                break;
            }
            ops.extend(self.modify(index, |kind| {
                if let ItemKind::User { entry: slot, .. } = kind {
                    *slot = Some(entry);
                }
            }));
        }
        ops
    }

    pub(crate) fn apply(&mut self, event: &SessionEvent) -> Vec<TranscriptOp> {
        match event {
            SessionEvent::AgentStart => {
                self.run_answered = false;
                self.run_failure_shown = false;
                Vec::new()
            }
            SessionEvent::MessageStart { message, assistant_message_event } => {
                self.message_start(message, assistant_message_event.as_ref())
            }
            SessionEvent::MessageUpdate { message, .. } => self.message_update(message),
            SessionEvent::MessageEnd { message } => self.message_end(message),
            SessionEvent::ToolExecutionStart { tool_call_id, tool_name, args } => {
                self.tool_started(tool_call_id, tool_name, args)
            }
            SessionEvent::ToolExecutionUpdate { tool_call_id, partial_result, .. } => {
                self.tool_output(tool_call_id, output_text(&partial_result.content))
            }
            SessionEvent::ToolExecutionEnd { tool_call_id, result, is_error, .. } => {
                let state = if *is_error { ToolState::Failed } else { ToolState::Succeeded };
                let output = output_text(&result.content);
                self.live_card(tool_call_id)
                    .and_then(|index| {
                        self.modify(index, |kind| {
                            if let ItemKind::Tool { state: slot, output: text, .. } = kind {
                                *slot = state;
                                *text = output;
                            }
                        })
                    })
                    .into_iter()
                    .collect()
            }
            SessionEvent::TurnEnd { error, .. } => {
                let mut ops: Vec<TranscriptOp> = self.close_streaming().into_iter().collect();
                if let Some(error) = error {
                    if !self.run_failure_shown {
                        self.run_failure_shown = true;
                        ops.push(self.push(ItemKind::Notice { level: NoticeLevel::Error, text: error.clone() }, None));
                    }
                }
                ops
            }
            SessionEvent::AgentEnd { .. } => {
                let mut ops: Vec<TranscriptOp> = self.close_streaming().into_iter().collect();
                if !self.run_answered && !self.run_failure_shown {
                    ops.push(
                        self.push(ItemKind::Notice { level: NoticeLevel::Info, text: NO_REPLY.to_string() }, None),
                    );
                }
                self.run_answered = true;
                ops.extend(self.settle());
                ops
            }
            SessionEvent::CompactionEnd { result: Some(result), .. } => vec![self.push(
                ItemKind::Compaction { summary: result.summary.clone(), tokens_before: result.tokens_before },
                None,
            )],
            SessionEvent::AutoRetryEnd { success: false, final_error: Some(error), .. } => {
                self.run_failure_shown = true;
                vec![self.push(ItemKind::Notice { level: NoticeLevel::Error, text: error.clone() }, None)]
            }
            SessionEvent::RanEffectsUpdate { effects } => {
                self.ran.clone_from(effects);
                Vec::new()
            }
            SessionEvent::UnknownEffectsUpdate { effects } => {
                self.unknown.clone_from(effects);
                Vec::new()
            }
            SessionEvent::RunReport { ran, unknown } => {
                self.report(&RunReport { ran: ran.clone(), unknown: unknown.clone() }, false, Some(self.turn))
            }
            SessionEvent::CompactionEnd { result: None, .. }
            | SessionEvent::AutoRetryEnd { .. }
            | SessionEvent::TurnStart
            | SessionEvent::PromptProgress { .. }
            | SessionEvent::AutoRetryStart { .. }
            | SessionEvent::CompactionStart { .. }
            | SessionEvent::CompactionSummaryDelta { .. }
            | SessionEvent::SessionInfoChanged { .. }
            | SessionEvent::ServiceTierChanged { .. }
            | SessionEvent::SessionActionUpdate { .. }
            | SessionEvent::MemoryUpdate { .. }
            | SessionEvent::BashStart { .. }
            | SessionEvent::BashOutput { .. }
            | SessionEvent::BashEnd { .. }
            | SessionEvent::RefineComplete { .. }
            | SessionEvent::RefineFailed { .. }
            | SessionEvent::PlanUsage { .. }
            | SessionEvent::CheckUpdate { .. }
            | SessionEvent::LoopUpdate { .. }
            | SessionEvent::BudgetUpdate { .. }
            | SessionEvent::AcceptanceUpdate { .. }
            | SessionEvent::PythonSentAgentMessage { .. } => Vec::new(),
        }
    }

    fn tool_output(&mut self, call_id: &str, output: String) -> Vec<TranscriptOp> {
        self.live_card(call_id)
            .and_then(|index| {
                self.modify(index, |kind| {
                    if let ItemKind::Tool { output: slot, .. } = kind {
                        *slot = output;
                    }
                })
            })
            .into_iter()
            .collect()
    }

    fn message_start(&mut self, message: &AgentMessage, stream: Option<&StreamUpdate>) -> Vec<TranscriptOp> {
        match message {
            AgentMessage::User(user) => self.user(&user.content, millis(user.timestamp)),
            AgentMessage::Assistant(assistant) => {
                if matches!(stream, Some(StreamUpdate::Start)) {
                    self.streaming = None;
                }
                self.assistant(assistant, true)
            }
            AgentMessage::Custom(custom) if custom.display => {
                let (text, _) = user_parts(&custom.content);
                if text.trim().is_empty() {
                    Vec::new()
                } else {
                    vec![self.push(ItemKind::Notice { level: custom_level(custom), text }, None)]
                }
            }
            AgentMessage::Custom(_)
            | AgentMessage::ToolResult(_)
            | AgentMessage::BashExecution(_)
            | AgentMessage::BranchSummary(_)
            | AgentMessage::CompactionSummary(_) => Vec::new(),
        }
    }

    fn message_update(&mut self, message: &AgentMessage) -> Vec<TranscriptOp> {
        match message {
            AgentMessage::Assistant(assistant) => self.assistant(assistant, true),
            AgentMessage::User(_)
            | AgentMessage::ToolResult(_)
            | AgentMessage::BashExecution(_)
            | AgentMessage::Custom(_)
            | AgentMessage::BranchSummary(_)
            | AgentMessage::CompactionSummary(_) => Vec::new(),
        }
    }

    fn message_end(&mut self, message: &AgentMessage) -> Vec<TranscriptOp> {
        match message {
            AgentMessage::Assistant(assistant) => {
                let mut ops = self.assistant(assistant, false);
                self.streaming = None;
                if matches!(assistant.stop_reason, StopReason::Aborted | StopReason::Error) {
                    ops.extend(self.abort_pending_cards());
                }
                ops
            }
            AgentMessage::ToolResult(result) => self.tool_result(result),
            AgentMessage::User(_)
            | AgentMessage::BashExecution(_)
            | AgentMessage::Custom(_)
            | AgentMessage::BranchSummary(_)
            | AgentMessage::CompactionSummary(_) => Vec::new(),
        }
    }

    fn user(&mut self, content: &UserContent, at: i64) -> Vec<TranscriptOp> {
        let mut ops = self.settle();
        ops.extend(self.retire());
        self.turn += 1;
        self.open = Some(OpenTurn { started_at: Some(at), last_at: Some(at), ..OpenTurn::default() });
        let (text, images) = user_parts(content);
        let thumbnails = user_thumbnails(content);
        ops.push(self.push(ItemKind::User { text, images, entry: None, thumbnails }, Some(at)));
        ops
    }

    fn touch(&mut self, at: i64) {
        if let Some(open) = self.open.as_mut() {
            open.started_at = Some(open.started_at.map_or(at, |first| first.min(at)));
            open.last_at = Some(open.last_at.map_or(at, |last| last.max(at)));
        }
    }

    #[expect(clippy::disallowed_types, reason = "a tool call's arguments are schema-free JSON")]
    fn tool_started(&mut self, call_id: &str, name: &str, args: &serde_json::Value) -> Vec<TranscriptOp> {
        let arguments = arguments_text(args);
        let parsed = Args::read(args);
        match self.live_card(call_id) {
            Some(index) => self
                .modify(index, |kind| {
                    if let ItemKind::Tool { arguments: slot, summary, kind: tool_kind, name, state, .. } = kind {
                        if !args.is_null() {
                            *slot = arguments;
                            *tool_kind = classify(name, &parsed);
                            *summary = summarize(name, &parsed);
                        }
                        *state = ToolState::Running;
                    }
                })
                .into_iter()
                .collect(),
            None => vec![self.push(
                ItemKind::Tool {
                    call_id: call_id.to_string(),
                    name: name.to_string(),
                    kind: classify(name, &parsed),
                    summary: summarize(name, &parsed),
                    arguments,
                    state: ToolState::Running,
                    output: String::new(),
                    images: Vec::new(),
                    file_change: None,
                    started_at: None,
                    ended_at: None,
                },
                None,
            )],
        }
    }

    fn tool_result(&mut self, result: &ToolResultMessage) -> Vec<TranscriptOp> {
        let at = millis(result.timestamp);
        self.touch(at);
        let output = output_text(&result.content);
        let state = if result.is_error { ToolState::Failed } else { ToolState::Succeeded };
        let changes = file_changes(result.details.as_ref());
        let file_change = combine(&changes);
        if let Some(open) = self.open.as_mut() {
            for (change, absolute) in changes {
                if !open.absolute.contains(&absolute) {
                    open.absolute.push(absolute);
                }
                match open.files.iter_mut().find(|file| file.path == change.path) {
                    Some(file) => {
                        file.additions = file.additions.saturating_add(change.additions);
                        file.deletions = file.deletions.saturating_add(change.deletions);
                        if !file.diff.is_empty() {
                            file.diff.push('\n');
                        }
                        file.diff.push_str(&change.diff);
                    }
                    None => open.files.push(change),
                }
            }
        }
        let shown = tool_images(&result.content);
        if let Some(index) = self.pending_card(&result.tool_call_id).or_else(|| self.live_card(&result.tool_call_id)) {
            return self
                .modify(index, |kind| {
                    if let ItemKind::Tool { state: slot, output: text, images, file_change: change, ended_at, .. } =
                        kind
                    {
                        *slot = state;
                        *text = output;
                        *images = shown;
                        *change = file_change;
                        *ended_at = Some(at);
                    }
                })
                .into_iter()
                .collect();
        }
        let name = result.tool_name.clone();
        vec![self.push(
            ItemKind::Tool {
                call_id: result.tool_call_id.clone(),
                kind: classify(&name, &Args::default()),
                summary: String::new(),
                arguments: String::new(),
                state,
                output,
                images: shown,
                name,
                file_change,
                started_at: None,
                ended_at: Some(at),
            },
            None,
        )]
    }

    pub(crate) fn show_image(&mut self, call: &str, index: usize, loaded: ToolImage) -> Option<TranscriptOp> {
        let at = self.card(call)?;
        self.modify(at, |kind| {
            if let ItemKind::Tool { images, .. } = kind {
                if let Some(slot @ ToolImage::NotLoaded) = images.get_mut(index) {
                    *slot = loaded;
                }
            }
        })
    }

    pub(crate) fn keep_images(&mut self, old: &Self) {
        for item in &mut self.items {
            if let ItemKind::Tool { call_id, images, .. } = &mut item.kind {
                let known = old.card(call_id).and_then(|at| old.items.get(at)).and_then(|item| match &item.kind {
                    ItemKind::Tool { images, .. } => Some(images),
                    ItemKind::User { .. }
                    | ItemKind::Assistant { .. }
                    | ItemKind::TurnSummary { .. }
                    | ItemKind::Notice { .. }
                    | ItemKind::Compaction { .. }
                    | ItemKind::RunReport { .. } => None,
                });
                for (slot, was) in images.iter_mut().zip(known.into_iter().flatten()) {
                    if matches!((&slot, was), (ToolImage::NotLoaded, ToolImage::Shown { .. })) {
                        *slot = was.clone();
                    }
                }
            }
        }
    }

    fn card(&self, call: &str) -> Option<usize> {
        self.items.iter().rposition(|item| matches!(&item.kind, ItemKind::Tool { call_id, .. } if call_id == call))
    }

    fn assistant(&mut self, assistant: &AssistantMessage, streaming: bool) -> Vec<TranscriptOp> {
        let at = millis(assistant.timestamp);
        self.touch(at);
        self.touch(answered_at(assistant));
        let parts = assistant_parts(assistant);
        if parts.blocks.iter().any(|block| matches!(block, Block::Text { .. })) || !parts.calls.is_empty() {
            self.run_answered = true;
        }
        if parts.error.is_some() {
            self.run_failure_shown = true;
        }
        let mut ops = Vec::new();
        let has_body = !parts.blocks.is_empty() || parts.error.is_some();
        let blocks = parts.blocks;
        let error = parts.error;
        if let Some(index) = self.streaming {
            ops.extend(self.modify(index, |kind| {
                if let ItemKind::Assistant { blocks: slot, streaming: live, error: failure, .. } = kind {
                    *slot = blocks;
                    *live = streaming;
                    *failure = error;
                }
            }));
        } else if has_body {
            ops.push(self.push(ItemKind::Assistant { blocks, streaming, error, changed_files: Vec::new() }, Some(at)));
            self.streaming = Some(self.items.len() - 1);
        }
        for call in parts.calls {
            ops.extend(self.upsert_call(call, at));
        }
        ops
    }

    fn adopt_partial(&mut self, last: &AssistantMessage) {
        let Some(index) = self.items.iter().rposition(|item| matches!(item.kind, ItemKind::Assistant { .. })) else {
            return;
        };
        self.streaming = Some(index);
        if matches!(last.stop_reason, StopReason::Stop) {
            if let Some(ItemKind::Assistant { streaming, .. }) = self.items.get_mut(index).map(|item| &mut item.kind) {
                *streaming = true;
            }
        }
    }

    fn close_streaming(&mut self) -> Option<TranscriptOp> {
        let index = self.streaming.take()?;
        self.modify(index, |kind| {
            if let ItemKind::Assistant { streaming, .. } = kind {
                *streaming = false;
            }
        })
    }

    fn settle(&mut self) -> Vec<TranscriptOp> {
        let Some(open) = self.open.take() else { return Vec::new() };
        let turn = self.turn;
        let in_turn = |item: &Item| item.turn == turn;
        let tool_count =
            self.items.iter().filter(|item| in_turn(item) && matches!(item.kind, ItemKind::Tool { .. })).count();
        let last_tool = self.items.iter().rposition(|item| in_turn(item) && matches!(item.kind, ItemKind::Tool { .. }));
        let answer = self
            .items
            .iter()
            .enumerate()
            .rev()
            .find(|(index, item)| {
                in_turn(item)
                    && last_tool.is_none_or(|tool| *index > tool)
                    && matches!(&item.kind, ItemKind::Assistant { blocks, .. } if blocks.iter().any(|block| matches!(block, Block::Text { .. })))
            })
            .map(|(index, _)| index);
        let mut ops = Vec::new();
        let mut target = answer.or_else(|| {
            self.items.iter().rposition(|item| in_turn(item) && matches!(item.kind, ItemKind::Assistant { .. }))
        });
        if tool_count > 0 {
            let duration = match (open.started_at, open.last_at) {
                (Some(start), Some(end)) => u64::try_from(end.saturating_sub(start)).unwrap_or(0),
                _ => 0,
            };
            let position = answer
                .unwrap_or_else(|| self.items.iter().rposition(in_turn).map_or(self.items.len(), |index| index + 1));
            ops.push(self.insert(
                position,
                ItemKind::TurnSummary {
                    turn,
                    duration_ms: duration,
                    tool_count: u32::try_from(tool_count).unwrap_or(u32::MAX),
                    newest: true,
                },
                open.last_at,
            ));
            target = target.map(|index| if index >= position { index + 1 } else { index });
        }
        let additions = open.files.iter().map(|file| file.additions).sum();
        let deletions = open.files.iter().map(|file| file.deletions).sum();
        if let (Some(index), false) = (target, open.files.is_empty()) {
            let files = open.files;
            ops.extend(self.modify(index, |kind| {
                if let ItemKind::Assistant { changed_files, .. } = kind {
                    *changed_files = files;
                }
            }));
        }
        self.settled.push(SettledTurn { turn, additions, deletions, files: open.absolute });
        ops
    }

    fn upsert_call(&mut self, call: &ToolCall, at: i64) -> Option<TranscriptOp> {
        if call.id.is_empty() || call.name.is_empty() {
            return None;
        }
        let parsed = Args::read(&call.arguments);
        let arguments = arguments_text(&call.arguments);
        match self.live_card(&call.id) {
            Some(index) => self.modify(index, |kind| {
                if let ItemKind::Tool { arguments: slot, summary, kind: tool_kind, name, started_at, .. } = kind {
                    *slot = arguments;
                    *tool_kind = classify(name, &parsed);
                    *summary = summarize(name, &parsed);
                    started_at.get_or_insert(at);
                }
            }),
            None => Some(self.push(
                ItemKind::Tool {
                    call_id: call.id.clone(),
                    name: call.name.clone(),
                    kind: classify(&call.name, &parsed),
                    summary: summarize(&call.name, &parsed),
                    arguments,
                    state: ToolState::Pending,
                    output: String::new(),
                    images: Vec::new(),
                    file_change: None,
                    started_at: Some(at),
                    ended_at: None,
                },
                Some(at),
            )),
        }
    }

    fn abort_pending_cards(&mut self) -> Vec<TranscriptOp> {
        self.modify_where(
            |kind| matches!(kind, ItemKind::Tool { state: ToolState::Pending | ToolState::Running, .. }),
            |kind| {
                if let ItemKind::Tool { state, output, .. } = kind {
                    *state = ToolState::Aborted;
                    ABORTED.clone_into(output);
                }
            },
        )
    }

    pub(crate) fn driving(&self) -> Option<(&str, Option<String>, Option<i64>)> {
        self.items.iter().rev().find_map(|item| match &item.kind {
            ItemKind::Tool {
                call_id,
                name,
                kind: ToolKind::Computer,
                state: ToolState::Running,
                arguments,
                started_at,
                ..
            } => {
                let tool = Tool::parse(name).filter(|tool| tool.drives())?;
                Some((call_id.as_str(), tool.target(&Args::parse(arguments)), started_at.or(item.created_at)))
            }
            _ => None,
        })
    }

    pub(crate) fn drove_since(&self, at: i64) -> Option<String> {
        self.items.iter().rev().find_map(|item| match &item.kind {
            ItemKind::Tool {
                name,
                kind: ToolKind::Computer,
                state: ToolState::Succeeded,
                arguments,
                started_at: Some(started),
                ..
            } if *started >= at => {
                let tool = Tool::parse(name).filter(|tool| tool.drives())?;
                Some(computer::label(tool.target(&Args::parse(arguments)).as_deref()))
            }
            _ => None,
        })
    }

    pub(crate) fn latest_screen(&self) -> Option<&ImageThumbnail> {
        let images = self.items.iter().rev().find_map(|item| match &item.kind {
            ItemKind::Tool {
                kind: ToolKind::Computer,
                state: ToolState::Succeeded | ToolState::Failed,
                images,
                ..
            } if !images.is_empty() => Some(images),
            _ => None,
        })?;
        match images.last()? {
            ToolImage::Shown { thumbnail } => Some(thumbnail),
            ToolImage::NotLoaded | ToolImage::Unreadable => None,
        }
    }

    fn live_card(&self, call_id: &str) -> Option<usize> {
        self.items.iter().rposition(|item| {
            matches!(&item.kind, ItemKind::Tool { call_id: id, state, .. } if id == call_id && *state != ToolState::Aborted)
        })
    }

    fn pending_card(&self, call_id: &str) -> Option<usize> {
        self.items.iter().rposition(|item| {
            matches!(&item.kind, ItemKind::Tool { call_id: id, state: ToolState::Pending | ToolState::Running, .. } if id == call_id)
        })
    }

    fn modify(&mut self, index: usize, change: impl FnOnce(&mut ItemKind)) -> Option<TranscriptOp> {
        let item = self.items.get_mut(index)?;
        let before = item.kind.clone();
        change(&mut item.kind);
        if item.kind == before {
            return None;
        }
        Some(TranscriptOp::Update { index: to_u64(index), item: item.clone() })
    }

    fn push(&mut self, kind: ItemKind, created_at: Option<i64>) -> TranscriptOp {
        self.insert(self.items.len(), kind, created_at)
    }

    fn insert(&mut self, index: usize, kind: ItemKind, created_at: Option<i64>) -> TranscriptOp {
        self.place(index, self.turn, kind, created_at)
    }

    fn place(&mut self, index: usize, turn: u64, kind: ItemKind, created_at: Option<i64>) -> TranscriptOp {
        self.next_id += 1;
        let item = Item { id: self.next_id, turn, created_at, kind };
        let index = index.min(self.items.len());
        self.items.insert(index, item.clone());
        if let Some(streaming) = self.streaming.as_mut() {
            if *streaming >= index && index + 1 < self.items.len() {
                *streaming += 1;
            }
        }
        TranscriptOp::Insert { index: to_u64(index), item }
    }
}

pub(crate) fn classify(name: &str, args: &Args<'_>) -> ToolKind {
    let is = |names: &[&str]| names.iter().any(|known| name.eq_ignore_ascii_case(known));
    let has =
        |part: &str| name.as_bytes().windows(part.len()).any(|window| window.eq_ignore_ascii_case(part.as_bytes()));
    if is(&["read"]) {
        ToolKind::Read
    } else if is(&["edit", "write"]) {
        ToolKind::Edit
    } else if is(&["grep", "glob", "find", "search"]) {
        ToolKind::Search
    } else if is(&["bash"]) {
        ToolKind::Command
    } else if Tool::parse(name).is_some() {
        ToolKind::Computer
    } else if is(&["python", "ipython"]) {
        if args.code.get().is_some_and(|code| code.contains("rlm.spawn")) {
            ToolKind::Agent
        } else {
            ToolKind::Command
        }
    } else if is(&["workflow", "worker_assign", "worker_forward", "worker_status"]) {
        ToolKind::Agent
    } else if has("web") || has("fetch") || has("browser") {
        ToolKind::Web
    } else {
        ToolKind::Other
    }
}

pub(crate) fn summarize(name: &str, args: &Args<'_>) -> String {
    let first_line = |value: &str| value.lines().map(str::trim).find(|line| !line.is_empty()).map(str::to_owned);
    let code = args.code.trimmed();
    let intent = || args.i.trimmed().map(str::to_owned);
    let summary = match name {
        "bash" => args.script.trimmed().and_then(first_line),
        "read" | "write" => args.path.trimmed().map(str::to_owned),
        "edit" => args.input.trimmed().map(edited_paths).filter(|paths| !paths.is_empty()),
        "grep" => args.pattern.trimmed().map(str::to_owned),
        "glob" => args.pattern.trimmed().or_else(|| args.path.trimmed()).map(str::to_owned),
        "python" | "ipython" => {
            if code.is_some_and(|code| code.contains("rlm.spawn")) {
                intent()
            } else {
                code.and_then(first_line)
            }
        }
        _ => Tool::parse(name).and_then(|tool| tool.target(args)),
    };
    let summary = summary.or_else(intent).unwrap_or_default();
    truncate(&summary, SUMMARY_LIMIT)
}

fn edited_paths(input: &str) -> String {
    let mut paths = input
        .lines()
        .filter_map(|line| line.trim().strip_prefix('['))
        .filter_map(|rest| rest.split_once('#').map(|(path, _)| path))
        .filter(|path| !path.is_empty());
    let Some(first) = paths.next() else { return String::new() };
    match paths.count() {
        0 => first.to_owned(),
        rest => format!("{first} +{rest}"),
    }
}

#[derive(Default, Deserialize)]
struct Details<'a> {
    #[serde(borrow, default)]
    files: Vec<Loose<ChangedFile<'a>>>,
}

#[derive(Deserialize)]
struct ChangedFile<'a> {
    #[serde(borrow)]
    diff: Cow<'a, str>,
    #[serde(borrow, default)]
    path: Text<'a>,
    #[serde(borrow, default)]
    absolute: Text<'a>,
}

fn file_changes<'a>(details: Option<impl Deserializer<'a>>) -> Vec<(FileChange, String)> {
    let details = details.map(Details::deserialize).and_then(Result::ok).unwrap_or_default();
    details
        .files
        .iter()
        .filter_map(Loose::get)
        .map(|file| {
            let path = file.path.get().unwrap_or_default().to_owned();
            let absolute = file.absolute.get().map_or_else(|| path.clone(), str::to_owned);
            let diff = file.diff.as_ref().to_owned();
            let (additions, deletions) = count_lines(&diff);
            (FileChange { path, additions, deletions, diff }, absolute)
        })
        .collect()
}

fn combine(changes: &[(FileChange, String)]) -> Option<FileChange> {
    match changes {
        [] => None,
        [(only, _)] => Some(only.clone()),
        [(first, _), ..] => {
            let mut diff = String::with_capacity(changes.iter().map(|(change, _)| change.diff.len() + 1).sum());
            for (index, (change, _)) in changes.iter().enumerate() {
                if index > 0 {
                    diff.push('\n');
                }
                diff.push_str(&change.diff);
            }
            Some(FileChange {
                path: format!("{} +{}", first.path, changes.len() - 1),
                additions: changes.iter().map(|(change, _)| change.additions).sum(),
                deletions: changes.iter().map(|(change, _)| change.deletions).sum(),
                diff,
            })
        }
    }
}

fn count_lines(diff: &str) -> (u32, u32) {
    let mut additions = 0u32;
    let mut deletions = 0u32;
    for line in diff.lines() {
        if line.starts_with('+') && !line.starts_with("+++") {
            additions = additions.saturating_add(1);
        } else if line.starts_with('-') && !line.starts_with("---") {
            deletions = deletions.saturating_add(1);
        }
    }
    (additions, deletions)
}

fn truncate(text: &str, limit: usize) -> String {
    if text.chars().count() <= limit {
        return text.to_string();
    }
    let mut cut: String = text.chars().take(limit).collect();
    cut.push('…');
    cut
}

fn custom_level(custom: &eukhe_types::session::CustomMessage) -> NoticeLevel {
    if custom.custom_type == "kernel_unavailable" {
        NoticeLevel::Warning
    } else {
        NoticeLevel::Info
    }
}

pub(crate) fn ended_in_error(messages: &[AgentMessage]) -> bool {
    messages
        .iter()
        .rev()
        .find_map(|message| match message {
            AgentMessage::Assistant(assistant) => Some(matches!(assistant.stop_reason, StopReason::Error)),
            AgentMessage::User(_) => Some(false),
            AgentMessage::ToolResult(_)
            | AgentMessage::BashExecution(_)
            | AgentMessage::Custom(_)
            | AgentMessage::BranchSummary(_)
            | AgentMessage::CompactionSummary(_) => None,
        })
        .unwrap_or(false)
}

fn ordered_for_display(messages: &[AgentMessage]) -> Vec<&AgentMessage> {
    let mut ordered: Vec<&AgentMessage> = messages.iter().collect();
    let Some(position) = ordered.iter().position(|message| matches!(message, AgentMessage::CompactionSummary(_)))
    else {
        return ordered;
    };
    let summary = ordered.remove(position);
    let target = match summary {
        AgentMessage::CompactionSummary(compaction) => compaction.retained_message_count.map_or_else(
            || ordered.iter().filter(|message| timestamp(message) < compaction.timestamp).count(),
            |count| usize::try_from(count).unwrap_or(usize::MAX),
        ),
        AgentMessage::User(_)
        | AgentMessage::Assistant(_)
        | AgentMessage::ToolResult(_)
        | AgentMessage::BashExecution(_)
        | AgentMessage::Custom(_)
        | AgentMessage::BranchSummary(_) => 0,
    };
    ordered.insert(target.min(ordered.len()), summary);
    ordered
}

fn timestamp(message: &AgentMessage) -> u64 {
    match message {
        AgentMessage::User(user) => user.timestamp,
        AgentMessage::Assistant(assistant) => assistant.timestamp,
        AgentMessage::ToolResult(result) => result.timestamp,
        AgentMessage::BashExecution(bash) => bash.timestamp,
        AgentMessage::Custom(custom) => custom.timestamp,
        AgentMessage::BranchSummary(summary) => summary.timestamp,
        AgentMessage::CompactionSummary(summary) => summary.timestamp,
    }
}

fn assistant_parts(assistant: &AssistantMessage) -> AssistantParts<'_> {
    let mut blocks = Vec::new();
    let mut calls = Vec::new();
    for block in &assistant.content {
        match block {
            AssistantContentBlock::Text(text) if !text.text.trim().is_empty() => {
                blocks.push(Block::Text { text: text.text.to_string() });
            }
            AssistantContentBlock::Thinking(thinking) if !thinking.thinking.trim().is_empty() => {
                blocks.push(Block::Thinking { text: thinking.thinking.to_string() });
            }
            AssistantContentBlock::ToolCall(call) => calls.push(call),
            AssistantContentBlock::Text(_) | AssistantContentBlock::Thinking(_) => {}
        }
    }
    let error = match assistant.stop_reason {
        StopReason::Aborted => Some(assistant.error_message.clone().unwrap_or_else(|| ABORTED.to_string())),
        StopReason::Error if calls.is_empty() => {
            Some(format!("Error: {}", assistant.error_message.as_deref().unwrap_or("Unknown error")))
        }
        StopReason::Error | StopReason::Stop | StopReason::Length | StopReason::ToolUse => None,
    };
    AssistantParts { blocks, calls, error }
}

fn user_thumbnails(content: &UserContent) -> Vec<ImageThumbnail> {
    match content {
        UserContent::Text(_) => Vec::new(),
        UserContent::Blocks(blocks) => blocks
            .iter()
            .filter_map(|block| match block {
                UserContentBlock::Image(image) => images::thumbnail(&image.mime_type, &image.data),
                UserContentBlock::Text(_) | UserContentBlock::Raw(_) => None,
            })
            .collect(),
    }
}

pub(crate) fn user_parts(content: &UserContent) -> (String, u32) {
    match content {
        UserContent::Text(text) => (text.clone(), 0),
        UserContent::Blocks(blocks) => {
            let images = blocks.iter().filter(|block| matches!(block, UserContentBlock::Image(_))).count();
            (output_text(blocks), u32::try_from(images).unwrap_or(u32::MAX))
        }
    }
}

fn output_text(content: &[UserContentBlock]) -> String {
    let mut out = String::new();
    let mut texts = content.iter().filter_map(|block| match block {
        UserContentBlock::Text(text) => Some(&*text.text),
        UserContentBlock::Image(_) | UserContentBlock::Raw(_) => None,
    });
    if let Some(first) = texts.next() {
        out.push_str(first);
        for text in texts {
            out.push('\n');
            out.push_str(text);
        }
    }
    out
}

pub(crate) fn tool_image(image: &ImageContent) -> ToolImage {
    if image.data.is_empty() {
        return ToolImage::NotLoaded;
    }
    images::thumbnail(&image.mime_type, &image.data)
        .map_or(ToolImage::Unreadable, |thumbnail| ToolImage::Shown { thumbnail })
}

fn tool_images(content: &[UserContentBlock]) -> Vec<ToolImage> {
    content
        .iter()
        .filter_map(|block| match block {
            UserContentBlock::Image(image) => Some(tool_image(image)),
            UserContentBlock::Text(_) | UserContentBlock::Raw(_) => None,
        })
        .collect()
}

fn arguments_text(arguments: &impl Serialize) -> String {
    serde_json::to_string_pretty(arguments).unwrap_or_default()
}

fn answered_at(assistant: &AssistantMessage) -> i64 {
    let elapsed = assistant.timing.and_then(|timing| timing.last_token_ms).unwrap_or(0);
    millis(assistant.timestamp.saturating_add(elapsed))
}

fn call_of(effect: &RanEffect) -> &str {
    effect
        .key
        .strip_prefix(&*effect.session_id)
        .and_then(|rest| rest.strip_prefix(':'))
        .and_then(|rest| rest.rsplit_once(':'))
        .map_or("", |(call, _)| call)
}

fn settled_at(effect: &UnknownEffect) -> Option<i64> {
    let since = std::time::Duration::try_from_secs_f64(effect.at / 1000.0).ok()?;
    i64::try_from(since.as_millis()).ok()
}

fn millis(timestamp: u64) -> i64 {
    i64::try_from(timestamp).unwrap_or(i64::MAX)
}

fn to_u64(index: usize) -> u64 {
    u64::try_from(index).unwrap_or(u64::MAX)
}
