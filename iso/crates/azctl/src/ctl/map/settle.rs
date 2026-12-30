//! `azctl map settle`: two signed maps have one number, and the root key says which one counts.
//!
//! It happens when two operators publish at the same time from two copies of the database, or when somebody has the map key who should
//! not. No server can tell which map is right ([`azlin_proto::placement::sign::Dispute`]). So each keeps the one it has, saves nothing
//! new and deletes nothing, and azctl changes nothing on the map.
//!
//! The person names the map that counts by its hash. Example: 2 and 2' are there, and 3' was built on 2'. With `--counts` and the hash
//! of 2 this publishes map 4 with what 2 says, and the root key signs beside it "2 is <hash of 2>". Every server takes it, also one that
//! holds 3'. A map that is built on the one that counts does not count by itself: the person names the newest one that is right.
//!
//! The new map has a number above every one that a server or this computer holds: a server never takes a lower one than its own. A disk
//! that was in use on a side that is given up stays listed, because there may be files on it. When files could become unreadable all the
//! same, the command refuses until the person says `--lose-files`. Example: two servers joined on the side that is given up.
//!
//! A server may know of a second map that this computer never saw. So the root key names the whole history that counts, as far back as
//! this computer has it, and `--counts` with the newest map works although no dispute is known here.
//!
//! The map key has signed both maps. If nobody can say how that came about, somebody else has the key. So the command offers to replace it
//! in the same step. The root key's word is good without that.

use std::collections::{BTreeMap, BTreeSet};

use azlin_proto::placement::map::{ClusterMap, Disk, DiskState, Server, ServerState};
use azlin_proto::placement::names::MapHash;
use azlin_proto::placement::sign::{self, Dispute, MapKey, MapMemory, MapRow, MapTrust, RootKey};
use azlin_proto::placement::{DiskId, PlaceError, Placer, PARITY_SHARDS, PG_COUNT, SHARDS};
use azlin_proto::time::rfc3339;
use azlin_proto::units::{Secs, UnixSecs};
use serde_json::json;

use azinit::util::now;

use super::super::config::confirm;
use super::super::control::Ctl;
use super::super::env::Env;
use super::super::out::{self, Action};
use super::super::target::{Target, TargetKind, Targets};
use super::changes::changes;
use super::keys::{self, key_rotate_with, own_card_checked, own_trust, signing_key, OldKey, Root};
use super::rotate::{rotate, NotSignedHere};
use super::{
    held, kept_record, newest_kept, publish_keeping, rows, seal_keys_first, settle_receipts,
    LOST_AT_MOST,
};

/// So many of the newest maps are looked at. A dispute is noticed within minutes, and an operator signs a few maps in a week.
const LOOK_BACK: u16 = 64;

/// This computer's clock may differ from the database's by so much before the person hears of it. The date of the new map comes from
/// it, and when that one lies ahead, files stay in the trash for so much longer.
const CLOCK_MAY_DIFFER: Secs = Secs::mins(2);

/// What the person has said already.
#[derive(Debug, Clone, Copy, Default)]
pub struct Answers<'a> {
    /// The beginning of the hash of the map that counts.
    pub counts: Option<&'a str>,
    /// Replace the map key as well.
    pub new_key: bool,
    /// Go on although files that were saved on a side that is given up can become unreadable.
    pub lose_files: bool,
    pub yes: bool,
    pub dry_run: bool,
}

/// A signed map of the cluster that this computer can read.
#[derive(Debug, Clone)]
struct Known {
    row: MapRow,
    map: ClusterMap,
    hash: MapHash,
    /// The database has its row. Otherwise it is only a copy on this computer, and no server may ever have seen it.
    published: bool,
}

impl Known {
    /// None when the row is not signed by a key that the root key vouches for. The end of a key does not count: the map may have been
    /// signed before it.
    fn of(trust: &MapTrust, cluster: &str, row: MapRow, published: bool) -> Option<Known> {
        if row.cluster != cluster {
            return None;
        }
        let map = sign::verify_taken(trust, &row).ok()?;
        let hash = row.hash_of_body();
        Some(Known {
            row,
            map,
            hash,
            published,
        })
    }

    fn memory(&self) -> MapMemory {
        MapMemory::of(&self.row, &self.map)
    }

    /// `number 2, 3fa94c0d17be`
    fn name(&self) -> String {
        name(self.map.epoch, &self.hash)
    }
}

