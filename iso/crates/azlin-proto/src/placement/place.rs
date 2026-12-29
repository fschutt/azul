//! The placement function: which 6 disks hold a placement group, one per shard position.
//!
//! First the positions are split over the levels the rule uses whole (datacenters, then the
//! servers of each), by unweighted draws, so a weight change inside a datacenter never moves a
//! position to another one. Below those levels every (position, disk) pair gets one weighted
//! straw2 score, and a greedy pass takes the pairs in score order: a pair is taken when its
//! position is still open, its disk is free, and its server and datacenter are under the rule's
//! limits. One score per pair, rather than one walk per position, matters for the data moved:
//! a disk that joins only takes the pairs it wins, and the positions it frees ripple less far
//! than when each position picks in turn from what the earlier ones left.
//!
//! The limits form nested capacities (a laminar matroid), so the greedy pass always fills all 6
//! positions when the limits leave room for them.
//!
//! A disk that left (`Draining`, `Out`, or out in the liveness overlay) keeps its seat in that
//! pass, so the other positions stay where they are; only its own positions move, each to the
//! first live disk of its candidate order that the others leave room for. When no such disk is
//! left under the rule (a whole server or datacenter is out), the limits are loosened one step
//! at a time, innermost level first ([`Rule::limits`]): with two servers per datacenter a lost
//! server's shards go to the other server of its datacenter; a lost datacenter's go 3 + 3 into
//! the other two.
//!
//! Readers try a position's [`candidates`] in order, writers use [`substitutes`] when a home disk
//! does not answer; both follow the same per-position order, so a reader finds what a writer put
//! on a substitute.

use serde::{Deserialize, Serialize};

use super::draw::{Score, LEVEL_DC, LEVEL_DISK, LEVEL_SERVER};
use super::liveness::OutSet;
use super::map::{ClusterMap, DcId, DiskId, Rule, ServerId, MAX_RELAX};
use super::{PG_COUNT, SHARDS};

/// The disks of one placement group, by shard position, and how far the rule had to be loosened
/// to place it (0: the rule holds as written).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Placement {
    /// The disk of each shard position: position i holds shard i (0-3 data, 4-5 parity).
    pub disks: [DiskId; SHARDS],
    /// The loosening steps of [`Rule::limits`] the placement needed; above 0 it breaks the rule
    /// as written and is reported.
    pub relax: u8,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum PlaceError {
    #[error("only {0} disks take shards; a placement needs {SHARDS} different disks")]
    NotEnoughDisks(usize),
    #[error("placement group {0} is out of range")]
    BadPg(u32),
    #[error("the placement left a position open although the limits had room (a bug)")]
    Unfilled,
}

#[derive(Debug, Clone)]
struct DcIx {
    /// The datacenter's map id (draws and tie-breaks use it).
    id: DcId,
}

#[derive(Debug, Clone)]
struct ServerIx {
    /// The server's map id.
    id: ServerId,
    /// Its datacenter's index in [`Placer`]'s list.
    dc: usize,
}

#[derive(Debug, Clone)]
struct DiskIx {
    /// The disk's map id.
    id: DiskId,
    /// Its server's and datacenter's indexes in [`Placer`]'s lists.
    server: usize,
    dc: usize,
    /// Its seat's weight in the first pass ([`crate::placement::Disk::nominal_weight`]).
    weight: u64,
    /// It takes shards: `In`, weight above 0, not in the out set.
    live: bool,
}

/// One thing a greedy pass can hand positions to: a datacenter, a server or a disk.
#[derive(Debug, Clone, Copy)]
struct Item {
    /// The map id: the draws hash it.
    id: u32,
    /// The draw's weight (1 on a level used whole).
    weight: u64,
    /// How many positions it may take.
    cap: u8,
    /// Its datacenter's index: counts against the datacenter limit.
    dc: usize,
    /// Its server's index, for disks: counts against the server limit.
    server: Option<usize>,
}

