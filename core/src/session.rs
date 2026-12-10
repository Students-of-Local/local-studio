use std::borrow::Cow;

use eukhe_types::ai::CatalogModel;
use eukhe_types::daemon::{SessionActionSnapshot, SessionEvent};
use serde::de::IgnoredAny;
use serde::{Deserialize, Deserializer, Serialize};

use crate::model::{ComputerAccess, ContextUsage, ModelOption, ModelRef, QueuedMessage, ThreadInfo};

#[derive(Default, Deserialize)]
#[serde(untagged)]
pub(crate) enum Text<'a> {
    Str(#[serde(borrow)] Cow<'a, str>),
    Other(IgnoredAny),
    #[default]
    #[serde(skip)]
    Absent,
}

impl Text<'_> {
    pub(crate) fn get(&self) -> Option<&str> {
        match self {
            Self::Str(text) => Some(text),
            Self::Other(_) | Self::Absent => None,
        }
    }

    pub(crate) fn filled(&self) -> Option<&str> {
        self.get().filter(|text| !text.is_empty())
    }

    pub(crate) fn trimmed(&self) -> Option<&str> {
        self.get().map(str::trim).filter(|text| !text.is_empty())
    }

    pub(crate) fn present(&self) -> bool {
        !matches!(self, Self::Absent)
    }
}

#[derive(Default, Deserialize)]
#[serde(untagged)]
pub(crate) enum Loose<T> {
    Is(T),
    Other(IgnoredAny),
    #[default]
    #[serde(skip)]
    Absent,
}

impl<T> Loose<T> {
    pub(crate) fn get(&self) -> Option<&T> {
        match self {
            Self::Is(value) => Some(value),
            Self::Other(_) | Self::Absent => None,
        }
    }

    fn present(&self) -> bool {
        !matches!(self, Self::Absent)
    }

    pub(crate) fn into_value(self) -> Option<T> {
        match self {
            Self::Is(value) => Some(value),
            Self::Other(_) | Self::Absent => None,
        }
    }
}

impl<T: Copy> Loose<T> {
    pub(crate) fn value(&self) -> Option<T> {
        self.get().copied()
    }
}

#[derive(Default, Deserialize)]
#[serde(untagged)]
pub(crate) enum WireModel<'a> {
    Full {
        #[serde(borrow)]
        provider: Cow<'a, str>,
        #[serde(borrow, default)]
        id: Text<'a>,
        #[serde(borrow, default, rename = "modelId")]
        model_id: Text<'a>,
        #[serde(borrow, default)]
        name: Text<'a>,
        #[serde(default)]
        reasoning: Loose<bool>,
    },
    Id(#[serde(borrow)] Cow<'a, str>),
    Other(IgnoredAny),
    #[default]
    #[serde(skip)]
    Absent,
}

