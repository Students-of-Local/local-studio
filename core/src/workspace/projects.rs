use std::collections::BTreeMap;
use std::path::Path;
use std::sync::PoisonError;

use serde::{Deserialize, Serialize};

use super::git::slug;
use super::model::{ProjectScript, ProjectSettings, Settings};
use super::terminal::Launch;
use super::{files, settings, trimmed, ProjectAdder, Workspace};
use crate::model::{NoticeLevel, Update};
use crate::session::{Loose, Text};

const PROJECT_FILE: &str = "local-studio.json";
const MAX_SCRIPTS: usize = 50;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub(crate) struct ProjectEntry {
    pub(crate) scripts: Vec<ProjectScript>,
    pub(crate) settings: ProjectSettings,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub(crate) struct ProjectFile {
    pub(crate) projects: BTreeMap<String, ProjectEntry>,
}

pub(crate) fn effective(mut settings: Settings, overrides: &ProjectSettings) -> Settings {
    if overrides.default_provider.is_some() {
        settings.default_provider.clone_from(&overrides.default_provider);
    }
    if overrides.default_model.is_some() {
        settings.default_model.clone_from(&overrides.default_model);
    }
    if overrides.default_thinking_level.is_some() {
        settings.default_thinking_level.clone_from(&overrides.default_thinking_level);
    }
    if let Some(workspace) = overrides.new_thread_workspace {
        settings.new_thread_workspace = workspace;
    }
    if let Some(origin) = overrides.new_worktrees_start_from_origin {
        settings.new_worktrees_start_from_origin = origin;
    }
    settings
}

pub(crate) fn sanitize_overrides(mut overrides: ProjectSettings) -> ProjectSettings {
    let clean = |value: Option<String>| value.map(trimmed).filter(|text| !text.is_empty());
    overrides.default_provider = clean(overrides.default_provider);
    overrides.default_model = clean(overrides.default_model);
    overrides.default_thinking_level = clean(overrides.default_thinking_level);
    overrides
}

#[expect(clippy::disallowed_methods, reason = "a key binding is a lookup key that ignores case")]
fn binding_key(key: &str) -> String {
    key.trim().to_lowercase()
}

pub(crate) fn sanitize_scripts(scripts: Vec<ProjectScript>) -> Vec<ProjectScript> {
    let mut kept: Vec<ProjectScript> = Vec::with_capacity(scripts.len().min(MAX_SCRIPTS));
    for mut script in scripts {
        if kept.len() == MAX_SCRIPTS {
            break;
        }
        script.name = trimmed(script.name);
        script.command = trimmed(script.command);
        if script.name.is_empty() || script.command.is_empty() {
            continue;
        }
        script.icon = script.icon.map(trimmed).filter(|icon| !icon.is_empty());
        script.keybinding = script.keybinding.as_deref().map(binding_key).filter(|key| !key.is_empty());
        let source = if script.id.trim().is_empty() { script.name.as_str() } else { script.id.trim() };
        let mut base = slug(source);
        base.make_ascii_lowercase();
        let mut id = None;
        let mut suffix = 2;
        while kept.iter().any(|other| other.id.as_str() == id.as_deref().unwrap_or(base.as_str())) {
            id = Some(format!("{base}-{suffix}"));
            suffix += 1;
        }
        script.id = id.unwrap_or(base);
        kept.push(script);
    }
    kept
}

fn strip_jsonc(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    let mut in_string = false;
    while let Some(character) = chars.next() {
        if in_string {
            out.push(character);
            if character == '\\' {
                if let Some(next) = chars.next() {
                    out.push(next);
                }
            } else if character == '"' {
                in_string = false;
            }
            continue;
        }
        match character {
            '"' => {
                in_string = true;
                out.push(character);
            }
            '/' if chars.peek() == Some(&'/') => {
                for next in chars.by_ref() {
                    if next == '\n' {
                        out.push('\n');
                        break;
                    }
                }
            }
            '/' if chars.peek() == Some(&'*') => {
                chars.next();
                let mut previous = ' ';
                for next in chars.by_ref() {
                    if previous == '*' && next == '/' {
                        break;
                    }
                    previous = next;
                }
            }
            _ => out.push(character),
        }
    }
    remove_trailing_commas(&out)
}

fn remove_trailing_commas(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut in_string = false;
    let mut characters = text.chars();
    while let Some(character) = characters.next() {
        if in_string {
            out.push(character);
            if character == '\\' {
                if let Some(next) = characters.next() {
                    out.push(next);
                }
            } else if character == '"' {
                in_string = false;
            }
        } else if character == '"' {
            in_string = true;
            out.push(character);
        } else if character == ',' {
            let next = characters.clone().find(|next| !next.is_whitespace());
            if !matches!(next, Some('}' | ']')) {
                out.push(character);
            }
        } else {
            out.push(character);
        }
    }
    out
}

#[derive(Deserialize)]
struct ImportFile<'a> {
    #[serde(borrow, default)]
    scripts: Loose<Vec<Loose<ImportScript<'a>>>>,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct ImportScript<'a> {
    #[serde(borrow, default)]
    id: Text<'a>,
    #[serde(borrow, default)]
    name: Text<'a>,
    #[serde(borrow, default)]
    command: Text<'a>,
    #[serde(borrow, default)]
    icon: Text<'a>,
    #[serde(borrow, default)]
    keybinding: Text<'a>,
    #[serde(default)]
    run_on_worktree_create: Loose<bool>,
    #[serde(default)]
    run_on_worktree_setup: Loose<bool>,
    #[serde(default, rename = "async")]
    background: Loose<bool>,
    #[serde(default)]
    wait_for_setup: Loose<bool>,
}

impl ImportScript<'_> {
    fn script(&self) -> ProjectScript {
        let text = |text: &Text<'_>| text.get().unwrap_or_default().to_string();
        let filled = |text: &Text<'_>| text.filled().map(str::to_string);
        ProjectScript {
            id: text(&self.id),
            name: text(&self.name),
            command: text(&self.command),
            icon: filled(&self.icon),
            keybinding: filled(&self.keybinding),
            run_on_worktree_setup: self
                .run_on_worktree_create
                .value()
                .or_else(|| self.run_on_worktree_setup.value())
                .unwrap_or(false),
            wait_for_setup: self
                .background
                .value()
                .map(|background| !background)
                .or_else(|| self.wait_for_setup.value())
                .unwrap_or(false),
        }
    }
}

