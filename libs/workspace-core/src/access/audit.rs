//! The log of access: who took what away from whom, when, and what came of it.
//!
//! One JSON line per entry in `access-log.jsonl`. Each line holds the hash of the line before, so a
//! line that was changed or taken out later shows. New entries wait in the saved workspace
//! ([`super::model::Book::log`]) and are appended by a worker: an entry is in the one or the other
//! after a crash, never in none. The number of an entry decides whether it is in the file already.
//!
//! The chain shows a change; it does not stop somebody who can write the file from writing a new
//! one. In a workspace that several people have, the entries are signed in the shared space as well,
//! and an entry that the file lacks shows ([`super::shared`]). No secret is ever in it.

use std::{
    fs,
    io::{Read, Seek, SeekFrom, Write},
    path::Path,
};

use azul_crypto::hash::{hash_role, HashRole};
use serde::{Deserialize, Serialize};

use crate::{
    access::model::{Place, Ref},
    words::{Outcome, Words},
};

/// The file of the log, in the workspace folder.
pub const FILE: &str = "access-log.jsonl";
/// The biggest log that is read, in bytes.
pub const MAX_BYTES: u64 = 64 * 1024 * 1024;
/// The most entries that wait for the file.
pub const MAX_WAITING: usize = 5_000;

/// What happened.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Act {
    /// The plan was confirmed and the work began.
    Started,
    /// Nothing is left at the place: a second look says so.
    TakenAway,
    /// Tried, and still open.
    StillOpen,
    /// A person said that it is done.
    SaidDone,
    /// It ended by itself.
    RanOut,
    /// Something that was taken away was there again.
    CameBack,
    /// A thing was assigned to a person.
    Assigned,
    /// A kept mailbox got a new password for the successor.
    HandedOver,
    /// A kept mailbox was let go.
    Released,
    /// Programs that were stopped with an account of a server were started again.
    StartedAgain,
    /// A thing on somebody else's mailbox was left there on purpose.
    Spared,
    /// The one at this computer said that a workspace of an earlier version is his, and is its owner since.
    BecameOwner,
    /// The owner said that this entry is somebody else's: it lost the account of the owner, and is a member.
    LostAccount,
    /// An owner said that the workspace belongs to this person, who is an owner since.
    MadeOwner,
    /// This owner can be taken out after a wait (`crate::leaving`).
    AskedToGo,
    /// This owner stays.
    Stays,
}

/// One entry.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Event {
    /// Goes up by one.
    pub seq: u64,
    pub at: u64,
    /// The id of the person who acted, or whose job it is.
    pub by: String,
    /// The id of the person it is about.
    pub person: String,
    pub act: Act,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub place: Option<Place>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub items: Vec<Ref>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub why: Option<Words>,
}

#[derive(Serialize, Deserialize)]
struct Line {
    event: Event,
    prev: String,
    hash: String,
}

fn chain(prev: &str, event: &Event) -> Outcome<String> {
    let json = serde_json::to_vec(event).map_err(|_| failed(Path::new(FILE)))?;
    let mut data = Vec::with_capacity(json.len() + prev.len() + 1);
    data.extend_from_slice(prev.as_bytes());
    data.push(b'\n');
    data.extend_from_slice(&json);
    Ok(hash_role(HashRole::Transcript, &data).bytes.iter().map(|b| format!("{b:02x}")).collect())
}

fn failed(path: &Path) -> Words {
    Words::new("azworkspace-access-log-failed").arg("path", path.display())
}

/// What a check of the whole log says.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Checked {
    /// The entries, the oldest first, up to the first line that does not fit.
    pub events: Vec<Event>,
    /// The number of the first line that does not fit (from 1). `None`: every line fits.
    pub broken_at: Option<usize>,
    /// The hash of the last line that fits.
    pub head: String,
    /// The length of the lines that are whole, in bytes: a line that was cut by a crash is after it.
    whole: u64,
}

