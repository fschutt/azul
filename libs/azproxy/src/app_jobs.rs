//! How the jobs of the app of a site stand (`[[job]]` in `sdt.toml`: a backup every six hours, wp-cron every five minutes, a step after
//! the start), as the small text file `state/jobs.txt`. The app runner knows how the last run of each job ended; the loop of the site asks
//! it and writes the file, and `azproxy status`, `site list` and AzWorkspace read it. A job that failed stays named until it ran again and
//! ended well: a new version or a restart of the runner begins with jobs that did not run yet, and that is no good news.

use std::{fs, io, path::Path};

use azdrive_cli::tools::{exit::Failure, perm};
use azrun::words::LastRun;
use serde_json::{json, Value};

use crate::{
    store::Store,
    strict::{Lines, MAX_BYTES},
};

pub const HEADER: &str = "azproxy-jobs 1";
/// The most characters of a note.
const MOST_NOTE: usize = 160;
/// The most jobs that are read out of the JSON of another server.
const MOST_ROWS: usize = 200;

/// How the last run of a job ended, as far as this proxy can read it.
#[must_use]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum End {
    Said(LastRun),
    /// The runner is newer than this proxy and has this word for it.
    NotKnown(String),
}

/// What a job asks of the owner of the site.
#[must_use]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Weight {
    /// Nothing.
    Well,
    /// Nothing yet: it did not run, or runs on another server.
    Waits,
    /// Somebody has to look.
    Trouble,
}

impl End {
    /// `word` is a name of [`LastRun`], or one that this version does not know.
    pub fn of_word(word: &str) -> End {
        LastRun::of_word(word).map_or_else(|| End::NotKnown(clean(word).replace(' ', "-")), End::Said)
    }

    #[must_use]
    pub fn word(&self) -> &str {
        match self {
            End::Said(last) => last.word(),
            End::NotKnown(word) => word,
        }
    }

    pub const fn weight(&self) -> Weight {
        match self {
            End::Said(LastRun::Done) => Weight::Well,
            End::Said(LastRun::NotYet | LastRun::Elsewhere) => Weight::Waits,
            End::Said(LastRun::Failed | LastRun::OverTime | LastRun::NotStarted | LastRun::NoClock) | End::NotKnown(_) => Weight::Trouble,
        }
    }
}

fn clean(text: &str) -> String {
    let clean: String = text.chars().map(|c| if c.is_control() { ' ' } else { c }).take(MOST_NOTE).collect();
    clean.trim().to_string()
}

/// How one job stands.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct JobState {
    pub name: String,
    pub end: End,
    /// Since when its runs end like the last one, seconds since 1970.
    pub since: u64,
    /// What the run said about its end, without a secret.
    pub note: String,
}

impl JobState {
    /// What the runner says of a job in the state of a version (`jobs` of `Instance::view`); `None` for a row without a name or a word.
    #[must_use]
    pub fn of_runner(row: &Value, now: u64) -> Option<JobState> {
        let since = now.saturating_sub(row.get("seconds").and_then(Value::as_u64).unwrap_or(0));
        Some(JobState { name: name_of(row)?, end: End::of_word(row.get("last")?.as_str()?), since, note: clean(row.get("note").and_then(Value::as_str).unwrap_or("")) })
    }

    /// Its end in words, without its name.
    #[must_use]
    pub fn sentence(&self) -> String {
        let note = if self.note.is_empty() { "no reason given" } else { &self.note };
        match &self.end {
            End::Said(LastRun::Done) => "done".to_string(),
            End::Said(LastRun::NotYet) => "did not run yet".to_string(),
            End::Said(LastRun::Elsewhere) => "another server runs it".to_string(),
            End::Said(LastRun::Failed) => format!("failed: {note}"),
            End::Said(LastRun::OverTime) => format!("ended before it was done: {note}"),
            End::Said(LastRun::NotStarted) => format!("did not start: {note}"),
            End::Said(LastRun::NoClock) => format!("does not run at all: {note}"),
            End::NotKnown(word) => format!("not known: the runner says {word:?}, which this azproxy does not know"),
        }
    }

    #[must_use]
    pub fn to_json(&self) -> Value {
        json!({ "name": self.name, "last": self.end.word(), "since": self.since, "note": self.note })
    }

