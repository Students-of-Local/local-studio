use std::borrow::Cow;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::de::DeserializeOwned;
use serde::Serialize;

use super::model::{Keybinding, Settings};
use super::trimmed;

const DEFAULT_KEYBINDINGS: &[(&str, &str, Option<&str>)] = &[
    ("sidebar.toggle", "cmd+b", None),
    ("navigation.back", "cmd+[", Some("!terminalFocus")),
    ("navigation.forward", "cmd+]", Some("!terminalFocus")),
    ("focus.next", "cmd+option+right", None),
    ("focus.previous", "cmd+option+left", None),
    ("focus.cycle", "f6", None),
    ("focus.cycleBack", "shift+f6", None),
    ("focus.composer", "cmd+l", Some("!terminalFocus")),
    ("rightPanel.previousTab", "ctrl+cmd+left", None),
    ("rightPanel.nextTab", "ctrl+cmd+right", None),
    ("terminal.toggle", "cmd+j", None),
    ("rightPanel.toggle", "cmd+option+b", None),
    ("terminal.split", "cmd+d", Some("terminalFocus")),
    ("terminal.splitVertical", "cmd+shift+d", Some("terminalFocus")),
    ("terminal.new", "cmd+n", Some("terminalFocus")),
    ("terminal.close", "cmd+w", Some("terminalFocus")),
    ("rightPanel.close", "cmd+w", Some("!terminalFocus")),
    ("thread.close", "cmd+w", Some("!terminalFocus")),
    ("diff.toggle", "cmd+d", Some("!terminalFocus")),
    ("preview.toggle", "cmd+shift+j", None),
    ("preview.refresh", "cmd+r", Some("previewFocus")),
    ("preview.focusUrl", "cmd+l", Some("previewFocus")),
    ("preview.zoomIn", "cmd+=", Some("previewFocus")),
    ("preview.zoomOut", "cmd+-", Some("previewFocus")),
    ("preview.resetZoom", "cmd+0", Some("previewFocus")),
    ("commandPalette.toggle", "cmd+k", Some("!terminalFocus")),
    ("filePicker.toggle", "cmd+p", Some("!terminalFocus")),
    ("projectSearch.toggle", "cmd+shift+f", Some("!terminalFocus")),
    ("usage.open", "cmd+u", Some("!terminalFocus")),
    ("theme.select", "cmd+option+a", Some("!terminalFocus")),
    ("appearance.cycle", "cmd+option+shift+a", Some("!terminalFocus")),
    ("themeEditor.toggle", "cmd+option+shift+t", None),
    ("composer.stash", "cmd+s", Some("!terminalFocus")),
    ("thread.steerQueuedMessage", "cmd+shift+return", Some("!terminalFocus")),
    ("chat.new", "cmd+n", Some("!terminalFocus")),
    ("chat.newLocal", "cmd+shift+n", Some("!terminalFocus")),
    ("chat.newWithoutProject", "cmd+option+n", Some("!terminalFocus")),
    ("chat.newTab", "cmd+t", None),
    ("modelPicker.toggle", "cmd+shift+m", Some("!terminalFocus")),
    ("composer.effort", "cmd+shift+e", Some("!terminalFocus")),
    ("composer.workspace", "cmd+shift+x", Some("!terminalFocus")),
    ("composer.branch", "cmd+shift+g", Some("!terminalFocus")),
    ("composer.previousWorktree", "cmd+shift+l", Some("!terminalFocus")),
    ("pullRequest.copyNumber", "cmd+shift+k", Some("!terminalFocus")),
    ("modelPicker.previousProvider", "cmd+shift+up", Some("modelPickerOpen")),
    ("modelPicker.nextProvider", "cmd+shift+down", Some("modelPickerOpen")),
    ("editor.openFavorite", "cmd+o", None),
    ("thread.previous", "cmd+shift+[", None),
    ("thread.next", "cmd+shift+]", None),
    ("thread.recentNext", "ctrl+tab", None),
    ("thread.recentPrevious", "ctrl+shift+tab", None),
    ("timeline.copyMessage", "cmd+c", Some("timelineFocus")),
    ("thread.copyReference", "cmd+shift+c", Some("!terminalFocus")),
    ("thread.settle", "cmd+shift+s", Some("!terminalFocus")),
    ("thread.pin", "cmd+shift+p", Some("!terminalFocus")),
    ("thread.undo", "cmd+z", Some("!terminalFocus && !editableFocus")),
    ("thread.jump.1", "cmd+1", Some("isDesktop")),
    ("thread.jump.2", "cmd+2", Some("isDesktop")),
    ("thread.jump.3", "cmd+3", Some("isDesktop")),
    ("thread.jump.4", "cmd+4", Some("isDesktop")),
    ("thread.jump.5", "cmd+5", Some("isDesktop")),
    ("thread.jump.6", "cmd+6", Some("isDesktop")),
    ("thread.jump.7", "cmd+7", Some("isDesktop")),
    ("thread.jump.8", "cmd+8", Some("isDesktop")),
    ("thread.jump.9", "cmd+9", Some("isDesktop")),
    ("modelPicker.jump.1", "cmd+1", Some("modelPickerOpen && isDesktop")),
    ("modelPicker.jump.2", "cmd+2", Some("modelPickerOpen && isDesktop")),
    ("modelPicker.jump.3", "cmd+3", Some("modelPickerOpen && isDesktop")),
    ("modelPicker.jump.4", "cmd+4", Some("modelPickerOpen && isDesktop")),
    ("modelPicker.jump.5", "cmd+5", Some("modelPickerOpen && isDesktop")),
    ("modelPicker.jump.6", "cmd+6", Some("modelPickerOpen && isDesktop")),
    ("modelPicker.jump.7", "cmd+7", Some("modelPickerOpen && isDesktop")),
    ("modelPicker.jump.8", "cmd+8", Some("modelPickerOpen && isDesktop")),
    ("modelPicker.jump.9", "cmd+9", Some("modelPickerOpen && isDesktop")),
    ("usage.cost", "c", Some("usagePageOpen")),
    ("usage.tokens", "t", Some("usagePageOpen")),
    ("usage.limits", "l", Some("usagePageOpen")),
    ("usage.period.day", "cmd+shift+1", Some("usagePageOpen")),
    ("usage.period.week", "cmd+shift+2", Some("usagePageOpen")),
    ("usage.period.month", "cmd+shift+3", Some("usagePageOpen")),
    ("usage.period.quarter", "cmd+shift+4", Some("usagePageOpen")),
    ("snapshot.capture", "cmd+option+shift+s", None),
];

