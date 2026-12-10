use std::borrow::Cow;
use std::fmt;
use std::time::{SystemTime, UNIX_EPOCH};

use gtk::glib;
use local_studio_core::{NoticeLevel, ThreadStatus, ToolKind, ToolState};

use crate::icons;

pub fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| i64::try_from(elapsed.as_millis()).unwrap_or(i64::MAX))
}

pub fn escape(text: &str) -> String {
    glib::markup_escape_text(text).to_string()
}

pub fn capitalize(text: &str) -> String {
    let mut chars = text.chars();
    chars.next().map_or_else(String::new, |first| first.to_uppercase().chain(chars).collect())
}

pub fn relative(at: i64, now: i64) -> String {
    let seconds = (now - at).max(0) / 1000;
    match seconds {
        0..60 => "now".to_string(),
        60..3_600 => format!("{}m", seconds / 60),
        3_600..86_400 => format!("{}h", seconds / 3_600),
        86_400..604_800 => format!("{}d", seconds / 86_400),
        _ => format!("{}w", seconds / 604_800),
    }
}

#[derive(Clone, Copy)]
pub enum Countdown {
    Soon,
    Minutes(i64),
    Hours(i64),
    Days(i64),
}

impl fmt::Display for Countdown {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match *self {
            Self::Soon => formatter.write_str("soon"),
            Self::Minutes(minutes) => write!(formatter, "{minutes}m"),
            Self::Hours(hours) => write!(formatter, "{hours}h"),
            Self::Days(days) => write!(formatter, "{days}d"),
        }
    }
}

pub fn countdown(until: i64, now: i64) -> Countdown {
    let seconds = (until - now).max(0) / 1000;
    match seconds {
        0..60 => Countdown::Soon,
        60..3_600 => Countdown::Minutes(seconds / 60),
        3_600..86_400 => Countdown::Hours(seconds / 3_600),
        _ => Countdown::Days(seconds / 86_400),
    }
}

pub fn duration(millis: u64) -> String {
    let seconds = millis / 1000;
    match seconds {
        0..60 => format!("{seconds}s"),
        60..3_600 => format!("{}m {}s", seconds / 60, seconds % 60),
        _ => format!("{}h {}m", seconds / 3_600, (seconds % 3_600) / 60),
    }
}

#[expect(clippy::cast_precision_loss, reason = "a shown count keeps one decimal")]
pub fn tokens(count: u64) -> String {
    match count {
        0..1_000 => count.to_string(),
        1_000..1_000_000 => format!("{:.1}k", count as f64 / 1_000.0),
        1_000_000..1_000_000_000 => format!("{:.1}M", count as f64 / 1_000_000.0),
        _ => format!("{:.1}B", count as f64 / 1_000_000_000.0),
    }
}

#[expect(clippy::cast_precision_loss, reason = "a shown size keeps no decimals")]
pub fn gigabytes(bytes: u64) -> String {
    format!("{:.0} GB", bytes as f64 / 1_000_000_000.0)
}

pub fn status(status: ThreadStatus) -> Option<(&'static str, &'static str, &'static str)> {
    match status {
        ThreadStatus::Idle => None,
        ThreadStatus::Working => Some((icons::WORKING, "Working", "status-working")),
        ThreadStatus::Failed => Some((icons::ERROR, "Failed", "status-failed")),
        ThreadStatus::Done => Some((icons::DONE, "Done", "status-done")),
        ThreadStatus::Woke => Some((icons::TIME, "Woke", "status-woke")),
        ThreadStatus::Monitoring => Some((icons::WATCH, "Monitoring", "status-monitoring")),
    }
}

pub fn tool_icon(kind: ToolKind) -> &'static str {
    match kind {
        ToolKind::Read => icons::WATCH,
        ToolKind::Edit => icons::EDIT,
        ToolKind::Command => icons::TERMINAL,
        ToolKind::Search => icons::SEARCH,
        ToolKind::Web => icons::WEB,
        ToolKind::Agent => icons::AGENT,
        ToolKind::Computer => icons::COMPUTER,
        ToolKind::Other => icons::TOOL,
    }
}

pub fn tool_state(state: ToolState) -> Option<(&'static str, Option<&'static str>)> {
    match state {
        ToolState::Pending | ToolState::Running => Some((icons::WORKING, Some("status-working"))),
        ToolState::Succeeded => None,
        ToolState::Failed => Some((icons::ERROR, Some("status-failed"))),
        ToolState::Aborted => Some((icons::STOP, None)),
    }
}

pub fn notice(level: NoticeLevel) -> (&'static str, &'static str) {
    match level {
        NoticeLevel::Info => (icons::INFO, "dim-label"),
        NoticeLevel::Warning => (icons::WARNING, "warning"),
        NoticeLevel::Error => (icons::ERROR, "error"),
    }
}

pub fn shortcut_label(binding: &str) -> String {
    let accelerator = accelerator(binding);
    gtk::accelerator_parse(&accelerator)
        .map_or(accelerator, |(key, modifiers)| gtk::accelerator_get_label(key, modifiers).to_string())
}