fn name(epoch: u64, hash: &MapHash) -> String {
    format!("number {epoch}, {}", short(hash))
}

fn short(hash: &MapHash) -> String {
    hash.to_string().chars().take(12).collect()
}

/// What this computer finds about the maps of a cluster.
struct Found {
    known: Vec<Known>,
    /// What it remembers of the newest map it took.
    held: Option<MapMemory>,
    /// Every number that a row of the database has, also of a row that does not count.
    used: BTreeSet<u64>,
}

impl Found {
    async fn read(ctl: &Ctl, env: &str, cluster: &str, trust: &MapTrust) -> anyhow::Result<Found> {
        let page = rows::newest(ctl, cluster).await?;
        // a row that is no map hides none of them, and its number is not free
        let may_be = |row: &MapRow| sign::verify_taken(trust, row).map(|_| ());
        let listed = rows::down(ctl, cluster, page, usize::from(LOOK_BACK), may_be).await?;
        let rows = listed.rows;
        let used: BTreeSet<u64> = rows.iter().map(|row| row.epoch).collect();
        let held = ctl.seen.read(|seen| seen.maps().remove(cluster))?;
        let mut known: Vec<Known> = Vec::new();
        let copies = kept_rows(env, cluster, held.as_ref())?;
        let rows = rows.into_iter().map(|row| (row, true));
        let copies = copies.into_iter().map(|row| (row, false));
        for (row, published) in rows.chain(copies) {
            if let Some(map) = Known::of(trust, cluster, row, published) {
                if !known.iter().any(|k| k.hash == map.hash) {
                    known.push(map);
                }
            }
        }
        // a map above one that a newer key has signed: no server takes it, so it is no side of a dispute
        let left_behind = |map: &Known| {
            let newer = |k: &Known| k.map.epoch < map.map.epoch && k.row.key_gen > map.row.key_gen;
            known.iter().any(newer)
        };
        let mut known: Vec<Known> = known
            .iter()
            .filter(|map| !left_behind(map))
            .cloned()
            .collect();
        known.sort_by_key(|map| (map.map.epoch, map.hash));
        Ok(Found { known, held, used })
    }

    /// The highest number that this computer knows of.
    fn highest(&self) -> u64 {
        let known = self.known.iter().map(|map| map.map.epoch);
        let held = self.held.iter().flat_map(|held| {
            let disputed = held.dispute.as_ref().map(|dispute| dispute.epoch);
            [Some(held.epoch), disputed].into_iter().flatten()
        });
        known.chain(held).max().unwrap_or(0)
    }

    /// The first number that two maps have, and every map from there on, by its number. When no number has two, only the newest map.
    /// None when this computer knows no map at all.
    ///
    /// Below a map that settled a dispute there is nothing left to say, but only when that map is published. A run of this command that
    /// was cut off before that leaves a copy here, and no server has it.
    fn sides(&self) -> Option<Sides> {
        let settles = |map: &&Known| map.memory().settles;
        let published = self.known.iter().filter(|map| map.published);
        let settled = published.filter(settles).map(|map| map.map.epoch);
        let settled = settled.max().unwrap_or(0);

        let mut maps: BTreeMap<u64, BTreeSet<MapHash>> = BTreeMap::new();
        let mut add = |epoch: u64, hash: MapHash| {
            maps.entry(epoch).or_default().insert(hash);
        };
        for map in &self.known {
            add(map.map.epoch, map.hash);
            // the map below may be nowhere, and this one names it
            if map.map.epoch > 1 && !settles(&map) {
                add(map.map.epoch.saturating_sub(1), map.map.prev);
            }
        }
        if let Some(held) = &self.held {
            add(held.epoch, held.hash);
            for dispute in &held.dispute {
                for hash in &dispute.hashes {
                    add(dispute.epoch, *hash);
                }
            }
        }
        let mut maps = maps.split_off(&settled);
        let mut several = maps.iter().filter(|(_, hashes)| hashes.len() > 1);
        let disputed = several.next().map(|(epoch, _)| *epoch);
        let first = disputed.or_else(|| maps.keys().next_back().copied())?;
        Some(Sides {
            disputed,
            maps: maps.split_off(&first),
        })
    }

