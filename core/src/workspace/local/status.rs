use std::fmt::Write as _;

use crate::workspace::model::{LocalController, LocalElsewhere, LocalEndpoint, LocalEngineState, LocalMachineStatus};

fn age(ms: i64) -> String {
    let seconds = (ms / 1000).max(0);
    match seconds {
        0..60 => format!("{seconds} s"),
        60..3600 => format!("{} min", seconds / 60),
        3600..86_400 => format!("{} h", seconds / 3600),
        _ => format!("{} d", seconds / 86_400),
    }
}

fn place(endpoint: &LocalEndpoint) -> String {
    endpoint
        .provider
        .as_ref()
        .filter(|_| endpoint.controller_id.is_empty())
        .map_or_else(|| format!("port {}", endpoint.port), |provider| format!("{provider} at {}", endpoint.address))
}

fn confirmed(endpoint: &LocalEndpoint, now: i64) -> Option<String> {
    endpoint.confirmed_at_ms.map(|at| format!("confirmed {} ago", age(now - at)))
}

fn models<'a>(endpoints: impl IntoIterator<Item = &'a LocalEndpoint>) -> String {
    let mut all: Vec<&str> =
        endpoints.into_iter().flat_map(|endpoint| endpoint.models.iter().map(String::as_str)).collect();
    all.sort_unstable();
    all.dedup();
    all.join(", ")
}

fn status(controller: &LocalController) -> LocalMachineStatus {
    let any = |state| controller.endpoints.iter().any(|endpoint| endpoint.state == state);
    if controller.has_controller && !controller.reachable {
        LocalMachineStatus::Offline
    } else if any(LocalEngineState::Loaded) {
        LocalMachineStatus::Serving
    } else if controller.jobs.iter().any(|job| !job.failed) {
        LocalMachineStatus::Loading
    } else if any(LocalEngineState::Unreachable) {
        LocalMachineStatus::EngineUnreachable
    } else {
        LocalMachineStatus::NoModel
    }
}

fn serving(controller: &mut LocalController, now: i64) {
    let loaded: Vec<&LocalEndpoint> =
        controller.endpoints.iter().filter(|endpoint| endpoint.state == LocalEngineState::Loaded).collect();
    let Some(first) = loaded.first() else { return };
    let names = models(loaded.iter().copied());
    let mut detail = String::new();
    let _ = write!(detail, "{} · {}", controller.name, place(first));
    let summary = if first.stale {
        let since = confirmed(first, now);
        let since = since.as_deref().unwrap_or("not confirmed yet");
        let _ = write!(detail, " · last {since}");
        if let Some(error) = &first.error {
            let _ = write!(detail, "; the latest check failed: {error}");
        }
        format!(
            "{names} · not confirmed for {}",
            first.confirmed_at_ms.map_or_else(|| "a while".to_string(), |at| age(now - at))
        )
    } else {
        if let Some(latency) = first.latency_ms.filter(|_| first.controller_id.is_empty()) {
            let _ = write!(detail, " · answered /models in {latency} ms");
        }
        names.clone()
    };
    if loaded.len() > 1 {
        let more = loaded.len() - 1;
        let _ = write!(detail, " · {more} more engine{} running", if more == 1 { "" } else { "s" });
    }
    controller.summary = summary;
    controller.headline = names;
    controller.detail = detail;
}

fn unreachable(controller: &mut LocalController, now: i64) {
    let down: Vec<&LocalEndpoint> =
        controller.endpoints.iter().filter(|endpoint| endpoint.state == LocalEngineState::Unreachable).collect();
    let Some(first) = down.first() else { return };
    let error = first.error.as_deref().unwrap_or("It did not answer.");
    let last = models(down.iter().copied());
    let mut detail = format!("{} · {}: {error}", controller.name, place(first));
    if !last.is_empty() {
        let _ = write!(detail, " It last served {last}");
        if let Some(since) = confirmed(first, now) {
            let _ = write!(detail, ", {since}");
        }
        detail.push('.');
    }
    let summary = format!("Engine not answering: {error}");
    controller.headline = format!("The engine on {} is not answering", controller.name);
    controller.summary = summary;
    controller.detail = detail;
}

fn idle(controller: &mut LocalController) {
    controller.headline = format!("No model loaded on {}", controller.name);
    let empty = controller.endpoints.iter().find(|endpoint| endpoint.state == LocalEngineState::Empty);
    controller.summary = empty.map_or("No model loaded", |_| "Engine up, no model loaded").to_string();
    controller.detail = if let Some(empty) = empty {
        format!("The engine at {} answered with an empty model list.", place(empty))
    } else if let Some(failed) = controller.jobs.iter().find(|job| job.failed) {
        failed.detail.clone()
    } else if let Some(elsewhere) = &controller.elsewhere {
        format!("{} is loaded on {}.", elsewhere.models, elsewhere.name)
    } else if controller.has_controller {
        format!("{} is idle. Load a model from the registry to serve it.", controller.name)
    } else {
        format!("No engine answers on {}.", controller.name)
    };
}

pub(super) fn describe(controllers: &mut [LocalController], now: i64) {
    for controller in controllers.iter_mut() {
        controller.status = status(controller);
    }
    let loaded_elsewhere: Vec<LocalElsewhere> = controllers
        .iter()
        .filter(|controller| controller.status == LocalMachineStatus::Serving)
        .map(|controller| {
            let loaded = controller.endpoints.iter().filter(|endpoint| endpoint.state == LocalEngineState::Loaded);
            LocalElsewhere { url: controller.url.clone(), name: controller.name.clone(), models: models(loaded) }
        })
        .collect();
    for controller in controllers.iter_mut() {
        controller.elsewhere = (controller.status != LocalMachineStatus::Serving)
            .then(|| loaded_elsewhere.iter().find(|other| other.url != controller.url).cloned())
            .flatten();
        controller.note = (!controller.has_controller).then(|| {
            format!(
                "Hardware, decode and token figures need a Local controller on {}. Add one in Settings → Local.",
                controller.name
            )
        });
        match controller.status {
            LocalMachineStatus::Serving => serving(controller, now),
            LocalMachineStatus::EngineUnreachable => unreachable(controller, now),
            LocalMachineStatus::NoModel => idle(controller),
            LocalMachineStatus::Loading => {
                let job = controller.jobs.iter().find(|job| !job.failed);
                controller.headline =
                    format!("Loading {} on {}", job.map_or("a model", |job| job.recipe_id.as_str()), controller.name);
                controller.detail = job.map(|job| job.detail.clone()).unwrap_or_default();
                controller.summary = job.map(|job| format!("Loading {}", job.recipe_id)).unwrap_or_default();
            }
            LocalMachineStatus::Offline => {
                let last = models(&controller.endpoints);
                let error = controller.error.as_deref().unwrap_or("Its controller does not answer.");
                let detail = if last.is_empty() {
                    format!("{error} It shows live figures again once it reconnects.")
                } else {
                    format!("{error} It last ran {last}. It shows live figures again once it reconnects.")
                };
                controller.summary = error.to_string();
                controller.headline = format!("{} is offline", controller.name);
                controller.detail = detail;
            }
        }
    }
}