pub(crate) fn import(root: &Path) -> Result<Vec<ProjectScript>, String> {
    let Ok(text) = std::fs::read_to_string(root.join(PROJECT_FILE)) else {
        return Err(format!("No {PROJECT_FILE} at the project root."));
    };
    let text = strip_jsonc(&text);
    let file: ImportFile<'_> =
        serde_json::from_str(&text).map_err(|error| format!("{PROJECT_FILE} is not valid JSON: {error}"))?;
    let empty = ImportScript::default();
    let entries = file.scripts.get().map_or(&[][..], Vec::as_slice);
    Ok(entries.iter().map(|entry| entry.get().unwrap_or(&empty).script()).collect())
}

pub(crate) fn merge_imported(mut merged: Vec<ProjectScript>, imported: Vec<ProjectScript>) -> Vec<ProjectScript> {
    for mut script in imported {
        match merged.iter_mut().find(|current| current.name.eq_ignore_ascii_case(script.name.trim())) {
            Some(current) => {
                let id = std::mem::take(&mut current.id);
                let keybinding = script.keybinding.take().or_else(|| current.keybinding.take());
                *current = ProjectScript { id, keybinding, ..script };
            }
            None => merged.push(script),
        }
    }
    sanitize_scripts(merged)
}

impl Workspace {
    pub(crate) fn project_entry(&self, project: &str) -> ProjectEntry {
        self.read_project(project, |entry| entry.cloned().unwrap_or_default())
    }

    pub(super) fn read_project<T>(&self, project: &str, read: impl FnOnce(Option<&ProjectEntry>) -> T) -> T {
        read(self.inner.project_file.lock().unwrap_or_else(PoisonError::into_inner).projects.get(project))
    }

    pub(crate) fn effective_settings(&self, project: Option<&str>) -> Settings {
        let global = self.current_settings();
        match project {
            Some(project) => self.read_project(project, |entry| match entry {
                Some(entry) => effective(global, &entry.settings),
                None => global,
            }),
            None => global,
        }
    }

    pub(crate) fn set_project_adder(&self, adder: ProjectAdder) {
        *self.inner.project_adder.lock().unwrap_or_else(PoisonError::into_inner) = Some(adder);
    }

