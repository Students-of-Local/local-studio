pub(crate) mod dashboard;
mod engines;
mod status;

use std::borrow::Cow;
use std::collections::{BTreeMap, HashMap};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use reqwest::{Method, StatusCode, Url};
use serde::de::{DeserializeOwned, IgnoredAny};
use serde::{Deserialize, Serialize};
use tokio::task::JoinSet;

use super::model::{
    LocalAction, LocalController, LocalDownload, LocalEndpoint, LocalEngineState, LocalGpu, LocalHardware, LocalJob,
    LocalMachineStatus, LocalModelUsage, LocalRecipe, LocalRecord, LocalRegistry, LocalRegistryMatch, LocalShare,
    LocalSnapshot, LocalTailnet, LocalUsage, RegistryModel, RegistryVariant, Settings, TailnetDevice, UsageDay,
};
use super::process;
use super::time::{day_key, monday_of, now_ms, parse_rfc3339_ms, DAY_MS};
use super::wire::{Entries, Field, Lax};
use crate::session::Loose;

const DEFAULT_URL: &str = "http://127.0.0.1:18091";
const HEALTH_TIMEOUT: Duration = Duration::from_secs(2);
const READ_TIMEOUT: Duration = Duration::from_secs(30);
const PEER_TIMEOUT: Duration = Duration::from_secs(10);
const SILENT_LIMIT_MS: i64 = 60_000;
const FORGET_MS: i64 = 10 * 60_000;
const ACTION_TIMEOUT: Duration = Duration::from_secs(180);
const START_TIMEOUT: Duration = Duration::from_secs(30);
const STOP_GRACE: Duration = Duration::from_secs(3);

fn texts(list: &Lax<Vec<Loose<String>>>) -> Vec<String> {
    list.0.iter().filter_map(Loose::get).cloned().collect()
}

fn small(value: &Lax<u64>) -> u32 {
    u32::try_from(value.0).unwrap_or(u32::MAX)
}

fn port_of(value: &Lax<u64>) -> u16 {
    u16::try_from(value.0).unwrap_or(0)
}

fn whole(value: &Loose<u64>) -> Option<u32> {
    value.value().and_then(|value| u32::try_from(value).ok())
}

