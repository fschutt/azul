//! What one pass works from, and the survey that finds the groups needing work.
//!
//! A [`View`] is the signed map with the overlay applied: the disks that are out move their
//! positions to the next candidates (the effective placement), the disks that are down or in
//! maintenance are only skipped. Every server computes the same views, so every group has one
//! acting server: the server of its first position whose disk can be reached. Only the acting
//! server repairs a group and reports it, so two servers never rebuild the same shard.
//!
//! The survey compares the digests of a group's holders (its 6 homes, the disks of earlier
//! layouts, the substitutes a writer would have used): when all 6 homes agree and nobody else
//! holds a shard of the group, it is whole and in place, and nothing more is read. Only the
//! groups that differ are listed and healed.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::Arc;

use azlin_proto::pghealth::Priority;
use azlin_proto::placement::liveness::{self, Liveness, OutSet, Subject};
use azlin_proto::placement::{
    map::Disk, ClusterMap, DiskId, DiskState, Placement, Placer, ServerId, PG_COUNT, SHARDS,
};
use azlin_proto::shard::{PgDigest, MAX_DIGESTS};

use super::members::Members;

/// Substitutes a writer may have used per position, listed as holders: the next two candidates.
const SUBSTITUTES: usize = 2;
/// The most holders one group lists.
pub const MAX_HOLDERS: usize = 48;

/// One pass's view of the map.
pub struct View {
    pub map: Arc<ClusterMap>,
    /// This server's id in the map.
    pub me: ServerId,
    /// The effective placement (the map with the overlay's out disks at weight 0).
    pub placer: Placer,
    /// Every group's effective placement, by group number; none where the map cannot place it.
    pub homes: Vec<Option<Placement>>,
    /// Earlier layouts whose disks may still hold a group's shards: the epochs before this one
    /// (until their groups settle) and this map with its draining disks still in.
    pub earlier: Vec<Vec<Option<Placement>>>,
    /// Disks that cannot be read or written now: out, down or in maintenance.
    pub away: BTreeSet<DiskId>,
    /// Disks that do not answer now, or are in maintenance, and that nobody counts out: their server restarts, for
    /// example. What lies on them comes back with them. In the first minutes in which a whole datacenter is dark
    /// its disks are here and not yet in `away`, because the writers do not go around it yet.
    returning: BTreeSet<DiskId>,
    /// Which server each disk is on.
    owner: HashMap<DiskId, ServerId>,
    /// A fingerprint of the epoch, the placements and the away set: when it changes, the work
    /// planned under the old view is stale.
    pub key: [u8; 32],
}

/// Whether `set` has disk `d` of `map`: the disk, its server or its datacenter.
fn within(set: &OutSet, map: &ClusterMap, d: &Disk) -> bool {
    set.disks.contains(&d.id)
        || set.servers.contains(&d.server)
        || map
            .server(d.server)
            .is_some_and(|server| set.dcs.contains(&server.dc))
}

/// The disks that the writers and the repair go around under the overlay `entries` at `now`: what a view has in
/// [`View::away`], without the work of placing every group.
pub fn away_disks(map: &ClusterMap, entries: &[(Subject, Liveness)], now: i64) -> BTreeSet<DiskId> {
    let out = liveness::out_set(map, entries.iter(), now);
    let skip = liveness::skip_set(map, entries.iter(), now);
    let away = map
        .disks
        .iter()
        .filter(|d| d.state == DiskState::Out || within(&out, map, d) || within(&skip, map, d));
    away.map(|d| d.id).collect()
}

/// The groups of a map, placed, by group number.
fn layout(placer: &Placer) -> Vec<Option<Placement>> {
    (0..PG_COUNT).map(|pg| placer.place(pg).ok()).collect()
}

