use serde_json::Value;

const WINDOWS: &str = "computer_windows";
pub(crate) const OBSERVE: &str = "computer_observe";
const ACT: &str = "computer_act";

pub(crate) fn is_tool(name: &str) -> bool {
    matches!(name, WINDOWS | OBSERVE | ACT)
}

pub(crate) fn drives(name: &str) -> bool {
    matches!(name, OBSERVE | ACT)
}

pub(crate) fn label(target: Option<&str>) -> String {
    format!("Using {}", target.unwrap_or("your computer"))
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