    fn push_project(&self, project: String) {
        let entry = self.project_entry(&project);
        let effective = effective(self.current_settings(), &entry.settings);
        self.push(Update::ProjectScripts { project: project.clone(), scripts: entry.scripts });
        self.push(Update::ProjectSettings { project, effective, settings: entry.settings });
    }

    pub(crate) fn push_overridden_projects(&self) {
        let projects: Vec<String> = self
            .inner
            .project_file
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .projects
            .iter()
            .filter(|(_, entry)| entry.settings != ProjectSettings::default())
            .map(|(project, _)| project.clone())
            .collect();
        for project in projects {
            self.push_project(project);
        }
    }

    fn edit_project(&self, project: String, change: impl FnOnce(&mut ProjectEntry)) {
        let snapshot = {
            let mut file = self.inner.project_file.lock().unwrap_or_else(PoisonError::into_inner);
            let entry = file.projects.entry(project.clone()).or_default();
            change(entry);
            if entry.scripts.is_empty() && entry.settings == ProjectSettings::default() {
                file.projects.remove(&project);
            }
            file.clone()
        };
        self.push_project(project);
        let workspace = self.clone();
        self.inner.runtime.spawn(async move {
            let _guard = workspace.inner.save_lock.lock().await;
            let path = workspace.inner.data_dir.join("project-workspace.json");
            let result = tokio::task::spawn_blocking(move || settings::save_json(&path, &snapshot))
                .await
                .map_err(|error| error.to_string())
                .and_then(|result| result);
            if let Err(message) = result {
                workspace.error(message);
            }
        });
    }

    pub(crate) fn load_project_settings(&self, project: String) {
        self.push_project(project);
    }

    pub(crate) fn set_project_scripts(&self, project: String, scripts: Vec<ProjectScript>) {
        let scripts = sanitize_scripts(scripts);
        self.edit_project(project, move |entry| entry.scripts = scripts);
    }

    pub(crate) fn update_project_settings(&self, project: String, overrides: ProjectSettings) {
        let overrides = sanitize_overrides(overrides);
        self.edit_project(project, move |entry| entry.settings = overrides);
    }

    pub(crate) fn import_project_scripts(&self, request: String, project: String) {
        let workspace = self.clone();
        self.answer(
            request,
            async move {
                let root = files::root(&project)?;
                let imported =
                    tokio::task::spawn_blocking(move || import(&root)).await.map_err(|error| error.to_string())??;
                let count = imported.len();
                let existing = workspace.read_project(&project, |entry| entry.map(|entry| entry.scripts.clone()));
                let merged = merge_imported(existing.unwrap_or_default(), imported);
                workspace.edit_project(project, move |entry| entry.scripts = merged);
                Ok(format!("Imported {count} script(s) from {PROJECT_FILE}."))
            },
            |request, message| vec![Update::RequestDone { request, message }],
        );
    }

    pub(crate) fn run_project_script(&self, request: String, project: String, script: String) {
        let workspace = self.clone();
        let scrollback = self.setting(|settings| settings.terminal_scrollback);
        self.inner.runtime.spawn_blocking(move || {
            let inner = &workspace.inner;
            let found = workspace.read_project(&project, |entry| {
                entry?.scripts.iter().find(|candidate| candidate.id == script).map(|found| found.command.clone())
            });
            let Some(command) = found else {
                workspace.push(Update::RequestFailed { request, message: format!("Unknown project script {script}.") });
                return;
            };
            let opened = files::root(&project).and_then(|root| {
                let launch = Launch { cwd: &root, cols: 120, rows: 32, scrollback };
                inner.terminals.open(&inner.mailbox, request.clone(), &launch)
            });
            match opened {
                Ok(terminal) => {
                    let mut line = command.into_bytes();
                    line.push(b'\n');
                    if let Err(message) = inner.terminals.write(&terminal, line) {
                        inner.mailbox.notice(NoticeLevel::Error, message);
                    }
                }
                Err(message) => workspace.push(Update::RequestFailed { request, message }),
            }
        });
    }

    pub(crate) fn add_project_path(&self, path: String) {
        let adder = self.inner.project_adder.lock().unwrap_or_else(PoisonError::into_inner).clone();
        match adder {
            Some(adder) => adder(path),
            None => self.inner.mailbox.notice(NoticeLevel::Warning, "Add the cloned folder as a project manually."),
        }
    }
}
