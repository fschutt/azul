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
use azlin_proto::placement::liveness::{self, Liveness, OutSet, Subject, SERVER_OUT_SECS};
use azlin_proto::placement::{
    map::Disk, ClusterMap, DiskId, DiskState, Placement, Placer, ServerId, PG_COUNT, SHARDS,
};
use azlin_proto::shard::{PgDigest, MAX_DIGESTS};
use azlin_proto::units::{NodeClock, UnixSecs};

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
    /// Disks that do not answer now, or are in maintenance, and that did not report an error: their server restarts,
    /// or has no power. What lies on them comes back with them. In the first minutes in which a whole datacenter is
    /// dark its disks are here and not yet in `away`, because the writers do not go around it yet.
    quiet: BTreeMap<DiskId, Quiet>,
    /// `homes` and `earlier` as they are when nobody is counted out: the seats that the quiet disks had. `None`: they
    /// are the same.
    seats: Option<Vec<Vec<Option<Placement>>>>,
    /// Which server each disk is on.
    owner: HashMap<DiskId, ServerId>,
    /// A fingerprint of the epoch, the placements and the away set: when it changes, the work
    /// planned under the old view is stale.
    pub key: [u8; 32],
}

/// Since when a disk is quiet.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Quiet {
    /// By the clock of the leader that wrote it down.
    Since(UnixSecs<NodeClock>),
    /// It is in maintenance, and nobody wrote down when that began. It ends at a time that is known.
    Planned,
}

impl Quiet {
    fn of(live: Liveness, now: UnixSecs<NodeClock>) -> Option<Quiet> {
        match live {
            Liveness::Up => None,
            Liveness::Down { since, .. } => Some(Quiet::Since(UnixSecs::new(since))),
            Liveness::Maintenance { until } if now.get() < until => Some(Quiet::Planned),
            // the work should be over, and the disk is still not there
            Liveness::Maintenance { until } => Some(Quiet::Since(UnixSecs::new(until))),
        }
    }

    /// Of two reasons the one that began first, as far as that is known.
    fn first(self, other: Quiet) -> Quiet {
        match (self, other) {
            (Quiet::Since(a), Quiet::Since(b)) => Quiet::Since(a.min(b)),
            (Quiet::Since(at), Quiet::Planned) | (Quiet::Planned, Quiet::Since(at)) => {
                Quiet::Since(at)
            }
            (Quiet::Planned, Quiet::Planned) => Quiet::Planned,
        }
    }
}

/// Whether a shard that nobody has now can still lie on a disk that is only quiet.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Behind {
    /// Its disks answer and do not have it, or are broken, or were quiet already when the chunk was written.
    Nobody,
    /// Its disk is quiet for less than [`liveness::SERVER_OUT_SECS`].
    Quiet,
    /// Its disk is quiet for longer than a server needs to start again. Somebody has to look.
    LongQuiet,
}

impl Behind {
    /// The best that one of these quiet disks lets us hope for.
    fn one_of<'a>(
        quiet: impl Iterator<Item = &'a Quiet>,
        written_at: UnixSecs<NodeClock>,
        now: UnixSecs<NodeClock>,
    ) -> Behind {
        let mut found = Behind::Nobody;
        for quiet in quiet {
            match quiet {
                Quiet::Planned => return Behind::Quiet,
                Quiet::Since(at) if *at < written_at => {}
                Quiet::Since(at) if now.minus(SERVER_OUT_SECS) < *at => {
                    return Behind::Quiet;
                }
                Quiet::Since(_) => found = Behind::LongQuiet,
            }
        }
        found
    }
}

