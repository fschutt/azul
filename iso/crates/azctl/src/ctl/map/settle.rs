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
//! that was in use on a side that is given up stays listed, because there may be files on it.
//!
//! The map key has signed both maps. If nobody can say how that came about, somebody else has the key. So the command offers to replace it
//! in the same step. The root key's word is good without that.

use std::collections::{BTreeMap, BTreeSet};

use azlin_proto::placement::map::{ClusterMap, Disk, DiskState, Server, ServerState};
use azlin_proto::placement::names::MapHash;
use azlin_proto::placement::sign::{
    self, Dispute, MapKey, MapMemory, MapRow, MapTrust, Pause, RootKey, LONGEST_PAUSE_SECS,
};
use azlin_proto::time::rfc3339;
use serde_json::json;

use azinit::util::now;

use super::super::config::confirm;
use super::super::control::Ctl;
use super::super::env::Env;
use super::super::out::{self, Action};
use super::super::target::{Target, TargetKind, Targets};
use super::changes::changes;
use super::keys::{self, key_rotate_with, own_card_checked, own_trust, signing_key, Root};
use super::rotate::{rotate, NotSignedHere};
use super::{
    kept_record, newest_kept, newest_rows, publish_keeping, seal_keys_first, servers_epochs,
    LOST_AT_MOST,
};

/// So many of the newest maps are looked at. A dispute is noticed within minutes, and an operator signs a few maps in a week.
const LOOK_BACK: u32 = 64;

/// This computer's clock may differ from the database's by so much. The times of the dispute are signed with it, and the servers count
/// the days of the trash with them.
const CLOCK_MAY_DIFFER_SECS: i64 = 120;

/// What the person has said already.
#[derive(Debug, Clone, Copy, Default)]
pub struct Answers<'a> {
    /// The beginning of the hash of the map that counts.
    pub counts: Option<&'a str>,
    /// Replace the map key as well.
    pub new_key: bool,
    pub yes: bool,
    pub dry_run: bool,
}

/// A signed map of the cluster that this computer can read.
#[derive(Debug, Clone)]
struct Known {
    row: MapRow,
    map: ClusterMap,
    hash: MapHash,
}