/// A map prepared for placing many groups: the indexes, the weights after the out set, and the
/// limits and capacities, which do not depend on the group.
#[derive(Debug, Clone)]
pub struct Placer {
    /// The map's rule.
    rule: Rule,
    /// The datacenters, servers and disks, each sorted by id.
    dcs: Vec<DcIx>,
    servers: Vec<ServerIx>,
    disks: Vec<DiskIx>,
    /// The loosening steps every group of this map needs (the same for all of them), or the
    /// reason no group can be placed.
    relax: Result<u8, PlaceError>,
    /// The datacenter and server limits after `relax`.
    dl: u8,
    sl: u8,
    /// Per datacenter / server: how many positions it can take under the limits, given its disks.
    cap_dc: Vec<u8>,
    cap_srv: Vec<u8>,
}

fn count_at(v: &[u8], i: usize) -> u8 {
    v.get(i).copied().unwrap_or(u8::MAX)
}

fn bump(v: &mut [u8], i: usize) {
    if let Some(c) = v.get_mut(i) {
        *c = c.saturating_add(1);
    }
}

impl Placer {
    pub fn new(map: &ClusterMap) -> Placer {
        Placer::with_out(map, &OutSet::default())
    }

    /// The map with everything in `out` at weight 0: the effective placement while the liveness
    /// overlay counts those disks, servers or datacenters out. When the operator later signs them
    /// out in the map, the placement is the same, so nothing moves twice.
    pub fn with_out(map: &ClusterMap, out: &OutSet) -> Placer {
        let mut dcs: Vec<DcIx> = map.dcs.iter().map(|d| DcIx { id: d.id }).collect();
        dcs.sort_by_key(|d| d.id);
        dcs.dedup_by_key(|d| d.id);
        let dc_ix = |id: DcId| dcs.binary_search_by_key(&id, |d| d.id).ok();
        let mut servers: Vec<ServerIx> = map
            .servers
            .iter()
            .filter_map(|s| dc_ix(s.dc).map(|dc| ServerIx { id: s.id, dc }))
            .collect();
        servers.sort_by_key(|s| s.id);
        servers.dedup_by_key(|s| s.id);
        let mut disks: Vec<DiskIx> = Vec::with_capacity(map.disks.len());
        for k in &map.disks {
            let Ok(si) = servers.binary_search_by_key(&k.server, |s| s.id) else {
                continue;
            };
            let Some(s) = servers.get(si) else { continue };
            let dc_id = dcs.get(s.dc).map(|d| d.id).unwrap_or(0);
            let gone = out.disks.contains(&k.id)
                || out.servers.contains(&s.id)
                || out.dcs.contains(&dc_id);
            let weight = k.nominal_weight();
            disks.push(DiskIx {
                id: k.id,
                server: si,
                dc: s.dc,
                weight,
                live: !gone && k.weight() > 0,
            });
        }
        disks.sort_by_key(|k| k.id);
        disks.dedup_by_key(|k| k.id);
        let mut p = Placer {
            rule: map.rule(),
            dcs,
            servers,
            disks,
            relax: Err(PlaceError::NotEnoughDisks(0)),
            dl: 0,
            sl: 0,
            cap_dc: Vec::new(),
            cap_srv: Vec::new(),
        };
        p.fit();
        p
    }

    /// Finds the fewest loosening steps under which the disks have room for all 6 positions.
    fn fit(&mut self) {
        let live = self.live_disks();
        for relax in 0..=MAX_RELAX {
            let (dl, sl) = self.rule.limits(relax);
            let mut per_srv = vec![0u8; self.servers.len()];
            for k in self.disks.iter().filter(|k| k.weight > 0) {
                bump(&mut per_srv, k.server);
            }
            let cap_srv: Vec<u8> = per_srv.iter().map(|n| (*n).min(sl)).collect();
            let mut per_dc = vec![0u8; self.dcs.len()];
            for (si, s) in self.servers.iter().enumerate() {
                if let Some(c) = per_dc.get_mut(s.dc) {
                    *c = c.saturating_add(count_at(&cap_srv, si).min(SHARDS as u8));
                }
            }
            let cap_dc: Vec<u8> = per_dc.iter().map(|n| (*n).min(dl)).collect();
            let total: usize = cap_dc.iter().map(|c| usize::from(*c)).sum();
            if total >= SHARDS {
                self.relax = Ok(relax);
                self.dl = dl;
                self.sl = sl;
                self.cap_dc = cap_dc;
                self.cap_srv = cap_srv;
                return;
            }
        }
        self.relax = Err(PlaceError::NotEnoughDisks(live));
    }