impl WireModel<'_> {
    pub(crate) fn model_ref(&self) -> Option<ModelRef> {
        match self {
            Self::Full { provider, id, model_id, name, reasoning } => Some(ModelRef {
                provider: provider.as_ref().to_owned(),
                id: if id.present() { id.get() } else { model_id.get() }?.to_owned(),
                name: name.get().map(str::to_owned),
                reasoning: reasoning.value().unwrap_or(false),
            }),
            Self::Id(id) => {
                Some(ModelRef { provider: String::new(), id: id.as_ref().to_owned(), name: None, reasoning: false })
            }
            Self::Other(_) | Self::Absent => None,
        }
    }

    fn present(&self) -> bool {
        !matches!(self, Self::Absent)
    }
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(crate) struct LiveState {
    pub(crate) session_id: String,
    pub(crate) session_file: Option<String>,
    pub(crate) name: Option<String>,
    pub(crate) cwd: String,
    pub(crate) model: Option<ModelRef>,
    pub(crate) thinking_level: String,
    pub(crate) thinking_levels: Vec<String>,
    pub(crate) busy: bool,
    pub(crate) compacting: bool,
    pub(crate) retry_attempt: u32,
    pub(crate) context: Option<ContextUsage>,
    pub(crate) queue: Queue,
    pub(crate) service_tier: Option<String>,
    pub(crate) service_tiers: Vec<String>,
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(crate) struct Queue {
    pub(crate) steering: Vec<String>,
    pub(crate) follow_ups: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum Lane {
    Steering,
    FollowUp,
}

impl Lane {
    fn name(self) -> &'static str {
        match self {
            Self::Steering => "steering",
            Self::FollowUp => "followUp",
        }
    }

    fn parse(name: &str) -> Option<Self> {
        [Self::Steering, Self::FollowUp].into_iter().find(|lane| lane.name() == name)
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Context {
    tokens: u64,
    context_window: u64,
}

impl From<&Context> for ContextUsage {
    fn from(context: &Context) -> Self {
        Self { tokens: context.tokens, window: context.context_window }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct State<'a> {
    #[serde(borrow, default)]
    session_id: Text<'a>,
    #[serde(borrow, default)]
    session_file: Text<'a>,
    #[serde(borrow, default)]
    session_name: Text<'a>,
    #[serde(borrow, default)]
    cwd: Text<'a>,
    #[serde(borrow, default)]
    model: WireModel<'a>,
    #[serde(borrow, default)]
    thinking_level: Text<'a>,
    #[serde(borrow, default)]
    available_thinking_levels: Loose<Vec<Text<'a>>>,
    #[serde(default)]
    is_streaming: Loose<bool>,
    #[serde(default)]
    is_compacting: Loose<bool>,
    #[serde(default)]
    retry_attempt: Loose<u64>,
    #[serde(default)]
    session_actions: Loose<SessionActionSnapshot>,
    #[serde(default)]
    context_usage: Loose<Context>,
    #[serde(borrow, default)]
    service_tier: Text<'a>,
    #[serde(borrow, default)]
    available_service_tiers: Loose<Vec<Text<'a>>>,
}

fn texts(list: &[Text<'_>]) -> Vec<String> {
    list.iter().filter_map(Text::get).map(str::to_owned).collect()
}

impl Queue {
    fn from_snapshot(actions: &SessionActionSnapshot) -> Self {
        Self {
            steering: actions.steering.iter().map(|item| item.text.clone()).collect(),
            follow_ups: actions.follow_ups.iter().map(|item| item.text.clone()).collect(),
        }
    }

    pub(crate) fn len(&self) -> u32 {
        u32::try_from(self.steering.len() + self.follow_ups.len()).unwrap_or(u32::MAX)
    }

    pub(crate) fn messages(&self, sending: &[String]) -> Vec<QueuedMessage> {
        let mut messages = Vec::with_capacity(self.steering.len() + self.follow_ups.len());
        for (lane, texts) in [(Lane::Steering, &self.steering), (Lane::FollowUp, &self.follow_ups)] {
            messages.extend(texts.iter().enumerate().map(|(index, text)| {
                let id = format!("{}:{index}", lane.name());
                QueuedMessage {
                    sending: sending.contains(&id),
                    id,
                    text: text.clone(),
                    steering: lane == Lane::Steering,
                }
            }));
        }
        messages
    }

    pub(crate) fn find(&self, id: &str) -> Option<(Lane, u64, &str)> {
        let (lane, index) = id.split_once(':')?;
        let index: usize = index.parse().ok()?;
        let lane = Lane::parse(lane)?;
        let texts = match lane {
            Lane::Steering => &self.steering,
            Lane::FollowUp => &self.follow_ups,
        };
        Some((lane, u64::try_from(index).ok()?, texts.get(index)?.as_str()))
    }
}

impl LiveState {
    pub(crate) fn merge<'a>(&mut self, state: impl Deserializer<'a>) {
        let Ok(state) = State::deserialize(state) else { return };
        if let Some(value) = state.session_id.get() {
            value.clone_into(&mut self.session_id);
        }
        if let Some(value) = state.session_file.get() {
            self.session_file = Some(value.to_owned());
        }
        if state.session_name.present() {
            self.name = state.session_name.get().filter(|name| !name.trim().is_empty()).map(str::to_owned);
        }
        if let Some(value) = state.cwd.get() {
            value.clone_into(&mut self.cwd);
        }
        if state.model.present() {
            self.model = state.model.model_ref();
        }
        if let Some(value) = state.thinking_level.get() {
            value.clone_into(&mut self.thinking_level);
        }
        if let Some(levels) = state.available_thinking_levels.get() {
            self.thinking_levels = texts(levels);
        }
        if let Some(value) = state.is_streaming.value() {
            self.busy = value;
        }
        if let Some(value) = state.is_compacting.value() {
            self.compacting = value;
        }
        if let Some(value) = state.retry_attempt.value() {
            self.retry_attempt = u32::try_from(value).unwrap_or(u32::MAX);
        }
        if let Some(actions) = state.session_actions.get() {
            self.queue = Queue::from_snapshot(actions);
        }
        if state.context_usage.present() {
            self.context = state.context_usage.get().map(ContextUsage::from);
        }
        if state.service_tier.present() {
            self.service_tier = state.service_tier.filled().map(str::to_owned);
        }
        if let Some(tiers) = state.available_service_tiers.get() {
            self.service_tiers = texts(tiers);
        }
    }

    pub(crate) fn apply(&mut self, event: &SessionEvent) -> bool {
        match event {
            SessionEvent::AgentStart => replace(&mut self.busy, true),
            SessionEvent::AgentEnd { .. } => replace(&mut self.busy, false),
            SessionEvent::CompactionStart { .. } => replace(&mut self.compacting, true),
            SessionEvent::CompactionEnd { .. } => replace(&mut self.compacting, false),
            SessionEvent::SessionInfoChanged { name } => {
                replace(&mut self.name, name.clone().filter(|name| !name.trim().is_empty()))
            }
            SessionEvent::SessionActionUpdate { actions } => replace(&mut self.queue, Queue::from_snapshot(actions)),
            SessionEvent::AutoRetryStart { attempt, .. } => {
                replace(&mut self.retry_attempt, u32::try_from(*attempt).unwrap_or(u32::MAX))
            }
            SessionEvent::AutoRetryEnd { .. } => replace(&mut self.retry_attempt, 0),
            SessionEvent::ServiceTierChanged { service_tier } => {
                replace(&mut self.service_tier, Some(service_tier.as_str().to_owned()))
            }
            SessionEvent::TurnStart
            | SessionEvent::TurnEnd { .. }
            | SessionEvent::PromptProgress { .. }
            | SessionEvent::MessageStart { .. }
            | SessionEvent::MessageUpdate { .. }
            | SessionEvent::MessageEnd { .. }
            | SessionEvent::ToolExecutionStart { .. }
            | SessionEvent::ToolExecutionUpdate { .. }
            | SessionEvent::ToolExecutionEnd { .. }
            | SessionEvent::CompactionSummaryDelta { .. }
            | SessionEvent::MemoryUpdate { .. }
            | SessionEvent::BashStart { .. }
            | SessionEvent::BashOutput { .. }
            | SessionEvent::BashEnd { .. }
            | SessionEvent::RefineComplete { .. }
            | SessionEvent::RefineFailed { .. }
            | SessionEvent::UnknownEffectsUpdate { .. }
            | SessionEvent::RanEffectsUpdate { .. }
            | SessionEvent::RunReport { .. }
            | SessionEvent::PlanUsage { .. }
            | SessionEvent::CheckUpdate { .. }
            | SessionEvent::LoopUpdate { .. }
            | SessionEvent::BudgetUpdate { .. }
            | SessionEvent::AcceptanceUpdate { .. }
            | SessionEvent::PythonSentAgentMessage { .. } => false,
        }
    }

    pub(crate) fn info(&self, thread: &str, title: String) -> ThreadInfo {
        ThreadInfo {
            thread: thread.to_owned(),
            project: None,
            title,
            cwd: self.cwd.clone(),
            model: self.model.clone(),
            thinking_level: self.thinking_level.clone(),
            thinking_levels: self.thinking_levels.clone(),
            busy: self.busy,
            run_started_at: None,
            compacting: self.compacting,
            retry_attempt: self.retry_attempt,
            queued: self.queue.len(),
            context: self.context,
            branch: None,
            worktree: None,
            service_tier: self.service_tier.clone(),
            service_tiers: self.service_tiers.clone(),
            computer: ComputerAccess::Unknown,
        }
    }
}

pub(crate) fn context_usage<'a>(value: impl Deserializer<'a>) -> Option<ContextUsage> {
    Context::deserialize(value).ok().as_ref().map(ContextUsage::from)
}

pub(crate) fn model_options<'a>(
    data: impl Deserializer<'a, Error = serde_json::Error>,
) -> anyhow::Result<(Vec<ModelOption>, Vec<String>)> {
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Catalog {
        models: Vec<CatalogModel>,
        #[serde(default)]
        configured_providers: Vec<String>,
        #[serde(default)]
        models_json_errors: Vec<String>,
    }
    let catalog = Catalog::deserialize(data)?;
    let options = catalog
        .models
        .into_iter()
        .map(|entry| ModelOption {
            configured: catalog.configured_providers.contains(&entry.model.provider),
            thinking_levels: entry.thinking_levels.iter().map(|level| level.wire_name().to_owned()).collect(),
            context_window: entry.model.context_window,
            reasoning: entry.model.reasoning,
            provider: entry.model.provider,
            id: entry.model.id.to_string(),
            name: entry.model.name.to_string(),
            service_tiers: entry.service_tiers.iter().map(|tier| tier.as_str().to_owned()).collect(),
        })
        .collect();
    Ok((options, catalog.models_json_errors))
}

pub(crate) fn model_ref<'a>(value: impl Deserializer<'a>) -> Option<ModelRef> {
    WireModel::deserialize(value).ok()?.model_ref()
}

fn replace<T: PartialEq>(slot: &mut T, value: T) -> bool {
    if *slot == value {
        return false;
    }
    *slot = value;
    true
}
