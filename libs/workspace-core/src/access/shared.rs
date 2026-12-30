//! The log of rights in a workspace that several people have. The computer of each administrator puts the entries of its own file ([`super::audit`])
//! into a log of the shared space as well. There each line is signed by the member who wrote it and names the one before it, and the computers of the
//! other administrators keep what they have read.
//!
//! Example: somebody can write the file on Ben's computer. He takes out the entry that says that Ben closed Carla's key, and makes all hashes of the
//! file anew, so the file fits. The shared log still has the line that Ben's computer signed. Anna sees it, and Ben's window says that his file lacks
//! it.

use serde::{Deserialize, Serialize};

use super::audit::Event;
use crate::words::{Outcome, Words};

/// The log in the space of the workspace.
pub static LOG: &str = "access";
/// The version of the form of a line.
const VERSION: u32 = 1;

#[derive(Serialize, Deserialize)]
struct Line {
    v: u32,
    event: Event,
}

/// The line that says `event`. The number is the one of the file, and stays there.
///
/// # Errors
///
/// `azworkspace-access-log-failed` when it cannot be written down.
pub fn line_of(event: &Event) -> Outcome<String> {
    serde_json::to_string(&Line { v: VERSION, event: plain(event) }).map_err(|_| Words::new("azworkspace-access-log-failed").arg("path", LOG))
}

/// A line of the shared log.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Said {
    /// The member who signed it.
    pub member: String,
    /// The computer it was written on.
    pub device: String,
    pub event: Event,
}

impl Said {
    /// What a line says. `None` for one without an entry, and for the form of a newer version.
    #[must_use]
    pub fn read(member: &str, device: &str, text: &str) -> Option<Said> {
        let line: Line = serde_json::from_str(text).ok().filter(|line: &Line| line.v == VERSION)?;
        Some(Said { member: member.to_string(), device: device.to_string(), event: line.event })
    }
}

/// Why the page of the log shows an entry that is not in the file of this computer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Source {
    /// Another computer signed it: the id of the member.
    Of(String),
    /// This computer signed it, and its file does not have it any more: somebody changed the file, or it is an older one.
    NotInTheFile,
}

/// An entry of the shared log that the file of this computer does not have.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub event: Event,
    pub source: Source,
}

fn plain(event: &Event) -> Event {
    Event { seq: 0, ..event.clone() }
}

/// The entries of the file `own` that the space does not have yet: those after the number `shared`. When the file ends before that number it is another
/// file, and all of it counts as new. An entry that is said twice is shown once ([`beside`]).
#[must_use]
pub fn still_to_say(own: &[Event], shared: u64) -> &[Event] {
    let is_another_file = own.last().is_none_or(|last| last.seq < shared);
    if is_another_file {
        return own;
    }
    let from = own.partition_point(|event| event.seq <= shared);
    own.get(from..).unwrap_or_default()
}

/// What the shared log says and the file `own` of the computer `device` does not, the newest first.
#[must_use]
pub fn beside(own: &[Event], said: &[Said], device: &str) -> Vec<Entry> {
    let mut out: Vec<Entry> = Vec::new();
    for one in said.iter().rev() {
        let source = if one.device != device {
            Source::Of(one.member.clone())
        } else if own.iter().rev().any(|event| plain(event) == plain(&one.event)) {
            continue;
        } else {
            Source::NotInTheFile
        };
        let entry = Entry { event: plain(&one.event), source };
        if !out.contains(&entry) {
            out.push(entry);
        }
    }
    out.sort_by_key(|entry| std::cmp::Reverse(entry.event.at));
    out
}

#[cfg(test)]
#[path = "shared_test.rs"]
mod tests;