fn check_bytes(bytes: &[u8]) -> Checked {
    let mut out = Checked { events: Vec::new(), broken_at: None, head: String::new(), whole: 0 };
    let whole = bytes.iter().rposition(|b| *b == b'\n').map_or(0, |at| at + 1);
    out.whole = whole as u64;
    for (at, line) in bytes[..whole].split(|b| *b == b'\n').filter(|l| !l.is_empty()).enumerate() {
        let fits = serde_json::from_slice::<Line>(line).ok().filter(|l| {
            l.prev == out.head && out.events.last().is_none_or(|e| l.event.seq == e.seq + 1) && chain(&l.prev, &l.event).is_ok_and(|h| h == l.hash)
        });
        match fits {
            Some(line) => {
                out.head = line.hash;
                out.events.push(line.event);
            }
            None => {
                out.broken_at = Some(at + 1);
                break;
            }
        }
    }
    out
}

fn read(path: &Path) -> Outcome<Vec<u8>> {
    let mut file = match fs::File::open(path) {
        Ok(file) => file,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(_) => return Err(failed(path)),
    };
    if file.metadata().map_err(|_| failed(path))?.len() > MAX_BYTES {
        return Err(Words::new("azworkspace-access-log-big").arg("path", path.display()));
    }
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes).map_err(|_| failed(path))?;
    Ok(bytes)
}

/// Reads the log and checks every line.
///
/// # Errors
///
/// The file cannot be read or is over [`MAX_BYTES`].
pub fn check(dir: &Path) -> Outcome<Checked> {
    Ok(check_bytes(&read(&dir.join(FILE))?))
}

/// Appends the entries that are not in the file yet. Returns the number of the last entry that was given:
/// everything up to it may be forgotten by the caller. An entry is in the file when the same one is there,
/// not when its number is: the numbers of a workspace that came from a backup start over, and such an entry
/// gets the next number of the file. A half line of a crash is cut off. A
/// log whose lines do not fit is put aside as `access-log.jsonl.broken-<n>` and never overwritten;
/// the new one goes on with the next number, so the gap shows.
///
/// # Errors
///
/// The file cannot be read or written: nothing may be forgotten.
pub fn append(dir: &Path, events: &[Event]) -> Outcome<u64> {
    let path = dir.join(FILE);
    let bytes = read(&path)?;
    let mut held = check_bytes(&bytes);
    if held.broken_at.is_some() {
        let aside = (1..1_000u32).map(|n| dir.join(format!("{FILE}.broken-{n}"))).find(|p| !p.exists()).ok_or_else(|| failed(&path))?;
        fs::rename(&path, aside).map_err(|_| failed(&path))?;
        held = check_bytes(&[]);
    }
    let given = events.last().map_or(0, |e| e.seq);
    let mut last = held.events.last().map(|e| e.seq);
    // what a crash between the file and the workspace gives twice is at its end
    let plain = |e: &Event| Event { seq: 0, ..e.clone() };
    let known: Vec<Event> = held.events.iter().rev().take(MAX_WAITING).map(plain).collect();
    let mut text = Vec::new();
    for event in events.iter().filter(|e| !known.contains(&plain(e))) {
        let event = Event { seq: last.map_or(event.seq, |l| l + 1), ..event.clone() };
        let hash = chain(&held.head, &event)?;
        let seq = event.seq;
        let line = Line { event, prev: std::mem::replace(&mut held.head, hash.clone()), hash };
        serde_json::to_writer(&mut text, &line).map_err(|_| failed(&path))?;
        text.push(b'\n');
        last = Some(seq);
    }
    if text.is_empty() {
        return Ok(given);
    }
    azul_storage::durable::create_private_dirs(dir).map_err(|_| failed(&path))?;
    let mut options = fs::OpenOptions::new();
    options.read(true).write(true).create(true).truncate(false);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(&path).map_err(|_| failed(&path))?;
    file.set_len(held.whole).map_err(|_| failed(&path))?;
    file.seek(SeekFrom::Start(held.whole)).map_err(|_| failed(&path))?;
    file.write_all(&text).map_err(|_| failed(&path))?;
    file.sync_all().map_err(|_| failed(&path))?;
    Ok(given)
}

#[cfg(test)]
#[path = "audit_test.rs"]
mod audit_test;
