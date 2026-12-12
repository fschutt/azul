//! A job's log as lines for the terminal view (picture 13): the time of each line apart from its
//! text, the colour class of each line, and GitHub's `##[group]` steps as folds. A fold that holds
//! an error is open; the others are closed.
//!
//! The text is the host's own words. Nothing is rewritten but two things that would only be
//! noise on a screen: the terminal colour codes, and the long timestamp in front of every line,
//! which becomes its own column.

/// The most lines one log keeps. A log is cut after this and the view says so.
pub const MAX_LINES: usize = 5000;
/// The longest line kept. A longer line is cut (and ends with an ellipsis).
pub const MAX_LINE_CHARS: usize = 600;

/// The colour class of a line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Plain,
    /// The header of a fold (`##[group]`).
    Group,
    Error,
    Warning,
    /// A command the runner ran (`##[command]`).
    Command,
}

/// One line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Line {
    /// `HH:MM:SS` of the host's timestamp, when the line has one.
    pub time: Option<String>,
    pub text: String,
    pub kind: Kind,
    /// The fold the line is in (a header is in its own).
    pub group: Option<usize>,
}

/// A fold.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Group {
    pub title: String,
    /// A line inside is an error: the fold starts open.
    pub has_error: bool,
    /// How many lines are inside, the header not counted.
    pub lines: usize,
}

/// A parsed log.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Log {
    pub lines: Vec<Line>,
    pub groups: Vec<Group>,
    /// The text was longer than the byte cap of the provider.
    pub bytes_cut: bool,
    /// More lines than [`MAX_LINES`]: the rest is left out.
    pub lines_cut: bool,
}

impl Log {
    /// Whether the fold `index` is shown open. `toggled` are the folds the person flipped.
    #[must_use]
    pub fn is_open(&self, index: usize, toggled: &[usize]) -> bool {
        let default = self.groups.get(index).is_some_and(|g| g.has_error);
        default != toggled.contains(&index)
    }

    /// Whether any line of the log is an error.
    #[must_use]
    pub fn has_error(&self) -> bool {
        self.lines.iter().any(|l| l.kind == Kind::Error)
    }
}

/// `text` without terminal colour and cursor codes (`ESC [ ... letter`).
#[must_use]
pub fn strip_ansi(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '\u{1b}' {
            out.push(c);
            continue;
        }
        if chars.peek() == Some(&'[') {
            chars.next();
            // Parameters and intermediates end at the final byte, a letter or one of @`~.
            for next in chars.by_ref() {
                if next.is_ascii_alphabetic() || matches!(next, '@' | '`' | '~') {
                    break;
                }
            }
        }
    }
    out
}

/// The `HH:MM:SS` of a line that starts with GitHub's timestamp
/// (`2026-12-09T12:04:11.1234567Z text`), and the rest of the line.
#[must_use]
pub fn split_time(line: &str) -> (Option<String>, &str) {
    let bytes = line.as_bytes();
    let shaped = bytes.len() > 20
        && bytes[4] == b'-'
        && bytes[7] == b'-'
        && bytes[10] == b'T'
        && bytes[13] == b':'
        && bytes[16] == b':'
        && bytes[..4].iter().all(u8::is_ascii_digit)
        && bytes[11..13].iter().all(u8::is_ascii_digit)
        && bytes[14..16].iter().all(u8::is_ascii_digit)
        && bytes[17..19].iter().all(u8::is_ascii_digit);
    if !shaped {
        return (None, line);
    }
    let Some(end) = line.find('Z') else {
        return (None, line);
    };
    // Only the timestamp itself is taken: digits and a dot between the seconds and the Z.
    if !line[19..end].bytes().all(|b| b == b'.' || b.is_ascii_digit()) {
        return (None, line);
    }
    let rest = line[end + 1..].strip_prefix(' ').unwrap_or(&line[end + 1..]);
    (Some(line[11..19].to_string()), rest)
}

fn is_error(text: &str) -> bool {
    text.starts_with("FAIL") || text.contains("--- FAIL") || text.starts_with("Error:") || text.starts_with("panic:")
}

fn cut(text: &str) -> String {
    if text.chars().count() <= MAX_LINE_CHARS {
        return text.to_string();
    }
    let mut short: String = text.chars().take(MAX_LINE_CHARS).collect();
    short.push('\u{2026}');
    short
}

/// The log of `text`. `bytes_cut` says the provider already cut the text.
#[must_use]
pub fn parse(text: &str, bytes_cut: bool) -> Log {
    let mut log = Log { bytes_cut, ..Log::default() };
    let mut current: Option<usize> = None;
    for raw in text.lines() {
        if log.lines.len() >= MAX_LINES {
            log.lines_cut = true;
            break;
        }
        let clean = strip_ansi(raw);
        let (time, body) = split_time(clean.trim_end_matches('\r'));
        if let Some(title) = body.strip_prefix("##[group]") {
            log.groups.push(Group { title: title.to_string(), has_error: false, lines: 0 });
            current = Some(log.groups.len() - 1);
            log.lines.push(Line { time, text: cut(title), kind: Kind::Group, group: current });
            continue;
        }
        if body.starts_with("##[endgroup]") {
            current = None;
            continue;
        }
        let (kind, shown) = if let Some(rest) = body.strip_prefix("##[error]") {
            (Kind::Error, rest)
        } else if let Some(rest) = body.strip_prefix("##[warning]") {
            (Kind::Warning, rest)
        } else if let Some(rest) = body.strip_prefix("##[command]") {
            (Kind::Command, rest)
        } else if is_error(body) {
            (Kind::Error, body)
        } else {
            (Kind::Plain, body)
        };
        if let Some(index) = current {
            if let Some(group) = log.groups.get_mut(index) {
                group.lines += 1;
                group.has_error |= kind == Kind::Error;
            }
        }
        log.lines.push(Line { time, text: cut(shown), kind, group: current });
    }
    log
}

#[cfg(test)]
#[path = "runlog_test.rs"]
mod runlog_test;