pub fn accelerator(binding: &str) -> String {
    let mut accelerator = String::new();
    let mut key = "";
    for part in binding.split('+').filter(|part| !part.is_empty()) {
        match part {
            "cmd" | "ctrl" | "mod" => {
                accelerator.push_str(if accelerator.contains("<Control>") { "<Super>" } else { "<Control>" });
            }
            "option" | "alt" => accelerator.push_str("<Alt>"),
            "shift" => accelerator.push_str("<Shift>"),
            other => key = other,
        }
    }
    if binding.ends_with("++") {
        key = "plus";
    }
    let key = match key {
        "return" | "enter" => "Return",
        "up" => "Up",
        "down" => "Down",
        "left" => "Left",
        "right" => "Right",
        "escape" => "Escape",
        "tab" => "Tab",
        "space" => "space",
        "delete" => "Delete",
        "[" => "bracketleft",
        "]" => "bracketright",
        "=" => "equal",
        "-" => "minus",
        "," => "comma",
        "." => "period",
        "/" => "slash",
        other => other,
    };
    if let Some(number) = function_number(key) {
        accelerator.push('F');
        accelerator.push_str(number);
    } else {
        accelerator.push_str(key);
    }
    accelerator
}

pub fn function_key(key: &str) -> bool {
    function_number(key).is_some()
}

