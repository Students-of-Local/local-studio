use super::model::{DiffHunk, DiffLine, DiffLineKind, FileDiff};

pub(crate) fn parse(text: &str) -> Vec<FileDiff> {
    let mut files: Vec<Builder> = Vec::new();
    for line in text.split('\n') {
        if let Some(header) = line.strip_prefix("diff --git ") {
            files.push(Builder::new(header));
        } else if let Some(builder) = files.last_mut() {
            builder.line(line);
        }
    }
    files.into_iter().map(Builder::finish).collect()
}

#[derive(Clone, Copy)]
enum Status {
    Modified,
    Added,
    Deleted,
    Renamed,
    Copied,
}

impl Status {
    fn name(self) -> &'static str {
        match self {
            Self::Modified => "modified",
            Self::Added => "added",
            Self::Deleted => "deleted",
            Self::Renamed => "renamed",
            Self::Copied => "copied",
        }
    }
}

const MODES: [(&str, Status); 2] = [("new file mode", Status::Added), ("deleted file mode", Status::Deleted)];

type PathOf = fn(&mut Builder) -> &mut Option<String>;

const MOVES: [(&str, Status, PathOf); 4] = [
    ("rename from ", Status::Renamed, |builder| &mut builder.old_path),
    ("rename to ", Status::Renamed, |builder| &mut builder.new_path),
    ("copy from ", Status::Copied, |builder| &mut builder.old_path),
    ("copy to ", Status::Copied, |builder| &mut builder.new_path),
];

const SIDES: [(&str, &str, PathOf); 2] =
    [("--- ", "a/", |builder| &mut builder.old_path), ("+++ ", "b/", |builder| &mut builder.new_path)];

struct Builder {
    old_path: Option<String>,
    new_path: Option<String>,
    status: Status,
    binary: bool,
    additions: u32,
    deletions: u32,
    hunks: Vec<DiffHunk>,
    in_hunk: bool,
    old_line: u32,
    new_line: u32,
}

impl Builder {
    fn new(header: &str) -> Self {
        let (old_path, new_path) = split_header(header);
        Self {
            old_path,
            new_path,
            status: Status::Modified,
            binary: false,
            additions: 0,
            deletions: 0,
            hunks: Vec::new(),
            in_hunk: false,
            old_line: 0,
            new_line: 0,
        }
    }

    fn line(&mut self, line: &str) {
        if self.in_hunk && self.hunk_line(line) {
            return;
        }
        self.in_hunk = false;
        if let Some(header) = line.strip_prefix("@@ ") {
            let (old_start, new_start) = hunk_starts(header);
            self.old_line = old_start;
            self.new_line = new_start;
            self.in_hunk = true;
            self.hunks.push(DiffHunk { header: line.to_string(), lines: Vec::new() });
        } else if let Some(&(_, status)) = MODES.iter().find(|&&(prefix, _)| line.starts_with(prefix)) {
            self.status = status;
        } else if let Some((status, field, path)) =
            MOVES.iter().find_map(|&(prefix, status, field)| Some((status, field, line.strip_prefix(prefix)?)))
        {
            self.status = status;
            *field(self) = Some(unquote(path));
        } else if let Some((field, path)) = SIDES.iter().find_map(|&(marker, side, field)| {
            line.strip_prefix(marker).and_then(|path| strip_side(path, side)).map(|path| (field, path))
        }) {
            *field(self) = Some(path);
        } else if line.starts_with("Binary files ") || line.starts_with("GIT binary patch") {
            self.binary = true;
        }
    }

    fn hunk_line(&mut self, line: &str) -> bool {
        let kind = match line.as_bytes().first() {
            Some(b'+') => DiffLineKind::Added,
            Some(b'-') => DiffLineKind::Removed,
            Some(b' ') => DiffLineKind::Context,
            Some(b'\\') => return true,
            _ => return false,
        };
        let old_line = (kind != DiffLineKind::Added).then_some(self.old_line);
        let new_line = (kind != DiffLineKind::Removed).then_some(self.new_line);
        self.old_line += u32::from(old_line.is_some());
        self.new_line += u32::from(new_line.is_some());
        self.additions += u32::from(old_line.is_none());
        self.deletions += u32::from(new_line.is_none());
        let text = line.get(1..).unwrap_or_default().to_string();
        self.hunks.last_mut().map(|hunk| hunk.lines.push(DiffLine { kind, old_line, new_line, text })).is_some()
    }

