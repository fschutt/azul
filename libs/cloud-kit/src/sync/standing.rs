//! Whether a synced folder is safe on its drive, for everyone who says so to a person: AzDrive's
//! status line, its row in the source list, a tray, a command line.
//!
//! One rule: a folder is up to date when every file that belongs to it is on the drive in its
//! newest version, and only then. Else [`behind`] names the most pressing reason, how many files it
//! keeps from the drive, and the first of their names. A person who reads "up to date" throws the
//! computer away; so a doubt is never "up to date".

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

use super::{
    problems::{code_of_sentence, Code, Problem, ProblemList},
    session::SyncStates,
};

/// The most names [`Behind::names`] holds.
pub const NAMES: usize = 3;

/// Why files are missing on the drive, the most pressing reason first: what stops every file comes
/// before what stops some, and what a person must do before what ends by itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Why {
    /// The folder here is gone, or it is not the one that was paired (a disk not mounted).
    FolderGone,
    /// The drive wants a new sign-in or its key: this device was signed out, the key was changed, or the
    /// answers are those of another account.
    SignIn,
    /// The drive cannot be reached.
    Offline,
    /// The app is too old for the drive.
    Update,
    /// What the drive says of itself cannot be read, or is older than what it said before.
    DriveUnreadable,
    /// The drive takes no writes.
    ReadOnly,
    /// The drive is full.
    DriveFull,
    /// Someone else's change of the ignore file stopped these files.
    Ignored,
    /// A question waits for its answer.
    Question,
    /// This computer's disk is full.
    DiskFull,
    /// Names the drive or this computer cannot hold.
    Names,
    /// Files bigger than the drive takes.
    TooLarge,
    /// Files that cannot be read or written here.
    Unreadable,
    /// Copies on the drive that are damaged.
    Damaged,
    /// Links, other disks and devices: not a file of the folder that could be copied.
    NotFiles,
    /// The last pass did not get to its end.
    Unfinished,
    /// The next passes bring them by themselves: a file in use, one that was changed a moment ago, a
    /// request the drive did not take.
    Waiting,
    /// Another reason: the problem list has its sentence.
    Other,
}

/// A folder that is not up to date.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Behind {
    pub why: Why,
    /// The files that `why` keeps from the drive; 0 when it cannot be known (the drive was not
    /// reached, so nobody counted).
    pub count: u64,
    /// The first of their names, as people should see them.
    #[serde(default)]
    pub names: Vec<String>,
    /// The files that other reasons keep from the drive.
    #[serde(default)]
    pub others: u64,
    /// Since when (seconds), when it is known.
    #[serde(default)]
    pub since: Option<i64>,
}