    /// The loosening steps this map's groups need, or why none can be placed.
    pub fn relax(&self) -> Result<u8, PlaceError> {
        self.relax.clone()
    }

    /// Disks that take shards.
    pub fn live_disks(&self) -> usize {
        self.disks.iter().filter(|k| k.live).count()
    }

    /// The disks of placement group `pg`.
    pub fn place(&self, pg: u32) -> Result<Placement, PlaceError> {
        if pg >= PG_COUNT {
            return Err(PlaceError::BadPg(pg));
        }
        let relax = self.relax.clone()?;
        let positions: Vec<u8> = (0..SHARDS as u8).collect();
        let mut out: [Option<DiskId>; SHARDS] = [None; SHARDS];
        // the groups of positions that share a datacenter (when datacenters are used whole) or
        // all positions together
        let mut groups: Vec<(Vec<u8>, Vec<usize>)> = Vec::new();
        if self.rule.whole_dc {
            let items: Vec<Item> = self
                .dcs
                .iter()
                .enumerate()
                .map(|(i, d)| Item {
                    id: d.id,
                    weight: 1,
                    cap: count_at(&self.cap_dc, i),
                    dc: i,
                    server: None,
                })
                .collect();
            let a = self.greedy(pg, LEVEL_DC, &positions, &items);
            for (i, _) in self.dcs.iter().enumerate() {
                let ps: Vec<u8> = positions
                    .iter()
                    .copied()
                    .filter(|p| {
                        assigned(&a, *p)
                            .and_then(|x| items.get(x))
                            .is_some_and(|it| it.dc == i)
                    })
                    .collect();
                if !ps.is_empty() {
                    groups.push((ps, vec![i]));
                }
            }
        } else {
            groups.push((positions.clone(), (0..self.dcs.len()).collect()));
        }
        for (ps, gdcs) in &groups {
            if self.rule.whole_server {
                let items: Vec<(usize, Item)> = self
                    .servers
                    .iter()
                    .enumerate()
                    .filter(|(_, s)| gdcs.contains(&s.dc))
                    .map(|(si, s)| {
                        let item = Item {
                            id: s.id,
                            weight: 1,
                            cap: count_at(&self.cap_srv, si),
                            dc: s.dc,
                            server: None,
                        };
                        (si, item)
                    })
                    .collect();
                let plain: Vec<Item> = items.iter().map(|(_, it)| *it).collect();
                let b = self.greedy(pg, LEVEL_SERVER, ps, &plain);
                for (x, (si, _)) in items.iter().enumerate() {
                    let qs: Vec<u8> = ps
                        .iter()
                        .copied()
                        .filter(|p| assigned(&b, *p) == Some(x))
                        .collect();
                    if qs.is_empty() {
                        continue;
                    }
                    let disks: Vec<Item> = self
                        .disks
                        .iter()
                        .filter(|k| k.server == *si)
                        .map(disk_item)
                        .collect();
                    let c = self.greedy(pg, LEVEL_DISK, &qs, &disks);
                    fill(&mut out, &c, &disks);
                }
            } else {
                let disks: Vec<Item> = self
                    .disks
                    .iter()
                    .filter(|k| gdcs.contains(&k.dc))
                    .map(disk_item)
                    .collect();
                let c = self.greedy(pg, LEVEL_DISK, ps, &disks);
                fill(&mut out, &c, &disks);
            }
        }
        // the seats of disks that left are filled by substitutes
        let mut cur: [Option<DiskId>; SHARDS] = [None; SHARDS];
        for (slot, got) in cur.iter_mut().zip(out.iter()) {
            let d = got.ok_or(PlaceError::Unfilled)?;
            if self.disk_ix(d).is_some_and(|k| k.live) {
                *slot = Some(d);
            }
        }
        let used = self
            .substitute(pg, &mut cur, relax, &|_| false)
            .ok_or(PlaceError::NotEnoughDisks(self.live_disks()))?;
        let mut disks = [0; SHARDS];
        for (slot, got) in disks.iter_mut().zip(cur.iter()) {
            *slot = got.ok_or(PlaceError::Unfilled)?;
        }
        Ok(Placement {
            disks,
            relax: relax.max(used),
        })
    }

