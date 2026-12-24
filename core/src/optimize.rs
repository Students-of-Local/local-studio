use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::model::ModelKey;
use crate::workspace::model::{LocalController, LocalEndpoint, LocalEngineState};

pub(crate) const SKILL: &str = "inference-optimisation";
pub(crate) const BEST: &str = "best-config.json";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "ffi", derive(uniffi::Enum))]
pub enum OptimizeGoal {
    SingleUserDecode,
    ConcurrentDecode,
    Prefill,
    Startup,
}

impl OptimizeGoal {
    const fn text(self) -> &'static str {
        match self {
            Self::SingleUserDecode => "single-user decode tok/s",
            Self::ConcurrentDecode => "concurrent decode tok/s",
            Self::Prefill => "prefill tok/s",
            Self::Startup => "startup time and time to first token",
        }
    }

    const fn concurrency(self) -> u32 {
        match self {
            Self::ConcurrentDecode => 8,
            Self::SingleUserDecode | Self::Prefill | Self::Startup => 1,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "ffi", derive(uniffi::Record))]
pub struct OptimizeTarget {
    pub controller: String,
    pub port: u16,
    pub driver: Option<ModelKey>,
    pub goal: OptimizeGoal,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "ffi", derive(uniffi::Enum))]
pub enum OptimizerAvailability {
    Ready,
    NotBundled,
    RemoteEngine,
    NotLoaded,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "ffi", derive(uniffi::Enum))]
pub enum OptimizeOutcome {
    Measured { best_config: String },
    NoResult,
    Failed { message: String },
}

#[cfg_attr(feature = "ffi", uniffi::export)]
#[must_use]
pub fn optimizer_availability(
    bundled: bool,
    local_controller: bool,
    state: LocalEngineState,
    has_model: bool,
) -> OptimizerAvailability {
    if !bundled {
        OptimizerAvailability::NotBundled
    } else if !local_controller {
        OptimizerAvailability::RemoteEngine
    } else if !matches!(state, LocalEngineState::Loaded) || !has_model {
        OptimizerAvailability::NotLoaded
    } else {
        OptimizerAvailability::Ready
    }
}

pub(crate) fn availability(
    bundled: bool,
    controller: &LocalController,
    endpoint: &LocalEndpoint,
) -> OptimizerAvailability {
    optimizer_availability(bundled, controller.local, endpoint.state, !endpoint.models.is_empty())
}

fn base_url(address: &str) -> Result<String, String> {
    match address.split_once("://") {
        None => Ok(format!("http://{address}")),
        Some((scheme, rest)) if scheme.eq_ignore_ascii_case("http") => Ok(format!("http://{rest}")),
        Some((scheme, rest)) if scheme.eq_ignore_ascii_case("https") => Ok(format!("https://{rest}")),
        Some((scheme, _)) => Err(format!("The endpoint address {address} is not http ({scheme}).")),
    }
}

#[derive(Serialize)]
pub(crate) struct BenchConfig<'a> {
    name: &'a str,
    base_url: String,
    model: &'a str,
    concurrency: u32,
    prefill_lengths: [u32; 2],
}

impl<'a> BenchConfig<'a> {
    pub(crate) fn new(
        name: &'a str,
        endpoint: &LocalEndpoint,
        model: &'a str,
        goal: OptimizeGoal,
    ) -> Result<Self, String> {
        let base_url = base_url(&endpoint.address)?;
        Ok(Self { name, base_url, model, concurrency: goal.concurrency(), prefill_lengths: [4096, 16384] })
    }
}

pub(crate) fn brief(config: &BenchConfig<'_>, goal: OptimizeGoal) -> String {
    format!(
        "${SKILL}\n\nMeasure the model server at {} (model `{}`) for {}, using the skill's existing-server \
         mode with `config.json` in the current folder. Rules for this run, which override the skill:\n\
         - Measure only: start, stop or relaunch no server, container or engine.\n\
         - Never propose or use --enforce-eager, --disable-cuda-graph or any output cap (max tokens), and \
         skip the graph-vs-eager check.\n\
         - Publish nothing.\n\
         Write the best configuration you measured to `{BEST}` in the current folder.",
        config.base_url,
        config.model,
        goal.text()
    )
}

#[derive(Deserialize)]
struct Anything(serde::de::IgnoredAny);

pub(crate) fn outcome(dir: &Path) -> OptimizeOutcome {
    match std::fs::read_to_string(dir.join(BEST)) {
        Ok(text) => match serde_json::from_str::<Anything>(&text) {
            Ok(_) => OptimizeOutcome::Measured { best_config: text },
            Err(error) => OptimizeOutcome::Failed { message: format!("{BEST} is not JSON: {error}") },
        },
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => OptimizeOutcome::NoResult,
        Err(error) => OptimizeOutcome::Failed { message: format!("read {BEST}: {error}") },
    }
}
