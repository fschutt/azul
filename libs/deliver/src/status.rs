//! `deliver-status.json`: what the Mail page shows. Written after every pass, whole or not at all.

use std::{fs, io::Write, path::Path};

use serde::{Deserialize, Serialize};

use crate::{journal::Counts, rules::Backlog};

/// The name of the file in the state folder.
pub static FILE_NAME: &str = "deliver-status.json";
/// The most bytes of a status file that are read.
pub const MAX_FILE_BYTES: usize = 4 * 1024 * 1024;

/// One mailbox.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MailboxStatus {
    /// The first 8 digits of SHA-256 of the address (what the journal calls it).
    pub id: String,
    pub address: String,
    pub delete_after_sync: bool,
    pub delay_seconds: u64,
    pub backlog: Backlog,
    /// Messages by where they are: `seen sealed verified deleted kept skipped failed`.
    pub counts: Counts,
    /// `ok`, `denied`, `down` or `unknown` (not asked yet).
    pub jmap: String,
    /// A "Stop deleting" flag is set.
    pub held: bool,
    /// When the next verified message may be deleted (seconds since 1970).
    pub next_delete_at: Option<u64>,
    /// How long the oldest message that is not yet verified has been waiting, in seconds.
    pub oldest_unverified_age: Option<u64>,
    /// The old mail was scanned to its end.
    pub backlog_done: bool,
    /// How many old messages the scan found in all (0 until it is done).
    pub backlog_total: u64,
    /// When the storage last confirmed a message of this mailbox (seconds since 1970).
    #[serde(default)]
    pub last_verified_at: Option<u64>,
    /// The code of the last problem of this mailbox in the last pass.
    pub last_error: Option<String>,
}

/// The whole file.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Status {
    pub version: u32,
    pub updated: u64,
    pub started: u64,
    pub pid: u32,
    /// `running`, or `waiting` when a file is missing or refused (the reason is in `waiting`).
    pub state: String,
    pub waiting: Option<String>,
    pub drop_suite: Option<u16>,
    pub drop_key_id: Option<String>,
    pub spool_files: u64,
    pub spool_bytes: u64,
    pub spool_cap_bytes: u64,
    pub spool_full: bool,
    pub disk_low: bool,
    /// Acks in the spool that belong to no message of this journal.
    pub foreign_acks: u64,
    /// Values of the rule file that were brought into their caps.
    pub notes: Vec<String>,
    pub last_error: Option<String>,
    pub journal_damaged: u64,
    pub mailboxes: Vec<MailboxStatus>,
}

impl Status {
    /// An empty status.
    #[must_use]
    pub fn new(now: u64, started: u64, pid: u32) -> Status {
        Status {
            version: 1,
            updated: now,
            started,
            pid,
            state: "running".to_string(),
            waiting: None,
            drop_suite: None,
            drop_key_id: None,
            spool_files: 0,
            spool_bytes: 0,
            spool_cap_bytes: 0,
            spool_full: false,
            disk_low: false,
            foreign_acks: 0,
            notes: Vec::new(),
            last_error: None,
            journal_damaged: 0,
            mailboxes: Vec::new(),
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
