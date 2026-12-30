//! One filter out of the filters of all groups.
//!
//! Once a week each disk throws away the pieces that nobody will ask for. It is sent a filter with the pieces that are still
//! needed, and drops what is not in it. Each group makes a filter of its own files, and a disk has pieces of all groups.
//!
//! So a filter that is missing is the worst fault there is: with group 1 left out, every disk of the cluster would drop the
//! files of group 1. That is why [`union`] is the only way to a [`UnionFilter`], and why it would rather give none: the next
//! sweep is a week later, and waste costs little.

use std::collections::BTreeSet;

use azlin_keys::Span;
use azlin_proto::units::ByteSize;
use azlin_regbase::{AccountId, LeaderTime, MetaGroupId};
use thiserror::Error;

/// How the filters are made. Two of them can only be put together when they are made alike.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BloomParams {
    /// The length of the filter in bits. A multiple of eight.
    pub bits: u64,
    /// How many bits each piece sets.
    pub hashes: u8,
    /// Mixed into every hash.
    pub seed: u64,
}

/// The pieces that one group still needs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GroupFilter {
    pub group: MetaGroupId,
    pub params: BloomParams,
    pub filter: Vec<u8>,
    /// The state of the group that it was made from.
    pub taken: LeaderTime,
}

/// The pieces that some group still needs. Only [`union`] makes one.
#[derive(Debug, PartialEq, Eq)]
pub struct UnionFilter {
    params: BloomParams,
    filter: Vec<u8>,
    oldest: LeaderTime,
}

impl UnionFilter {
    #[must_use]
    pub fn params(&self) -> BloomParams {
        self.params
    }

    #[must_use]
    pub fn filter(&self) -> &[u8] {
        &self.filter
    }

    /// The time of the oldest filter in it. A piece that was written after it can be needed without being in the filter.
    #[must_use]
    pub fn oldest(&self) -> LeaderTime {
        self.oldest
    }
}

/// Why there is no filter this week.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum UnionError {
    #[error("no group sent a filter")]
    Empty,
    #[error("the filter of group {0} is missing")]
    MissingGroup(MetaGroupId),
    #[error("group {0} is not in the map")]
    UnknownGroup(MetaGroupId),
    #[error("group {0} sent two filters")]
    Duplicate(MetaGroupId),
    #[error("the filter of group {0} is made in another way than the first one")]
    ParamMismatch(MetaGroupId),
    /// Cut short on its way, for example. What is missing at the end would read as "not needed".
    #[error("the filter of group {0} does not have the length that it says")]
    WrongLength(MetaGroupId),
    #[error("the filter of group {0} is too old")]
    Stale(MetaGroupId),
    #[error("the filter of group {0} is from a later time than now")]
    FromTheFuture(MetaGroupId),
    /// The rows of this account are in two groups, or on their way.
    #[error("account {0} is moving to another group")]
    MoveInProgress(AccountId),
}

/// The filter of all groups together: a piece is in it when it is in one of them.
///
/// `map_groups` are the groups of the newest map, and `moving` the accounts whose move has begun and is not over.
pub fn union(
    filters: &[GroupFilter],
    map_groups: &BTreeSet<MetaGroupId>,
    moving: &BTreeSet<AccountId>,
    now: LeaderTime,
    max_age: Span,
) -> Result<UnionFilter, UnionError> {
    if let Some(account) = moving.first() {
        return Err(UnionError::MoveInProgress(*account));
    }
    let Some(first) = filters.first() else {
        return Err(UnionError::Empty);
    };
    let mut have = BTreeSet::new();
    let mut together = vec![0u8; first.filter.len()];
    let mut oldest = first.taken;
    for one in filters {
        let group = one.group;
        if !map_groups.contains(&group) {
            return Err(UnionError::UnknownGroup(group));
        }
        if !have.insert(group) {
            return Err(UnionError::Duplicate(group));
        }
        if one.params != first.params {
            return Err(UnionError::ParamMismatch(group));
        }
        let length = ByteSize::of_len(one.filter.len()).get().checked_mul(8);
        if length != Some(one.params.bits) || one.params.bits == 0 {
            return Err(UnionError::WrongLength(group));
        }
        match now.elapsed_since(one.taken) {
            None => return Err(UnionError::FromTheFuture(group)),
            Some(age) if age > max_age => return Err(UnionError::Stale(group)),
            Some(_) => {}
        }
        for (all, bits) in together.iter_mut().zip(&one.filter) {
            *all |= bits;
        }
        oldest = oldest.min(one.taken);
    }
    if let Some(missing) = map_groups.difference(&have).next() {
        return Err(UnionError::MissingGroup(*missing));
    }
    Ok(UnionFilter {
        params: first.params,
        filter: together,
        oldest,
    })
}
