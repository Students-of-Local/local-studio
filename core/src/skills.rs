use std::borrow::Cow;
use std::fmt::{self, Write as _};
use std::path::Path;

use eukhe_types::slash_commands::parse_slash_command;
use serde::{Deserialize, Deserializer};

use crate::model::{CommandKind, SkillEntry, SkillSource, SlashCommand};
use crate::session::{Loose, Text};

#[derive(Clone, Copy)]
enum AppCommand {
    Model,
    Guide,
}

impl AppCommand {
    const ALL: [Self; 2] = [Self::Model, Self::Guide];

    const fn name(self) -> &'static str {
        match self {
            Self::Model => "model",
            Self::Guide => "guide",
        }
    }

    const fn description(self) -> &'static str {
        match self {
            Self::Model => "Switch the response model for this thread",
            Self::Guide => "Give this thread the Local Studio guide, then your text",
        }
    }

    fn parse(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|command| command.name() == name)
    }
}

const SESSION_COMMANDS: [(&str, &str); 6] = [
    ("compact", "Compact the conversation context"),
    ("refine", "Refine the last answer"),
    ("auto", "Toggle autonomous mode, or start it on a task"),
    ("remind", "Schedule a reminder in this session"),
    ("force", "Force the next step past a guard"),
    ("dynamic-workflow", "Start a dynamic workflow"),
];

#[derive(Debug, Clone, Default)]
pub(crate) struct Resources {
    skills: Vec<Resource>,
    templates: Vec<Resource>,
}

#[derive(Debug, Clone)]
struct Resource {
    name: String,
    file_path: String,
    description: String,
    source: SkillSource,
}

#[derive(Default, Deserialize)]
struct Listed<'a> {
    #[serde(borrow, default)]
    skills: Loose<Vec<Loose<Entry<'a>>>>,
    #[serde(borrow, default)]
    prompts: Loose<Vec<Loose<Entry<'a>>>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Entry<'a> {
    #[serde(borrow)]
    name: Cow<'a, str>,
    #[serde(borrow)]
    file_path: Cow<'a, str>,
    #[serde(borrow, default)]
    description: Text<'a>,
    #[serde(default)]
    source_info: Loose<SourceInfo>,
}

#[derive(Deserialize)]
struct SourceInfo {
    #[serde(default)]
    origin: Loose<Origin>,
    #[serde(default)]
    scope: Loose<Scope>,
}

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Origin {
    Package,
    #[serde(other)]
    Other,
}

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Scope {
    User,
    Project,
    Temporary,
    #[serde(other)]
    Other,
}

impl SourceInfo {
    fn source(&self) -> SkillSource {
        if matches!(self.origin.value(), Some(Origin::Package)) {
            return SkillSource::System;
        }
        match self.scope.value() {
            Some(Scope::User) => SkillSource::Personal,
            Some(Scope::Project) => SkillSource::Repo,
            Some(Scope::Temporary) => SkillSource::App,
            Some(Scope::Other) | None => SkillSource::System,
        }
    }
}

fn resources(list: &Loose<Vec<Loose<Entry<'_>>>>) -> Vec<Resource> {
    list.get()
        .into_iter()
        .flatten()
        .filter_map(Loose::get)
        .map(|entry| Resource {
            name: entry.name.as_ref().to_owned(),
            file_path: entry.file_path.as_ref().to_owned(),
            description: entry.description.get().unwrap_or_default().to_owned(),
            source: entry.source_info.get().map_or(SkillSource::System, SourceInfo::source),
        })
        .collect()
}

impl Resources {
    pub(crate) fn parse<'a>(data: impl Deserializer<'a>) -> Self {
        let listed = Listed::deserialize(data).unwrap_or_default();
        Self { skills: resources(&listed.skills), templates: resources(&listed.prompts) }
    }

    pub(crate) fn skills(&self) -> Vec<SkillEntry> {
        self.skills
            .iter()
            .map(|skill| SkillEntry {
                name: skill.name.clone(),
                description: skill.description.clone(),
                source: skill.source,
                path: skill.file_path.clone(),
            })
            .collect()
    }

    pub(crate) fn commands(&self) -> Vec<SlashCommand> {
        let mut commands = Vec::with_capacity(
            AppCommand::ALL.len() + SESSION_COMMANDS.len() + self.templates.len() + self.skills.len(),
        );
        commands.extend(AppCommand::ALL.into_iter().map(|command| SlashCommand {
            name: command.name().to_owned(),
            description: command.description().to_owned(),
            source: "app".to_owned(),
            kind: CommandKind::Command,
        }));
        commands.extend(SESSION_COMMANDS.iter().map(|(name, description)| SlashCommand {
            name: (*name).to_owned(),
            description: (*description).to_owned(),
            source: "session".to_owned(),
            kind: CommandKind::Command,
        }));
        commands.extend(self.templates.iter().map(|template| SlashCommand {
            name: template.name.clone(),
            description: template.description.clone(),
            source: source_label(template.source).to_owned(),
            kind: CommandKind::Template,
        }));
        commands.extend(self.skills.iter().map(|skill| SlashCommand {
            name: format!("skill:{}", skill.name),
            description: skill.description.clone(),
            source: source_label(skill.source).to_owned(),
            kind: CommandKind::Skill,
        }));
        commands
    }

    pub(crate) fn expand(&self, text: &str) -> String {
        if let Some((name, args)) = parse_slash_command(text) {
            let mut out = String::new();
            match AppCommand::parse(&name) {
                Some(AppCommand::Guide) if write_guide(&mut out) => return with_args(out, &args),
                Some(AppCommand::Guide | AppCommand::Model) | None => {}
            }
            if let Some(skill_name) = name.strip_prefix("skill:") {
                if self
                    .skills
                    .iter()
                    .find(|skill| skill.name == skill_name)
                    .is_some_and(|skill| write_skill(&mut out, skill))
                {
                    return with_args(out, &args);
                }
                return text.to_owned();
            }
            if let Some(template) = self.templates.iter().find(|template| template.name == name) {
                if let Ok(content) = std::fs::read_to_string(&template.file_path) {
                    return substitute_args(&strip_frontmatter(&content), &words(&args));
                }
            }
            return text.to_owned();
        }
        let mut out = String::new();
        let mut used: Vec<&str> = Vec::new();
        for token in text.split(|c: char| c.is_whitespace() || matches!(c, ',' | '.' | ';' | ':' | '(' | ')')) {
            let Some(name) = token.strip_prefix('$') else { continue };
            if used.contains(&name) {
                continue;
            }
            if self.skills.iter().find(|skill| skill.name == name).is_some_and(|skill| write_skill(&mut out, skill)) {
                used.push(name);
                out.push_str("\n\n");
            }
        }
        if out.is_empty() {
            return text.to_owned();
        }
        out.push_str(text);
        out
    }
}