impl Why {
    /// Every reason, for those that must have words for each.
    pub const ALL: &'static [Why] = &[
        Why::FolderGone, Why::SignIn, Why::Offline, Why::Update, Why::DriveUnreadable, Why::ReadOnly,
        Why::DriveFull, Why::Ignored, Why::Question, Why::DiskFull, Why::Names, Why::TooLarge,
        Why::Unreadable, Why::Damaged, Why::NotFiles, Why::Unfinished, Why::Waiting, Why::Other,
    ];

    /// What `code` means for the folder; `None` when the file it names is on the drive all the same.
    #[must_use]
    pub fn of(code: Code) -> Option<Why> {
        Some(match code {
            Code::Portability
            | Code::DisplayRisk
            | Code::ServerRestored
            | Code::StateReset
            | Code::XattrsNotSynced
            | Code::WatchLimited
            | Code::Unchecked
            | Code::Hardlink => return None,
            Code::RootMissing | Code::RootReplaced => Why::FolderGone,
            Code::SignInNeeded => Why::SignIn,
            Code::RemoteOffline | Code::ServerMoved => Why::Offline,
            Code::UpdateNeeded => Why::Update,
            Code::RemoteIndexUnreadable | Code::RemoteRollback => Why::DriveUnreadable,
            Code::ReadOnly => Why::ReadOnly,
            Code::QuotaExceeded => Why::DriveFull,
            Code::DiskFull | Code::DiskReserve => Why::DiskFull,
            Code::IgnoreChange => Why::Ignored,
            Code::MassDeleteHeld
            | Code::ConflictHeld
            | Code::UploadsPaused
            | Code::LoopFrozen
            | Code::DeletedElsewhereKept => Why::Question,
            Code::BadName
            | Code::BadRemoteName
            | Code::InvalidHere
            | Code::NameCollision
            | Code::TypeConflict
            | Code::RenamedToInvalid => Why::Names,
            Code::TooLarge => Why::TooLarge,
            Code::Unreadable | Code::IoError => Why::Unreadable,
            Code::RemoteEntryUnreadable | Code::HashMismatch | Code::DecompressionBomb => Why::Damaged,
            Code::SymlinkSkipped
            | Code::SpecialFile
            | Code::ThroughLink
            | Code::LinkRefused
            | Code::MountPoint => Why::NotFiles,
            Code::ChangedDuringSync
            | Code::Settling
            | Code::SaveInProgress
            | Code::Locked
            | Code::Transient
            | Code::RateLimited
            | Code::Busy
            | Code::HeldBack => Why::Waiting,
            Code::Other => Why::Other,
        })
    }
}

/// What keeps the folder from being up to date after its last pass; `None`: every file of it is on the
/// drive in its newest version. `unfinished`: a pass began to send or to get files and did not reach its
/// end ([`super::left_unfinished`]).
#[must_use]
pub fn behind(states: &SyncStates, list: &ProblemList, unfinished: bool) -> Option<Behind> {
    // What the states know and the list does not: the list could not be written, or an older version
    // wrote the states.
    let listed: BTreeSet<&str> = list.problems.iter().map(|p| p.key.as_str()).collect();
    let failed = states.files.iter().filter(|(_, r)| r.conflict.is_none());
    let more: Vec<Problem> = states
        .skipped
        .iter()
        .chain(failed.filter_map(|(key, r)| Some((key, r.error.as_ref()?))))
        .filter(|(key, _)| !listed.contains(key.as_str()))
        .map(|(key, why)| Problem::new(code_of_sentence(why), key, why.clone()))
        .collect();
    let mut found: Vec<(Why, &Problem)> = list
        .problems
        .iter()
        .chain(&more)
        .filter_map(|problem| Some((Why::of(problem.code)?, problem)))
        .collect();
    found.sort_by_key(|(why, _)| *why);
    let Some(&(why, _)) = found.first() else {
        let why = match (states.read_only, unfinished) {
            (true, _) => Why::ReadOnly,
            (false, true) => Why::Unfinished,
            (false, false) => return None,
        };
        return Some(Behind { why, count: 0, names: Vec::new(), others: 0, since: None });
    };
    let files = |of: &[(Why, &Problem)]| -> u64 {
        let named: BTreeSet<&str> =
            of.iter().map(|(_, p)| p.key.as_str()).filter(|key| !key.is_empty()).collect();
        let more: u64 = of.iter().map(|(_, p)| p.more).sum();
        named.len() as u64 + more
    };
    let (these, rest): (Vec<_>, Vec<_>) = found.into_iter().partition(|(w, _)| *w == why);
    Some(Behind {
        why,
        count: files(&these),
        names: names(these.iter().map(|(_, p)| p.shown_key())),
        others: files(&rest),
        since: these.iter().map(|(_, p)| p.since).filter(|since| *since > 0).min(),
    })
}

/// The first names of `all`.
fn names(all: impl Iterator<Item = String>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for name in all {
        if out.len() == NAMES {
            break;
        }
        if !name.is_empty() && !out.contains(&name) {
            out.push(name);
        }
    }
    out
}

#[cfg(test)]
#[path = "standing_test.rs"]
mod standing_test;