fn push_title_case(out: &mut String, segment: &str) {
    let mut spaced = String::with_capacity(segment.len() * 2);
    let mut previous: Option<char> = None;
    for character in segment.chars() {
        if character.is_uppercase()
            && previous.is_some_and(|previous| previous.is_lowercase() || previous.is_ascii_digit())
        {
            spaced.push(' ');
        }
        spaced.push(character);
        previous = Some(character);
    }
    for (index, word) in spaced.split(['-', '_', ' ']).filter(|word| !word.is_empty()).enumerate() {
        if index > 0 {
            out.push(' ');
        }
        let mut chars = word.chars();
        if let Some(first) = chars.next() {
            out.extend(first.to_uppercase());
            out.push_str(chars.as_str());
        }
    }
}

const COMMAND_TITLES: &[(&str, &str)] = &[
    ("thread.copyReference", "Pull Request: Copy Link or Thread ID"),
    ("usage.cost", "Usage: Cost"),
    ("usage.tokens", "Usage: Tokens"),
    ("usage.limits", "Usage: Limits"),
    ("usage.period.day", "Usage: Period: Past 24h"),
    ("usage.period.week", "Usage: Period: 7 days"),
    ("usage.period.month", "Usage: Period: 30 days"),
    ("usage.period.quarter", "Usage: Period: 90 days"),
    ("snapshot.capture", "SnapShot: Capture"),
    ("chat.newTab", "Chat: New in Current Project"),
    ("focus.cycle", "Focus: Next Region"),
    ("focus.cycleBack", "Focus: Previous Region"),
    ("focus.next", "Focus: Next Region (Arrow)"),
    ("focus.previous", "Focus: Previous Region (Arrow)"),
    ("thread.recentNext", "Thread: Next Recent"),
    ("thread.recentPrevious", "Thread: Previous Recent"),
];

pub(crate) fn command_title(command: &str) -> String {
    if let Some((_, title)) = COMMAND_TITLES.iter().find(|(known, _)| *known == command) {
        return (*title).to_string();
    }
    let mut title = String::with_capacity(command.len() * 2);
    for (index, segment) in command.split('.').enumerate() {
        if index > 0 {
            title.push_str(": ");
        }
        push_title_case(&mut title, segment);
    }
    title
}

pub(crate) fn is_known_command(command: &str) -> bool {
    DEFAULT_KEYBINDINGS.iter().any(|(known, _, _)| *known == command)
}

pub(crate) fn keybindings(overrides: &BTreeMap<String, Option<String>>) -> Vec<Keybinding> {
    DEFAULT_KEYBINDINGS
        .iter()
        .map(|(command, shortcut, when)| Keybinding {
            command: (*command).to_string(),
            title: command_title(command),
            shortcut: overrides.get(*command).cloned().unwrap_or_else(|| Some((*shortcut).to_string())),
            default_shortcut: Some((*shortcut).to_string()),
            when: when.map(str::to_string),
        })
        .collect()
}