    /// The map that `map` is built on. For one that settled a dispute it may lie several numbers below.
    fn below(&self, map: &Known) -> Option<(u64, MapHash)> {
        let below = map.map.epoch.checked_sub(1).filter(|epoch| *epoch > 0)?;
        if !map.memory().settles {
            return Some((below, map.map.prev));
        }
        let is_prev = |k: &&Known| k.hash == map.map.prev && k.map.epoch <= below;
        let prev = self.known.iter().find(is_prev)?;
        Some((prev.map.epoch, prev.hash))
    }

    fn map(&self, epoch: u64, hash: &MapHash) -> Option<&Known> {
        let same = |map: &&Known| map.map.epoch == epoch && map.hash == *hash;
        self.known.iter().find(same)
    }

    /// The map in the words of the plan: who signed it when, and what it changes.
    fn describe(&self, epoch: u64, hash: &MapHash) -> Vec<String> {
        let Some(map) = self.map(epoch, hash) else {
            return vec![format!(
                "{}: this computer has no copy of it",
                name(epoch, hash)
            )];
        };
        let below = self
            .below(map)
            .and_then(|(epoch, hash)| self.map(epoch, &hash));
        let what = match below {
            Some(below) => format!("it changes this on {}", name(below.map.epoch, &below.hash)),
            None => "this is all that is in it".to_string(),
        };
        let heading = format!(
            "{}, signed {} by map key g{}; {what}:",
            map.name(),
            rfc3339(map.map.created_at),
            map.row.key_gen
        );
        let changes = changes(below.map(|below| &below.map), &map.map);
        let changes = changes.iter().map(|change| format!("  {change}"));
        std::iter::once(heading).chain(changes).collect()
    }
}

/// The copies on this computer, the newest first. None for the local cluster, whose database is made anew all the time.
fn kept_rows(env: &str, cluster: &str, held: Option<&MapMemory>) -> anyhow::Result<Vec<MapRow>> {
    if Env::of(env).is_dev() {
        return Ok(Vec::new());
    }
    let newest = newest_kept(env, cluster)?.max(held.map(|held| held.epoch));
    let newest = newest.unwrap_or(0);
    let from = newest.saturating_sub(u64::from(LOOK_BACK)).max(1);
    Ok((from..=newest)
        .rev()
        .filter_map(|epoch| kept_record(env, cluster, epoch))
        .collect())
}

/// The maps of a dispute.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Sides {
    /// The lowest number that two maps have. None: this computer knows of no such number, but a server may.
    disputed: Option<u64>,
    /// The maps from there on; without a dispute only the newest one.
    maps: BTreeMap<u64, BTreeSet<MapHash>>,
}

impl Sides {
    fn all(&self) -> Vec<(u64, MapHash)> {
        let mut all = Vec::new();
        for (epoch, hashes) in &self.maps {
            all.extend(hashes.iter().map(|hash| (*epoch, *hash)));
        }
        all
    }

    /// The map whose hash begins with `counts`.
    fn chosen<'a>(&self, found: &'a Found, counts: &str) -> anyhow::Result<&'a Known> {
        let wanted = counts.trim().to_ascii_lowercase();
        let fits = |(_, hash): &(u64, MapHash)| {
            !wanted.is_empty() && hash.to_string().starts_with(&wanted)
        };
        let fitting: Vec<(u64, MapHash)> = self.all().into_iter().filter(fits).collect();
        match fitting.as_slice() {
            [(epoch, hash)] => found.map(*epoch, hash).ok_or_else(|| {
                out::err(
                    out::REFUSED,
                    format!(
                        "this computer has no copy of the map {}: run the command on the computer that signed it",
                        name(*epoch, hash)
                    ),
                )
            }),
            [] => Err(out::err(
                out::REFUSED,
                format!(
                    "no map that can count has a hash that begins with {counts:?}. There are:\n{}",
                    self.list(found)
                ),
            )),
            _ => Err(out::err(
                out::REFUSED,
                format!(
                    "more than one hash begins with {counts:?}: write more of it\n{}",
                    self.list(found)
                ),
            )),
        }
    }

    fn list(&self, found: &Found) -> String {
        let lines = self
            .all()
            .into_iter()
            .flat_map(|(epoch, hash)| found.describe(epoch, &hash));
        lines.collect::<Vec<_>>().join("\n")
    }

    /// The history that leads to `newest`: what the root key signs. It goes back as far as this computer has the maps, and at least to the
    /// first disputed number, because a server may know of a dispute further below.
    fn history(&self, found: &Found, newest: &Known) -> anyhow::Result<BTreeMap<u64, MapHash>> {
        let mut counts = BTreeMap::from([(newest.map.epoch, newest.hash)]);
        let mut at = newest;
        loop {
            let below = found.below(at);
            // the last one is only named, so its hash is enough
            counts.extend(below);
            let lowest = counts.keys().next().copied().unwrap_or(0);
            match below.and_then(|(epoch, hash)| found.map(epoch, &hash)) {
                Some(map) => at = map,
                None if self.disputed.is_none_or(|first| lowest <= first) => return Ok(counts),
                None => {
                    return Err(out::err(
                        out::REFUSED,
                        format!(
                            "{} is built on the map {}, and this computer has no copy of that one: run the command on the computer that signed it",
                            at.name(),
                            short(&at.map.prev)
                        ),
                    ))
                }
            }
        }
    }

    /// The maps that do not count when `counts` do.
    fn given_up(&self, counts: &BTreeMap<u64, MapHash>) -> Vec<(u64, MapHash)> {
        let lost = |(epoch, hash): &(u64, MapHash)| counts.get(epoch) != Some(hash);
        self.all().into_iter().filter(lost).collect()
    }

    /// The dispute as a server remembers it.
    fn as_seen(&self, since: UnixSecs) -> Option<Dispute> {
        let epoch = self.disputed?;
        Some(Dispute {
            epoch,
            since: since.get(),
            hashes: self.maps.get(&epoch)?.clone(),
        })
    }
}