fn time_of(value: &Loose<String>) -> Option<i64> {
    value.get().and_then(|text| parse_rfc3339_ms(text))
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct Snapshot {
    #[serde(default)]
    controllers: Lax<Vec<Lax<Link>>>,
    #[serde(default)]
    usage: Lax<Vec<Lax<UsageRow>>>,
    #[serde(default)]
    generated_at: Loose<String>,
    #[serde(default)]
    auto: Loose<String>,
    #[serde(default)]
    hardware: Field<WireHardware>,
    #[serde(default)]
    endpoints: Lax<Vec<Lax<WireEndpoint>>>,
    #[serde(default)]
    jobs: Lax<Vec<Lax<WireJob>>>,
    #[serde(default)]
    controller: Loose<ControllerInfo>,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct Link {
    #[serde(default)]
    url: Lax<String>,
    #[serde(default)]
    id: Loose<String>,
    #[serde(default, rename = "self")]
    local: Lax<bool>,
    #[serde(default)]
    name: Loose<String>,
    #[serde(default)]
    reachable: Lax<bool>,
    #[serde(default)]
    error: Loose<String>,
    #[serde(default)]
    usage: Lax<Vec<Lax<UsageRow>>>,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct UsageRow {
    #[serde(default)]
    model: Lax<String>,
    #[serde(default)]
    requests: Lax<u64>,
    #[serde(default)]
    measured_requests: Lax<u64>,
    #[serde(default)]
    tokens: Lax<BTreeMap<String, Lax<u64>>>,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct WireHardware {
    #[serde(default)]
    gpus: Lax<Vec<Lax<WireGpu>>>,
    #[serde(default)]
    cpus: Lax<u64>,
    #[serde(default)]
    mem_total_bytes: Lax<u64>,
    #[serde(default)]
    mem_free_bytes: Lax<u64>,
}

#[derive(Deserialize, Default)]
struct WireGpu {
    #[serde(default)]
    index: Lax<u64>,
    #[serde(default)]
    name: Lax<String>,
    #[serde(default)]
    card: Loose<String>,
    #[serde(default, rename = "memoryUsedMiB")]
    memory_used_mib: Lax<u64>,
    #[serde(default, rename = "memoryTotalMiB")]
    memory_total_mib: Lax<u64>,
    #[serde(default)]
    busy: Lax<bool>,
}

#[derive(Deserialize, Clone, Copy)]
#[serde(rename_all = "snake_case")]
enum WireState {
    Loaded,
    Empty,
    Unreachable,
    #[serde(other)]
    Other,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct WireEndpoint {
    #[serde(default)]
    id: Lax<String>,
    #[serde(default)]
    controller_id: Lax<String>,
    #[serde(default)]
    port: Lax<u64>,
    #[serde(default)]
    pid: Loose<u64>,
    #[serde(default)]
    models: Lax<Vec<Loose<String>>>,
    #[serde(default)]
    state: Loose<WireState>,
    #[serde(default)]
    live: Lax<bool>,
    #[serde(default)]
    failures: Lax<u64>,
    #[serde(default)]
    error: Loose<String>,
    #[serde(default)]
    last_seen_at: Loose<String>,
    #[serde(default)]
    latency_ms: Loose<u64>,
    #[serde(default)]
    job_id: Loose<String>,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct WireJob {
    #[serde(default)]
    id: Lax<String>,
    #[serde(default)]
    recipe_id: Lax<String>,
    #[serde(default)]
    port: Lax<u64>,
    #[serde(default)]
    phase: Lax<String>,
    #[serde(default)]
    progress: Loose<f64>,
    #[serde(default)]
    message: Loose<String>,
}

#[derive(Deserialize, Default)]
struct ControllerInfo {
    #[serde(default)]
    version: Loose<String>,
}

#[derive(Deserialize, Default)]
struct Recipes {
    #[serde(default)]
    recipes: Lax<Vec<Lax<WireRecipe>>>,
}

#[derive(Deserialize, Default)]
struct WireRecipe {
    #[serde(default)]
    id: Lax<String>,
    #[serde(default)]
    model: Lax<String>,
    #[serde(default)]
    card: Lax<String>,
    #[serde(default)]
    cards: Lax<u64>,
    #[serde(default)]
    engine: Lax<String>,
    #[serde(default)]
    ctx: Lax<u64>,
    #[serde(default)]
    tps: Loose<f64>,
    #[serde(default)]
    fits: Lax<bool>,
    #[serde(default)]
    blocked: Loose<String>,
}

#[derive(Deserialize, Default)]
struct Registry {
    #[serde(default)]
    commit: Loose<String>,
    #[serde(default)]
    error: Loose<String>,
    #[serde(default)]
    matches: Lax<Vec<Lax<RegistryHit>>>,
    #[serde(default)]
    total: Lax<u64>,
    #[serde(default)]
    models: Lax<Vec<Lax<WireRegistryModel>>>,
    #[serde(default)]
    downloads: Lax<Entries<Lax<String>>>,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct RegistryHit {
    #[serde(default)]
    name: Lax<String>,
    #[serde(default)]
    memory_gb: Loose<f64>,
    #[serde(default)]
    count: Lax<u64>,
    #[serde(default)]
    hardware_id: Loose<String>,
    #[serde(default)]
    hardware_name: Loose<String>,
}

#[derive(Deserialize, Default)]
struct WireRegistryModel {
    #[serde(default)]
    repo: Lax<String>,
    #[serde(default)]
    variants: Lax<Vec<Lax<WireVariant>>>,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct WireVariant {
    #[serde(default)]
    id: Lax<String>,
    #[serde(default)]
    status: Lax<String>,
    #[serde(default)]
    engine: Lax<String>,
    #[serde(default)]
    hardware_id: Lax<String>,
    #[serde(default)]
    hardware_count: Lax<u64>,
    #[serde(default)]
    format: Loose<String>,
    #[serde(default)]
    precision: Loose<String>,
    #[serde(default)]
    size_gb: Loose<f64>,
    #[serde(default)]
    launch_kind: Lax<String>,
    #[serde(default)]
    evidence: Lax<bool>,
    #[serde(default)]
    recommended: Lax<bool>,
    #[serde(default)]
    fits: Lax<bool>,
}

#[derive(Deserialize, Default)]
struct Tailnet {
    #[serde(default)]
    available: Lax<bool>,
    #[serde(default)]
    devices: Lax<Vec<Lax<WireDevice>>>,
}

#[derive(Deserialize, Default)]
struct WireDevice {
    #[serde(default)]
    name: Lax<String>,
    #[serde(default)]
    ip: Lax<String>,
    #[serde(default)]
    os: Lax<String>,
    #[serde(default)]
    controller: Loose<DeviceController>,
    #[serde(default)]
    linked: Lax<bool>,
}

#[derive(Deserialize)]
struct DeviceController {
    #[serde(default)]
    url: Loose<String>,
    #[serde(default)]
    name: Loose<String>,
}

#[expect(
    clippy::disallowed_types,
    reason = "a record's recipe, model and hardware are shown as the JSON the controller sent"
)]
type Shown = serde_json::Value;

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct Record {
    #[serde(default)]
    command: Loose<String>,
    #[serde(default)]
    weights: Loose<Weights>,
    #[serde(default)]
    recipe: Loose<Shown>,
    #[serde(default)]
    model_instance: Loose<Shown>,
    #[serde(default)]
    model: Loose<Shown>,
    #[serde(default)]
    hardware: Loose<Shown>,
}

#[derive(Deserialize)]
struct Weights {
    #[serde(default)]
    repo: Loose<String>,
    #[serde(default)]
    revision: Loose<String>,
    #[serde(default)]
    include: Loose<String>,
}

#[derive(Deserialize, Default)]
struct Share {
    #[serde(default)]
    target: Lax<String>,
    #[serde(default)]
    branch: Lax<String>,
    #[serde(default)]
    title: Lax<String>,
    #[serde(default)]
    body: Lax<String>,
    #[serde(default)]
    files: Lax<Vec<Lax<SharedFile>>>,
    #[serde(default)]
    reused: Lax<Vec<Loose<String>>>,
    #[serde(default)]
    redactions: Lax<Vec<Loose<String>>>,
    #[serde(default)]
    issues: Lax<Vec<Loose<String>>>,
    #[serde(default)]
    blockers: Lax<Vec<Loose<String>>>,
}

#[derive(Deserialize, Default)]
struct SharedFile {
    #[serde(default)]
    path: Lax<String>,
}

#[derive(Deserialize, Default)]
struct Shared {
    #[serde(default)]
    url: Loose<String>,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct ControllerConfig {
    #[serde(default)]
    fleet_key: Loose<String>,
}

#[derive(Deserialize, Default)]
struct Failure {
    #[serde(default)]
    error: Loose<FailureDetail>,
}

#[derive(Deserialize)]
struct FailureDetail {
    #[serde(default)]
    message: Loose<String>,
}

#[derive(Serialize)]
#[serde(untagged)]
enum Body<'a> {
    Deploy {
        ip: &'a str,
        name: &'a str,
    },
    Connect {
        url: &'a str,
    },
    Disconnect {
        url: &'a str,
        remove: bool,
    },
    Rename {
        name: &'a str,
    },
    Run {
        replace: bool,
    },
    Empty {},
    Download {
        #[serde(rename = "recipeId")]
        recipe_id: &'a str,
    },
    Share {
        port: u16,
        confirm: bool,
    },
}

#[derive(Default)]
struct Cached {
    registry: Option<LocalRegistry>,
    tailnet: Option<LocalTailnet>,
    record: Option<LocalRecord>,
    share: Option<LocalShare>,
}

pub(crate) struct Local {
    client: reqwest::Client,
    data_root: PathBuf,
    agent_dir: Option<PathBuf>,
    cached: tokio::sync::Mutex<Cached>,
    spawned: Mutex<Option<Child>>,
    controller_main: Option<PathBuf>,
    remembered: Mutex<HashMap<String, (i64, Arc<Snapshot>)>>,
    engines: engines::Engines,
}

type Fetched = (Result<Arc<Snapshot>, String>, Option<Recipes>);

enum Memory {
    Fresh,
    Silent { at: i64, error: String },
    Gone,
}

#[derive(Clone)]
struct Endpoint {
    base: Url,
    key: Option<Arc<str>>,
}

fn ratio(part: u64, whole: u64) -> f64 {
    if whole == 0 {
        return 0.0;
    }
    let scaled = part.saturating_mul(10_000) / whole;
    f64::from(u32::try_from(scaled).unwrap_or(u32::MAX)) / 100.0
}

fn pretty(value: &Loose<Shown>) -> String {
    value.get().and_then(|value| serde_json::to_string_pretty(value).ok()).unwrap_or_default()
}

fn host_of(url: &str) -> String {
    Url::parse(url).ok().and_then(|url| url.host_str().map(str::to_string)).unwrap_or_else(|| url.to_string())
}

fn normalize(url: &str) -> &str {
    url.trim().trim_end_matches('/')
}

fn tokens_of(usage: &[Lax<UsageRow>], since: &str, until: &str) -> u64 {
    usage
        .iter()
        .flat_map(|row| row.0.tokens.0.iter())
        .filter(|(day, _)| day.as_str() >= since && day.as_str() <= until)
        .map(|(_, count)| count.0)
        .sum()
}

fn hardware(value: &WireHardware) -> LocalHardware {
    let gpus: Vec<LocalGpu> = value
        .gpus
        .0
        .iter()
        .map(|gpu| LocalGpu {
            index: small(&gpu.0.index),
            name: gpu.0.name.0.clone(),
            card: gpu.0.card.get().cloned(),
            memory_used_mib: gpu.0.memory_used_mib.0,
            memory_total_mib: gpu.0.memory_total_mib.0,
            busy: gpu.0.busy.0,
        })
        .collect();
    let cpus = small(&value.cpus);
    let memory_total_bytes = value.mem_total_bytes.0;
    let memory_free_bytes = value.mem_free_bytes.0;
    let vram: u64 = gpus.iter().map(|gpu| gpu.memory_total_mib).sum::<u64>() * 1024 * 1024;
    let (memory_used_bytes, memory_capacity_bytes, memory_label) = if vram > 0 {
        (gpus.iter().map(|gpu| gpu.memory_used_mib).sum::<u64>() * 1024 * 1024, vram, "VRAM")
    } else {
        (memory_total_bytes.saturating_sub(memory_free_bytes), memory_total_bytes, "Memory")
    };
    let mut names: Vec<String> = Vec::with_capacity(gpus.len());
    for gpu in &gpus {
        let name = gpu.name.strip_prefix("NVIDIA ").unwrap_or(&gpu.name);
        let name = name.strip_prefix("GeForce ").unwrap_or(name);
        let name = name.replace(" Blackwell Workstation Edition", "").replace(" Workstation Edition", "");
        if !names.contains(&name) {
            names.push(name);
        }
    }
    let mut gpu_summary = String::new();
    if names.is_empty() {
        let _ = write!(gpu_summary, "{cpus} CPUs");
    } else {
        let _ = write!(gpu_summary, "{}× ", gpus.len());
        for (index, name) in names.iter().enumerate() {
            if index > 0 {
                gpu_summary.push_str(" / ");
            }
            gpu_summary.push_str(name);
        }
    }
    LocalHardware {
        cpus,
        memory_total_bytes,
        memory_free_bytes,
        gpus,
        memory_used_bytes,
        memory_capacity_bytes,
        memory_label: memory_label.to_string(),
        gpu_summary,
    }
}

fn endpoint(value: &WireEndpoint, host: &str, memory: &Memory, now: i64) -> LocalEndpoint {
    let port = port_of(&value.port);
    let mut state = match value.state.value() {
        Some(WireState::Loaded) => LocalEngineState::Loaded,
        Some(WireState::Empty) => LocalEngineState::Empty,
        Some(WireState::Other) | None if value.live.0 => LocalEngineState::Loaded,
        Some(WireState::Unreachable | WireState::Other) | None => LocalEngineState::Unreachable,
    };
    let mut error = value.error.get().cloned();
    match memory {
        Memory::Fresh => {}
        Memory::Silent { at, error: why } => {
            if now - at > SILENT_LIMIT_MS {
                state = LocalEngineState::Unreachable;
            }
            error = Some(why.clone());
        }
        Memory::Gone => state = LocalEngineState::Unreachable,
    }
    let outdated =
        state == LocalEngineState::Loaded && (small(&value.failures) > 0 || !matches!(memory, Memory::Fresh));
    LocalEndpoint {
        id: value.id.0.clone(),
        controller_id: value.controller_id.0.clone(),
        port,
        pid: value.pid.value().and_then(|pid| u32::try_from(pid).ok()),
        models: texts(&value.models),
        state,
        stale: outdated,
        error,
        confirmed_at_ms: time_of(&value.last_seen_at),
        latency_ms: whole(&value.latency_ms),
        address: format!("{host}:{port}"),
        provider: None,
        job_id: value.job_id.get().cloned(),
    }
}

enum JobPhase {
    Ready,
    Stopped,
    Failed,
    Other,
}

impl JobPhase {
    fn of(phase: &str) -> Self {
        match phase {
            "ready" => Self::Ready,
            "stopped" => Self::Stopped,
            "failed" => Self::Failed,
            _ => Self::Other,
        }
    }
}

fn job(value: &WireJob) -> Option<LocalJob> {
    let phase = &value.phase.0;
    let kind = JobPhase::of(phase);
    if matches!(kind, JobPhase::Ready | JobPhase::Stopped) {
        return None;
    }
    let progress = value.progress.value();
    let message = value.message.get().filter(|message| !message.is_empty()).cloned();
    let mut detail = String::with_capacity(phase.len());
    detail.push_str(phase);
    if let Some(progress) = progress {
        let _ = write!(detail, " {}%", (progress * 100.0).round());
    }
    if let Some(message) = &message {
        let _ = write!(detail, " · {message}");
    }
    Some(LocalJob {
        id: value.id.0.clone(),
        recipe_id: value.recipe_id.0.clone(),
        port: port_of(&value.port),
        failed: matches!(kind, JobPhase::Failed),
        phase: phase.clone(),
        progress,
        message,
        detail,
    })
}

fn recipe(value: &WireRecipe, rig: usize) -> LocalRecipe {
    let cards = small(&value.cards);
    let engine = &value.engine.0;
    let context = value.ctx.0;
    let tokens_per_second = value.tps.value();
    let fits = value.fits.0;
    let blocked = value.blocked.get().cloned();
    let mut detail = String::new();
    let _ = write!(
        detail,
        "{cards} of {rig} GPU{}{}",
        if rig == 1 { "" } else { "s" },
        if cards as usize == rig && rig > 1 { " · full rig" } else { "" }
    );
    if fits {
        let _ = write!(detail, " · {engine}");
        if context > 0 {
            let _ = write!(detail, " · {}k context", (context + 500) / 1000);
        }
        if let Some(tps) = tokens_per_second {
            let _ = write!(detail, " · {tps:.0} tok/s");
        }
    } else {
        let reason = blocked.as_deref().unwrap_or_default().split([':', ';']).next().unwrap_or_default().trim();
        let _ = write!(detail, " · {engine} · {reason}");
    }
    LocalRecipe {
        id: value.id.0.clone(),
        model: value.model.0.clone(),
        card: value.card.0.clone(),
        engine: engine.clone(),
        cards,
        context,
        tokens_per_second,
        fits,
        blocked,
        detail,
    }
}

fn registry(controller: &str, all: bool, value: Registry) -> LocalRegistry {
    LocalRegistry {
        controller: controller.to_string(),
        all,
        commit: value.commit.into_value(),
        error: value.error.into_value(),
        matches: value
            .matches
            .0
            .into_iter()
            .map(|Lax(entry)| LocalRegistryMatch {
                name: entry.name.0,
                memory_gb: entry.memory_gb.value(),
                count: small(&entry.count),
                hardware_id: entry.hardware_id.into_value(),
                hardware_name: entry.hardware_name.into_value(),
            })
            .collect(),
        total: small(&value.total),
        models: value
            .models
            .0
            .into_iter()
            .map(|Lax(model)| RegistryModel {
                repo: model.repo.0,
                variants: model
                    .variants
                    .0
                    .into_iter()
                    .map(|Lax(variant)| RegistryVariant {
                        id: variant.id.0,
                        status: variant.status.0,
                        engine: variant.engine.0,
                        hardware_id: variant.hardware_id.0,
                        hardware_count: small(&variant.hardware_count),
                        format: variant.format.into_value(),
                        precision: variant.precision.into_value(),
                        size_gb: variant.size_gb.value(),
                        launch_kind: variant.launch_kind.0,
                        evidence: variant.evidence.0,
                        recommended: variant.recommended.0,
                        fits: variant.fits.0,
                    })
                    .collect(),
            })
            .collect(),
        downloads: value
            .downloads
            .0
             .0
            .into_iter()
            .map(|(recipe, Lax(state))| LocalDownload { recipe, state })
            .collect(),
    }
}

fn registry_error(controller: &str, all: bool, error: String) -> LocalRegistry {
    LocalRegistry {
        controller: controller.to_string(),
        all,
        commit: None,
        error: Some(error),
        matches: Vec::new(),
        total: 0,
        models: Vec::new(),
        downloads: Vec::new(),
    }
}

fn usage(root: &Snapshot) -> LocalUsage {
    let rows = root.usage.0.as_slice();
    let now = time_of(&root.generated_at).unwrap_or_else(now_ms);
    let today = day_key(now);
    let monday = day_key(monday_of(now));
    let measured_requests: u64 = rows.iter().map(|row| row.0.measured_requests.0).sum();
    let requests: u64 = rows.iter().map(|row| row.0.requests.0).sum();
    let daily = (0..30)
        .rev()
        .map(|offset| {
            let day = day_key(now - offset * DAY_MS);
            UsageDay { tokens: tokens_of(rows, &day, &day), day, cost_usd: 0.0 }
        })
        .collect();
    let mut models: Vec<LocalModelUsage> = rows
        .iter()
        .map(|row| {
            let row_requests = row.0.requests.0;
            LocalModelUsage {
                model: row.0.model.0.clone(),
                requests: row_requests,
                share_percent: ratio(row_requests, requests),
                tokens: tokens_of(std::slice::from_ref(row), "", "9999"),
                measured: row.0.measured_requests.0 > 0,
            }
        })
        .collect();
    models.sort_by(|left, right| right.tokens.cmp(&left.tokens).then_with(|| right.requests.cmp(&left.requests)));
    LocalUsage {
        today_tokens: tokens_of(rows, &today, "9999"),
        week_tokens: tokens_of(rows, &monday, "9999"),
        all_tokens: tokens_of(rows, "", "9999"),
        requests,
        measured_requests,
        daily,
        models,
    }
}

fn controller(
    link: &Link,
    snapshot: Option<&Snapshot>,
    recipes: Option<&Recipes>,
    memory: &Memory,
    now: i64,
) -> LocalController {
    let url = link.url.0.clone();
    let id = link.id.get().cloned();
    let local = link.local.0;
    let host = host_of(&url);
    let usage_rows = link.usage.0.as_slice();
    let gone = matches!(memory, Memory::Gone);
    let hardware = snapshot.filter(|_| !gone).and_then(|snapshot| snapshot.hardware.get()).map(hardware);
    let rig = hardware.as_ref().map_or(0, |hardware| hardware.gpus.len());
    let endpoints = snapshot
        .map(|snapshot| {
            snapshot
                .endpoints
                .0
                .iter()
                .map(|value| endpoint(&value.0, &host, memory, now))
                .filter(|endpoint| {
                    id.as_deref().is_none_or(|id| endpoint.controller_id == id) && !(gone && endpoint.models.is_empty())
                })
                .collect()
        })
        .unwrap_or_default();
    let jobs = snapshot
        .filter(|_| !gone)
        .map(|snapshot| snapshot.jobs.0.iter().filter_map(|value| job(&value.0)).collect())
        .unwrap_or_default();
    let error = match memory {
        Memory::Silent { error, .. } => Some(format!("No fresh state from this machine: {error}")),
        Memory::Fresh | Memory::Gone => link.error.get().cloned(),
    };
    let mut recipes: Vec<LocalRecipe> = recipes
        .map(|recipes| recipes.recipes.0.iter().map(|entry| recipe(&entry.0, rig)).collect())
        .unwrap_or_default();
    recipes.sort_by(|left, right| {
        right
            .cards
            .cmp(&left.cards)
            .then_with(|| right.tokens_per_second.unwrap_or(0.0).total_cmp(&left.tokens_per_second.unwrap_or(0.0)))
            .then_with(|| left.model.cmp(&right.model))
    });
    LocalController {
        target: if local { String::new() } else { url.clone() },
        name: link.name.get().cloned().unwrap_or_else(|| host.clone()),
        host,
        url,
        id,
        local,
        has_controller: true,
        reachable: link.reachable.0,
        status: LocalMachineStatus::Offline,
        headline: String::new(),
        detail: String::new(),
        summary: String::new(),
        note: None,
        elsewhere: None,
        error,
        version: snapshot
            .filter(|_| !gone)
            .and_then(|snapshot| snapshot.controller.get())
            .and_then(|info| info.version.get().cloned()),
        hardware,
        endpoints,
        jobs,
        recipes,
        requests: usage_rows.iter().map(|row| row.0.requests.0).sum(),
        tokens: tokens_of(usage_rows, "", "9999"),
        measured_requests: usage_rows.iter().map(|row| row.0.measured_requests.0).sum(),
    }
}

fn tailnet(value: Tailnet) -> LocalTailnet {
    LocalTailnet {
        available: value.available.0,
        devices: value
            .devices
            .0
            .into_iter()
            .map(|Lax(device)| {
                let controller = device.controller.into_value();
                let (controller_url, controller_name) = controller
                    .map_or((None, None), |controller| (controller.url.into_value(), controller.name.into_value()));
                TailnetDevice {
                    name: device.name.0,
                    ip: device.ip.0,
                    os: device.os.0,
                    controller_url,
                    controller_name,
                    linked: device.linked.0,
                }
            })
            .collect(),
    }
}

fn record(controller: &str, id: &str, value: Record) -> LocalRecord {
    let weights = value.weights.into_value();
    let (weights_repo, weights_revision, weights_include) = weights.map_or((None, None, None), |weights| {
        (weights.repo.into_value(), weights.revision.into_value(), weights.include.into_value())
    });
    LocalRecord {
        controller: controller.to_string(),
        id: id.to_string(),
        command: value.command.into_value(),
        weights_repo,
        weights_revision,
        weights_include,
        recipe_json: pretty(&value.recipe),
        model_instance_json: pretty(&value.model_instance),
        model_json: pretty(&value.model),
        hardware_json: pretty(&value.hardware),
    }
}

fn share(controller: &str, port: u16, value: Share) -> LocalShare {
    let strings = |list: Lax<Vec<Loose<String>>>| list.0.into_iter().filter_map(Loose::into_value).collect();
    LocalShare {
        controller: controller.to_string(),
        port,
        target: value.target.0,
        branch: value.branch.0,
        title: value.title.0,
        body: value.body.0,
        files: value.files.0.into_iter().map(|Lax(file)| file.path.0).collect(),
        reused: strings(value.reused),
        redactions: strings(value.redactions),
        issues: strings(value.issues),
        blockers: strings(value.blockers),
        pull_request_url: None,
    }
}

fn encode_segment(segment: &str) -> String {
    let mut encoded = String::with_capacity(segment.len());
    for byte in segment.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            encoded.push(char::from(byte));
        } else {
            let _ = write!(encoded, "%{byte:02X}");
        }
    }
    encoded
}

fn find_bun() -> Option<PathBuf> {
    process::which("bun")
}

fn controller_script(configured: Option<&Path>) -> Option<PathBuf> {
    if let Some(path) = std::env::var_os("LOCAL_STUDIO_CONTROLLER_MAIN").filter(|path| !path.is_empty()) {
        return Some(PathBuf::from(path));
    }
    if let Some(path) = configured.filter(|path| path.is_file()) {
        return Some(path.to_path_buf());
    }
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("../controller/src/main.ts");
    source.canonicalize().ok().filter(|path| path.is_file())
}

fn is_loopback(url: &Url) -> bool {
    match url.host_str() {
        Some("localhost") => true,
        Some(host) => host
            .trim_start_matches('[')
            .trim_end_matches(']')
            .parse::<std::net::IpAddr>()
            .is_ok_and(|address| address.is_loopback()),
        None => false,
    }
}

fn parsed<T: DeserializeOwned + Default>(body: &[u8]) -> T {
    serde_json::from_slice(body).unwrap_or_default()
}

impl Local {
    pub(crate) fn new(data_dir: &Path, agent_dir: Option<PathBuf>, controller_main: Option<PathBuf>) -> Self {
        Self {
            client: reqwest::Client::builder()
                .connect_timeout(Duration::from_secs(5))
                .build()
                .unwrap_or_else(|_error| reqwest::Client::new()),
            data_root: data_dir.join("controller"),
            agent_dir,
            cached: tokio::sync::Mutex::new(Cached::default()),
            spawned: Mutex::new(None),
            controller_main,
            remembered: Mutex::new(HashMap::new()),
            engines: engines::Engines::default(),
        }
    }

    fn base_url(settings: &Settings) -> Result<Url, String> {
        let configured = std::env::var("LOCAL_STUDIO_CONTROLLER_URL").ok().filter(|url| !url.trim().is_empty());
        let raw = configured
            .as_deref()
            .or_else(|| Some(settings.local_controller_url.as_str()).filter(|url| !url.trim().is_empty()))
            .unwrap_or(DEFAULT_URL);
        Url::parse(raw.trim()).map_err(|error| format!("Invalid Local controller URL: {error}"))
    }

    fn fleet_key(&self, settings: &Settings) -> Option<Arc<str>> {
        if !settings.fleet_key.is_empty() {
            return Some(Arc::from(settings.fleet_key.as_str()));
        }
        let config: ControllerConfig =
            serde_json::from_slice(&std::fs::read(self.data_root.join("config.json")).ok()?).ok()?;
        config.fleet_key.get().filter(|key| !key.is_empty()).map(|key| Arc::from(key.as_str()))
    }

    async fn request<T: DeserializeOwned + Default>(
        &self,
        endpoint: &Endpoint,
        method: Method,
        path: &str,
        body: Option<&Body<'_>>,
        timeout: Duration,
    ) -> Result<T, String> {
        let url = endpoint.base.join(path).map_err(|error| error.to_string())?;
        let mut request = self.client.request(method, url).timeout(timeout);
        if let Some(key) = &endpoint.key {
            request = request.bearer_auth(key);
        }
        if let Some(body) = body {
            request = request.json(body);
        }
        let response = request.send().await.map_err(|error| {
            if error.is_timeout() {
                format!("The Local controller at {} did not answer in time.", endpoint.base)
            } else {
                format!("Local controller unavailable at {}.", endpoint.base)
            }
        })?;
        let status = response.status();
        let body = response.bytes().await.unwrap_or_default();
        if status == StatusCode::UNAUTHORIZED {
            return Err("The Local controller needs the fleet key. Set it in Settings → Local.".to_string());
        }
        if !status.is_success() {
            let failure: Failure = parsed(&body);
            let message = failure
                .error
                .into_value()
                .and_then(|error| error.message.into_value())
                .unwrap_or_else(|| format!("Local controller error {status}"));
            return Err(message);
        }
        Ok(parsed(&body))
    }

    async fn healthy(&self, base: &Url) -> bool {
        let Ok(url) = base.join("/api/health") else { return false };
        match self.client.get(url).timeout(HEALTH_TIMEOUT).send().await {
            Ok(response) => response.status().is_success(),
            Err(_) => false,
        }
    }

    fn spawned_alive(&self) -> bool {
        let mut spawned = self.spawned.lock().unwrap_or_else(PoisonError::into_inner);
        let alive = spawned.as_mut().is_some_and(|child| matches!(child.try_wait(), Ok(None)));
        if !alive {
            *spawned = None;
        }
        alive
    }

    fn spawn_controller(&self, base: &Url) -> Result<(), String> {
        let bun = find_bun().ok_or("bun is not installed, so Local Studio cannot start a Local controller.")?;
        let script =
            controller_script(self.controller_main.as_deref()).ok_or("The Local controller sources were not found.")?;
        let port = base.port_or_known_default().unwrap_or(18091);
        std::fs::create_dir_all(&self.data_root).map_err(|error| error.to_string())?;
        let log = std::fs::File::create(self.data_root.join("controller.log")).map_err(|error| error.to_string())?;
        let log_err = log.try_clone().map_err(|error| error.to_string())?;
        let mut command = Command::new(bun);
        command
            .arg(&script)
            .current_dir(script.parent().unwrap_or(Path::new("/")))
            .env("LOCAL_STUDIO_CONTROLLER_HOME", &self.data_root)
            .env("LOCAL_STUDIO_CONTROLLER_PORT", port.to_string())
            .env("LOCAL_STUDIO_CONTROLLER_HOST", "127.0.0.1")
            .stdin(Stdio::null())
            .stdout(log)
            .stderr(log_err);
        process::own_group(&mut command);
        let child = command.spawn().map_err(|error| format!("could not start the Local controller: {error}"))?;
        *self.spawned.lock().unwrap_or_else(PoisonError::into_inner) = Some(child);
        Ok(())
    }

    async fn ensure(&self, settings: &Settings) -> Result<Endpoint, String> {
        let base = Self::base_url(settings)?;
        if !self.healthy(&base).await {
            if !settings.start_controller {
                return Err(format!("No Local controller answers at {base}."));
            }
            if !is_loopback(&base) {
                return Err(format!("No Local controller answers at {base}."));
            }
            if !self.spawned_alive() {
                self.spawn_controller(&base)?;
            }
            let started = Instant::now();
            loop {
                if self.healthy(&base).await {
                    break;
                }
                if !self.spawned_alive() {
                    return Err(format!(
                        "The Local controller exited during startup; see {}.",
                        self.data_root.join("controller.log").display()
                    ));
                }
                if started.elapsed() > START_TIMEOUT {
                    return Err("The Local controller did not start in time.".to_string());
                }
                tokio::time::sleep(Duration::from_millis(250)).await;
            }
        }
        Ok(Endpoint { base, key: self.fleet_key(settings) })
    }

    async fn target<'r>(&self, root: &'r Endpoint, controller: &str) -> Result<Cow<'r, Endpoint>, String> {
        let controller = normalize(controller);
        if controller.is_empty() || controller == normalize(root.base.as_str()) {
            return Ok(Cow::Borrowed(root));
        }
        let graph: Snapshot = self.request(root, Method::GET, "/api/snapshot", None, READ_TIMEOUT).await?;
        let reachable =
            graph.controllers.0.iter().any(|link| link.0.reachable.0 && normalize(&link.0.url.0) == controller);
        if !reachable {
            return Err("That controller is not reachable from this machine's fleet.".to_string());
        }
        let base = Url::parse(controller).map_err(|error| error.to_string())?;
        Ok(Cow::Owned(Endpoint { base, key: root.key.as_ref().map(Arc::clone) }))
    }

    pub(crate) async fn snapshot(&self, settings: &Settings) -> Result<LocalSnapshot, String> {
        match self.ensure(settings).await {
            Ok(root) => self.assemble(&root).await,
            Err(error) => {
                let base = Self::base_url(settings).ok();
                let targets = {
                    let remembered = self.remembered.lock().unwrap_or_else(PoisonError::into_inner);
                    let gateways: Vec<&str> = remembered
                        .keys()
                        .map(String::as_str)
                        .chain(base.as_ref().map(|base| normalize(base.as_str())))
                        .collect();
                    self.engines.targets(self.agent_dir.as_deref(), &gateways)
                };
                self.engines.refresh(&self.client, &targets).await;
                let mut controllers = Vec::new();
                self.engines.place(&targets, &mut controllers).await;
                status::describe(&mut controllers, now_ms());
                if controllers.is_empty() {
                    return Err(error);
                }
                Ok(LocalSnapshot { controllers, error: Some(error), ..LocalSnapshot::default() })
            }
        }
    }

    pub(crate) async fn fleet(&self, settings: &Settings) -> Vec<LocalController> {
        let Ok(base) = Self::base_url(settings) else { return Vec::new() };
        if !self.healthy(&base).await {
            return Vec::new();
        }
        let root = Endpoint { base, key: self.fleet_key(settings) };
        let Ok(graph) = self.request(&root, Method::GET, "/api/snapshot", None, READ_TIMEOUT).await else {
            return Vec::new();
        };
        self.controllers(&root, Arc::new(graph), false).await
    }

    pub(crate) fn key(&self, settings: &Settings) -> Option<Arc<str>> {
        self.fleet_key(settings)
    }

    async fn controllers(&self, root: &Endpoint, graph: Arc<Snapshot>, with_recipes: bool) -> Vec<LocalController> {
        let mut tasks = JoinSet::new();
        for (index, link) in graph.controllers.0.iter().enumerate() {
            let link = &link.0;
            if !link.reachable.0 {
                continue;
            }
            let local = link.local.0;
            let base = if local {
                root.base.clone()
            } else {
                match Url::parse(&link.url.0) {
                    Ok(base) => base,
                    Err(_) => continue,
                }
            };
            let endpoint = Endpoint { base, key: root.key.as_ref().map(Arc::clone) };
            let client = self.client.clone();
            let own = local.then(|| Arc::clone(&graph));
            tasks.spawn(async move {
                let fetch = |path: &'static str, timeout: Duration| {
                    let client = client.clone();
                    let url = endpoint.base.join(path);
                    let key = endpoint.key.as_ref().map(Arc::clone);
                    async move {
                        let url = url.map_err(|error| error.to_string())?;
                        let mut request = client.get(url).timeout(timeout);
                        if let Some(key) = key {
                            request = request.bearer_auth(key);
                        }
                        let response = request.send().await.map_err(|error| {
                            if error.is_timeout() {
                                format!("no answer within {} s", timeout.as_secs())
                            } else {
                                "could not connect".to_string()
                            }
                        })?;
                        let status = response.status();
                        if !status.is_success() {
                            return Err(format!("HTTP {}", status.as_u16()));
                        }
                        let body = response.bytes().await.map_err(|_error| "not JSON".to_string())?;
                        Ok(body)
                    }
                };
                let snapshot = match own {
                    Some(own) => Ok(own),
                    None => fetch("/api/snapshot", PEER_TIMEOUT).await.and_then(|body| {
                        serde_json::from_slice::<Snapshot>(&body).map(Arc::new).map_err(|_error| "not JSON".to_string())
                    }),
                };
                let recipes = if with_recipes {
                    fetch("/api/recipes", READ_TIMEOUT)
                        .await
                        .ok()
                        .and_then(|body| serde_json::from_slice::<Recipes>(&body).ok())
                } else {
                    None
                };
                (index, snapshot, recipes)
            });
        }
        let mut fetched: BTreeMap<usize, Fetched> = BTreeMap::new();
        while let Some(result) = tasks.join_next().await {
            if let Ok((index, snapshot, recipes)) = result {
                fetched.insert(index, (snapshot, recipes));
            }
        }
        let now = now_ms();
        let mut remembered = self.remembered.lock().unwrap_or_else(PoisonError::into_inner);
        remembered.retain(|_, (at, _)| now - *at < FORGET_MS);
        graph
            .controllers
            .0
            .iter()
            .enumerate()
            .map(|(index, link)| {
                let link = &link.0;
                let url = normalize(&link.url.0);
                match fetched.remove(&index) {
                    Some((Ok(snapshot), recipes)) => {
                        let built = controller(link, Some(&snapshot), recipes.as_ref(), &Memory::Fresh, now);
                        remembered.insert(url.to_string(), (now, snapshot));
                        built
                    }
                    Some((Err(error), recipes)) => {
                        let (at, last) =
                            remembered.get(url).map_or((now, None), |(at, last)| (*at, Some(last.as_ref())));
                        controller(link, last, recipes.as_ref(), &Memory::Silent { at, error }, now)
                    }
                    None => {
                        let last = remembered.get(url).map(|(_, last)| last.as_ref());
                        controller(link, last, None, &Memory::Gone, now)
                    }
                }
            })
            .collect()
    }

    async fn assemble(&self, root: &Endpoint) -> Result<LocalSnapshot, String> {
        let graph: Arc<Snapshot> =
            Arc::new(self.request(root, Method::GET, "/api/snapshot", None, READ_TIMEOUT).await?);
        let targets = {
            let gateways: Vec<&str> = graph
                .controllers
                .0
                .iter()
                .map(|link| normalize(&link.0.url.0))
                .chain(std::iter::once(normalize(root.base.as_str())))
                .collect();
            self.engines.targets(self.agent_dir.as_deref(), &gateways)
        };
        let (mut controllers, ()) = tokio::join!(
            self.controllers(root, Arc::clone(&graph), true),
            self.engines.refresh(&self.client, &targets)
        );
        self.engines.place(&targets, &mut controllers).await;
        status::describe(&mut controllers, now_ms());
        let mut cached = self.cached.lock().await;
        let refresh =
            cached.registry.as_ref().is_none_or(|registry| registry.error.is_some() && registry.models.is_empty());
        if refresh {
            let previous = cached.registry.take();
            let (controller, all) =
                previous.as_ref().map_or(("", false), |registry| (registry.controller.as_str(), registry.all));
            cached.registry = Some(self.load_registry(root, controller, all).await);
        }
        Ok(LocalSnapshot {
            controllers,
            registry: cached.registry.clone(),
            usage: usage(&graph),
            tailnet: cached.tailnet.clone(),
            record: cached.record.clone(),
            share: cached.share.clone(),
            auto_model: graph.auto.get().cloned(),
            generated_at: graph.generated_at.get().cloned(),
            error: None,
        })
    }

    async fn load_registry(&self, root: &Endpoint, controller: &str, all: bool) -> LocalRegistry {
        let endpoint = match self.target(root, controller).await {
            Ok(endpoint) => endpoint,
            Err(error) => return registry_error(controller, all, error),
        };
        let path = if all { "/api/registry?all=1" } else { "/api/registry" };
        match self.request(&endpoint, Method::GET, path, None, READ_TIMEOUT).await {
            Ok(value) => registry(controller, all, value),
            Err(error) => registry_error(controller, all, error),
        }
    }

    pub(crate) async fn act(&self, settings: &Settings, action: LocalAction) -> Result<LocalSnapshot, String> {
        let root = self.ensure(settings).await?;
        match action {
            LocalAction::Registry { .. }
            | LocalAction::Inspect { .. }
            | LocalAction::Download { .. }
            | LocalAction::PreviewShare { .. }
            | LocalAction::Share { .. } => self.registry_action(&root, action).await?,
            LocalAction::ScanTailnet
            | LocalAction::Deploy { .. }
            | LocalAction::Connect { .. }
            | LocalAction::Disconnect { .. }
            | LocalAction::Rename { .. }
            | LocalAction::RunRecipe { .. }
            | LocalAction::StopRun { .. }
            | LocalAction::StopPort { .. } => self.fleet_action(&root, action).await?,
        }
        self.assemble(&root).await
    }

    async fn post(&self, endpoint: &Endpoint, path: &str, body: &Body<'_>) -> Result<(), String> {
        self.request::<IgnoredAny>(endpoint, Method::POST, path, Some(body), ACTION_TIMEOUT).await.map(drop)
    }

    async fn fleet_action(&self, root: &Endpoint, action: LocalAction) -> Result<(), String> {
        match action {
            LocalAction::ScanTailnet => {
                let value = self.request(root, Method::GET, "/api/tailnet", None, ACTION_TIMEOUT).await?;
                self.cached.lock().await.tailnet = Some(tailnet(value));
            }
            LocalAction::Deploy { ip, name } => {
                self.post(root, "/api/tailnet/deploy", &Body::Deploy { ip: &ip, name: &name }).await?;
                self.cached.lock().await.tailnet = None;
            }
            LocalAction::Connect { url } => {
                self.post(root, "/api/peers", &Body::Connect { url: &url }).await?;
                self.cached.lock().await.tailnet = None;
            }
            LocalAction::Disconnect { url } => {
                self.post(root, "/api/peers", &Body::Disconnect { url: &url, remove: true }).await?;
            }
            LocalAction::Rename { controller, name } => {
                let endpoint = self.target(root, &controller).await?;
                self.post(&endpoint, "/api/name", &Body::Rename { name: &name }).await?;
            }
            LocalAction::RunRecipe { controller, recipe, replace } => {
                let endpoint = self.target(root, &controller).await?;
                let path = format!("/api/recipes/{}/run", encode_segment(&recipe));
                self.post(&endpoint, &path, &Body::Run { replace }).await?;
            }
            LocalAction::StopRun { controller, run } => {
                let endpoint = self.target(root, &controller).await?;
                let path = format!("/api/runs/{}/stop", encode_segment(&run));
                self.post(&endpoint, &path, &Body::Empty {}).await?;
            }
            LocalAction::StopPort { controller, port } => {
                let endpoint = self.target(root, &controller).await?;
                let path = format!("/api/ports/{port}/stop");
                self.post(&endpoint, &path, &Body::Empty {}).await?;
            }
            LocalAction::Registry { .. }
            | LocalAction::Inspect { .. }
            | LocalAction::Download { .. }
            | LocalAction::PreviewShare { .. }
            | LocalAction::Share { .. } => {}
        }
        Ok(())
    }

    async fn registry_action(&self, root: &Endpoint, action: LocalAction) -> Result<(), String> {
        match action {
            LocalAction::Registry { controller, all } => {
                let loaded = self.load_registry(root, &controller, all).await;
                self.cached.lock().await.registry = Some(loaded);
            }
            LocalAction::Inspect { controller, record: id } => {
                let endpoint = self.target(root, &controller).await?;
                let path = format!("/api/registry/records/{}", encode_segment(&id));
                let value = self.request(&endpoint, Method::GET, &path, None, READ_TIMEOUT).await?;
                self.cached.lock().await.record = Some(record(&controller, &id, value));
            }
            LocalAction::Download { controller, record: id } => {
                let endpoint = self.target(root, &controller).await?;
                self.post(&endpoint, "/api/registry/download", &Body::Download { recipe_id: &id }).await?;
                let (registry_controller, all) = {
                    let cached = self.cached.lock().await;
                    cached
                        .registry
                        .as_ref()
                        .map_or((None, false), |registry| (Some(registry.controller.clone()), registry.all))
                };
                let loaded = self.load_registry(root, registry_controller.as_deref().unwrap_or(&controller), all).await;
                self.cached.lock().await.registry = Some(loaded);
            }
            LocalAction::PreviewShare { controller, port } => {
                let endpoint = self.target(root, &controller).await?;
                let path = format!("/api/registry/share?port={port}");
                let value = self.request(&endpoint, Method::GET, &path, None, ACTION_TIMEOUT).await?;
                self.cached.lock().await.share = Some(share(&controller, port, value));
            }
            LocalAction::Share { controller, port } => {
                let endpoint = self.target(root, &controller).await?;
                let shared: Shared = self
                    .request(
                        &endpoint,
                        Method::POST,
                        "/api/registry/share",
                        Some(&Body::Share { port, confirm: true }),
                        ACTION_TIMEOUT,
                    )
                    .await?;
                let url = shared.url.into_value();
                let mut cached = self.cached.lock().await;
                if let Some(existing) =
                    cached.share.as_mut().filter(|existing| existing.port == port && existing.controller == controller)
                {
                    existing.pull_request_url = url;
                } else {
                    let mut created = share(&controller, port, Share::default());
                    created.pull_request_url = url;
                    cached.share = Some(created);
                }
            }
            LocalAction::ScanTailnet
            | LocalAction::Deploy { .. }
            | LocalAction::Connect { .. }
            | LocalAction::Disconnect { .. }
            | LocalAction::Rename { .. }
            | LocalAction::RunRecipe { .. }
            | LocalAction::StopRun { .. }
            | LocalAction::StopPort { .. } => {}
        }
        Ok(())
    }

    pub(crate) fn shutdown(&self) {
        let Some(mut child) = self.spawned.lock().unwrap_or_else(PoisonError::into_inner).take() else { return };
        process::stop_group(&mut child, STOP_GRACE);
    }
}