#[expect(clippy::disallowed_methods, reason = "a shortcut is a lookup key that ignores case")]
fn lowered(shortcut: &str) -> String {
    shortcut.trim().to_lowercase()
}

const MODIFIERS: [(&str, &[&str]); 4] = [
    ("cmd", &["cmd", "command", "meta", "mod", "⌘"]),
    ("ctrl", &["ctrl", "control", "⌃"]),
    ("option", &["option", "opt", "alt", "⌥"]),
    ("shift", &["shift", "⇧"]),
];

const KEY_ALIASES: [(&str, &str); 7] = [
    ("enter", "return"),
    ("esc", "escape"),
    ("arrowup", "up"),
    ("arrowdown", "down"),
    ("arrowleft", "left"),
    ("arrowright", "right"),
    ("backspace", "delete"),
];

pub(crate) fn normalize_shortcut(shortcut: &str) -> Result<String, String> {
    let lowered = lowered(shortcut);
    if lowered.is_empty() {
        return Err("Shortcut is empty.".to_string());
    }
    let (body, plus_key) = match lowered.strip_suffix("++") {
        Some(body) => (body, true),
        None if lowered == "+" => ("", true),
        None => (lowered.as_str(), false),
    };
    let mut modifiers = [false; 4];
    let mut key: Option<&str> = plus_key.then_some("+");
    for token in body.split('+').filter(|token| !token.is_empty()) {
        let index = MODIFIERS.iter().position(|(_, names)| names.contains(&token));
        if let Some(modifier) = index.and_then(|index| modifiers.get_mut(index)) {
            *modifier = true;
            continue;
        }
        if key.is_some() {
            return Err(format!("`{shortcut}` has more than one key."));
        }
        key = Some(KEY_ALIASES.iter().find(|(alias, _)| *alias == token).map_or(token, |(_, name)| *name));
    }
    let key = key.ok_or_else(|| format!("`{shortcut}` has no key."))?;
    let mut normalized = String::with_capacity(lowered.len());
    for ((name, _), _) in MODIFIERS.iter().zip(modifiers).filter(|(_, on)| *on) {
        normalized.push_str(name);
        normalized.push('+');
    }
    normalized.push_str(key);
    Ok(normalized)
}

pub(crate) fn read_existing(path: &Path) -> Result<Option<Vec<u8>>, String> {
    match std::fs::read(path) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(format!("could not read {}: {error}", path.display())),
    }
}

pub(crate) fn invalid(path: &Path, error: &serde_json::Error) -> String {
    format!("{} is invalid and was ignored: {error}", path.display())
}

pub(crate) fn load_json<T: DeserializeOwned + Default>(path: &Path) -> (T, Option<String>) {
    let parsed = read_existing(path).and_then(|bytes| {
        bytes.map_or_else(
            || Ok(T::default()),
            |bytes| serde_json::from_slice(&bytes).map_err(|error| invalid(path, &error)),
        )
    });
    parsed.map_or_else(|problem| (T::default(), Some(problem)), |value| (value, None))
}

pub(crate) fn save_json<T: Serialize>(path: &Path, value: &T) -> Result<(), String> {
    let bytes = serde_json::to_vec_pretty(value).map_err(|error| error.to_string())?;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    }
    let file_name = path.file_name().map_or(Cow::Borrowed("settings"), |name| name.to_string_lossy());
    let temporary: PathBuf = path.with_file_name(format!(".{file_name}.{}.tmp", std::process::id()));
    std::fs::write(&temporary, bytes).map_err(|error| format!("could not write {}: {error}", temporary.display()))?;
    std::fs::rename(&temporary, path).map_err(|error| {
        let _ = std::fs::remove_file(&temporary);
        format!("could not save {}: {error}", path.display())
    })
}

pub(crate) fn sanitize(mut settings: Settings) -> Settings {
    settings.auto_settle_inactive_days = settings.auto_settle_inactive_days.clamp(1, 90);
    settings.contrast = settings.contrast.clamp(50, 200);
    settings.glass_opacity = settings.glass_opacity.min(100);
    settings.interface_font_size = settings.interface_font_size.clamp(9, 24);
    settings.prompt_font_size = settings.prompt_font_size.clamp(9, 24);
    settings.code_font_size = settings.code_font_size.clamp(8, 24);
    settings.terminal_font_size = settings.terminal_font_size.clamp(8, 24);
    settings.terminal_scrollback = settings.terminal_scrollback.min(1_000_000);
    settings.worktree_cleanup_after_days = settings.worktree_cleanup_after_days.map(|days| days.max(1));
    settings.local_controller_url = trimmed(settings.local_controller_url);
    let url_end = settings.local_controller_url.trim_end_matches('/').len();
    settings.local_controller_url.truncate(url_end);
    settings.fleet_key = trimmed(settings.fleet_key);
    settings
}