/// The next map on top of the one that counts, and a line for each thing that comes over from a side that is given up.
fn next_map(
    counting: &Known,
    given_up: &[&Known],
    epoch: u64,
    now: UnixSecs,
) -> (ClusterMap, Vec<String>) {
    let mut next = counting.map.successor(now.get());
    next.epoch = epoch;
    let mut lines = Vec::new();
    // the newest one first: it says last what became of a disk
    for lost in given_up.iter().rev() {
        // the servers of that side may have written files in the newer formats
        next.cluster_version = next.cluster_version.max(lost.map.cluster_version);
        for disk in lost.map.disks.iter().filter(|disk| in_use(disk.state)) {
            lines.extend(bring_over(&mut next, &lost.map, disk));
        }
    }
    settle_receipts(&mut next);
    (next, lines)
}

/// Whether a disk in this state holds pieces, or did.
const fn in_use(state: DiskState) -> bool {
    match state {
        DiskState::New | DiskState::BurnIn => false,
        DiskState::In | DiskState::Draining | DiskState::Out => true,
    }
}

/// Keeps `disk` of the map `lost` in the list of `next`. It stays in use when it is still in a server of the cluster; otherwise it is
/// listed as out. A server that holds `lost` takes no map in which the disk is missing, or in which it would be written from the
/// beginning.
///
/// Both sides may have given the same number to two disks. The one of the side that counts keeps it then. A new number for the other
/// one would not help: its pieces are looked for under the old one.
fn bring_over(next: &mut ClusterMap, lost: &ClusterMap, disk: &Disk) -> Option<String> {
    let was = lost.server(disk.server)?;
    let home = home_of(next, lost, was);
    let now = next.disk(disk.id).cloned();
    let same = now
        .as_ref()
        .is_none_or(|now| same_disk(next, now, was, disk));
    if now.as_ref().is_some_and(|now| in_use(now.state)) {
        return (!same).then(|| {
            format!(
                "disk {} is another one on the side that is given up, in server {}: that one is not used any more",
                disk.id, was.name
            )
        });
    }
    let member = next.server(home).is_some_and(|now| is_member(now, was));
    let tag_is_free = !next
        .disks_of(home)
        .any(|k| k.id != disk.id && k.tag == disk.tag && k.state != DiskState::Out);
    let state = if member && same && tag_is_free {
        disk.state
    } else {
        DiskState::Out
    };
    match next.disks.iter_mut().find(|k| k.id == disk.id) {
        Some(listed) => listed.state = state,
        None => next.disks.push(Disk {
            server: home,
            state,
            ..disk.clone()
        }),
    }
    Some(format!(
        "disk {} of server {} was in use on a side that is given up, so there may be files on it: it is listed as {}",
        disk.id,
        was.name,
        state.as_str()
    ))
}

/// Whether `now` in the map `next` is the disk `disk` that another map lists in the server `was`.
fn same_disk(next: &ClusterMap, now: &Disk, was: &Server, disk: &Disk) -> bool {
    now.tag == disk.tag && next.server(now.server).is_some_and(|s| s.link == was.link)
}

