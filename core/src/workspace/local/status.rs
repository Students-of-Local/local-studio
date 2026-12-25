use std::fmt::Write as _;

use crate::workspace::model::{
    LocalController, LocalElsewhere, LocalEndpoint, LocalEngineState, LocalJob, LocalMachineStatus,
};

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

struct Words {
    status: LocalMachineStatus,
    headline: String,
    detail: String,
    summary: String,
}

fn is_offline(controller: &LocalController) -> bool {
    controller.has_controller && !controller.reachable
}

fn in_state(controller: &LocalController, state: LocalEngineState) -> impl Iterator<Item = &LocalEndpoint> + '_ {
    controller.endpoints.iter().filter(move |endpoint| endpoint.state == state)
}

fn loaded(controller: &LocalController) -> Option<&LocalEndpoint> {
    in_state(controller, LocalEngineState::Loaded).next().filter(|_| !is_offline(controller))
}

fn serving(controller: &LocalController, first: &LocalEndpoint, now: i64) -> Words {
    let names = models(in_state(controller, LocalEngineState::Loaded));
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
    let more = in_state(controller, LocalEngineState::Loaded).skip(1).count();
    if more > 0 {
        let _ = write!(detail, " · {more} more engine{} running", if more == 1 { "" } else { "s" });
    }
    Words { status: LocalMachineStatus::Serving, headline: names, detail, summary }
}

fn unreachable(controller: &LocalController, first: &LocalEndpoint, now: i64) -> Words {
    let error = first.error.as_deref().unwrap_or("It did not answer.");
    let last = models(in_state(controller, LocalEngineState::Unreachable));
    let mut detail = format!("{} · {}: {error}", controller.name, place(first));
    if !last.is_empty() {
        let _ = write!(detail, " It last served {last}");
        if let Some(since) = confirmed(first, now) {
            let _ = write!(detail, ", {since}");
        }
        detail.push('.');
    }
    Words {
        status: LocalMachineStatus::EngineUnreachable,
        headline: format!("The engine on {} is not answering", controller.name),
        detail,
        summary: format!("Engine not answering: {error}"),
    }
}

fn idle(controller: &LocalController, elsewhere: Option<&LocalElsewhere>) -> Words {
    let empty = in_state(controller, LocalEngineState::Empty).next();
    let summary = empty.map_or("No model loaded", |_| "Engine up, no model loaded").to_string();
    let detail = if let Some(empty) = empty {
        format!("The engine at {} answered with an empty model list.", place(empty))
    } else if let Some(failed) = controller.jobs.iter().find(|job| job.failed) {
        failed.detail.clone()
    } else if let Some(elsewhere) = elsewhere {
        format!("{} is loaded on {}.", elsewhere.models, elsewhere.name)
    } else if controller.has_controller {
        format!("{} is idle. Load a model from the registry to serve it.", controller.name)
    } else {
        format!("No engine answers on {}.", controller.name)
    };
    Words {
        status: LocalMachineStatus::NoModel,
        headline: format!("No model loaded on {}", controller.name),
        detail,
        summary,
    }
}

fn loading(controller: &LocalController, job: &LocalJob) -> Words {
    Words {
        status: LocalMachineStatus::Loading,
        headline: format!("Loading {} on {}", job.recipe_id, controller.name),
        detail: job.detail.clone(),
        summary: format!("Loading {}", job.recipe_id),
    }
}

fn offline(controller: &LocalController) -> Words {
    let last = models(&controller.endpoints);
    let error = controller.error.as_deref().unwrap_or("Its controller does not answer.");
    let stop = if error.ends_with('.') { "" } else { "." };
    let detail = if last.is_empty() {
        format!("{error}{stop} It shows live figures again once it reconnects.")
    } else {
        format!("{error}{stop} It last ran {last}. It shows live figures again once it reconnects.")
    };
    Words {
        status: LocalMachineStatus::Offline,
        headline: format!("{} is offline", controller.name),
        detail,
        summary: error.to_string(),
    }
}

pub(super) fn describe(controllers: &mut [LocalController], now: i64) {
    let hosts: Vec<LocalElsewhere> = controllers
        .iter()
        .filter(|controller| loaded(controller).is_some())
        .map(|controller| LocalElsewhere {
            url: controller.url.clone(),
            name: controller.name.clone(),
            models: models(in_state(controller, LocalEngineState::Loaded)),
        })
        .collect();
    for controller in controllers.iter_mut() {
        let engine = loaded(controller);
        let elsewhere = hosts.iter().find(|other| engine.is_none() && other.url != controller.url).cloned();
        let words = if let Some(first) = engine {
            serving(controller, first, now)
        } else if is_offline(controller) {
            offline(controller)
        } else if let Some(job) = controller.jobs.iter().find(|job| !job.failed) {
            loading(controller, job)
        } else if let Some(first) = in_state(controller, LocalEngineState::Unreachable).next() {
            unreachable(controller, first, now)
        } else {
            idle(controller, elsewhere.as_ref())
        };
        controller.elsewhere = elsewhere;
        controller.note = (!controller.has_controller).then(|| {
            format!(
                "Hardware, decode and token figures need a Local controller on {}. Add one in Settings → Local.",
                controller.name
            )
        });
        controller.status = words.status;
        controller.headline = words.headline;
        controller.detail = words.detail;
        controller.summary = words.summary;
    }
}
