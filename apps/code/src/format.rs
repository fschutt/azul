//! Format a file: the formatter of its language (`rustfmt`, `gofmt`) given the text on its standard input, its
//! standard output taken as the new text. Plain Rust, no window in it: which program a file gets, the edition a
//! Rust file is formatted for, and the one edit that turns the old lines into the new ones (the lines that do not
//! change are left alone, so the caret, the undo history and the colours stay where they are).

use std::path::{Path, PathBuf};

use crate::buffer::{Edit, Pos};

/// The most bytes of a `Cargo.toml` read to find the edition.
const MAX_MANIFEST_BYTES: u64 = 256 * 1024;

/// The edition when no manifest names one.
pub const DEFAULT_EDITION: &str = "2021";

/// What to run for a file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Plan {
    pub program: String,
    pub args: Vec<String>,
    /// The folder it runs in (where `rustfmt.toml` is looked for).
    pub folder: PathBuf,
}

/// The formatter for `file` (a path on disk), by its extension: `rustfmt` for Rust, `gofmt` for Go; `None` for a
/// language that has none here.
#[must_use]
pub fn plan_for(file: &Path) -> Option<Plan> {
    let folder = file.parent().map_or_else(|| PathBuf::from("."), Path::to_path_buf);
    let ext = file.extension().and_then(|e| e.to_str()).map(str::to_ascii_lowercase)?;
    match ext.as_str() {
        "rs" => Some(Plan {
            program: "rustfmt".to_string(),
            // No `--config-path`: given a folder without a rustfmt.toml it stops with "unable to find a config file". Text
            // on the standard input is formatted with the config found from the current folder upward, and the process
            // runs in the file's folder.
            args: vec!["--edition".to_string(), rust_edition(file)],
            folder,
        }),
        "go" => Some(Plan { program: "gofmt".to_string(), args: Vec::new(), folder }),
        _ => None,
    }
}

/// The edition the Rust file `file` is written for: the `edition` of the `Cargo.toml` above it (or, when that
/// says `edition.workspace = true`, of the `[workspace.package]` of the one above that); [`DEFAULT_EDITION`] when
/// none is found.
#[must_use]
pub fn rust_edition(file: &Path) -> String {
    let mut inherits = false;
    let mut folder = file.parent();
    while let Some(dir) = folder {
        let manifest = dir.join("Cargo.toml");
        if let Some(text) = read_small(&manifest) {
            match edition_in(&text, inherits) {
                Edition::Named(name) => return name,
                Edition::Inherited => inherits = true,
                Edition::None => {}
            }
        }
        folder = dir.parent();
    }
    DEFAULT_EDITION.to_string()
}

fn read_small(path: &Path) -> Option<String> {
    let meta = std::fs::metadata(path).ok()?;
    if !meta.is_file() || meta.len() > MAX_MANIFEST_BYTES {
        return None;
    }
    std::fs::read_to_string(path).ok()
}

/// What a manifest says about the edition.
#[derive(Debug, PartialEq, Eq)]
enum Edition {
    Named(String),
    /// The package takes the workspace's.
    Inherited,
    None,
}

/// The edition of the manifest `text`: `[package]`'s, or (when `workspace`) `[workspace.package]`'s.
fn edition_in(text: &str, workspace: bool) -> Edition {
    let wanted = if workspace { "[workspace.package]" } else { "[package]" };
    let mut inside = false;
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            inside = line.split('#').next().unwrap_or("").trim() == wanted;
            continue;
        }
        if !inside {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let key = key.trim();
        let value = value.split('#').next().unwrap_or("").trim();
        if key == "edition.workspace" && value == "true" {
            return Edition::Inherited;
        }
        if key == "edition" {
            if value.contains("workspace") {
                return Edition::Inherited;
            }
            let name = value.trim_matches(|c| c == '"' || c == '\'');
            if !name.is_empty() && name.bytes().all(|b| b.is_ascii_digit()) {
                return Edition::Named(name.to_string());
            }
        }
    }
    Edition::None
}

/// How the old lines become the new ones: lines `first..first + removed` of the old text are replaced by `added`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LineChange {
    pub first: usize,
    pub removed: usize,
    pub added: Vec<String>,
}

/// The change between the lines `old` and `new`: what is left when the lines both texts start with and end with
/// are taken away. `None` when the lines are the same.
#[must_use]
pub fn line_change(old: &[String], new: &[String]) -> Option<LineChange> {
    let mut first = 0;
    while first < old.len() && first < new.len() && old[first] == new[first] {
        first += 1;
    }
    if first == old.len() && first == new.len() {
        return None;
    }
    let mut tail = 0;
    while tail < old.len() - first && tail < new.len() - first && old[old.len() - 1 - tail] == new[new.len() - 1 - tail] {
        tail += 1;
    }
    Some(LineChange { first, removed: old.len() - first - tail, added: new[first..new.len() - tail].to_vec() })
}

impl LineChange {
    /// The change as the one edit of the buffer (`old` are the lines it applies to).
    #[must_use]
    pub fn edit(&self, old: &[String]) -> Edit {
        let end_line = self.first + self.removed;
        let joined = self.added.join("\n");
        if end_line < old.len() {
            // Lines follow: the whole lines are taken, each with its break.
            let text = if self.added.is_empty() { String::new() } else { format!("{joined}\n") };
            return Edit { start: Pos::new(self.first, 0), end: Pos::new(end_line, 0), text };
        }
        // The change reaches the last line, which has no break of its own: the break before it goes too.
        let last = old.len().saturating_sub(1);
        let last_end = Pos::new(last, old.get(last).map_or(0, String::len));
        if self.first == 0 {
            return Edit { start: Pos::new(0, 0), end: last_end, text: joined };
        }
        let before = self.first - 1;
        let start = Pos::new(before, old.get(before).map_or(0, String::len));
        let text = if self.added.is_empty() { String::new() } else { format!("\n{joined}") };
        Edit { start, end: last_end, text }
    }

    /// Where a position of the old text is afterwards: lines above the change stay, lines below it move by the
    /// lines added less the lines removed, a place inside it is kept at the same distance from its start (but in
    /// the new lines), the column cut to the line it lands on.
    #[must_use]
    pub fn map(&self, at: Pos, new: &[String]) -> Pos {
        let line = if at.line < self.first {
            at.line
        } else if at.line >= self.first + self.removed {
            (at.line + self.added.len()).saturating_sub(self.removed)
        } else {
            self.first + (at.line - self.first).min(self.added.len().saturating_sub(1))
        };
        let line = line.min(new.len().saturating_sub(1));
        let text = new.get(line).map_or("", String::as_str);
        let mut column = at.column.min(text.len());
        while !text.is_char_boundary(column) {
            column -= 1;
        }
        Pos::new(line, column)
    }
}

/// The text a formatter wrote as lines (a `\r` before a break is not part of the line).
#[must_use]
pub fn lines_of(text: &str) -> Vec<String> {
    text.split('\n').map(|l| l.strip_suffix('\r').unwrap_or(l).to_string()).collect()
}

#[cfg(test)]
#[path = "format_test.rs"]
mod tests;
