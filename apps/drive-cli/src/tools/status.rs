//! What a backup run leaves behind for the people and programs that watch it: a JSON status file
//! per set, and a Prometheus textfile per set for the node exporter. Both are written whole or not
//! at all, and a failed run keeps the time of the last good one.

use std::{
    io::Write,
    path::{Path, PathBuf},
};

use serde_json::{json, Value};

use super::{
    exit::{self, Failure},
    perm::PartFile,
};

/// The layout of the status file.
pub const STATUS_VERSION: u32 = 1;

/// How one run of a backup ended.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RunRecord {
    pub set: String,
    pub engine: String,
    pub kind: String,
    pub tool: String,
    /// Everything went well, the retention too.
    pub ok: bool,
    pub started: u64,
    pub finished: u64,
    /// The object that was written, when one was.
    pub key: Option<String>,
    pub bytes: u64,
    pub stored: u64,
    pub sha256: Option<String>,
    pub key_id: Option<String>,
    /// The stable word of the failure.
    pub code: Option<String>,
    pub error: Option<String>,
    /// Backups removed by the retention, and backups kept.
    pub pruned: u64,
    pub kept: u64,
    /// The database the set is of: two databases never share a set they did not name.
    pub source: Option<String>,
    /// Where the set is: the login and the folder.
    pub place: Option<String>,
    /// What the user should change, although the run went well.
    pub warning: Option<String>,
}

impl RunRecord {
    /// The record as the JSON of the status file, with the time of the last good run.
    #[must_use]
    pub fn to_json(&self, last_success: Option<u64>) -> Value {
        json!({
            "version": STATUS_VERSION,
            "set": self.set,
            "engine": self.engine,
            "kind": self.kind,
            "tool": self.tool,
            "ok": self.ok,
            "started": self.started,
            "finished": self.finished,
            "seconds": self.finished.saturating_sub(self.started),
            "key": self.key,
            "bytes": self.bytes,
            "stored": self.stored,
            "sha256": self.sha256,
            "key_id": self.key_id,
            "code": self.code,
            "error": self.error,
            "pruned": self.pruned,
            "kept": self.kept,
            "source": self.source,
            "place": self.place,
            "warning": self.warning,
            "last_success": last_success,
        })
    }
}

/// A set name is a file name: the characters of a name only.
#[must_use]
pub fn valid_set(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && !name.starts_with('.')
        && name.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
}

fn write_public(path: &Path, bytes: &[u8]) -> Result<(), Failure> {
    let mut file = PartFile::create(path, 0o644, true)?;
    file.writer()
        .write_all(bytes)
        .map_err(|e| Failure::io(&path.display().to_string(), &e))?;
    file.commit()
}

/// The time of the last good run in the status file that is there, if it is readable.
#[must_use]
pub fn last_success_in(path: &Path) -> Option<u64> {
    let bytes = std::fs::read(path).ok()?;
    let value: Value = serde_json::from_slice(&bytes).ok()?;
    value.get("last_success").and_then(Value::as_u64)
}

/// The status file at `path`, when it is of the set at `place`: two sets of one name in two folders, or
/// on two drives, have one status file and nothing else in common.
fn of_place(path: &Path, place: &str) -> Option<Value> {
    let bytes = std::fs::read(path).ok()?;
    let value: Value = serde_json::from_slice(&bytes).ok()?;
    (value.get("place").and_then(Value::as_str) == Some(place)).then_some(value)
}

/// The database the set at `place` in the status file at `path` is of, when it says one.
#[must_use]
pub fn source_in(path: &Path, place: &str) -> Option<String> {
    of_place(path, place)?.get("source").and_then(Value::as_str).map(str::to_string)
}

/// Whether the status file at `path` tells of a good backup of `source` at `place`. A file of an older
/// version names neither: the set is this computer's all the same.
#[must_use]
pub fn kept_here(path: &Path, place: &str, source: &str) -> bool {
    let Some(value) = std::fs::read(path).ok().and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok()) else {
        return false;
    };
    let same = |name: &str, wanted: &str| value.get(name).and_then(Value::as_str).is_none_or(|text| text == wanted);
    value.get("last_success").is_some_and(Value::is_u64) && same("place", place) && same("source", source)
}

