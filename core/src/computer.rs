use serde_json::Value;

use crate::model::{
    ComputerCall, ComputerPermission, ComputerRefusal, ComputerStep, ComputerWindow, ImageSize, ToolImage,
};

const WINDOWS: &str = "computer_windows";
const OBSERVE: &str = "computer_observe";
const ACT: &str = "computer_act";

pub(crate) fn is_tool(name: &str) -> bool {
    matches!(name, WINDOWS | OBSERVE | ACT)
}

pub(crate) fn target(name: &str, args: &Value) -> Option<String> {
    let text = |value: &Value, key: &str| {
        value.get(key).and_then(Value::as_str).map(str::trim).filter(|text| !text.is_empty()).map(str::to_string)
    };
    let named = |value: &Value| match (text(value, "app"), text(value, "title")) {
        (Some(app), Some(title)) => Some(format!("{app}: {title}")),
        (Some(only), None) | (None, Some(only)) => Some(only),
        (None, None) => text(value, "id"),
    };
    match name {
        WINDOWS => named(args),
        OBSERVE | ACT => args.get("window").and_then(named),
        _ => None,
    }
}

pub(crate) fn call(name: &str, is_error: bool, details: Option<&Value>, images: &[ToolImage]) -> Option<ComputerCall> {
    let details = details.filter(|details| !details.is_null())?;
    if is_error {
        return match details.get("outcome")?.as_str()? {
            "refused" => Some(ComputerCall::Refused { refusal: refusal(details.get("reason")?) }),
            "unverified" => Some(ComputerCall::Unverified),
            _ => None,
        };
    }
    match name {
        WINDOWS => {
            let windows = details.get("windows")?.as_array()?.len();
            Some(ComputerCall::Listed { windows: u32::try_from(windows).unwrap_or(u32::MAX) })
        }
        OBSERVE => Some(ComputerCall::Observed { window: window(details, images)? }),
        ACT => {
            let steps = details.get("steps")?.as_array()?.iter().map(step).collect::<Option<Vec<_>>>()?;
            let after = details.get("after").and_then(|after| window(after, images));
            Some(ComputerCall::Acted { steps, after })
        }
        _ => None,
    }
}

fn window(details: &Value, images: &[ToolImage]) -> Option<ComputerWindow> {
    let seen = details.get("window")?;
    let size = |key: &str| details.get("screenshot")?.get(key)?.as_u64().and_then(|value| u32::try_from(value).ok());
    let screenshot = match (size("width"), size("height")) {
        (Some(width), Some(height)) if !images.is_empty() => Some(ImageSize { width, height }),
        _ => None,
    };
    Some(ComputerWindow {
        app: seen.get("app")?.as_str()?.to_string(),
        title: seen.get("title")?.as_str()?.to_string(),
        screenshot,
    })
}

fn step(effect: &Value) -> Option<ComputerStep> {
    match effect.get("effect")?.as_str()? {
        "confirmed" => Some(ComputerStep::Confirmed),
        "unverifiable" => Some(ComputerStep::Unverifiable),
        "refused" => Some(ComputerStep::Refused { refusal: refusal(effect.get("reason")?) }),
        _ => None,
    }
}

fn refusal(reason: &Value) -> ComputerRefusal {
    let data = |key: &str| reason.get("data").and_then(|data| data.get(key)).and_then(Value::as_str);
    match reason.get("kind").and_then(Value::as_str) {
        Some("not_permitted") => match data("permission") {
            Some("screen_recording") => {
                ComputerRefusal::NotPermitted { permission: ComputerPermission::ScreenRecording }
            }
            Some("accessibility") => ComputerRefusal::NotPermitted { permission: ComputerPermission::Accessibility },
            Some("input_monitoring") => {
                ComputerRefusal::NotPermitted { permission: ComputerPermission::InputMonitoring }
            }
            _ => ComputerRefusal::Other,
        },
        Some("unsupported") if data("feature") == Some("wayland") => ComputerRefusal::WaylandOnly,
        _ => ComputerRefusal::Other,
    }
}