fn with_args(mut block: String, args: &str) -> String {
    if !args.trim().is_empty() {
        block.push_str("\n\n");
        block.push_str(args);
    }
    block
}

fn write_block(out: &mut String, name: &str, location: &str, base: &dyn fmt::Display, body: &str) -> bool {
    write!(
        out,
        "<skill name=\"{name}\" location=\"{location}\">\nReferences are relative to {base}.\n\n{}\n</skill>",
        body.trim()
    )
    .is_ok()
}

fn write_guide(out: &mut String) -> bool {
    write_block(
        out,
        AppCommand::Guide.name(),
        "docs/guide.md",
        &"the root of the Local Studio repository",
        crate::GUIDE,
    )
}

fn write_skill(out: &mut String, skill: &Resource) -> bool {
    let Ok(content) = std::fs::read_to_string(&skill.file_path) else { return false };
    let base = Path::new(&skill.file_path).parent().unwrap_or_else(|| Path::new(""));
    write_block(out, &skill.name, &skill.file_path, &base.display(), &strip_frontmatter(&content))
}

fn source_label(source: SkillSource) -> &'static str {
    match source {
        SkillSource::App => "app",
        SkillSource::Repo => "repo",
        SkillSource::Project => "project",
        SkillSource::Personal => "personal",
        SkillSource::System => "system",
    }
}

fn strip_frontmatter(content: &str) -> String {
    let normalized = content.trim_start_matches('\u{feff}').replace("\r\n", "\n").replace('\r', "\n");
    let Some(rest) = normalized.strip_prefix("---") else { return normalized };
    let Some(end) = rest.find("\n---") else { return normalized };
    if rest.get(1..end).is_none_or(str::is_empty) {
        return normalized;
    }
    rest.get(end + 4..).unwrap_or_default().trim().to_owned()
}

fn words(args: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut current = String::new();
    let mut quote: Option<char> = None;
    let mut started = false;
    for c in args.chars() {
        match quote {
            Some(open) if c == open => quote = None,
            Some(_) => current.push(c),
            None if c == '"' || c == '\'' => {
                quote = Some(c);
                started = true;
            }
            None if c.is_whitespace() => {
                if started {
                    words.push(std::mem::take(&mut current));
                    started = false;
                }
            }
            None => {
                current.push(c);
                started = true;
            }
        }
    }
    if started {
        words.push(current);
    }
    words
}

fn push_joined<'a>(out: &mut String, words: impl IntoIterator<Item = &'a String>) {
    for (index, word) in words.into_iter().enumerate() {
        if index > 0 {
            out.push(' ');
        }
        out.push_str(word);
    }
}

fn substitute_args(content: &str, args: &[String]) -> String {
    let mut out = String::with_capacity(content.len());
    let mut rest = content;
    while let Some(at) = rest.find('$') {
        let (before, tail) = rest.split_at(at);
        out.push_str(before);
        let after_dollar = tail.strip_prefix('$').unwrap_or(tail);
        let digits = after_dollar.len() - after_dollar.trim_start_matches(|c: char| c.is_ascii_digit()).len();
        let range = after_dollar
            .strip_prefix('{')
            .and_then(|inner| inner.split_once('}'))
            .and_then(|(inner, after)| Some((inner.strip_prefix("@:")?, after)));
        rest = if let Some(after) = tail.strip_prefix("$ARGUMENTS").or_else(|| after_dollar.strip_prefix('@')) {
            push_joined(&mut out, args);
            after
        } else if let Some((range, after)) = range {
            let mut parts = range.splitn(2, ':');
            let start = parts.next().and_then(|start| start.parse::<usize>().ok()).unwrap_or(1);
            let picked = args.iter().skip(start.saturating_sub(1));
            match parts.next().and_then(|length| length.parse::<usize>().ok()) {
                Some(length) => push_joined(&mut out, picked.take(length)),
                None => push_joined(&mut out, picked),
            }
            after
        } else if digits > 0 {
            let (number, after) = after_dollar.split_at(digits);
            if let Some(value) = number.parse::<usize>().ok().and_then(|n| args.get(n.saturating_sub(1))) {
                out.push_str(value);
            }
            after
        } else {
            out.push('$');
            after_dollar
        };
    }
    out.push_str(rest);
    out
}
