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
    problems::{code_of_sentence, Code, Problem, ProblemList, Severity},
    session::SyncStates,
};

/// The most names [`Behind::names`] holds.
pub const NAMES: usize = 3;

/// Why files are missing on the drive, the most pressing reason first ([`Why::Other`] aside): what stops
/// every file comes before what stops some, and what a person must do before what ends by itself.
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
    /// The last pass did not get to its end.
    Unfinished,
    /// The next passes bring them by themselves: a file in use, one that was changed a moment ago, a
    /// request the drive did not take.
    Waiting,
    /// Links, other disks and devices: not a file of the folder that could be copied.
    NotFiles,
    /// Another reason: the problem list has its sentence. (And one that a newer version wrote.) It is
    /// ranked after [`Why::Damaged`].
    #[serde(other)]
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

    /// Its place among the reasons, the most pressing first.
    fn rank(self) -> u8 {
        match self {
            Why::Other => Why::Damaged as u8 * 2 + 1,
            why => why as u8 * 2,
        }
    }

    /// What `code` means for the folder; `None` when the file it names is on the drive all the same.
    #[must_use]
    pub fn of(code: Code) -> Option<Why> {
        Some(match code {
            Code::Portability
            | Code::DisplayRisk
            | Code::RepositorySettings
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
            // A frozen file waits for the user to settle it; nobody asks him.
            Code::LoopFrozen | Code::RepositoryHeld | Code::Other => Why::Other,
        })
    }
}

/// What keeps the folder from being up to date after its last pass; `None`: every file of it is on the
/// drive in its newest version. `unfinished`: a pass began to send or to get files and did not reach its
/// end ([`super::left_unfinished`]).
#[must_use]
pub fn behind(states: &SyncStates, list: &ProblemList, unfinished: bool) -> Option<Behind> {
    // What the states know and the list does not: the list could not be written, or an older version
    // wrote the states. (A note about a file does not say that it is missing.)
    let missing = |p: &&Problem| {
        // Two codes tell of a file that is where it should be when they only warn: one the user left out
        // himself, and a damaged copy that was made whole again.
        let settled = matches!(p.code, Code::IgnoreChange | Code::HashMismatch);
        Why::of(p.code).is_some() && !(settled && p.severity == Severity::Warning)
    };
    let listed: BTreeSet<&str> = list.problems.iter().filter(missing).map(|p| p.key.as_str()).collect();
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
        .filter(missing)
        .chain(&more)
        .filter_map(|problem| Some((Why::of(problem.code)?, problem)))
        .collect();
    found.sort_by_key(|(why, _)| why.rank());
    // A drive that takes no writes and a pass that was cut keep more from the drive than the rows say.
    let whole = match (states.read_only, unfinished) {
        (true, _) => Some(Why::ReadOnly),
        (false, true) => Some(Why::Unfinished),
        (false, false) => None,
    };
    let why = found.first().map(|(why, _)| *why).into_iter().chain(whole).min_by_key(|why| why.rank())?;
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

/// The longest name [`Behind::names`] shows whole, in characters.
const NAME_LONG: usize = 60;

/// The first names of `all`, a long one cut in its middle: its folder and its ending stay.
fn names(all: impl Iterator<Item = String>) -> Vec<String> {
    let all = all.map(|name| {
        let long = name.chars().count();
        if long <= NAME_LONG {
            return name;
        }
        let half = NAME_LONG / 2;
        let (first, last): (String, String) =
            (name.chars().take(half).collect(), name.chars().skip(long - half + 1).collect());
        format!("{first}\u{2026}{last}")
    });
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