/// What it means when a disk gives no answer about a chunk that is short of shards.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Owes {
    /// It serves, so nobody can say that the chunk is lost.
    AnAnswer,
    /// The operator took it out of the map, or it has never had data. If it is in its server it may have something, but
    /// nobody waits for it.
    Nothing,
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
pub fn away_disks(
    map: &ClusterMap,
    entries: &[(Subject, Liveness)],
    now: UnixSecs<NodeClock>,
) -> BTreeSet<DiskId> {
    let out = liveness::out_set(map, entries.iter(), now.get());
    let skip = liveness::skip_set(map, entries.iter(), now.get());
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

/// The layouts before the one of `map`: those of the maps in `earlier`, and that of `map` with its draining disks
/// still in. The disks in `out` have no seat in them.
fn older(
    map: &ClusterMap,
    earlier: &[Arc<ClusterMap>],
    out: &OutSet,
) -> Vec<Vec<Option<Placement>>> {
    let mut layouts = Vec::new();
    for m in earlier.iter().filter(|m| m.epoch < map.epoch) {
        layouts.push(layout(&Placer::with_out(m, out)));
    }
    if map.disks.iter().any(|d| d.state == DiskState::Draining) {
        let mut seats = map.clone();
        for d in seats.disks.iter_mut() {
            if d.state == DiskState::Draining {
                d.state = DiskState::In;
            }
        }
        layouts.push(layout(&Placer::with_out(&seats, out)));
    }
    layouts
}

impl View {
    /// The view of `map` for server `me` under the overlay `entries` at `now`; `earlier` are the
    /// maps of the epochs before it whose groups may not have settled; `draining` the disks the
    /// disk monitor advises draining, which count as draining in the map.
    pub fn build(
        map: Arc<ClusterMap>,
        me: ServerId,
        entries: &[(Subject, Liveness)],
        now: UnixSecs<NodeClock>,
        earlier: &[Arc<ClusterMap>],
        draining: &BTreeSet<DiskId>,
    ) -> View {
        let map = if draining.is_empty() {
            map
        } else {
            Arc::new(map.with_draining(draining))
        };
        let out: OutSet = liveness::out_set(&map, entries.iter(), now.get());
        let skip: OutSet = liveness::skip_set(&map, entries.iter(), now.get());
        let placer = Placer::with_out(&map, &out);
        let homes = layout(&placer);
        let layouts = older(&map, earlier, &out);
        let owner: HashMap<DiskId, ServerId> = map.disks.iter().map(|d| (d.id, d.server)).collect();
        let mut away = BTreeSet::new();
        let mut quiet = BTreeMap::new();
        for d in &map.disks {
            let server_dc = map.server(d.server).map(|s| s.dc);
            let gone = |set: &OutSet| within(set, &map, d);
            if gone(&out) || gone(&skip) || d.state == DiskState::Out {
                away.insert(d.id);
            }
            let its = |subject: &Subject| match subject {
                Subject::Disk(id) => *id == d.id,
                Subject::Server(id) => *id == d.server,
                Subject::Dc(id) => server_dc == Some(*id),
            };
            // what lies on a broken disk does not come back when its server does
            let broken = entries.iter().any(|(subject, live)| {
                *subject == Subject::Disk(d.id)
                    && matches!(
                        live,
                        Liveness::Down {
                            io_errors: true,
                            ..
                        }
                    )
            });
            if broken || d.state == DiskState::Out {
                continue;
            }
            let reasons = entries.iter().filter(|(subject, _)| its(subject));
            let reasons = reasons.filter_map(|(_, live)| Quiet::of(*live, now));
            if let Some(since) = reasons.reduce(Quiet::first) {
                quiet.insert(d.id, since);
            }
        }
        let seats = (!out.is_empty() && !quiet.is_empty()).then(|| {
            let nobody = OutSet::default();
            let mut seats = vec![layout(&Placer::new(&map))];
            seats.extend(older(&map, earlier, &nobody));
            seats
        });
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
            quiet,
            seats,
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

    /// Whether shard `pos` of a chunk of `pg`, which no disk that answers has, may lie on a quiet one. `written_at`
    /// is when the chunk was written: the writers went around every disk that was quiet by then. One example: a
    /// server is dead for a day. A chunk of last week has two shards there, a chunk of this morning has none.
    ///
    /// Only the disk where the map wants the shard counts, now or under an earlier map. A substitute may have it
    /// too, and with that guess a chunk would count as "comes back" that nobody has any more.
    pub fn behind(
        &self,
        pg: u32,
        pos: usize,
        written_at: UnixSecs<NodeClock>,
        now: UnixSecs<NodeClock>,
    ) -> Behind {
        let layouts: Vec<&Vec<Option<Placement>>> = match &self.seats {
            Some(seats) => seats.iter().collect(),
            None => std::iter::once(&self.homes).chain(&self.earlier).collect(),
        };
        let seats = layouts.into_iter().filter_map(|layout| {
            let placed = layout.get(pg as usize)?.as_ref()?;
            self.quiet.get(placed.disks.get(pos)?)
        });
        Behind::one_of(seats, written_at, now)
    }

    /// Whether any disk that cannot be asked now may have a shard of a chunk that was written at `written_at`. Not only
    /// the homes: a writer that found no room, or a substitute of a substitute, may have put one anywhere.
    pub fn behind_anybody(
        &self,
        written_at: UnixSecs<NodeClock>,
        now: UnixSecs<NodeClock>,
    ) -> Behind {
        Behind::one_of(self.quiet.values(), written_at, now)
    }

    /// Every disk of the map that is not in `asked`, for the question about a chunk that those have too little of.
    pub fn others(&self, asked: &[DiskId]) -> Vec<(DiskId, Owes)> {
        let quiet: BTreeSet<ServerId> = self.quiet.keys().filter_map(|d| self.owner(*d)).collect();
        let others = self.map.disks.iter().filter(|d| !asked.contains(&d.id));
        others
            .filter_map(|d| match d.state {
                DiskState::New | DiskState::BurnIn | DiskState::Out => {
                    (!quiet.contains(&d.server)).then_some((d.id, Owes::Nothing))
                }
                DiskState::In | DiskState::Draining if self.away.contains(&d.id) => None,
                DiskState::In | DiskState::Draining => Some((d.id, Owes::AnAnswer)),
            })
            .collect()
    }

    /// The disks that may hold shards of `pg` and can be reached: its homes, the disks of the
    /// earlier layouts, and the substitutes of each position. The homes come first, by position.
    pub fn holders(&self, pg: u32) -> Vec<DiskId> {
        let mut out: Vec<DiskId> = Vec::new();
        let add = |d: DiskId, out: &mut Vec<DiskId>| {
            if !self.away.contains(&d) && !out.contains(&d) && out.len() < MAX_HOLDERS {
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