    /// Fills the empty positions of `cur` in position order: each takes the first live disk of
    /// its candidate order that is not dead, not taken, and under the limits given the positions
    /// filled so far, loosening step by step from `relax0`. Returns the most loosening used;
    /// `None` when a position stays empty.
    fn substitute(
        &self,
        pg: u32,
        cur: &mut [Option<DiskId>; SHARDS],
        relax0: u8,
        dead: &dyn Fn(DiskId) -> bool,
    ) -> Option<u8> {
        let mut used = 0u8;
        for pos in 0..SHARDS {
            if cur.get(pos).copied().flatten().is_some() {
                continue;
            }
            let taken: Vec<DiskId> = cur.iter().flatten().copied().collect();
            let (n_srv, n_dc) = self.counts(&taken);
            let order = self.order(pg, pos as u8);
            let mut found = None;
            'relax: for relax in relax0..=MAX_RELAX {
                let (dl, sl) = self.rule.limits(relax);
                for &i in &order {
                    let Some(k) = self.disks.get(i) else { continue };
                    if taken.contains(&k.id) || dead(k.id) {
                        continue;
                    }
                    if count_at(&n_srv, k.server) >= sl || count_at(&n_dc, k.dc) >= dl {
                        continue;
                    }
                    found = Some(k.id);
                    used = used.max(relax);
                    break 'relax;
                }
            }
            let slot = cur.get_mut(pos)?;
            *slot = Some(found?);
        }
        Some(used)
    }

    /// Every group's placement, by group number.
    pub fn all(&self) -> Result<Vec<Placement>, PlaceError> {
        (0..PG_COUNT).map(|pg| self.place(pg)).collect()
    }

    /// The greedy pass over (position, item) pairs in score order. Returns, per position, the
    /// index into `items` it got.
    fn greedy(
        &self,
        pg: u32,
        level: u8,
        positions: &[u8],
        items: &[Item],
    ) -> [Option<usize>; SHARDS] {
        let mut pairs: Vec<(Score, u32, u8, usize)> =
            Vec::with_capacity(positions.len() * items.len());
        for &p in positions {
            for (x, it) in items.iter().enumerate() {
                if it.cap > 0 && it.weight > 0 {
                    pairs.push((Score::of(pg, p, level, it.id, it.weight), it.id, p, x));
                }
            }
        }
        pairs.sort_by(|a, b| a.0.cmp_cost(&b.0).then(a.1.cmp(&b.1)).then(a.2.cmp(&b.2)));
        let mut got: [Option<usize>; SHARDS] = [None; SHARDS];
        let mut n_item = vec![0u8; items.len()];
        let mut n_srv = vec![0u8; self.servers.len()];
        let mut n_dc = vec![0u8; self.dcs.len()];
        for (_, _, p, x) in pairs {
            let Some(slot) = got.get_mut(usize::from(p)) else {
                continue;
            };
            if slot.is_some() {
                continue;
            }
            let Some(it) = items.get(x) else { continue };
            if count_at(&n_item, x) >= it.cap {
                continue;
            }
            if let Some(si) = it.server {
                if count_at(&n_srv, si) >= self.sl {
                    continue;
                }
            }
            if count_at(&n_dc, it.dc) >= self.dl {
                continue;
            }
            *slot = Some(x);
            bump(&mut n_item, x);
            if let Some(si) = it.server {
                bump(&mut n_srv, si);
            }
            bump(&mut n_dc, it.dc);
        }
        got
    }

    /// The order a position tries disks in: its datacenters (when used whole) and servers (when
    /// used whole) by its own unweighted draws, then its weighted disk draws. A placement's disk
    /// for a position is the first disk in this order that the other positions leave room for,
    /// so readers and writers can walk on from it.
    fn order(&self, pg: u32, pos: u8) -> Vec<usize> {
        let rank = |level: u8, ids: Vec<u32>| -> Vec<usize> {
            let mut scored: Vec<(Score, u32, usize)> = ids
                .iter()
                .enumerate()
                .map(|(i, id)| (Score::of(pg, pos, level, *id, 1), *id, i))
                .collect();
            scored.sort_by(|a, b| a.0.cmp_cost(&b.0).then(a.1.cmp(&b.1)));
            let mut rank = vec![0usize; ids.len()];
            for (r, (_, _, i)) in scored.iter().enumerate() {
                if let Some(slot) = rank.get_mut(*i) {
                    *slot = r;
                }
            }
            rank
        };
        let dc_rank = if self.rule.whole_dc {
            rank(LEVEL_DC, self.dcs.iter().map(|d| d.id).collect())
        } else {
            vec![0; self.dcs.len()]
        };
        let srv_rank = if self.rule.whole_server {
            rank(LEVEL_SERVER, self.servers.iter().map(|s| s.id).collect())
        } else {
            vec![0; self.servers.len()]
        };
        let mut ks: Vec<(usize, usize, Score, u32, usize)> = self
            .disks
            .iter()
            .enumerate()
            .filter(|(_, k)| k.live && k.weight > 0)
            .map(|(i, k)| {
                let dr = dc_rank.get(k.dc).copied().unwrap_or(usize::MAX);
                let sr = srv_rank.get(k.server).copied().unwrap_or(usize::MAX);
                (
                    dr,
                    sr,
                    Score::of(pg, pos, LEVEL_DISK, k.id, k.weight),
                    k.id,
                    i,
                )
            })
            .collect();
        ks.sort_by(|a, b| {
            a.0.cmp(&b.0)
                .then(a.1.cmp(&b.1))
                .then(a.2.cmp_cost(&b.2))
                .then(a.3.cmp(&b.3))
        });
        ks.into_iter().map(|t| t.4).collect()
    }

    fn disk_ix(&self, id: DiskId) -> Option<&DiskIx> {
        let i = self.disks.binary_search_by_key(&id, |k| k.id).ok()?;
        self.disks.get(i)
    }

    /// Up to `n` disks for position `pos`, in the order readers try them: the placement's disk
    /// first, then each further disk that the other positions' disks leave room for under the
    /// limits, loosening them step by step when one level runs out (a whole server or
    /// datacenter down). Every live disk the other positions do not use appears eventually.
    pub fn candidates(&self, pg: u32, placement: &Placement, pos: u8, n: usize) -> Vec<DiskId> {
        let Some(&home) = placement.disks.get(usize::from(pos)) else {
            return Vec::new();
        };
        let others: Vec<DiskId> = placement
            .disks
            .iter()
            .enumerate()
            .filter(|(i, _)| *i != usize::from(pos))
            .map(|(_, d)| *d)
            .collect();
        let (n_srv, n_dc) = self.counts(&others);
        let mut out = vec![home];
        let order = self.order(pg, pos);
        for relax in placement.relax..=MAX_RELAX {
            let (dl, sl) = self.rule.limits(relax);
            for &i in &order {
                if out.len() >= n {
                    return out;
                }
                let Some(k) = self.disks.get(i) else { continue };
                if out.contains(&k.id) || others.contains(&k.id) {
                    continue;
                }
                if count_at(&n_srv, k.server) >= sl || count_at(&n_dc, k.dc) >= dl {
                    continue;
                }
                out.push(k.id);
            }
        }
        out.truncate(n);
        out
    }

    /// The disks writers use while some of a placement's disks do not answer: a position whose
    /// disk (or its server or datacenter) is in `dead` gets the first disk of its candidate order
    /// that is not dead and that the live positions and the substitutes chosen so far leave room
    /// for; the others keep their disks. `None` where no disk is left.
    pub fn substitutes(
        &self,
        pg: u32,
        placement: &Placement,
        dead: &OutSet,
    ) -> [Option<DiskId>; SHARDS] {
        self.substituted(pg, placement, dead).0
    }

    /// [`Placer::substitutes`], and the loosening they needed: the most any substitute took, the
    /// placement's own when none did (one datacenter of three gone, its two shards go to the
    /// other two at three each).
    pub fn substituted(
        &self,
        pg: u32,
        placement: &Placement,
        dead: &OutSet,
    ) -> ([Option<DiskId>; SHARDS], u8) {
        self.substituted_given(pg, placement, dead, &[])
    }

    /// [`Placer::substitutes`] for positions that choose one after the other: a chunk's six
    /// positions are written at once and each chooses when its own disk fails, so one computes
    /// its disk while another has taken its own already. `chosen` are the (position, disk) pairs
    /// the other positions took. A chosen disk stands where it was taken: it is that position's
    /// disk (no other position is given it) and the server and datacenter limits count it, as
    /// they count a live home. Left to the dead set instead, it is a disk nobody may take that
    /// no limit counts, and the positions that go around a skipped datacenter or two dead disks
    /// end on one server or over-fill a datacenter (X-DELTA-TESTFIX-2). A chosen disk that is
    /// dead now (its position found it dead and chooses again) is no occupant, nor is the pair
    /// of a position whose own home answers.
    pub fn substitutes_given(
        &self,
        pg: u32,
        placement: &Placement,
        dead: &OutSet,
        chosen: &[(u8, DiskId)],
    ) -> [Option<DiskId>; SHARDS] {
        self.substituted_given(pg, placement, dead, chosen).0
    }

    /// [`Placer::substituted`] with the disks the other positions took ([`Placer::substitutes_given`]):
    /// the loosening is that of the substitutes this computes, not of the chosen ones.
    pub fn substituted_given(
        &self,
        pg: u32,
        placement: &Placement,
        dead: &OutSet,
        chosen: &[(u8, DiskId)],
    ) -> ([Option<DiskId>; SHARDS], u8) {
        let is_dead = |id: DiskId| -> bool {
            match self.disk_ix(id) {
                Some(k) => {
                    let srv = self.servers.get(k.server).map(|s| s.id);
                    let dc = self.dcs.get(k.dc).map(|d| d.id);
                    dead.disks.contains(&id)
                        || srv.is_some_and(|s| dead.servers.contains(&s))
                        || dc.is_some_and(|d| dead.dcs.contains(&d))
                        || !k.live
                }
                None => true,
            }
        };
        let mut cur: [Option<DiskId>; SHARDS] = [None; SHARDS];
        for (slot, d) in cur.iter_mut().zip(placement.disks.iter()) {
            if !is_dead(*d) {
                *slot = Some(*d);
            }
        }
        // what the positions that chose before took stands where it was taken
        for &(pos, disk) in chosen {
            let held = cur.contains(&Some(disk));
            if let Some(slot) = cur.get_mut(usize::from(pos)) {
                if slot.is_none() && !held && !is_dead(disk) {
                    *slot = Some(disk);
                }
            }
        }
        // a position that finds no disk stays None; the others are still filled
        let mut relax = placement.relax;
        for pos in 0..SHARDS {
            if cur.get(pos).copied().flatten().is_some() {
                continue;
            }
            let mut one = cur;
            if let Some(used) = self.substitute_one(pg, &mut one, pos, placement.relax, &is_dead) {
                cur = one;
                relax = relax.max(used);
            }
        }
        (cur, relax)
    }

    /// [`Placer::substitute`] for one position: the loosening it took, None when no disk is
    /// left for it.
    fn substitute_one(
        &self,
        pg: u32,
        cur: &mut [Option<DiskId>; SHARDS],
        pos: usize,
        relax0: u8,
        dead: &dyn Fn(DiskId) -> bool,
    ) -> Option<u8> {
        let taken: Vec<DiskId> = cur.iter().flatten().copied().collect();
        let (n_srv, n_dc) = self.counts(&taken);
        for relax in relax0..=MAX_RELAX {
            let (dl, sl) = self.rule.limits(relax);
            for &i in &self.order(pg, pos as u8) {
                let Some(k) = self.disks.get(i) else { continue };
                if taken.contains(&k.id) || dead(k.id) {
                    continue;
                }
                if count_at(&n_srv, k.server) >= sl || count_at(&n_dc, k.dc) >= dl {
                    continue;
                }
                if let Some(slot) = cur.get_mut(pos) {
                    *slot = Some(k.id);
                    return Some(relax);
                }
            }
        }
        None
    }

    /// Shards per server and per datacenter index of a set of disks.
    fn counts(&self, disks: &[DiskId]) -> (Vec<u8>, Vec<u8>) {
        let mut n_srv = vec![0u8; self.servers.len()];
        let mut n_dc = vec![0u8; self.dcs.len()];
        for d in disks {
            if let Some(k) = self.disk_ix(*d) {
                bump(&mut n_srv, k.server);
                bump(&mut n_dc, k.dc);
            }
        }
        (n_srv, n_dc)
    }

    /// The most shards of this placement on one disk, one server and one datacenter.
    pub fn spread(&self, placement: &Placement) -> (u8, u8, u8) {
        let (n_srv, n_dc) = self.counts(&placement.disks);
        let mut ds = placement.disks.to_vec();
        ds.sort_unstable();
        let mut per_disk = 0u8;
        let mut run = 0u8;
        let mut last = None;
        for d in ds {
            run = if last == Some(d) {
                run.saturating_add(1)
            } else {
                1
            };
            last = Some(d);
            per_disk = per_disk.max(run);
        }
        let max = |v: &[u8]| v.iter().copied().max().unwrap_or(0);
        (per_disk, max(&n_srv), max(&n_dc))
    }

    /// Whether a placement keeps the rule as written: every disk live and distinct, no server
    /// and no datacenter over its limit. A loosened placement fails this (on purpose: it is
    /// reported).
    pub fn keeps_rule(&self, placement: &Placement) -> bool {
        let all_live = placement
            .disks
            .iter()
            .all(|d| self.disk_ix(*d).is_some_and(|k| k.live));
        let (disk, srv, dc) = self.spread(placement);
        all_live && disk <= 1 && srv <= self.rule.max_per_server && dc <= self.rule.max_per_dc
    }

    /// The server and datacenter id of a disk.
    pub fn location(&self, disk: DiskId) -> Option<(ServerId, DcId)> {
        let k = self.disk_ix(disk)?;
        let s = self.servers.get(k.server)?;
        let d = self.dcs.get(k.dc)?;
        Some((s.id, d.id))
    }
}

