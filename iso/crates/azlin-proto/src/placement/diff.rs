//! What moves between two maps, and what a layout survives: the dry run behind `azctl map plan`.
//!
//! A move is one shard position of one group whose disk changes. The fewest moves any placement
//! could make is the sum of what each disk gains (every shard that lands somewhere new must be
//! copied there), so a plan reports its moves against that floor.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use super::map::{ClusterMap, DiskId};
use super::place::{PlaceError, Placement, Placer};
use super::{PARITY_SHARDS, PG_COUNT, SHARDS};

/// One shard position that changes disk.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Move {
    /// The placement group.
    pub pg: u32,
    /// The shard position (= the shard index).
    pub pos: u8,
    /// Where the shard is under the old map, and where it goes under the new one.
    pub from: DiskId,
    pub to: DiskId,
}

/// One disk's change in shard positions.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiskDelta {
    pub disk: DiskId,
    /// Shard positions it holds over all groups under the old map, and under the new one.
    pub before: u32,
    pub after: u32,
}

/// What a layout survives: the most shards of one group on one disk, server and datacenter, and
/// whether losing one of each still leaves every group readable (at most 2 shards lost).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Survival {
    /// The most shards of one group on one disk, server and datacenter, over all groups.
    pub max_per_disk: u8,
    pub max_per_server: u8,
    pub max_per_dc: u8,
    /// Losing one of each still leaves every group at least 4 shards.
    pub survives_disk: bool,
    pub survives_server: bool,
    pub survives_dc: bool,
    /// Groups placed under a loosened rule (a server or datacenter out).
    pub relaxed_groups: u32,
    /// Datacenters and servers with disks that take shards.
    pub datacenters: usize,
    pub servers: usize,
}

/// The dry run of a map change.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Plan {
    /// The epochs compared (0: no old map).
    pub from_epoch: u64,
    pub to_epoch: u64,
    /// Shard positions whose disk changes.
    pub moved: u32,
    /// The fewest any placement could move: the sum of every disk's gain.
    pub optimum: u32,
    /// Groups with at least one move.
    pub groups_touched: u32,
    /// Every disk's change in shard positions.
    pub disks: Vec<DiskDelta>,
    /// The first moves in group order (at most [`Plan::SAMPLE`]), for a look at what changes.
    pub sample: Vec<Move>,
    /// What the new layout survives.
    pub survival: Survival,
    /// Plain sentences for the operator: what the new layout no longer survives, a loosened rule.
    pub warnings: Vec<String>,
}

impl Plan {
    pub const SAMPLE: usize = 50;

    /// The share of all shard positions that move, in permille.
    pub fn moved_permille(&self) -> u32 {
        let all = u64::from(PG_COUNT) * SHARDS as u64;
        u32::try_from(u64::from(self.moved) * 1000 / all).unwrap_or(u32::MAX)
    }

    /// moved / optimum in permille; 1000 when nothing had to move.
    pub fn ratio_permille(&self) -> u32 {
        if self.optimum == 0 {
            return if self.moved == 0 { 1000 } else { u32::MAX };
        }
        u32::try_from(u64::from(self.moved) * 1000 / u64::from(self.optimum)).unwrap_or(u32::MAX)
    }

    /// The bytes the moves copy when the cluster stores `stored_bytes` (shards included): shards
    /// are spread evenly over the groups, so the moved share of positions is the moved share of
    /// bytes.
    pub fn bytes_to_move(&self, stored_bytes: u64) -> u64 {
        let all = u128::from(PG_COUNT) * SHARDS as u128;
        u64::try_from(u128::from(stored_bytes) * u128::from(self.moved) / all).unwrap_or(u64::MAX)
    }
}

/// Seconds to copy `bytes` at `bytes_per_sec` (0 when the rate is unknown).
pub fn seconds_at(bytes: u64, bytes_per_sec: u64) -> u64 {
    if bytes_per_sec == 0 {
        return 0;
    }
    bytes.div_ceil(bytes_per_sec)
}