    fn finish(self) -> FileDiff {
        let (old, new) = (self.old_path, self.new_path);
        let (path, old_path) = match (self.status, new) {
            (Status::Renamed | Status::Copied, Some(new)) => {
                let old = old.filter(|old| *old != new);
                (Some(new), old)
            }
            (Status::Deleted | Status::Renamed | Status::Copied, new) => (old.or(new), None),
            (Status::Modified | Status::Added, new) => (new.or(old), None),
        };
        FileDiff {
            path: path.unwrap_or_default(),
            old_path,
            status: self.status.name().to_string(),
            additions: self.additions,
            deletions: self.deletions,
            binary: self.binary,
            hunks: self.hunks,
        }
    }
}

fn strip_side(path: &str, prefix: &str) -> Option<String> {
    let path = path.trim_end_matches('\t');
    if path == "/dev/null" {
        return None;
    }
    let mut path = unquote(path);
    if path.starts_with(prefix) {
        path.drain(..prefix.len());
    }
    Some(path)
}

fn split_header(header: &str) -> (Option<String>, Option<String>) {
    if header.starts_with('"') {
        let (first, rest) = take_quoted(header);
        let second = unquote(rest.trim_start());
        return (first.strip_prefix("a/").map(str::to_string), second.strip_prefix("b/").map(str::to_string));
    }
    let Some(rest) = header.strip_prefix("a/") else { return (None, None) };
    let half = rest.len() / 2;
    let same = rest
        .get(..half)
        .zip(rest.get(half + 3..))
        .filter(|(old, new)| old == new && rest.get(half..half + 3) == Some(" b/"));
    same.or_else(|| rest.split_once(" b/"))
        .map_or((None, None), |(old, new)| (Some(old.to_string()), Some(new.to_string())))
}

fn take_quoted(text: &str) -> (String, &str) {
    let mut bytes = Vec::new();
    let mut chars = text.char_indices().skip(1).peekable();
    while let Some((index, character)) = chars.next() {
        let character = match (character, character == '\\') {
            ('"', _) => {
                return (String::from_utf8_lossy(&bytes).into_owned(), text.get(index + 1..).unwrap_or_default())
            }
            (_, false) => character,
            (_, true) => match chars.next() {
                None => break,
                Some((_, digit @ '0'..='7')) => {
                    let digits = std::iter::once(digit).chain(
                        std::iter::from_fn(|| chars.next_if(|&(_, next)| next.is_digit(8)).map(|(_, next)| next))
                            .take(2),
                    );
                    let value = digits.fold(0, |value, digit| value * 8 + digit.to_digit(8).unwrap_or(0));
                    bytes.push(u8::try_from(value & 0xff).unwrap_or(b'?'));
                    continue;
                }
                Some((_, escaped)) => unescape(escaped),
            },
        };
        bytes.extend_from_slice(character.encode_utf8(&mut [0; 4]).as_bytes());
    }
    (String::from_utf8_lossy(&bytes).into_owned(), "")
}

fn unescape(escaped: char) -> char {
    match escaped {
        'n' => '\n',
        't' => '\t',
        'r' => '\r',
        'a' => '\x07',
        'b' => '\x08',
        'f' => '\x0c',
        'v' => '\x0b',
        other => other,
    }
}

fn unquote(text: &str) -> String {
    if text.starts_with('"') {
        take_quoted(text).0
    } else {
        text.to_string()
    }
}

fn hunk_starts(header: &str) -> (u32, u32) {
    let start = |sign| {
        header
            .split(' ')
            .take_while(|part| *part != "@@")
            .find_map(|part| part.strip_prefix(sign))
            .and_then(|range| range.split(',').next()?.parse().ok())
            .unwrap_or(0)
    };
    (start('-'), start('+'))
}