/// Whether `now` is the server `was` and still in the cluster.
fn is_member(now: &Server, was: &Server) -> bool {
    match now.state {
        ServerState::Member => now.link == was.link,
        ServerState::Removed => false,
    }
}

/// Whether the servers still read `disk` of the map `lost` when `next` counts. A disk that is listed as out is not opened.
fn still_read(next: &ClusterMap, lost: &ClusterMap, disk: &Disk) -> bool {
    let (Some(was), Some(now)) = (lost.server(disk.server), next.disk(disk.id)) else {
        return false;
    };
    let opened = match now.state {
        DiskState::In | DiskState::Draining => true,
        DiskState::New | DiskState::BurnIn | DiskState::Out => false,
    };
    let home = next.server(now.server);
    opened && same_disk(next, now, was, disk) && home.is_some_and(|now| is_member(now, was))
}

/// What cannot be read any more under the new map.
#[derive(Debug, Default)]
struct Unreadable {
    /// The placement groups of a side that is given up that have too few pieces left, the most of any side.
    groups: usize,
    /// The disks of these groups that no server opens any more.
    disks: BTreeSet<DiskId>,
    /// The groups that lose a piece or two, the most of any side. A file there still reads, unless it lacks another piece already.
    thinner: usize,
}

/// Places every group with each map that is given up, and looks which of its pieces lie on disks that are still read. A file needs 4 of
/// its 6 pieces.
fn unreadable(next: &ClusterMap, given_up: &[&Known]) -> anyhow::Result<Unreadable> {
    let mut all = Unreadable::default();
    for lost in given_up.iter().map(|lost| &lost.map) {
        let gone: BTreeSet<DiskId> = lost
            .disks
            .iter()
            .filter(|disk| !still_read(next, lost, disk))
            .map(|disk| disk.id)
            .collect();
        let placements = match Placer::new(lost).all() {
            Ok(placements) => placements,
            // nobody could save a file under this map
            Err(PlaceError::NotEnoughDisks(_)) => continue,
            Err(e @ (PlaceError::BadPg(_) | PlaceError::Unfilled)) => return Err(e.into()),
        };
        let (mut groups, mut thinner) = (0, 0);
        for placement in placements {
            let missing = placement.disks.iter().filter(|disk| gone.contains(*disk));
            let missing: Vec<DiskId> = missing.copied().collect();
            if missing.len() > PARITY_SHARDS {
                groups += 1;
                all.disks.extend(missing);
            } else if !missing.is_empty() {
                thinner += 1;
            }
        }
        all.groups = all.groups.max(groups);
        all.thinner = all.thinner.max(thinner);
    }
    Ok(all)
}

impl Unreadable {
    fn describe(&self) -> String {
        let disks: Vec<String> = self.disks.iter().map(ToString::to_string).collect();
        format!(
            "in {} of {PG_COUNT} groups more than {PARITY_SHARDS} of the {SHARDS} pieces of a file lie on disks that are not read any more: {}. Files that were saved there on the side that is given up are lost then",
            self.groups,
            disks.join(", ")
        )
    }

    fn describe_thinner(&self) -> String {
        format!(
            "in {} of {PG_COUNT} groups up to {PARITY_SHARDS} of the {SHARDS} pieces of a file go. A file there that lacks another piece right now cannot be read until that one is back: look first that repair has nothing left to do",
            self.thinner
        )
    }
}

/// The number that the server `was` of the map `lost` has in `next`. One that is not there is listed as removed.
fn home_of(next: &mut ClusterMap, lost: &ClusterMap, was: &Server) -> u32 {
    let same = next.servers.iter().find(|s| s.shares_a_key(was));
    let there = same.or(next.server(was.id));
    if let Some(there) = there {
        return there.id;
    }
    if !next.dcs.iter().any(|dc| dc.id == was.dc) {
        next.dcs
            .extend(lost.dcs.iter().find(|dc| dc.id == was.dc).cloned());
    }
    next.servers.push(Server {
        state: ServerState::Removed,
        ..was.clone()
    });
    was.id
}

