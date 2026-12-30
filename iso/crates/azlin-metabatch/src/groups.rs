//! Several metadata groups: which one answers for an account, which tables only the first one has, and what a new group
//! needs.
//!
//! A cluster starts with one group. An account belongs to one group as a whole, and the signed map says to which. Example:
//! the map puts a company into group 1. A server of group 0 that is asked about it answers "your map is old", and the
//! app fetches the newer one and asks the right server.
//!
//! Everything here only judges. The map, the hold of an account and the group that a server stored are handed in.

use std::collections::BTreeSet;

use azlin_regbase::{AccountId, MetaGroupId, VoterId};
use azlin_registry::{StoreError, REGISTRY_COLUMNS};
use thiserror::Error;

/// The number of a datacenter in the map.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct DcKey(u32);

impl DcKey {
    #[must_use]
    pub const fn new(number: u32) -> DcKey {
        DcKey(number)
    }

    #[must_use]
    pub const fn get(self) -> u32 {
        self.0
    }
}

/// What the metadata of a voter would lie on. Each write waits for this disk.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MetaDisk {
    Ssd,
    Spinning,
}

/// One server that is to vote in a group.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VoterPlacement {
    pub voter: VoterId,
    pub datacenter: DcKey,
    pub disk: MetaDisk,
}

/// A group as the map names it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GroupInfo {
    pub id: MetaGroupId,
    pub voters: Vec<VoterPlacement>,
}

/// Whether an account stays where it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Moving {
    No,
    /// The map says that it moves to this group. It still belongs to the old one.
    To(MetaGroupId),
}

/// Where the map puts an account.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Placement {
    pub group: MetaGroupId,
    pub moving: Moving,
    /// The number of the map that says so.
    pub map_epoch: u64,
}

/// What a map says about one account.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Placed {
    In(Placement),
    /// The map names no group for it.
    Nowhere,
}

/// The signed map, as far as the groups need it.
///
/// Caller: the node, over the newest map that it has checked.
pub trait PlacementView {
    fn placement(&self, account: &AccountId) -> Result<Placed, StoreError>;
}

/// Whether the group holds back the writes of an account, because its rows are being copied.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AccountHold {
    Free,
    Held,
}

/// What a request does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RouteOp {
    Read,
    Write,
}

/// What a server of a group answers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RouteAnswer {
    /// It answers the request.
    Serve,
    /// Another group has the account. The app needs a map at least as new as `epoch`.
    MapStale { epoch: u64 },
    /// The account is being copied. The write works again in a few seconds, here or there.
    RetryAfter,
    /// No group has it.
    NotMine,
}

/// What a server of group `me` does with a request for `account`.
///
/// While an account moves, its old group goes on reading, and it writes until the copy begins. The new group answers no request
/// before the map says that the account is there. So at no time two groups write.
pub fn route(
    view: &impl PlacementView,
    me: MetaGroupId,
    account: &AccountId,
    op: RouteOp,
    hold: AccountHold,
) -> Result<RouteAnswer, StoreError> {
    let placement = match view.placement(account)? {
        Placed::In(placement) => placement,
        Placed::Nowhere => return Ok(RouteAnswer::NotMine),
    };
    if placement.group != me {
        return Ok(RouteAnswer::MapStale {
            epoch: placement.map_epoch,
        });
    }
    Ok(match (op, hold) {
        (RouteOp::Read, AccountHold::Free | AccountHold::Held)
        | (RouteOp::Write, AccountHold::Free) => RouteAnswer::Serve,
        (RouteOp::Write, AccountHold::Held) => RouteAnswer::RetryAfter,
    })
}

/// Which groups have a table.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TableScope {
    /// Only the first group: what is true for the whole cluster, such as which disks are down.
    ClusterWide,
    /// Each group, for its own accounts.
    PerGroup,
}

/// The tables that only the first group has.
const CLUSTER_WIDE: [&str; 3] = ["liveness", "disk_states", "drain_advice"];