/// What the layout of `map` survives, from its placements.
pub fn survival(map: &ClusterMap, placer: &Placer, placements: &[Placement]) -> Survival {
    let (mut disk, mut srv, mut dc) = (0u8, 0u8, 0u8);
    let mut relaxed = 0u32;
    for p in placements {
        let (a, b, c) = placer.spread(p);
        disk = disk.max(a);
        srv = srv.max(b);
        dc = dc.max(c);
        if p.relax > 0 {
            relaxed += 1;
        }
    }
    let lim = PARITY_SHARDS as u8;
    let live_dcs = map.dcs.iter().filter(|d| map.dc_weight(d.id) > 0).count();
    let live_servers = map
        .servers
        .iter()
        .filter(|s| map.server_weight(s.id) > 0)
        .count();
    Survival {
        max_per_disk: disk,
        max_per_server: srv,
        max_per_dc: dc,
        survives_disk: disk <= lim,
        survives_server: srv <= lim,
        survives_dc: dc <= lim,
        relaxed_groups: relaxed,
        datacenters: live_dcs,
        servers: live_servers,
    }
}

/// The warnings an operator reads before signing `map`.
pub fn warnings(map: &ClusterMap, s: &Survival) -> Vec<String> {
    let mut w = Vec::new();
    if s.relaxed_groups > 0 {
        w.push(format!(
            "{} groups are placed under a loosened rule ({} per server, {} per datacenter allowed by the rule): something is out",
            s.relaxed_groups, map.rule().max_per_server, map.rule().max_per_dc
        ));
    }
    if !s.survives_server {
        w.push(if s.servers <= 1 {
            "one server holds every shard: losing it loses everything this copy has (the off-site copy must run)".to_string()
        } else {
            format!(
                "a server holds up to {} shards of a group: losing one makes some groups unreadable",
                s.max_per_server
            )
        });
    }
    if s.datacenters >= 3 && !s.survives_dc {
        w.push(format!(
            "a datacenter holds up to {} shards of a group: losing one makes some groups unreadable",
            s.max_per_dc
        ));
    }
    if s.datacenters > 1 && s.datacenters < 3 {
        w.push(format!(
            "{} datacenters: with 4+2 a datacenter only adds safety from three on",
            s.datacenters
        ));
    }
    w
}

/// The dry run from `old` to `new`. `old` may be `None` (the first epoch): then nothing moves
/// and only the survival is reported.
pub fn plan(old: Option<&ClusterMap>, new: &ClusterMap) -> Result<Plan, PlaceError> {
    let new_placer = Placer::new(new);
    let after = new_placer.all()?;
    let before = match old {
        Some(m) => {
            let p = Placer::new(m);
            match p.all() {
                Ok(v) => Some(v),
                // an old map that placed nothing (an empty first epoch): every shard is new
                Err(PlaceError::NotEnoughDisks(_)) => None,
                Err(e) => return Err(e),
            }
        }
        None => None,
    };
    let mut counts: BTreeMap<DiskId, (u32, u32)> = BTreeMap::new();
    let mut moved = 0u32;
    let mut touched = 0u32;
    let mut sample = Vec::new();
    for (pg, a) in after.iter().enumerate() {
        for d in a.disks {
            counts.entry(d).or_default().1 += 1;
        }
        let Some(b) = before.as_ref().and_then(|v| v.get(pg)) else {
            continue;
        };
        for d in b.disks {
            counts.entry(d).or_default().0 += 1;
        }
        let mut any = false;
        for (pos, (x, y)) in b.disks.iter().zip(a.disks.iter()).enumerate() {
            if x != y {
                moved += 1;
                any = true;
                if sample.len() < Plan::SAMPLE {
                    sample.push(Move {
                        pg: pg as u32,
                        pos: pos as u8,
                        from: *x,
                        to: *y,
                    });
                }
            }
        }
        if any {
            touched += 1;
        }
    }
    let optimum = if before.is_some() {
        counts.values().map(|(b, a)| a.saturating_sub(*b)).sum()
    } else {
        0
    };
    let disks = counts
        .iter()
        .map(|(d, (b, a))| DiskDelta {
            disk: *d,
            before: *b,
            after: *a,
        })
        .collect();
    let survival = survival(new, &new_placer, &after);
    let warnings = warnings(new, &survival);
    Ok(Plan {
        from_epoch: old.map(|m| m.epoch).unwrap_or(0),
        to_epoch: new.epoch,
        moved,
        optimum,
        groups_touched: touched,
        disks,
        sample,
        survival,
        warnings,
    })
}