impl View {
    /// The view of `map` for server `me` under the overlay `entries` at `now`; `earlier` are the
    /// maps of the epochs before it whose groups may not have settled; `draining` the disks the
    /// disk monitor advises draining, which count as draining in the map.
    pub fn build(
        map: Arc<ClusterMap>,
        me: ServerId,
        entries: &[(Subject, Liveness)],
        now: azlin_proto::units::UnixSecs<azlin_proto::units::NodeClock>,
        earlier: &[Arc<ClusterMap>],
        draining: &BTreeSet<DiskId>,
    ) -> View {
        let now = now.get();
        let map = if draining.is_empty() {
            map
        } else {
            Arc::new(map.with_draining(draining))
        };
        let out: OutSet = liveness::out_set(&map, entries.iter(), now);
        let skip: OutSet = liveness::skip_set(&map, entries.iter(), now);
        let placer = Placer::with_out(&map, &out);
        let homes = layout(&placer);
        let mut layouts = Vec::new();
        for m in earlier.iter().filter(|m| m.epoch < map.epoch) {
            layouts.push(layout(&Placer::with_out(m, &out)));
        }
        if map.disks.iter().any(|d| d.state == DiskState::Draining) {
            let mut seats = (*map).clone();
            for d in seats.disks.iter_mut() {
                if d.state == DiskState::Draining {
                    d.state = DiskState::In;
                }
            }
            layouts.push(layout(&Placer::with_out(&seats, &out)));
        }
        let owner: HashMap<DiskId, ServerId> = map.disks.iter().map(|d| (d.id, d.server)).collect();
        let mut away = BTreeSet::new();
        let mut returning = BTreeSet::new();
        let silent: Vec<Subject> = entries
            .iter()
            .filter(|(_, live)| *live != Liveness::Up)
            .map(|(subject, _)| *subject)
            .collect();
        for d in &map.disks {
            let server_dc = map.server(d.server).map(|s| s.dc);
            let gone = |set: &OutSet| within(set, &map, d);
            if gone(&out) || d.state == DiskState::Out {
                away.insert(d.id);
                continue;
            }
            if gone(&skip) {
                away.insert(d.id);
            }
            let quiet = silent.iter().any(|subject| match subject {
                Subject::Disk(id) => *id == d.id,
                Subject::Server(id) => *id == d.server,
                Subject::Dc(id) => server_dc == Some(*id),
            });
            if quiet || gone(&skip) {
                returning.insert(d.id);
            }
        }
        let mut h = blake3::Hasher::new();
        h.update(&map.epoch.to_le_bytes());
        for p in &homes {
            match p {
                Some(p) => {
                    for d in p.disks {
                        h.update(&d.to_le_bytes());
                    }
                }
                None => {
                    h.update(&[0xff; 4]);
                }
            }
        }
        for d in &away {
            h.update(&d.to_le_bytes());
        }
        View {
            map,
            me,
            placer,
            homes,
            earlier: layouts,
            away,
            returning,
            owner,
            key: *h.finalize().as_bytes(),
        }
    }

    pub fn epoch(&self) -> u64 {
        self.map.epoch
    }

    /// The server a disk is on.
    pub fn owner(&self, disk: DiskId) -> Option<ServerId> {
        self.owner.get(&disk).copied()
    }

    /// The disk of position `pos` of group `pg`.
    pub fn home(&self, pg: u32, pos: usize) -> Option<DiskId> {
        let p = self.homes.get(pg as usize)?.as_ref()?;
        p.disks.get(pos).copied()
    }

    /// The server that acts for `pg`: the server of its first position whose disk is not away.
    pub fn acting(&self, pg: u32) -> Option<ServerId> {
        let p = self.homes.get(pg as usize)?.as_ref()?;
        let d = p.disks.iter().find(|d| !self.away.contains(d))?;
        self.owner(*d)
    }

    /// The groups this server acts for.
    pub fn acting_pgs(&self) -> Vec<u32> {
        (0..PG_COUNT)
            .filter(|pg| self.acting(*pg) == Some(self.me))
            .collect()
    }

    /// The disks that may hold shards of `pg` and can be reached: its homes, the disks of the
    /// earlier layouts, and the substitutes of each position. The homes come first, by position.
    pub fn holders(&self, pg: u32) -> Vec<DiskId> {
        self.seats(pg, |d| !self.away.contains(&d))
    }

    /// Whether shards of `pg` may lie on a disk that is only away and comes back with them. One example: a server
    /// restarts, and of a chunk written a moment ago it holds three shards.
    pub fn may_come_back(&self, pg: u32) -> bool {
        !self.seats(pg, |d| self.returning.contains(&d)).is_empty()
    }

