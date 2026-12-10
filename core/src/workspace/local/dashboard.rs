use std::time::{Duration, Instant};

use reqwest::Method;
use serde::Deserialize;

use super::{port_of, small, texts, time_of, whole, Endpoint, Field, Lax, Local};
use crate::session::Loose;
use crate::workspace::history::{self, DayTokens};
use crate::workspace::model::{LocalDashboard, LocalEngineTelemetry, LocalGpuTelemetry, Settings, TokenHistory};
use crate::workspace::time::{days_since_epoch, now_ms, parse_rfc3339_ms};

const HISTORY_EVERY: Duration = Duration::from_secs(60);
const TELEMETRY_TIMEOUT: Duration = Duration::from_secs(8);
const MIB: u64 = 1024 * 1024;

pub(crate) struct DashboardWatch {
    controller: String,
    endpoint: Option<Endpoint>,
    history: Option<(Instant, History)>,
}

impl DashboardWatch {
    pub(crate) fn new(controller: String) -> Self {
        Self { controller, endpoint: None, history: None }
    }
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct Telemetry {
    #[serde(default)]
    live: Lax<Current>,
    #[serde(default)]
    peaks: Lax<Peaks>,
    #[serde(default)]
    gpus: Lax<Vec<Lax<WireGpu>>>,
    #[serde(default)]
    memory: Lax<Memory>,
    #[serde(default)]
    engines: Lax<Vec<Lax<WireEngine>>>,
    #[serde(default)]
    generated_at: Loose<String>,
    #[serde(default)]
    history: Field<History>,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct Current {
    #[serde(default)]
    running: Loose<u64>,
    #[serde(default)]
    waiting: Loose<u64>,
    #[serde(default)]
    decode_tps: Loose<f64>,
    #[serde(default)]
    kv_percent: Loose<f64>,
    #[serde(default)]
    ttft_ms: Loose<f64>,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct Peaks {
    #[serde(default)]
    running: Loose<u64>,
    #[serde(default)]
    kv_percent: Loose<f64>,
    #[serde(default)]
    ttft_best_ms: Loose<f64>,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct WireGpu {
    #[serde(default)]
    index: Lax<u64>,
    #[serde(default)]
    name: Lax<String>,
    #[serde(default, rename = "memoryUsedMiB")]
    memory_used_mib: Lax<u64>,
    #[serde(default, rename = "memoryTotalMiB")]
    memory_total_mib: Lax<u64>,
    #[serde(default)]
    power_w: Loose<f64>,
    #[serde(default)]
    power_limit_w: Loose<f64>,
    #[serde(default)]
    temperature_c: Loose<f64>,
    #[serde(default)]
    utilization: Loose<f64>,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct Memory {
    #[serde(default)]
    total_bytes: Lax<u64>,
    #[serde(default)]
    free_bytes: Lax<u64>,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct WireEngine {
    #[serde(default)]
    port: Lax<u64>,
    #[serde(default)]
    models: Lax<Vec<Loose<String>>>,
    #[serde(default)]
    kind: Loose<String>,
    #[serde(default)]
    loaded_at: Loose<String>,
}

#[derive(Deserialize, Default)]
struct History {
    #[serde(default)]
    decode: Lax<Decode>,
    #[serde(default)]
    days: Lax<Vec<Lax<Day>>>,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct Decode {
    #[serde(default)]
    step_seconds: Loose<i64>,
    #[serde(default)]
    values: Lax<Vec<Loose<f64>>>,
    #[serde(default)]
    start: Loose<String>,
}

#[derive(Deserialize, Default)]
struct Day {
    #[serde(default, rename = "day")]
    date: Lax<String>,
    #[serde(default)]
    prompt: Lax<u64>,
    #[serde(default)]
    generation: Lax<u64>,
}

fn short_name(name: &str) -> String {
    let name = name.strip_prefix("NVIDIA ").unwrap_or(name);
    let name = name.strip_prefix("GeForce ").unwrap_or(name);
    name.replace(" Blackwell Workstation Edition", " Blackwell").replace(" Workstation Edition", "")
}

fn gpu(value: &WireGpu) -> LocalGpuTelemetry {
    LocalGpuTelemetry {
        index: small(&value.index),
        name: short_name(&value.name.0),
        memory_used_mib: value.memory_used_mib.0,
        memory_total_mib: value.memory_total_mib.0,
        power_watts: value.power_w.value(),
        power_limit_watts: value.power_limit_w.value(),
        temperature_c: value.temperature_c.value(),
        utilization: value.utilization.value(),
    }
}

fn day_number(day: &str) -> Option<i64> {
    parse_rfc3339_ms(&format!("{day}T00:00:00Z")).map(days_since_epoch)
}

fn token_history(days: &[Lax<Day>], now: i64) -> TokenHistory {
    let days = days.iter().filter_map(|Lax(day)| {
        let number = day_number(&day.date.0)?;
        Some(DayTokens { day: number, read: day.prompt.0, written: day.generation.0 })
    });
    history::token_history(days, None, now)
}

fn dashboard(controller: &str, live: &Telemetry, history: Option<&History>, now: i64) -> LocalDashboard {
    let current = &live.live.0;
    let peaks = &live.peaks.0;
    let gpus: Vec<LocalGpuTelemetry> = live.gpus.0.iter().map(|Lax(value)| gpu(value)).collect();
    let mut gpu_name = String::new();
    for (index, gpu) in gpus.iter().enumerate() {
        if gpus.iter().take(index).all(|earlier| earlier.name != gpu.name) {
            if !gpu_name.is_empty() {
                gpu_name.push_str(" / ");
            }
            gpu_name.push_str(&gpu.name);
        }
    }
    let vram: u64 = gpus.iter().map(|gpu| gpu.memory_total_mib).sum::<u64>() * MIB;
    let memory = &live.memory.0;
    let (memory_used_bytes, memory_total_bytes) = if vram > 0 {
        (gpus.iter().map(|gpu| gpu.memory_used_mib).sum::<u64>() * MIB, vram)
    } else {
        let total = memory.total_bytes.0;
        (total.saturating_sub(memory.free_bytes.0), total)
    };
    let running = whole(&current.running);
    let decode_tps = current.decode_tps.value();
    let decode = history.map(|history| &history.decode.0);
    let step = decode.and_then(|decode| decode.step_seconds.value()).map_or(0, |seconds| seconds * 1000);
    LocalDashboard {
        controller: controller.to_string(),
        error: None,
        engines: live
            .engines
            .0
            .iter()
            .map(|Lax(engine)| LocalEngineTelemetry {
                port: port_of(&engine.port),
                models: texts(&engine.models),
                kind: engine.kind.get().cloned(),
                loaded_at_ms: time_of(&engine.loaded_at),
            })
            .collect(),
        decode_tps,
        per_request_tps: decode_tps
            .zip(running.filter(|running| *running > 0))
            .map(|(tps, running)| tps / f64::from(running)),
        running,
        running_peak: whole(&peaks.running),
        waiting: whole(&current.waiting),
        kv_percent: current.kv_percent.value(),
        kv_peak_percent: peaks.kv_percent.value(),
        first_token_ms: current.ttft_ms.value(),
        first_token_best_ms: peaks.ttft_best_ms.value(),
        power_watts: gpus.iter().filter_map(|gpu| gpu.power_watts).reduce(|sum, watts| sum + watts),
        power_limit_watts: gpus.iter().filter_map(|gpu| gpu.power_limit_watts).reduce(|sum, watts| sum + watts),
        gpu_name,
        gpus,
        memory_used_bytes,
        memory_total_bytes,
        decode_series: decode
            .map(|decode| decode.values.0.iter().filter_map(Loose::value).collect())
            .unwrap_or_default(),
        decode_series_start_ms: decode.and_then(|decode| time_of(&decode.start)).unwrap_or(0),
        decode_series_step_ms: step,
        tokens: token_history(history.map_or(&[], |history| history.days.0.as_slice()), now),
        generated_at_ms: time_of(&live.generated_at).unwrap_or(now),
    }
}

impl Local {
    pub(crate) async fn dashboard(&self, settings: &Settings, watch: &mut DashboardWatch) -> LocalDashboard {
        match self.telemetry(settings, watch).await {
            Ok(live) => {
                dashboard(&watch.controller, &live, watch.history.as_ref().map(|(_, history)| history), now_ms())
            }
            Err(error) => {
                let error = if error.contains("/api/telemetry") {
                    "This machine runs an older Local controller without live figures. Update it to see them."
                        .to_string()
                } else {
                    error
                };
                LocalDashboard { controller: watch.controller.clone(), error: Some(error), ..LocalDashboard::default() }
            }
        }
    }

    async fn telemetry(&self, settings: &Settings, watch: &mut DashboardWatch) -> Result<Telemetry, String> {
        let endpoint = if let Some(endpoint) = watch.endpoint.take() {
            endpoint
        } else {
            let root = self.ensure(settings).await?;
            self.target(&root, &watch.controller).await?.into_owned()
        };
        let stale = watch.history.as_ref().is_none_or(|(at, _)| at.elapsed() >= HISTORY_EVERY);
        let path = if stale { "/api/telemetry?history=1" } else { "/api/telemetry" };
        let mut value: Telemetry = self.request(&endpoint, Method::GET, path, None, TELEMETRY_TIMEOUT).await?;
        watch.endpoint = Some(endpoint);
        if let Field::Present(history) = std::mem::take(&mut value.history) {
            if stale {
                watch.history = Some((Instant::now(), history));
            }
        }
        Ok(value)
    }
}