fn function_number(key: &str) -> Option<&str> {
    key.strip_prefix(['f', 'F']).filter(|number| !number.is_empty() && number.chars().all(|ch| ch.is_ascii_digit()))
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub struct Style {
    pub bold: bool,
    pub italic: bool,
    pub code: bool,
}

pub struct Span {
    pub text: String,
    pub style: Style,
    pub link: Option<String>,
}

pub enum Markdown {
    Paragraph(Vec<Span>),
    Heading(u8, Vec<Span>),
    Bullet(usize, Cow<'static, str>, Vec<Span>),
    Quote(Vec<Span>),
    Code(Option<String>, String),
    Table(Vec<Vec<Vec<Span>>>),
    Rule,
}

pub fn markdown(text: &str) -> Vec<Markdown> {
    let mut blocks = Vec::new();
    let mut paragraph = String::new();
    let mut table: Vec<Vec<Vec<Span>>> = Vec::new();
    let mut code: Option<(Option<String>, Option<String>)> = None;
    for line in text.lines() {
        let trimmed = line.trim_start();
        if let Some((language, lines)) = code.as_mut() {
            if trimmed.starts_with("```") {
                blocks.push(Markdown::Code(language.take(), lines.take().unwrap_or_default()));
                code = None;
            } else {
                match lines {
                    Some(lines) => {
                        lines.push('\n');
                        lines.push_str(line);
                    }
                    None => *lines = Some(line.to_owned()),
                }
            }
            continue;
        }
        let cells = row(trimmed.trim_end());
        if cells.is_none() && !table.is_empty() {
            blocks.push(Markdown::Table(std::mem::take(&mut table)));
        }
        if let Some(fence) = trimmed.strip_prefix("```") {
            flush(&mut paragraph, &mut blocks);
            let language = Some(fence.trim()).filter(|language| !language.is_empty()).map(str::to_owned);
            code = Some((language, None));
            continue;
        }
        if trimmed.is_empty() {
            flush(&mut paragraph, &mut blocks);
            continue;
        }
        if let Some(cells) = cells {
            flush(&mut paragraph, &mut blocks);
            if !divider(&cells) {
                table.push(cells.into_iter().map(inline).collect());
            }
            continue;
        }
        if let Some((level, heading)) = heading(trimmed) {
            flush(&mut paragraph, &mut blocks);
            blocks.push(Markdown::Heading(level, inline(heading)));
            continue;
        }
        if trimmed.chars().all(|ch| matches!(ch, '-' | '*' | '_')) && trimmed.len() >= 3 {
            flush(&mut paragraph, &mut blocks);
            blocks.push(Markdown::Rule);
            continue;
        }
        if let Some((marker, item)) = bullet(trimmed) {
            flush(&mut paragraph, &mut blocks);
            let indent: usize =
                line.chars().take_while(|ch| ch.is_whitespace()).map(|ch| if ch == '\t' { 4 } else { 1 }).sum();
            blocks.push(Markdown::Bullet((indent / 2).min(3), marker, inline(item)));
            continue;
        }
        if let Some(quote) = trimmed.strip_prefix('>') {
            flush(&mut paragraph, &mut blocks);
            blocks.push(Markdown::Quote(inline(quote.trim_start())));
            continue;
        }
        if !paragraph.is_empty() {
            paragraph.push(' ');
        }
        paragraph.push_str(trimmed);
    }
    if let Some((language, lines)) = code {
        blocks.push(Markdown::Code(language, lines.unwrap_or_default()));
    }
    if !table.is_empty() {
        blocks.push(Markdown::Table(table));
    }
    flush(&mut paragraph, &mut blocks);
    blocks
}

fn flush(paragraph: &mut String, blocks: &mut Vec<Markdown>) {
    if !paragraph.is_empty() {
        blocks.push(Markdown::Paragraph(inline(paragraph)));
        paragraph.clear();
    }
}

fn row(line: &str) -> Option<Vec<&str>> {
    let inner = line.strip_prefix('|')?;
    let inner = inner.strip_suffix('|').unwrap_or(inner);
    Some(inner.split('|').map(str::trim).collect())
}

fn divider(cells: &[&str]) -> bool {
    cells.iter().all(|cell| {
        let dashes = cell.trim_matches(':');
        !dashes.is_empty() && dashes.chars().all(|ch| ch == '-')
    })
}

fn heading(line: &str) -> Option<(u8, &str)> {
    let level = line.chars().take_while(|ch| *ch == '#').count();
    let rest = line.get(level..)?;
    (1..=6).contains(&level).then_some(())?;
    let text = rest.strip_prefix(' ')?;
    Some((u8::try_from(level).unwrap_or(6), text))
}

fn bullet(line: &str) -> Option<(Cow<'static, str>, &str)> {
    for marker in ["- ", "* ", "+ "] {
        if let Some(rest) = line.strip_prefix(marker) {
            let rest = rest.strip_prefix("[ ] ").map_or(rest, |todo| todo);
            return Some((Cow::Borrowed("•"), rest));
        }
    }
    let digits = line.chars().take_while(char::is_ascii_digit).count();
    if digits > 0 {
        let (number, rest) = line.split_at_checked(digits)?;
        if let Some(item) = rest.strip_prefix(". ").or_else(|| rest.strip_prefix(") ")) {
            return Some((Cow::Owned(format!("{number}.")), item));
        }
    }
    None
}

fn inline(text: &str) -> Vec<Span> {
    let mut spans = Vec::new();
    push_inline(text, Style::default(), None, &mut spans);
    spans
}

fn push_inline(text: &str, style: Style, link: Option<&str>, spans: &mut Vec<Span>) {
    let mut plain = String::new();
    let mut rest = text;
    let mut chars = rest.chars();
    while let Some(ch) = chars.next() {
        if let Some((code, tail)) = rest.strip_prefix('`').and_then(|after| after.split_once('`')) {
            push_span(spans, &std::mem::take(&mut plain), style, link);
            push_span(spans, code, Style { code: true, ..style }, link);
            rest = tail;
            chars = rest.chars();
            continue;
        }
        let bold = rest.strip_prefix("**").map(|after| ("**", after));
        if let Some((inner, tail)) = bold
            .or_else(|| rest.strip_prefix("__").map(|after| ("__", after)))
            .and_then(|(marker, after)| after.split_once(marker))
            .filter(|(inner, _)| !inner.is_empty())
        {
            push_span(spans, &std::mem::take(&mut plain), style, link);
            push_inline(inner, Style { bold: true, ..style }, link, spans);
            rest = tail;
            chars = rest.chars();
            continue;
        }
        if let Some((label, url, tail)) = rest.strip_prefix('[').and_then(self::link) {
            push_span(spans, &std::mem::take(&mut plain), style, link);
            push_inline(label, style, Some(url), spans);
            rest = tail;
            chars = rest.chars();
            continue;
        }
        if let Some((inner, tail)) = emphasis(rest, ch) {
            push_span(spans, &std::mem::take(&mut plain), style, link);
            push_inline(inner, Style { italic: true, ..style }, link, spans);
            rest = tail;
            chars = rest.chars();
            continue;
        }
        plain.push(ch);
        rest = chars.as_str();
    }
    push_span(spans, &plain, style, link);
}

fn emphasis(rest: &str, ch: char) -> Option<(&str, &str)> {
    if ch != '*' && ch != '_' {
        return None;
    }
    let after = rest.strip_prefix(ch)?;
    after.chars().next().filter(|next| !next.is_whitespace() && *next != ch)?;
    let (inner, tail) = after.split_once(ch).filter(|(inner, _)| !inner.is_empty())?;
    let boundary = tail.chars().next().is_none_or(|next| !next.is_alphanumeric());
    (boundary && !inner.ends_with(' ')).then_some((inner, tail))
}

fn push_span(spans: &mut Vec<Span>, text: &str, style: Style, link: Option<&str>) {
    if text.is_empty() {
        return;
    }
    if let Some(last) = spans.last_mut().filter(|last| last.style == style && last.link.as_deref() == link) {
        last.text.push_str(text);
        return;
    }
    spans.push(Span { text: text.to_string(), style, link: link.map(str::to_string) });
}

fn link(after: &str) -> Option<(&str, &str, &str)> {
    let (label, tail) = after.split_once("](")?;
    if label.contains('[') {
        return None;
    }
    let (url, rest) = tail.split_once(')')?;
    (!url.contains(char::is_whitespace)).then_some((label, url, rest))
}