    /// Reads what [`JobState::to_json`] wrote.
    #[must_use]
    pub fn from_json(row: &Value) -> Option<JobState> {
        Some(JobState { name: name_of(row)?, end: End::of_word(row.get("last")?.as_str()?), since: row.get("since")?.as_u64()?, note: clean(row.get("note").and_then(Value::as_str).unwrap_or("")) })
    }

    fn line(&self) -> String {
        format!("job {} {} {} {}\n", self.name, self.end.word(), self.since, if self.note.is_empty() { "-" } else { &self.note })
    }

    fn of_line(value: &str) -> Option<JobState> {
        let mut parts = value.splitn(4, ' ');
        let (name, word, since, note) = (parts.next()?, parts.next()?, parts.next()?, parts.next()?);
        Some(JobState { name: name.to_string(), end: End::of_word(word), since: since.parse().ok()?, note: if note == "-" { String::new() } else { note.to_string() } })
    }
}

/// The name of a job is one word (`[[job]]` takes a-z, 0-9 and -).
fn name_of(row: &Value) -> Option<String> {
    row.get("name")?.as_str().filter(|name| !name.is_empty() && name.len() <= 64 && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')).map(str::to_string)
}

/// Reads the rows out of a JSON list.
#[must_use]
pub fn rows_of(list: Option<&Value>) -> Vec<JobState> {
    list.and_then(Value::as_array).map(|rows| rows.iter().take(MOST_ROWS).filter_map(JobState::from_json).collect()).unwrap_or_default()
}

/// What is to be written after a look: the rows of the runner in `seen`, and from the rows of `before` what they do not say themselves. A
/// job that did not run yet keeps the trouble of its last run, and a trouble that goes on keeps the time it began.
#[must_use]
pub fn after_look(before: &[JobState], seen: Vec<JobState>) -> Vec<JobState> {
    let rows = seen.into_iter().map(|row| {
        let Some(old) = before.iter().find(|old| old.name == row.name) else { return row };
        match (&row.end, old.end.weight()) {
            (End::Said(LastRun::NotYet), Weight::Trouble) => old.clone(),
            (end, _) if *end == old.end => JobState { since: old.since.min(row.since), ..row },
            _ => row,
        }
    });
    rows.collect()
}

/// The rows of the file `path`; none when there is no file.
///
/// # Errors
///
/// An IO failure (74), a config failure (78) for a damaged file: a job that failed may stand in it.
pub fn load(path: &Path) -> Result<Vec<JobState>, Failure> {
    match fs::symlink_metadata(path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(Failure::io(&path.display().to_string(), &error)),
        Ok(_) => {}
    }
    parse(&Store::read_text(path)?)
}

fn parse(text: &str) -> Result<Vec<JobState>, Failure> {
    let mut lines = Lines::new("the state of the jobs", text, HEADER)?;
    let mut rows = Vec::new();
    while let Some(value) = lines.optional("job")? {
        rows.push(JobState::of_line(value).ok_or_else(|| Failure::config("file-line", "the state of the jobs has a line that is not a job"))?);
    }
    lines.end()?;
    Ok(rows)
}

/// The text of the file. When it would be too long, what is left out is a job without a trouble.
fn to_text(rows: &[JobState]) -> String {
    let mut text = format!("{HEADER}\n");
    let (trouble, rest): (Vec<&JobState>, Vec<&JobState>) = rows.iter().partition(|row| row.end.weight() == Weight::Trouble);
    for line in trouble.into_iter().chain(rest).map(JobState::line) {
        if text.len() + line.len() <= MAX_BYTES {
            text.push_str(&line);
        }
    }
    text
}

/// Writes `rows` to `path` when they say something else than the file does; no rows take the file away.
///
/// # Errors
///
/// An IO failure (74).
pub fn note_in(rows: &[JobState], path: &Path) -> Result<(), Failure> {
    if rows.is_empty() {
        return match fs::remove_file(path) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => Err(Failure::io(&path.display().to_string(), &error)),
            Ok(()) | Err(_) => Ok(()),
        };
    }
    let text = to_text(rows);
    if Store::read_text(path).is_ok_and(|have| have == text) {
        return Ok(());
    }
    perm::write_file(path, text.as_bytes(), 0o600, true)
}

#[cfg(test)]
#[path = "app_jobs_test.rs"]
mod tests;