/// The number of the new map, above every one that a server holds, and what the person has to know about the servers.
fn next_number(found: &Found, held: &[super::HeldEpoch], members: &[i64]) -> (u64, Vec<String>) {
    let here = found.highest();
    let mut warnings = Vec::new();
    let mut highest = here;
    for held in held {
        if held.epoch.saturating_sub(here) > LOST_AT_MOST {
            warnings.push(format!(
                "{} map {}: no operator signs that many, so this does not count",
                super::holds(held.by),
                held.epoch
            ));
        } else {
            highest = highest.max(held.epoch);
        }
    }
    let heard = |id: &i64| held.iter().any(|h| h.by == super::Holder::Server(*id));
    let silent: Vec<String> = members
        .iter()
        .filter(|id| !heard(*id))
        .map(i64::to_string)
        .collect();
    if !silent.is_empty() {
        warnings.push(format!(
            "server {} did not report which map it holds. If one of them holds a higher number than the new map, it does not take it: then run the command once more",
            silent.join(", ")
        ));
    }
    let mut number = highest.saturating_add(1);
    while found.used.contains(&number) {
        number = number.saturating_add(1);
    }
    (number, warnings)
}

/// What the person hears when this computer's clock and the one of the control database are more than two minutes apart. It stops
/// nobody: files stay in the trash for longer then, never for less.
fn clocks_apart(here: i64, there: i64) -> Option<String> {
    let apart = here.saturating_sub(there);
    if apart.unsigned_abs() <= CLOCK_MAY_DIFFER.get() {
        return None;
    }
    let way = if apart > 0 { "ahead of" } else { "behind" };
    Some(format!(
        "this computer's clock is {} {way} the control database's, and the new map gets its date from it. With a date that lies ahead, files stay in the trash for so much longer",
        super::duration(apart.unsigned_abs())
    ))
}

async fn database_clock(ctl: &Ctl) -> anyhow::Result<i64> {
    let sql = format!("select {} as db_now", azlin_proto::control::DB_NOW_SQL);
    let rows = ctl.rows(&sql, vec![]).await?;
    let clock = rows.first().and_then(|row| row.get("db_now")?.parse().ok());
    clock.ok_or_else(|| anyhow::anyhow!("the control database did not say what time it is"))
}

/// What the person confirms, worked out before anything is changed.
struct Order {
    next: ClusterMap,
    counts: BTreeMap<u64, MapHash>,
    /// The dispute as the servers know it. None when this computer knows of none.
    dispute: Option<Dispute>,
}

impl Order {
    /// The new map under `key`, with the word of `root`.
    ///
    /// Before it leaves this computer, the rules of the servers judge it once for every map of the dispute: a server that holds that
    /// one must take it.
    fn signed(
        &self,
        key: &MapKey,
        root: &RootKey,
        trust: &MapTrust,
        sides: &[&Known],
    ) -> anyhow::Result<MapRow> {
        let refused = |e: sign::Refusal| out::err(out::REFUSED, e.to_string());
        let row = key.sign(&self.next).map_err(|e| refused(e.into()))?;
        let row = root
            .settle(&row, self.counts.clone())
            .map_err(|e| refused(e.into()))?;
        for side in sides {
            let held = MapMemory {
                dispute: self.dispute.clone(),
                ..side.memory()
            };
            let look = sign::accept_over(
                trust,
                Some(&held),
                Some(&side.map),
                &row.cluster,
                std::slice::from_ref(&row),
                now(),
            );
            if look.take.is_none() {
                let why: Vec<String> = look
                    .refused
                    .iter()
                    .filter(|r| r.epoch == row.epoch)
                    .map(|r| r.refusal.to_string())
                    .collect();
                return Err(out::err(
                    out::REFUSED,
                    format!(
                        "no map was published: a server that holds {} would not take the new one: {}",
                        side.name(),
                        why.join("; ")
                    ),
                ));
            }
        }
        Ok(row)
    }
}

