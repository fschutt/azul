//! How much a group still carries, and how big its database gets.
//!
//! A new group is made long before the old one is full: as soon as its busiest second passes a third of what was measured
//! as possible. Example: a group was measured at 9,000 requests a second. At 3,000 all is well; at 3,001 the operator reads
//! that it is time for a second group.

use azlin_proto::units::ByteSize;
use azlin_regbase::MetaGroupId;

/// Requests in one second.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct PerSecond(u64);

impl PerSecond {
    #[must_use]
    pub const fn new(requests: u64) -> PerSecond {
        PerSecond(requests)
    }

    #[must_use]
    pub const fn get(self) -> u64 {
        self.0
    }

    /// Whether `times` as much is more than `limit`.
    fn passes(self, times: u128, limit: PerSecond) -> bool {
        // two numbers of 64 bits always fit
        u128::from(self.0).saturating_mul(times) > u128::from(limit.0)
    }
}

/// What a group can carry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Capacity {
    /// Nobody measured it on this cluster's servers. An estimate does not stand in for it.
    NotMeasured,
    Measured(PerSecond),
}

/// How busy a group is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GroupLoad {
    pub group: MetaGroupId,
    /// Its busiest second.
    pub peak: PerSecond,
    pub capacity: Capacity,
}

/// What the page with the capacity says about a group.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Advice {
    Fine,
    /// More than a fifth of what it can carry.
    Watch,
    /// More than a third.
    AddGroup,
    /// It was not measured.
    Unknown,
}

/// What to do about a group with this load.
#[must_use]
pub fn advice(load: &GroupLoad) -> Advice {
    let capacity = match load.capacity {
        Capacity::NotMeasured => return Advice::Unknown,
        Capacity::Measured(capacity) => capacity,
    };
    if load.peak.passes(3, capacity) {
        Advice::AddGroup
    } else if load.peak.passes(5, capacity) {
        Advice::Watch
    } else {
        Advice::Fine
    }
}

/// What the database keeps about one pack of 4 MiB, an estimate: 50 GB for a petabyte.
const ROW_OF_A_PACK: ByteSize = ByteSize::new(200);

/// What it keeps about one object of a repository, an estimate.
const ROW_OF_AN_OBJECT: ByteSize = ByteSize::new(200);

/// How big `meta.db` is with so many packs and objects of repositories, and so much in logs that were not put together
/// yet. An estimate, for the SSDs of the voters.
#[must_use]
pub fn meta_db_estimate(packs: u64, repo_objects: u64, uncompacted_log: ByteSize) -> ByteSize {
    ROW_OF_A_PACK
        .saturating_mul(packs)
        .saturating_add(ROW_OF_AN_OBJECT.saturating_mul(repo_objects))
        .saturating_add(uncompacted_log)
}