/// Writes `<dir>/<set>.json`. The time of the last good run is this run's end when it went well,
/// and the one in the file that was there when it did not. That time is returned.
///
/// # Errors
///
/// A failure (74) for an error of the disk; (64) for a set name that is not a file name.
pub fn write_status(dir: &Path, record: &RunRecord) -> Result<Option<u64>, Failure> {
    if !valid_set(&record.set) {
        return Err(Failure::new(exit::USAGE, "bad-set", format!("\"{}\" is not a name for a set", record.set)));
    }
    let path = dir.join(format!("{}.json", record.set));
    let last = if record.ok { Some(record.finished) } else { last_success_in(&path) };
    let text = serde_json::to_string_pretty(&record.to_json(last))
        .map(|t| format!("{t}\n"))
        .map_err(|e| Failure::new(exit::FAILED, "json", format!("the status cannot be written: {e}")))?;
    write_public(&path, text.as_bytes())?;
    Ok(last)
}

/// The file of a refused job, beside those of the sets. No set has a `+` in its name ([`valid_set`]).
fn refusal_file(dir: &Path, job: &str) -> PathBuf {
    dir.join(format!("job+{job}.json"))
}

/// Writes that a job was refused before its set was known; `record.set` is the name of the job. The files of the sets stay as they are.
///
/// # Errors
///
/// As [`write_status`].
pub fn write_refusal(dir: &Path, record: &RunRecord) -> Result<(), Failure> {
    if !valid_set(&record.set) {
        return Err(Failure::new(exit::USAGE, "bad-set", format!("\"{}\" is not a name for a job", record.set)));
    }
    write_public(&refusal_file(dir, &record.set), format!("{:#}\n", record.to_json(None)).as_bytes())
}

/// Takes the refusal of `job` away: this time its file is read.
///
/// # Errors
///
/// A failure (74) for an error of the disk.
pub fn remove_refusal(dir: &Path, job: &str) -> Result<(), Failure> {
    let path = refusal_file(dir, job);
    match std::fs::remove_file(&path) {
        Ok(()) => Ok(()),
        Err(why) if why.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(why) => Err(Failure::io(&path.display().to_string(), &why)),
    }
}

fn label(value: &str) -> String {
    value.replace('\\', "\\\\").replace('"', "\\\"").replace('\n', "\\n")
}

/// The Prometheus textfile of a run.
#[must_use]
pub fn prometheus(record: &RunRecord, last_success: Option<u64>) -> String {
    let labels = format!("set=\"{}\",engine=\"{}\"", label(&record.set), label(&record.engine));
    let mut out = String::new();
    let mut metric = |name: &str, help: &str, value: u64| {
        out.push_str(&format!("# HELP {name} {help}\n# TYPE {name} gauge\n{name}{{{labels}}} {value}\n"));
    };
    metric("azdrive_backup_success", "1 if the last run of the set ended well, 0 if not.", u64::from(record.ok));
    metric(
        "azdrive_backup_last_run_timestamp_seconds",
        "When the last run of the set ended, in seconds since 1970.",
        record.finished,
    );
    if let Some(at) = last_success {
        metric(
            "azdrive_backup_last_success_timestamp_seconds",
            "When the last good run of the set ended, in seconds since 1970.",
            at,
        );
    }
    metric(
        "azdrive_backup_duration_seconds",
        "How long the last run took, in whole seconds.",
        record.finished.saturating_sub(record.started),
    );
    if record.ok {
        metric("azdrive_backup_bytes", "The size of the last good dump before it was compressed.", record.bytes);
        metric("azdrive_backup_stored_bytes", "The size of the last good backup on the drive.", record.stored);
    }
    out
}

/// Writes `<dir>/azdrive-<set>.prom`.
///
/// # Errors
///
/// A failure (74) for an error of the disk; (64) for a set name that is not a file name.
pub fn write_prometheus(dir: &Path, record: &RunRecord, last_success: Option<u64>) -> Result<PathBuf, Failure> {
    if !valid_set(&record.set) {
        return Err(Failure::new(exit::USAGE, "bad-set", format!("\"{}\" is not a name for a set", record.set)));
    }
    let path = dir.join(format!("azdrive-{}.prom", record.set));
    write_public(&path, prometheus(record, last_success).as_bytes())?;
    Ok(path)
}
