//! `sync-status.json`: what the Mail page shows of the upload. Written after every pass.

use std::{fs, io::Write, path::Path};

use serde::{Deserialize, Serialize};

/// The name of the file in the state folder.
pub static FILE_NAME: &str = "sync-status.json";
/// The most bytes of a status file that are read.
pub const MAX_FILE_BYTES: usize = 4 * 1024 * 1024;

/// The whole file.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Status {
    pub version: u32,
    pub updated: u64,
    pub started: u64,
    pub pid: u32,
    /// `running`, or `waiting` when the link or the storage cannot be used (see `waiting`).
    pub state: String,
    pub waiting: Option<String>,
    /// The space that the mails go to, as its id. Empty as long as no link says it.
    pub space: String,
    /// Sealed files without an ack, and their bytes.
    pub pending_files: u64,
    pub pending_bytes: u64,
    /// How long the oldest of them has waited, in seconds.
    pub oldest_pending_age: Option<u64>,
    /// Files that the storage has taken since the program started, by the receipts of its servers.
    pub acked: u64,
    /// Files with a note of why they are not done.
    pub failed_files: u64,
    /// Since when nothing reaches the storage (seconds since 1970); `None` when it answers.
    pub unreachable_since: Option<u64>,
    pub last_error: Option<String>,
}

impl Status {
    #[must_use]
    pub fn new(now: u64, started: u64, pid: u32) -> Status {
        Status {
            version: 2,
            updated: now,
            started,
            pid,
            state: "running".to_string(),
            waiting: None,
            space: String::new(),
            pending_files: 0,
            pending_bytes: 0,
            oldest_pending_age: None,
            acked: 0,
            failed_files: 0,
            unreachable_since: None,
            last_error: None,
        }
    }
}

/// Writes the status as a temp file and renames it.
///
/// # Errors
///
/// The reason it cannot be written.
pub fn write(dir: &Path, status: &Status) -> Result<(), String> {
    fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let json = serde_json::to_string_pretty(status).map_err(|e| e.to_string())?;
    let temp = dir.join(format!(".tmp-{FILE_NAME}"));
    let mut file = fs::File::create(&temp).map_err(|e| e.to_string())?;
    file.write_all(json.as_bytes()).map_err(|e| e.to_string())?;
    file.sync_all().map_err(|e| e.to_string())?;
    drop(file);
    fs::rename(&temp, dir.join(FILE_NAME)).map_err(|e| e.to_string())
}

/// The status in `dir`, `None` when there is none or it cannot be read.
#[must_use]
pub fn read(dir: &Path) -> Option<Status> {
    let bytes = fs::read(dir.join(FILE_NAME)).ok()?;
    if bytes.len() > MAX_FILE_BYTES {
        return None;
    }
    serde_json::from_slice(&bytes).ok()
}