    /// The disks that may hold shards of `pg`, those of them that `counts` takes.
    fn seats(&self, pg: u32, counts: impl Fn(DiskId) -> bool) -> Vec<DiskId> {
        let mut out: Vec<DiskId> = Vec::new();
        let add = |d: DiskId, out: &mut Vec<DiskId>| {
            if counts(d) && !out.contains(&d) && out.len() < MAX_HOLDERS {
                out.push(d);
            }
        };
        let Some(p) = self.homes.get(pg as usize).and_then(|p| p.as_ref()) else {
            return out;
        };
        for d in p.disks {
            add(d, &mut out);
        }
        for l in &self.earlier {
            if let Some(Some(e)) = l.get(pg as usize) {
                for d in e.disks {
                    add(d, &mut out);
                }
            }
        }
        for pos in 0..SHARDS {
            let c = self
                .placer
                .candidates(pg, p, pos as u8, SUBSTITUTES.saturating_add(1));
            for d in c.into_iter().skip(1) {
                add(d, &mut out);
            }
        }
        out
    }
}

/// One group as the survey found it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GroupState {
    pub pg: u32,
    /// All 6 homes agree and nobody else holds a shard of it.
    pub clean: bool,
    /// Shards of its worst chunk, as far as the digests tell: homes that hold the fullest set,
    /// plus other holders with that same set. Exact once the group has been listed.
    pub estimate: u8,
    pub priority: Priority,
    /// Live shards in the fullest set: the bytes at risk, counted in shards.
    pub shards: u64,
}

/// Surveys the groups `pgs` (the ones this server acts for). A holder whose digests cannot be
/// read counts as holding nothing, so its groups are listed and healed; the errors come back.
pub async fn survey(members: &Members, view: &View, pgs: &[u32]) -> (Vec<GroupState>, Vec<String>) {
    let mut asks: BTreeMap<DiskId, Vec<u32>> = BTreeMap::new();
    let mut holders: Vec<(u32, Vec<DiskId>)> = Vec::with_capacity(pgs.len());
    for &pg in pgs {
        let hs = view.holders(pg);
        for d in &hs {
            asks.entry(*d).or_default().push(pg);
        }
        holders.push((pg, hs));
    }
    let mut digests: HashMap<(DiskId, u32), PgDigest> = HashMap::new();
    let mut errors = Vec::new();
    for (disk, list) in asks {
        for part in list.chunks(MAX_DIGESTS) {
            match members.digests(disk, part.to_vec()).await {
                Ok(ds) => {
                    for (pg, d) in part.iter().zip(ds) {
                        digests.insert((disk, *pg), d);
                    }
                }
                Err(e) => {
                    errors.push(e);
                    break;
                }
            }
        }
    }
    let mut out = Vec::with_capacity(holders.len());
    for (pg, hs) in holders {
        out.push(classify(view, pg, &hs, &digests));
    }
    (out, errors)
}

/// One group's state from its holders' digests.
fn classify(
    view: &View,
    pg: u32,
    holders: &[DiskId],
    digests: &HashMap<(DiskId, u32), PgDigest>,
) -> GroupState {
    let homes: Vec<Option<DiskId>> = (0..SHARDS)
        .map(|p| view.home(pg, p).filter(|d| !view.away.contains(d)))
        .collect();
    let digest_of = |d: DiskId| digests.get(&(d, pg)).copied();
    let best = holders
        .iter()
        .filter_map(|d| digest_of(*d))
        .max_by_key(|d| d.shards)
        .unwrap_or_default();
    let present_homes = homes
        .iter()
        .filter(|h| h.and_then(digest_of) == Some(best))
        .count();
    let others: Vec<DiskId> = holders
        .iter()
        .copied()
        .filter(|d| !homes.contains(&Some(*d)))
        .collect();
    let others_any = others
        .iter()
        .filter(|d| digest_of(**d).is_some_and(|x| x.shards > 0))
        .count();
    let others_full = if best.shards == 0 {
        0
    } else {
        others
            .iter()
            .filter(|d| digest_of(**d) == Some(best))
            .count()
    };
    let clean = (present_homes == SHARDS || best.shards == 0) && others_any == 0;
    let estimate = if best.shards == 0 {
        SHARDS
    } else {
        present_homes.saturating_add(others_full).min(SHARDS)
    };
    // estimate <= 6, so the cast keeps every bit
    let estimate = estimate as u8;
    let priority = if clean || present_homes == SHARDS {
        Priority::Home
    } else {
        Priority::of_shards(estimate)
    };
    GroupState {
        pg,
        clean,
        estimate,
        priority,
        shards: best.shards,
    }
}
