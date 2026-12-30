//! Which formats the servers of a cluster write.
//!
//! A release that brings a new form of something first only reads it. When every server runs such a release, the operator raises
//! `cluster_version` in the signed map, and from that map on the servers write the new form. Until then every one of them can go back to
//! the release before, and finds only forms on its disks that it reads.
//!
//! The number stands in the signed map and not in what a server says of itself: a server that claims a newer form moves nobody.

use std::fmt;

use azlin_proto::placement::map::{ClusterMap, CLUSTER_VERSION, FORM, PLACEMENT_VERSION};
use azlin_proto::raft::PROTOCOL;

use crate::keys::each;

/// The formats that the servers may write, as one number for the whole cluster.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ClusterVersion(u32);

impl ClusterVersion {
    /// What a cluster begins with.
    pub const FIRST: ClusterVersion = ClusterVersion(1);

    #[must_use]
    pub const fn new(number: u32) -> ClusterVersion {
        ClusterVersion(number)
    }

    #[must_use]
    pub const fn of(map: &ClusterMap) -> ClusterVersion {
        ClusterVersion(map.cluster_version)
    }

    #[must_use]
    pub const fn get(self) -> u32 {
        self.0
    }

    /// The one after it: a cluster goes up one by one.
    #[must_use]
    pub const fn next(self) -> ClusterVersion {
        ClusterVersion(self.0.saturating_add(1))
    }
}

impl fmt::Display for ClusterVersion {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(out, "{}", self.0)
    }
}

/// What a release can do with the formats of a cluster.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Release {
    /// The name that a person sees, such as `2026.12.1`.
    pub name: String,
    /// The newest version whose forms it reads.
    pub reads_up_to: ClusterVersion,
}

impl Release {
    /// This program.
    #[must_use]
    pub fn this(name: &str) -> Release {
        Release {
            name: name.to_string(),
            reads_up_to: ClusterVersion(CLUSTER_VERSION),
        }
    }

    #[must_use]
    pub fn reads(&self, version: ClusterVersion) -> bool {
        version <= self.reads_up_to
    }
}

each! {
    /// Something that is written on one server and read on another, or read again after an update.
    Format {
        /// An entry of the log of the metadata group. The number of its form is the protocol of the group.
        LogEntry,
        /// The function that says which disks hold a piece.
        Placement,
        /// The text of the signed map.
        MapText,
    }
}

/// A form of a format, and the version of the cluster from which on it is written.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Form {
    pub number: u32,
    pub since: ClusterVersion,
}

const fn from_the_beginning(number: u32) -> Form {
    Form {
        number,
        since: ClusterVersion::FIRST,
    }
}

/// The forms that this program writes: the newest entry of the log, the placement, the text of the map. Whoever raises one of the three
/// numbers in its own file does not get past here without saying from which version of the cluster on the new form is written.
const LOG_ENTRY: &[Form] = &[from_the_beginning(9)];
const PLACEMENT: &[Form] = &[from_the_beginning(1)];
const MAP_TEXT: &[Form] = &[from_the_beginning(2)];

const _: () = assert!(
    newest(LOG_ENTRY) == PROTOCOL,
    "a new log entry needs a line in LOG_ENTRY"
);
const _: () = assert!(
    newest(PLACEMENT) == PLACEMENT_VERSION,
    "a new placement needs a line in PLACEMENT"
);
const _: () = assert!(
    newest(MAP_TEXT) == FORM,
    "a new map needs a line in MAP_TEXT"
);

const fn newest(mut forms: &[Form]) -> u32 {
    let mut number = 0;
    while let [form, rest @ ..] = forms {
        number = form.number;
        forms = rest;
    }
    number
}

impl Format {
    /// Its forms, oldest first.
    #[must_use]
    pub const fn forms(self) -> &'static [Form] {
        match self {
            Format::LogEntry => LOG_ENTRY,
            Format::Placement => PLACEMENT,
            Format::MapText => MAP_TEXT,
        }
    }

    /// Whether a server may write form `number` in a cluster of this version. A form that this program does not know is never written.
    #[must_use]
    pub fn may_write(self, number: u32, version: ClusterVersion) -> bool {
        may_write(self.forms(), number, version)
    }
}

/// [`Format::may_write`] over any table. The log has one number for many entries, so a number between two forms belongs to the later one.
pub(crate) fn may_write(forms: &[Form], number: u32, version: ClusterVersion) -> bool {
    forms
        .iter()
        .find(|form| number <= form.number)
        .is_some_and(|form| form.since <= version)
}

#[cfg(test)]
#[path = "version_test.rs"]
mod tests;
