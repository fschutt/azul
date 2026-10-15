//! How full a disk may get, and how evenly the placement spreads.
//!
//! The ratios are Ceph's defaults plus our own ordering threshold. A disk that fills faster than
//! the others gets a lower `weight_milli` in the next epoch, which moves some of its groups away;
//! new writes are never steered by free space, because readers could not find them.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use super::map::{ClusterMap, DiskId};
use super::place::Placement;

/// Order capacity when the disks reach this fill (permille).
pub const ORDER_PERMILLE: u32 = 700;
/// The daily report names the disk.
pub const NEARFULL_PERMILLE: u32 = 850;
/// No shards move in (backfill skips it).
pub const BACKFILL_FULL_PERMILLE: u32 = 900;
/// No new shards: writes use the next candidate.
pub const FULL_PERMILLE: u32 = 950;
/// On one server the 12 disks must keep room to heal a dead disk into the other 11: past 75 %
/// fill two dead disks no longer fit, past 82 % one does not.
pub const ONE_SERVER_HEAL_TWO_PERMILLE: u32 = 750;
pub const ONE_SERVER_HEAL_ONE_PERMILLE: u32 = 820;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Fullness {
    Ok,
    /// Time to order disks or servers.
    Order,
    Nearfull,
    BackfillFull,
    Full,
}

/// Fill in permille, rounded down; a disk of size 0 counts as full.
pub fn permille(used: u64, total: u64) -> u32 {
    if total == 0 {
        return 1000;
    }
    let p = u128::from(used) * 1000 / u128::from(total);
    u32::try_from(p).unwrap_or(u32::MAX)
}

pub fn fullness(used: u64, total: u64) -> Fullness {
    match permille(used, total) {
        p if p >= FULL_PERMILLE => Fullness::Full,
        p if p >= BACKFILL_FULL_PERMILLE => Fullness::BackfillFull,
        p if p >= NEARFULL_PERMILLE => Fullness::Nearfull,
        p if p >= ORDER_PERMILLE => Fullness::Order,
        _ => Fullness::Ok,
    }
}

/// How many dead disks a server's free space can heal locally (0, 1 or 2): the shards of a dead
/// disk must fit into the others' free space.
pub fn local_heal(fill_permille: u32) -> u8 {
    if fill_permille < ONE_SERVER_HEAL_TWO_PERMILLE {
        2
    } else if fill_permille < ONE_SERVER_HEAL_ONE_PERMILLE {
        1
    } else {
        0
    }
}

/// One disk's share of the placement against its share of the weight.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Share {
    /// The disk.
    pub disk: DiskId,
    /// Shard positions it holds over all groups.
    pub shards: u32,
    /// What its weight alone would give it, rounded.
    pub expected: u32,
    /// shards / expected in permille (1000 = exactly its share).
    pub ratio_permille: u32,
}

/// Every live disk's shard count against its weight share, most overloaded first.
pub fn shares(map: &ClusterMap, placements: &[Placement]) -> Vec<Share> {
    let mut count: BTreeMap<DiskId, u32> = BTreeMap::new();
    for p in placements {
        for d in p.disks {
            *count.entry(d).or_default() += 1;
        }
    }
    let total_w: u128 = map.disks.iter().map(|k| u128::from(k.weight())).sum();
    let total_shards: u128 = placements.len() as u128 * super::SHARDS as u128;
    let mut out: Vec<Share> = map
        .disks
        .iter()
        .filter(|k| k.weight() > 0)
        .map(|k| {
            let shards = count.get(&k.id).copied().unwrap_or(0);
            let expected = if total_w == 0 {
                0
            } else {
                u32::try_from(total_shards * u128::from(k.weight()) / total_w).unwrap_or(u32::MAX)
            };
            let ratio_permille = if expected == 0 {
                0
            } else {
                u32::try_from(u64::from(shards) * 1000 / u64::from(expected)).unwrap_or(u32::MAX)
            };
            Share {
                disk: k.id,
                shards,
                expected,
                ratio_permille,
            }
        })
        .collect();
    out.sort_by(|a, b| {
        b.ratio_permille
            .cmp(&a.ratio_permille)
            .then(a.disk.cmp(&b.disk))
    });
    out
}