fn disk_item(k: &DiskIx) -> Item {
    Item {
        id: k.id,
        weight: k.weight,
        cap: 1,
        dc: k.dc,
        server: Some(k.server),
    }
}

fn assigned(a: &[Option<usize>; SHARDS], pos: u8) -> Option<usize> {
    a.get(usize::from(pos)).copied().flatten()
}

fn fill(out: &mut [Option<DiskId>; SHARDS], got: &[Option<usize>; SHARDS], items: &[Item]) {
    for (slot, g) in out.iter_mut().zip(got.iter()) {
        if let Some(it) = g.and_then(|x| items.get(x)) {
            *slot = Some(it.id);
        }
    }
}

/// The disks of placement group `pg` under `map` (see [`Placer`] to place many groups).
pub fn place(map: &ClusterMap, pg: u32) -> Result<Placement, PlaceError> {
    Placer::new(map).place(pg)
}

/// Up to `n` disks for one position, in the order readers try them ([`Placer::candidates`]).
pub fn candidates(
    map: &ClusterMap,
    pg: u32,
    placement: &Placement,
    pos: u8,
    n: usize,
) -> Vec<DiskId> {
    Placer::new(map).candidates(pg, placement, pos, n)
}

/// The disks writers use while the ones in `dead` do not answer ([`Placer::substitutes`]).
pub fn substitutes(
    map: &ClusterMap,
    pg: u32,
    placement: &Placement,
    dead: &OutSet,
) -> [Option<DiskId>; SHARDS] {
    Placer::new(map).substitutes(pg, placement, dead)
}