/// The tables that each group has: those of today's `meta.db`, and those that the plan names. The tables of the registry
/// are in the registry's own list.
const PER_GROUP: [&str; 19] = [
    "sm_meta",
    "objects",
    "chunks",
    "uploads",
    "parts",
    "sessions",
    "heads",
    "logs",
    "deletes",
    "garbage",
    "orphans",
    "degraded",
    "missing",
    "purges",
    "chunk_shards",
    "bucket_usage",
    "bucket_retained",
    "share_usage",
    "requests",
];

/// Which groups have `table`. None for a name that nobody has sorted yet: a new table belongs into one of the two lists.
#[must_use]
pub fn scope_of(table: &str) -> Option<TableScope> {
    if CLUSTER_WIDE.contains(&table) {
        Some(TableScope::ClusterWide)
    } else if PER_GROUP.contains(&table) || REGISTRY_COLUMNS.iter().any(|c| c.table == table) {
        Some(TableScope::PerGroup)
    } else {
        None
    }
}

/// Why a group cannot be made, or joined.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum GroupError {
    /// Two voters are worse than one, because each write needs both. Only the first group may begin with one.
    #[error("a group needs three or five voters, and this one has {0}")]
    VoterCount(usize),
    #[error("server {0} is named twice")]
    NamedTwice(VoterId),
    #[error("server {0} would keep the metadata on a spinning disk")]
    NoSsd(VoterId),
    /// The voters stand in fewer datacenters than the cluster offers.
    #[error("the voters stand in {used} datacenters, and {possible} are possible")]
    Together { used: usize, possible: usize },
    /// The server has the metadata of another group on its disks.
    #[error("this server belongs to group {stored} and is asked to join group {asked}")]
    OtherGroup {
        stored: MetaGroupId,
        asked: MetaGroupId,
    },
}

/// Whether `group` can be made in a cluster with these datacenters.
///
/// Three voters in one building already survive the loss of one server, so a cluster with one datacenter may have them
/// there. Where there are three, they stand in three.
pub fn validate_new_group(
    group: &GroupInfo,
    datacenters: &BTreeSet<DcKey>,
) -> Result<(), GroupError> {
    let count = group.voters.len();
    let enough = match count {
        1 => group.id == MetaGroupId::FIRST,
        3 | 5 => true,
        _ => false,
    };
    if !enough {
        return Err(GroupError::VoterCount(count));
    }
    let mut named = BTreeSet::new();
    let mut used = BTreeSet::new();
    for place in &group.voters {
        if !named.insert(place.voter) {
            return Err(GroupError::NamedTwice(place.voter));
        }
        match place.disk {
            MetaDisk::Ssd => {}
            MetaDisk::Spinning => return Err(GroupError::NoSsd(place.voter)),
        }
        used.insert(place.datacenter);
    }
    let possible = count.min(datacenters.len());
    if used.len() < possible {
        return Err(GroupError::Together {
            used: used.len(),
            possible,
        });
    }
    Ok(())
}

/// The group that a server wrote down when it joined one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StoredGroup {
    /// It was in none.
    None,
    Was(MetaGroupId),
}

/// How a server joins a group.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Join {
    /// For the first time. It is sent everything.
    New,
    /// It was in this group before and goes on from its own log.
    Again,
}

/// Whether a server may join group `asked`. One that has another group's metadata may not: two groups would become one, and
/// the accounts of one of them would be gone.
pub fn join_decision(stored: StoredGroup, asked: MetaGroupId) -> Result<Join, GroupError> {
    match stored {
        StoredGroup::None => Ok(Join::New),
        StoredGroup::Was(stored) if stored == asked => Ok(Join::Again),
        StoredGroup::Was(stored) => Err(GroupError::OtherGroup { stored, asked }),
    }
}

/// The group whose list of deleted pieces a disk works on next: the first one after `last` that has any, and then from the
/// beginning. A group with a long list does not keep the others waiting.
#[must_use]
pub fn next_delete_group(
    last: Option<MetaGroupId>,
    groups: &BTreeSet<MetaGroupId>,
    has_any: impl Fn(MetaGroupId) -> bool,
) -> Option<MetaGroupId> {
    let after = groups.iter().filter(|g| last.is_none_or(|last| **g > last));
    let before = groups
        .iter()
        .filter(|g| last.is_some_and(|last| **g <= last));
    after.chain(before).copied().find(|g| has_any(*g))
}