impl Known {
    /// None when the row is not signed by a key that the root key vouches for. The end of a key does not count: the map may have been
    /// signed before it.
    fn of(trust: &MapTrust, cluster: &str, row: MapRow) -> Option<Known> {
        if row.cluster != cluster {
            return None;
        }
        let map = sign::verify_row(trust, &row, i64::MIN).ok()?;
        let hash = row.hash_of_body();
        Some(Known { row, map, hash })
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
        let rows = newest_rows(ctl, cluster, i64::from(LOOK_BACK)).await?;
        let used: BTreeSet<u64> = rows.iter().map(|row| row.epoch).collect();
        let held = ctl.seen.read(|seen| seen.maps().remove(cluster))?;
        let mut known: Vec<Known> = Vec::new();
        let copies = kept_rows(env, cluster, held.as_ref())?;
        for row in rows.into_iter().chain(copies) {
            if let Some(map) = Known::of(trust, cluster, row) {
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

    /// The first number that two maps have, and every map from there on, by its number; none when no number has two. Below a map that
    /// settled a dispute there is nothing left to say.
    fn dispute(&self) -> Option<Sides> {
        let settles = |map: &&Known| map.memory().settles;
        let settled = self.known.iter().filter(settles).map(|map| map.map.epoch);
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
        let (first, _) = maps.iter().find(|(_, hashes)| hashes.len() > 1)?;
        let first = *first;
        Some(Sides {
            first,
            maps: maps.split_off(&first),
        })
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
        let below = self.map(epoch.saturating_sub(1), &map.map.prev);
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
    /// The lowest number that two maps have.
    first: u64,
    /// The maps from there on.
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
                    "no map in this dispute has a hash that begins with {counts:?}:\n{}",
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

    /// The history that leads to `newest`, from the first disputed number on: what the root key signs.
    fn history(&self, found: &Found, newest: &Known) -> anyhow::Result<BTreeMap<u64, MapHash>> {
        let mut counts = BTreeMap::from([(newest.map.epoch, newest.hash)]);
        let mut at = newest;
        while at.map.epoch > self.first {
            let (epoch, hash) = (at.map.epoch.saturating_sub(1), at.map.prev);
            counts.insert(epoch, hash);
            // the first one is only named, so its hash is enough
            if epoch == self.first {
                break;
            }
            at = found.map(epoch, &hash).ok_or_else(|| {
                out::err(
                    out::REFUSED,
                    format!(
                        "{} is built on {}, and this computer has no copy of that one: run the command on the computer that signed it",
                        at.name(),
                        name(epoch, &hash)
                    ),
                )
            })?;
        }
        Ok(counts)
    }

    /// The maps that do not count when `counts` do.
    fn given_up(&self, counts: &BTreeMap<u64, MapHash>) -> Vec<(u64, MapHash)> {
        let lost = |(epoch, hash): &(u64, MapHash)| counts.get(epoch) != Some(hash);
        self.all().into_iter().filter(lost).collect()
    }

    /// The dispute as a server remembers it.
    fn as_seen(&self, since: i64) -> Dispute {
        Dispute {
            epoch: self.first,
            since,
            hashes: self.maps.get(&self.first).cloned().unwrap_or_default(),
        }
    }
}

/// Since when the dispute was open. No server can have met it before both sides were signed. This computer may have met it before that,
/// when a time in a map is not true. An earlier time only keeps the trash longer. `first`: the map with the first disputed number that
/// counts, when there is a copy of it.
fn since(first: Option<&Known>, given_up: &[&Known], held: Option<&MapMemory>, now: i64) -> i64 {
    let signed = |map: &Known| map.map.created_at;
    let ours = first.map_or(0, signed);
    let theirs = given_up.iter().copied().map(signed).min();
    let both = theirs
        .filter(|at| *at <= now)
        .map_or(ours, |at| at.max(ours));
    let here = held.and_then(|held| held.dispute.as_ref()).map(|d| d.since);
    here.map_or(both, |here| here.min(both))
        .clamp(now.saturating_sub(LONGEST_PAUSE_SECS).max(1), now.max(1))
}

/// The next map on top of the one that counts, and a line for each thing that comes over from a side that is given up.
fn next_map(
    counting: &Known,
    given_up: &[&Known],
    epoch: u64,
    now: i64,
) -> (ClusterMap, Vec<String>) {
    let mut next = counting.map.successor(now);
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
fn bring_over(next: &mut ClusterMap, lost: &ClusterMap, disk: &Disk) -> Option<String> {
    let now = next.disk(disk.id).cloned();
    if now.as_ref().is_some_and(|now| in_use(now.state)) {
        return None;
    }
    let was = lost.server(disk.server)?;
    let home = home_of(next, lost, was);
    let member = |s: &Server| match s.state {
        ServerState::Member => s.link == was.link,
        ServerState::Removed => false,
    };
    let its_server = next.server(home).is_some_and(member);
    let same_disk = now
        .as_ref()
        .is_none_or(|now| now.server == home && now.tag == disk.tag);
    let tag_is_free = !next
        .disks_of(home)
        .any(|k| k.id != disk.id && k.tag == disk.tag && k.state != DiskState::Out);
    let state = if its_server && same_disk && tag_is_free {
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

/// The number that the server `was` of the map `lost` has in `next`. One that is not there is listed as removed.
fn home_of(next: &mut ClusterMap, lost: &ClusterMap, was: &Server) -> u32 {
    let same = |s: &&Server| s.link == was.link || s.sign_pubkey == was.sign_pubkey;
    let there = next.servers.iter().find(same).or(next.server(was.id));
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

/// Whether this computer's clock agrees with the one of the control database.
fn clocks_agree(here: i64, there: i64) -> anyhow::Result<()> {
    let apart = here.saturating_sub(there);
    if apart.saturating_abs() <= CLOCK_MAY_DIFFER_SECS {
        return Ok(());
    }
    let way = if apart > 0 { "ahead of" } else { "behind" };
    Err(out::err(
        out::REFUSED,
        format!(
            "this computer's clock is {} {way} the control database's. The root key signs from when to when the dispute was open, and with a wrong time files leave the trash too early or too late: set the clock and run this again",
            super::duration(apart.unsigned_abs())
        ),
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
    pause: Pause,
    /// The dispute as the servers know it.
    dispute: Dispute,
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
            .settle(&row, self.counts.clone(), self.pause)
            .map_err(|e| refused(e.into()))?;
        for side in sides {
            let held = MapMemory {
                dispute: Some(self.dispute.clone()),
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
/// No two maps have one number. `counts` is missing, or it names no map or more than one. The root key is needed and not named, or is the
/// one of another cluster. This computer's clock is wrong. A server that holds one of the maps would not take the new one. The keychain or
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
        (Root::Open(key), false) => keys::trust_from(ctl, &key.id()).await?,
        (Root::Open(_) | Root::NotNamed | Root::File(_), _) => own_trust(ctl, env).await?,
    };

    let found = Found::read(ctl, env, cluster, &trust).await?;
    let sides = found.dispute().ok_or_else(|| {
        out::err(
            out::REFUSED,
            format!(
                "no two maps of cluster {cluster} have one number, as far as this computer knows"
            ),
        )
    })?;
    let Some(counts) = counts else {
        return Err(out::err(
            out::REFUSED,
            format!(
                "two or more maps of cluster {cluster} have the number {}. Name the newest one that is right with `--counts` and the beginning of its hash. All others from number {} on are given up:\n{}",
                sides.first,
                sides.first,
                sides.list(&found)
            ),
        ));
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
    clocks_agree(now(), database_clock(ctl).await?)?;

    let mut members: BTreeSet<i64> = BTreeSet::new();
    for map in std::iter::once(counting).chain(lost.iter().copied()) {
        members.extend(map.map.members().map(|s| i64::from(s.id)));
    }
    let members: Vec<i64> = members.into_iter().collect();
    let held = servers_epochs(ctl, &members).await?;
    let (number, about_servers) = next_number(&found, &held, &members);
    let (next, brought) = next_map(counting, &lost, number, now());
    next.validate()
        .map_err(|e| out::err(out::REFUSED, e.to_string()))?;
    let first = counts
        .get(&sides.first)
        .and_then(|hash| found.map(sides.first, hash));
    let since = since(first, &lost, found.held.as_ref(), now());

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
                "cluster {cluster}'s published map: {} is given up, and map {number} takes its place on every server",
                given_up
                    .iter()
                    .map(|(epoch, hash)| name(*epoch, hash))
                    .collect::<Vec<_>>()
                    .join("; ")
            ),
        )),
    );
    a.steps = vec![
        format!("publish what {} says as map {number}", counting.name()),
        format!(
            "sign with the root key that it settles the dispute, which was open since {}: that time does not count for files in the trash",
            rfc3339(since)
        ),
        "every server takes it on its next poll, whichever map it holds".to_string(),
    ];
    if new_key {
        a.steps.insert(
            0,
            "replace the map key, and sign the rest again with the new one".to_string(),
        );
    }
    a.warnings
        .push("writing stands still until then, reading goes on, and nothing is lost".to_string());
    a.warnings.push("this is the map that counts:".to_string());
    a.warnings
        .extend(found.describe(counting.map.epoch, &counting.hash));
    a.warnings.push("this is given up:".to_string());
    for (epoch, hash) in &given_up {
        a.warnings.extend(found.describe(*epoch, hash));
        if found.map(*epoch, hash).is_none() {
            a.warnings.push("  a server that holds it does not take the new map when a disk was in use only there: then run the command on the computer that has it".to_string());
        }
    }
    a.warnings.extend(brought);
    a.warnings.extend(about_servers);
    a.details = json!({
        "cluster": cluster,
        "epoch": number,
        "counts": counts,
        "given_up": given_up,
        "since": since,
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
        key_rotate_with(ctl, env, Root::Open(&root)).await?
    } else {
        signing_key(ctl, env).await?
    };
    // with the word for the new key
    let trust = keys::trust_from(ctl, &root.id()).await?;
    let mut order = Order {
        next,
        counts,
        pause: Pause {
            from: since,
            until: now(),
        },
        dispute: sides.as_seen(since),
    };
    order.next.created_at = order.pause.until;
    let holders: Vec<&Known> = found
        .known
        .iter()
        .filter(|map| map.map.epoch >= sides.first)
        .collect();
    let row = order.signed(&key, &root, &trust, &holders)?;

    a.warnings.extend(seal_keys_first(ctl, &row).await?);
    a.warnings.extend(publish_keeping(ctl, env, &row).await?);
    let memory = MapMemory::of(&row, &order.next);
    ctl.seen.change(|seen| seen.map(&memory)).await?;
    if new_key {
        // the map is published already, so whatever stops here is said and does not undo it
        let rest = rotate(ctl, env, Root::Open(&root), NotSignedHere::Ask, true, false);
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
