use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::iter::Peekable;
use std::path::Path;
use std::str::Chars;
use std::sync::PoisonError;

use serde::{Deserialize, Serialize};

use super::git::slug;
use super::model::{ProjectScript, ProjectSettings, Settings};
use super::{blocking, files, trimmed, Workspace};
use crate::model::Update;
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
    settings.default_provider = overrides.default_provider.clone().or(settings.default_provider);
    settings.default_model = overrides.default_model.clone().or(settings.default_model);
    settings.default_thinking_level = overrides.default_thinking_level.clone().or(settings.default_thinking_level);
    settings.new_thread_workspace = overrides.new_thread_workspace.unwrap_or(settings.new_thread_workspace);
    settings.new_worktrees_start_from_origin =
        overrides.new_worktrees_start_from_origin.unwrap_or(settings.new_worktrees_start_from_origin);
    settings
}

pub(crate) fn sanitize_overrides(mut overrides: ProjectSettings) -> ProjectSettings {
    overrides.default_provider = super::nonblank(overrides.default_provider);
    overrides.default_model = super::nonblank(overrides.default_model);
    overrides.default_thinking_level = super::nonblank(overrides.default_thinking_level);
    overrides
}

#[expect(clippy::disallowed_methods, reason = "a key binding is a lookup key that ignores case")]
fn binding_key(key: &str) -> String {
    key.trim().to_lowercase()
}

pub(crate) fn sanitize_scripts(scripts: Vec<ProjectScript>) -> Vec<ProjectScript> {
    let mut kept: Vec<ProjectScript> = Vec::with_capacity(scripts.len().min(MAX_SCRIPTS));
    let named = scripts
        .into_iter()
        .map(|script| ProjectScript { name: trimmed(script.name), command: trimmed(script.command), ..script })
        .filter(|script| !script.name.is_empty() && !script.command.is_empty())
        .take(MAX_SCRIPTS);
    for mut script in named {
        script.icon = super::nonblank(script.icon);
        script.keybinding = script.keybinding.as_deref().map(binding_key).filter(|key| !key.is_empty());
        let source = Some(script.id.trim()).filter(|id| !id.is_empty()).unwrap_or(script.name.as_str());
        let mut id = slug(source);
        id.make_ascii_lowercase();
        let stem = id.len();
        let mut suffix = 2;
        while kept.iter().any(|other| other.id == id) {
            id.truncate(stem);
            let _ = write!(id, "-{suffix}");
            suffix += 1;
        }
        script.id = id;
        kept.push(script);
    }
    kept
}

fn string_char(character: char, rest: &mut impl Iterator<Item = char>, out: &mut String) -> bool {
    out.push(character);
    if character == '\\' {
        out.extend(rest.next());
        return true;
    }
    character != '"'
}

fn outside_strings(text: &str, mut outside: impl FnMut(char, &mut Peekable<Chars<'_>>, &mut String)) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    let mut in_string = false;
    while let Some(character) = chars.next() {
        if in_string {
            in_string = string_char(character, &mut chars, &mut out);
        } else if character == '"' {
            in_string = true;
            out.push(character);
        } else {
            outside(character, &mut chars, &mut out);
        }
    }
    out
}

fn strip_jsonc(text: &str) -> String {
    let stripped = outside_strings(text, |character, chars, out| match character {
        '/' if chars.peek() == Some(&'/') => out.extend(chars.find(|next| *next == '\n')),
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
    });
    remove_trailing_commas(&stripped)
}

fn remove_trailing_commas(text: &str) -> String {
    outside_strings(text, |character, chars, out| {
        if character != ',' || !matches!(chars.clone().find(|next| !next.is_whitespace()), Some('}' | ']')) {
            out.push(character);
        }
    })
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
        let found = merged.iter_mut().find(|current| current.name.eq_ignore_ascii_case(script.name.trim()));
        if let Some(current) = found {
            let id = std::mem::take(&mut current.id);
            let keybinding = script.keybinding.take().or_else(|| current.keybinding.take());
            *current = ProjectScript { id, keybinding, ..script };
        } else {
            merged.push(script);
        }
    }
    sanitize_scripts(merged)
}

impl Workspace {
    pub(super) fn read_project<T>(&self, project: &str, read: impl FnOnce(&ProjectEntry) -> T) -> T {
        let file = self.inner.project_file.lock().unwrap_or_else(PoisonError::into_inner);
        read(file.projects.get(project).unwrap_or(&ProjectEntry::default()))
    }

    pub(crate) fn effective_settings(&self, project: Option<&str>) -> Settings {
        let global = self.current_settings();
        let Some(project) = project else { return global };
        self.read_project(project, |entry| effective(global, &entry.settings))
    }

    fn push_project(&self, project: String) {
        let entry = self.read_project(&project, ProjectEntry::clone);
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
            workspace.save("project-workspace.json", snapshot).await;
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
                let imported = blocking(move || import(&root)).await?;
                let count = imported.len();
                let existing = workspace.read_project(&project, |entry| entry.scripts.clone());
                let merged = merge_imported(existing, imported);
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
            let found = workspace.read_project(&project, |entry| {
                entry.scripts.iter().find(|candidate| candidate.id == script).map(|found| found.command.clone())
            });
            let Some(command) = found else {
                workspace.push(Update::RequestFailed { request, message: format!("Unknown project script {script}.") });
                return;
            };
            if let Some(terminal) = workspace.start_terminal(request, &project, 120, 32, scrollback) {
                let mut line = command.into_bytes();
                line.push(b'\n');
                workspace.write_terminal(&terminal, line);
            }
        });
    }
}