/// `map settle`: the root key says which of two maps with one number counts, in a new map with a higher number. The plan (`dry_run`)
/// changes nothing and unlocks no key.
///
/// # Errors
/// `counts` is missing, or it names no map or more than one. Files could become unreadable, and nobody said `lose_files`. The root key is
/// needed and not named, or is the one of another cluster. A server that holds one of the maps would not take the new one. The keychain or
/// the database does not answer. In all of these cases no map was published.
pub async fn settle(
    ctl: &Ctl,
    env: &str,
    cluster: &str,
    root: Root<'_>,
    answers: Answers<'_>,
) -> anyhow::Result<Action> {
    let Answers {
        counts,
        new_key,
        lose_files,
        yes,
        dry_run,
    } = answers;
    // without a map key in the keychain the root key says whose maps are good; it is opened once
    let own_key = own_card_checked(env)?.is_some();
    let opened = match (&root, own_key) {
        (Root::File(file), false) => Some(super::root::open(file)?),
        (Root::Open(_) | Root::NotNamed, _) | (Root::File(_), true) => None,
    };
    let root = opened.as_ref().map_or(root, Root::Open);
    let trust = match (&root, own_key) {
        (Root::Open(key), false) => {
            let issuer = keys::issuer_of(ctl, env, key.id()).await?;
            keys::trust_from(ctl, &issuer).await?
        }
        (Root::Open(_) | Root::NotNamed | Root::File(_), _) => own_trust(ctl, env).await?,
    };

    if !own_key && trust.rows().is_empty() {
        return Err(out::err(
            out::REFUSED,
            "this is not the root key of the cluster: it vouches for none of the map keys in the control database",
        ));
    }

    let found = Found::read(ctl, env, cluster, &trust).await?;
    let sides = found.sides().ok_or_else(|| {
        out::err(
            out::REFUSED,
            format!("this computer knows no signed map of cluster {cluster}"),
        )
    })?;
    let Some(counts) = counts else {
        let maps = sides.list(&found);
        let what = match sides.disputed {
            Some(first) => format!(
                "two or more maps of cluster {cluster} have the number {first}. Name the newest one that is right with `--counts` and the beginning of its hash. All others from number {first} on are given up:\n{maps}"
            ),
            None => format!(
                "no two maps of cluster {cluster} have one number, as far as this computer knows. When a server reports two, name the newest map with `--counts` and the beginning of its hash:\n{maps}"
            ),
        };
        return Err(out::err(out::REFUSED, what));
    };
    let counting = sides.chosen(&found, counts)?;
    let counts = sides.history(&found, counting)?;
    let given_up = sides.given_up(&counts);
    let lost: Vec<&Known> = given_up
        .iter()
        .filter_map(|(epoch, hash)| found.map(*epoch, hash))
        .collect();
    root.named(env, keys::SETTLE)?;
    let new_key_is_a_must = !own_key && !Env::of(env).is_dev();
    if new_key_is_a_must && !new_key {
        return Err(out::err(
            out::NOT_CONFIGURED,
            "this computer has no map key to sign the new map with: `--new-key` makes the next one",
        ));
    }
    let clock = clocks_apart(now(), database_clock(ctl).await?);

    // on the two sides one number can be two machines with two keys, so each side is asked with its own
    let mut members: BTreeSet<i64> = BTreeSet::new();
    let mut held: Vec<super::HeldEpoch> = Vec::new();
    for map in std::iter::once(counting).chain(lost.iter().copied()) {
        members.extend(map.map.members().map(|s| i64::from(s.id)));
        let servers = held::members(&map.map);
        for said in held::recently(&held::words(ctl, &servers).await?) {
            if !held.contains(&said) {
                held.push(said);
            }
        }
    }
    let members: Vec<i64> = members.into_iter().collect();
    let (number, about_servers) = next_number(&found, &held, &members);
    let (next, brought) = next_map(counting, &lost, number, UnixSecs::new(now()));
    next.validate()
        .map_err(|e| out::err(out::REFUSED, e.to_string()))?;
    let unreadable = unreadable(&next, &lost)?;
    if unreadable.groups > 0 && !lose_files {
        return Err(out::err(
            out::REFUSED,
            format!(
                "nothing was changed: {}. Name the other map with `--counts`, or say `--lose-files`",
                unreadable.describe()
            ),
        ));
    }
    // a map of which there is no copy here may name disks that this computer knows nothing about
    let all_known = sides.disputed.is_some() && lost.len() == given_up.len();

    let mut a = Action::destructive(
        "map settle",
        dry_run,
        format!(
            "the root key says that map {} of cluster {cluster} counts, in the new map {number}",
            counting.name()
        ),
        Targets::one(Target::own(
            TargetKind::Database,
            format!(
                "cluster {cluster}'s published map: map {number} takes its place on every server, and {}",
                if given_up.is_empty() {
                    "every map that is not in its history is given up".to_string()
                } else {
                    let names = given_up.iter().map(|(epoch, hash)| name(*epoch, hash));
                    format!("{} is given up", names.collect::<Vec<_>>().join("; "))
                }
            ),
        )),
    );
    a.steps = vec![
        format!("publish what {} says as map {number}", counting.name()),
        "sign with the root key that it settles the dispute".to_string(),
        "every server takes it on its next poll, whichever map it holds; the time of everything in the trash starts anew then".to_string(),
    ];
    if new_key {
        a.steps.insert(
            0,
            "replace the map key, and sign the rest again with the new one".to_string(),
        );
    }
    if sides.disputed.is_none() {
        a.warnings.push(
            "this computer knows of no two maps with one number: go on only when a server reports two"
                .to_string(),
        );
    }
    a.warnings
        .push("writing stands still until then, and reading goes on".to_string());
    if unreadable.groups > 0 {
        a.warnings.push(unreadable.describe());
    }
    if unreadable.thinner > 0 {
        a.warnings.push(unreadable.describe_thinner());
    }
    if !all_known {
        a.warnings.push("this computer has no copy of a map that is given up, so it cannot say whether files lie on disks that only that map names".to_string());
    }
    if all_known && unreadable.groups == 0 && unreadable.thinner == 0 {
        a.warnings.push("nothing is lost".to_string());
    }
    a.warnings.push("this is the map that counts:".to_string());
    a.warnings
        .extend(found.describe(counting.map.epoch, &counting.hash));
    if !given_up.is_empty() {
        a.warnings.push("this is given up:".to_string());
    }
    for (epoch, hash) in &given_up {
        a.warnings.extend(found.describe(*epoch, hash));
        if found.map(*epoch, hash).is_none() {
            a.warnings.push("  a server that holds it does not take the new map when a disk was in use only there: then run the command on the computer that has it".to_string());
        }
    }
    a.warnings.extend(brought);
    a.warnings.extend(about_servers);
    a.warnings.extend(clock);
    a.details = json!({
        "cluster": cluster,
        "epoch": number,
        "counts": counts,
        "given_up": given_up,
    });
    if dry_run {
        return Ok(a);
    }

    if !yes {
        for line in &a.warnings {
            say!("{line}");
        }
    }
    let question = format!("say with the root key that {} counts?", counting.name());
    if !confirm(&question, yes)? {
        return Err(out::err(out::REFUSED, "cancelled"));
    }
    let new_key = new_key
        || (!yes
            && confirm(
                "replace the map key as well? It has signed both maps. If you cannot say how that came about, somebody else has it",
                false,
            )?);
    let root = root.open(env)?;
    let key = if new_key {
        key_rotate_with(ctl, env, Root::Open(&root), OldKey::EndsNow).await?
    } else {
        signing_key(ctl, env).await?
    };
    // with the word for the new key
    let trust = keys::trust_from(ctl, &key.issuer()).await?;
    let mut order = Order {
        next,
        counts,
        dispute: sides.as_seen(UnixSecs::new(now())),
    };
    order.next.created_at = now();
    let mut holders: Vec<&Known> = vec![counting];
    holders.extend(lost.iter().copied());
    let row = order.signed(&key, &root, &trust, &holders)?;

    a.warnings.extend(seal_keys_first(ctl, &row).await?);
    a.warnings.extend(publish_keeping(ctl, env, &row).await?);
    let memory = MapMemory::of(&row, &order.next);
    ctl.seen.change(|seen| seen.map(&memory)).await?;
    if new_key {
        // the map is published already, so whatever stops here is said and does not undo it
        let rest = rotate(
            ctl,
            env,
            Root::Open(&root),
            OldKey::EndsNow,
            NotSignedHere::Ask,
            true,
            false,
        );
        match rest.await {
            Ok(rest) => a.warnings.extend(rest.warnings),
            Err(e) => a.warnings.push(format!(
                "map key g{} signs the new map. The rest still needs its signature: `{}`. {e:#}",
                key.gen,
                keys::ROTATE
            )),
        }
    } else {
        a.warnings.push(format!(
            "the map key is still the one that signed both maps. If somebody else has it, he can do this again: `{}` replaces it",
            keys::ROTATE
        ));
    }
    a.finish(json!({
        "epoch": row.epoch,
        "hash": row.hash,
        "key_gen": row.key_gen,
        "new_key": new_key,
    }));
    Ok(a)
}

/// What the command prints when it is done.
#[must_use]
pub fn settle_text(a: &Action) -> String {
    format!(
        "published map {} with the word of the root key, signed by map key g{}\n`azctl map progress` shows which servers have it; from then on they save again\n",
        a.result["epoch"], a.result["key_gen"]
    )
}

#[cfg(test)]
#[path = "settle_tests.rs"]
mod tests;
