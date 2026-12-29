//! The cluster map as a node sees it. Every control poll reads the operator's map keys and the newest signed maps of the node's cluster
//! from Turso and checks them: a map key that the cluster's root key vouches for, both of its signatures, the epoch, the hash chain
//! (`azlin_cluster_map::sign`). The newest good map is kept in the state home with its epoch and its hash, so deleting rows in Turso, or
//! restoring that database from an old backup, brings no older map back, also not after a restart. A forged or a forked map is refused
//! with an event, and a node without Turso keeps the map it has.
//!
//! **"No map" and "the map cannot be read" are two answers** ([`Held`], [`MapState::signed`]). A cluster without a map writes the way one
//! server does; a node that had a map and lost its copy waits for it instead.
#![cfg_attr(
    not(test),
    deny(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::indexing_slicing,
        clippy::unreachable,
        clippy::todo,
        clippy::unimplemented
    )
)]

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, RwLock};

use azlin_known::{Read as Known, Why};
use azlin_proto::args;
use azlin_proto::outcome::Read;
use azlin_proto::placement::names::RootId;
use azlin_proto::placement::open::{SignedMap, SignedSeeds};
use azlin_proto::placement::rows::{key_row, map_row, POLL_BUDGET, POLL_ROWS};
use azlin_proto::placement::sign::{
    self, key_trust, KeyRow, MapMemory, MapRefusal, MapRow, MapTrust, MAX_BODY,
};
use azlin_proto::placement::ClusterMap;
use bytes::Bytes;
use serde::{Deserialize, Serialize};

use super::control::read_json_state;
use super::BuildKind;
use crate::util::http::ControlClient;
use azlin_proto::units::UnixSecs;

/// The map this node took last and its memory, in the state home.
pub const MAP_FILE: &str = "cluster-map.json";
/// The root key that a dev build kept because it saw it first.
pub const MAP_PINS_FILE: &str = "map-trust.json";
/// The map-key rows this node trusted, so deleting a newer key's row cannot bring back an older
/// key.
pub const MAP_KEYS_FILE: &str = "map-keys.json";

/// At most this many map-key generations are read per poll.
const MAX_KEY_ROWS: usize = 64;
/// At most this many distinct refusals are remembered as already logged; then the memory starts
/// over (a refusal is logged again at most once per this many others).
const MAX_LOGGED: usize = 256;

/// Bytes that a node hands out as they are: whoever gets them checks them himself (`azlin_cluster_map::open`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Signed {
    pub epoch: u64,
    pub bytes: Bytes,
}

/// The map in use.
#[derive(Debug, Clone)]
pub struct Current {
    /// The signed row as Turso had it (what the cache file keeps).
    pub row: MapRow,
    /// The map key that signed it, with the root's word for that key.
    pub key: KeyRow,
    /// Its map, parsed and checked.
    pub map: ClusterMap,
    /// Its epoch and hash: what nothing older or forked may replace.
    pub memory: MapMemory,
    /// For a caller with a credential.
    pub signed: Arc<Signed>,
    /// For a caller without one.
    pub seeds: Arc<Signed>,
}

impl Current {
    /// `map` is the one in `row`, checked before; `key` is the row of the key that signed it.
    ///
    /// # Errors
    /// The signed bytes would be longer than anybody reads.
    pub fn of(row: MapRow, map: ClusterMap, key: KeyRow) -> Result<Current, String> {
        let hand = |bytes: Vec<u8>| {
            Arc::new(Signed {
                epoch: map.epoch,
                bytes: bytes.into(),
            })
        };
        let signed = SignedMap::of(&row, &key).to_bytes().map(hand);
        let seeds = SignedSeeds::of(&row, &map, &key).to_bytes().map(hand);
        let signed = signed.map_err(|e| e.to_string())?;
        let seeds = seeds.map_err(|e| e.to_string())?;
        let memory = MapMemory::of(&row, &map);
        Ok(Current {
            row,
            key,
            map,
            memory,
            signed,
            seeds,
        })
    }
}

/// What a node has of the cluster's map.
#[derive(Debug, Clone)]
pub enum Held {
    /// It never took one.
    NoMap,
    /// It took one, and its own copy does not hold up any more: the disk changed it, or the root in node.toml is another one. What is
    /// left is enough to refuse everything older. The same map counts again as soon as the database lists it.
    OnlyMemory {
        memory: MapMemory,
        why: String,
    },
    Map(Arc<Current>),
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct MapFile {
    /// The epoch and hash taken last; kept even when the row no longer checks out.
    memory: MapMemory,
    /// The row itself, so a restart without Turso serves the same map.
    row: MapRow,
    /// The key that signed it, so that the copy is checked at the start like any other map.
    key: KeyRow,
}

impl MapFile {
    /// The map in the file, checked like one from the database. The time does not count here: a map that was taken while its key still
    /// signed stays the map of the cluster after that key has ended.
    fn checked(self, root: Option<&RootId>) -> Held {
        let MapFile { memory, row, key } = self;
        let trust = key_trust(root, &[], std::slice::from_ref(&key));
        let current = sign::verify_row(&trust, &row, i64::MIN)
            .map_err(|refusal| refusal.to_string())
            .and_then(|map| Current::of(row, map, key));
        match current {
            Ok(current) if current.memory == memory => Held::Map(Arc::new(current)),
            Ok(_) => Held::OnlyMemory {
                memory,
                why: "it is not the map that was taken".to_string(),
            },
            Err(why) => Held::OnlyMemory { memory, why },
        }
    }
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct RootFile {
    root: RootId,
}

/// Which root key this node starts from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Root {
    /// node.toml names it.
    NodeToml(RootId),
    /// A dev build saw it first, and kept it ([`MAP_PINS_FILE`]).
    FirstSeen(RootId),
    /// A dev build that has seen none yet: it keeps the first one that vouches for a map key.
    NoneSeen,
    /// Nobody named one, and this node must not pick one itself: it takes no map.
    Nobody,
}

impl Root {
    const fn id(&self) -> Option<&RootId> {
        match self {
            Root::NodeToml(id) | Root::FirstSeen(id) => Some(id),
            Root::NoneSeen | Root::Nobody => None,
        }
    }
}

/// The rows of the map keys this node has trusted, and whether [`MAP_KEYS_FILE`] has them too.
struct KeptKeys {
    rows: Vec<KeyRow>,
    file: KeysFile,
}

/// How the file of the map keys stands to the rows in memory.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum KeysFile {
    /// It has the same rows, or this node keeps no files.
    Same,
    /// The last write failed (a full disk): the next poll writes again. Were it left at that, this node would
    /// not know generation 2 after a restart, and with its row gone from the database generation 1 would
    /// count again.
    Behind,
}

/// What the last poll found, for `/admin/status` and the heartbeat: the admin document's type.
pub type PollReport = azlin_proto::admin_doc::MapPoll;

/// The node's map state.
pub struct MapState {
    /// The cluster whose maps this node reads (node.toml `[map] cluster`).
    cluster: String,
    root: RwLock<Root>,
    /// The state home, where the files live; None in tests that keep nothing.
    dir: Option<PathBuf>,
    held: RwLock<Held>,
    /// The map-key rows trusted before ([`MAP_KEYS_FILE`]).
    remembered: RwLock<KeptKeys>,
    /// Refusals already logged, so a bad row in Turso is one event, not one per poll.
    logged: Mutex<HashSet<String>>,
    /// The last poll, for `/admin/status`; none before the first one.
    last: RwLock<Option<PollReport>>,
    /// Files that exist but did not read at the start ([`MapState::unreadable_state`]).
    unreadable: Vec<String>,
}

/// Writes `v` to `p` durably; the error names the file.
fn write_json<T: Serialize>(p: &Path, v: &T) -> Result<(), String> {
    serde_json::to_vec_pretty(v)
        .map_err(std::io::Error::other)
        .and_then(|b| crate::util::durable::DurableFile::new(p).replace(&b))
        .map_err(|e| format!("{}: {e}", p.display()))
}

/// The `node_events` kind of a refusal: `map_refused` for the ones the watcher pages on
/// (forged signatures, older epochs, forks, broken chains, a server that is back), `map` for the rest (no root yet,
/// a key not trusted yet, a body that does not parse, a map newer than this program).
pub fn event_kind(r: &azlin_proto::placement::sign::Refusal) -> azlin_proto::events::EventKind {
    if r.alerts() {
        azlin_proto::events::EventKind::MapRefused
    } else {
        azlin_proto::events::EventKind::Map
    }
}

impl MapState {
    /// The state from the files in the state home. `root` is the one that node.toml names. Without it a dev build keeps the first root that
    /// it sees, and a release build takes no map.
    ///
    /// The cached map is checked again like a new one. When it does not hold up, its memory is kept, so the node still refuses anything
    /// older ([`Held::OnlyMemory`]).
    pub fn load(
        cluster: &str,
        root: Option<RootId>,
        build: BuildKind,
        dir: Option<PathBuf>,
    ) -> MapState {
        let mut files = Files {
            dir: dir.as_deref(),
            unreadable: Vec::new(),
        };
        let root = match (root, build) {
            (Some(id), BuildKind::Release | BuildKind::Dev) => Root::NodeToml(id),
            (None, BuildKind::Release) => Root::Nobody,
            (None, BuildKind::Dev) => match files.read::<RootFile>(MAP_PINS_FILE) {
                Read::Found(kept) => Root::FirstSeen(kept.root),
                Read::Absent => Root::NoneSeen,
                // the file names a root that this node cannot read: it must not pick another one
                Read::Failed(_) => Root::Nobody,
            },
        };
        let remembered = match files.read::<Vec<KeyRow>>(MAP_KEYS_FILE) {
            Read::Found(rows) => rows,
            Read::Absent | Read::Failed(_) => Vec::new(),
        };
        let held = match files.read::<MapFile>(MAP_FILE) {
            Read::Found(f) => f.checked(root.id()),
            Read::Absent | Read::Failed(_) => Held::NoMap,
        };
        if let Held::OnlyMemory { memory, why } = &held {
            log::error!(target: "azlin::map", "{MAP_FILE}: the copy of map {} does not count ({why}); waiting for the next poll", memory.epoch);
        }
        let unreadable = files.unreadable;
        MapState {
            cluster: cluster.to_string(),
            root: RwLock::new(root),
            dir,
            held: RwLock::new(held),
            remembered: RwLock::new(KeptKeys {
                rows: remembered,
                file: KeysFile::Same,
            }),
            logged: Mutex::new(HashSet::new()),
            last: RwLock::new(None),
            unreadable,
        }
    }

    /// The map files that exist but did not read or decode at the start (K5-6). s3d does not start while any is listed.
    pub fn unreadable_state(&self) -> Vec<String> {
        self.unreadable.clone()
    }

    /// What this node has of the map.
    pub fn held(&self) -> Held {
        self.held.read().unwrap_or_else(|p| p.into_inner()).clone()
    }

    /// The map in use; None before the first good map (or when only its memory survived).
    pub fn current(&self) -> Option<Arc<Current>> {
        match self.held() {
            Held::Map(current) => Some(current),
            Held::NoMap | Held::OnlyMemory { .. } => None,
        }
    }

    /// The newest epoch this node took (even when only its memory survived).
    pub fn memory(&self) -> Option<MapMemory> {
        match self.held() {
            Held::NoMap => None,
            Held::OnlyMemory { memory, .. } => Some(memory),
            Held::Map(current) => Some(current.memory.clone()),
        }
    }

    /// The signed map, for a caller with a credential. `NotThere`: the cluster has no map as far as the database says. `NotKnown`: it has
    /// one that this node could not read, or no poll has answered yet.
    pub fn signed(&self) -> Known<Arc<Signed>> {
        self.handed(|current| current.signed.clone())
    }

    /// The signed list of the seeds, for a caller without a credential; the three answers are those of [`MapState::signed`].
    pub fn seeds(&self) -> Known<Arc<Signed>> {
        self.handed(|current| current.seeds.clone())
    }

    fn handed(&self, pick: impl FnOnce(&Current) -> Arc<Signed>) -> Known<Arc<Signed>> {
        match self.held() {
            Held::Map(current) => Known::Known(pick(&current)),
            Held::OnlyMemory { .. } => Known::NotKnown(Why::Unreadable),
            Held::NoMap => {
                let last = self.last.read().unwrap_or_else(|p| p.into_inner());
                match last.as_ref() {
                    Some(poll) if poll.error.is_none() && poll.refused.is_empty() => {
                        Known::NotThere
                    }
                    Some(poll) if poll.error.is_none() => Known::NotKnown(Why::Unreadable),
                    Some(_) | None => Known::NotKnown(Why::NoAnswer),
                }
            }
        }
    }

    /// The root this node starts from. A dev build that has seen none keeps the first one that vouches for one of `rows`, and only when it
    /// can write it down: after a restart it would take another one.
    fn root(&self, rows: &[KeyRow]) -> Option<RootId> {
        let mut root = self.root.write().unwrap_or_else(|p| p.into_inner());
        match *root {
            Root::NodeToml(id) | Root::FirstSeen(id) => Some(id),
            Root::Nobody => None,
            Root::NoneSeen => {
                let vouches = |id: &RootId| !key_trust(Some(id), &[], rows).trusted().is_empty();
                let id = rows.iter().filter_map(KeyRow::claimed_root).find(vouches)?;
                if let Some(dir) = &self.dir {
                    if let Err(e) = write_json(&dir.join(MAP_PINS_FILE), &RootFile { root: id }) {
                        log::error!(target: "azlin::map", "the first root key is not taken: {e}");
                        return None;
                    }
                }
                log::warn!(target: "azlin::map", "node.toml names no root key: this dev build keeps the first one it saw, {id}");
                *root = Root::FirstSeen(id);
                Some(id)
            }
        }
    }

    /// The map keys this node trusts, given Turso's `map_keys` rows; remembers what it trusted.
    pub fn trust(&self, rows: &[KeyRow]) -> MapTrust {
        let root = self.root(rows);
        let mut kept = self.remembered.write().unwrap_or_else(|p| p.into_inner());
        let trust = key_trust(root.as_ref(), &kept.rows, rows);
        let keep = trust.rows();
        if !keep.is_empty() && (*keep != *kept.rows || kept.file == KeysFile::Behind) {
            *kept = KeptKeys {
                rows: keep.to_vec(),
                file: self.write_keys(keep),
            };
        }
        drop(kept);
        for refused in trust.refused() {
            if self.first_time(format!("key {refused:?}")) {
                crate::event!(
                    log::Level::Warn,
                    "map",
                    "map key g{} not taken: {}",
                    refused.gen,
                    refused.why
                );
            }
        }
        trust
    }

    fn write_keys(&self, rows: &[KeyRow]) -> KeysFile {
        let Some(dir) = &self.dir else {
            return KeysFile::Same;
        };
        match write_json(&dir.join(MAP_KEYS_FILE), &rows) {
            Ok(()) => KeysFile::Same,
            Err(e) => {
                log::error!(target: "azlin::map", "{e}; the next poll writes it again");
                KeysFile::Behind
            }
        }
    }

    /// Judges one poll's rows: refusals become events (each once), a good newer map is saved
    /// and installed.
    pub fn judge(&self, keys: &[KeyRow], rows: &[MapRow], now: i64) -> PollReport {
        let trust = self.trust(keys);
        // the held map itself, so a successor's disks and servers are checked against it even when Turso no
        // longer lists the held epoch's row; its memory alone does what it can (X-DELTA-NODE5-11)
        let held = self.held();
        let (memory, map) = match &held {
            Held::NoMap => (None, None),
            Held::OnlyMemory { memory, .. } => (Some(memory), None),
            Held::Map(current) => (Some(&current.memory), Some(&current.map)),
        };
        let out = sign::accept_over(&trust, memory, map, &self.cluster, rows, now);
        for r in &out.refused {
            self.log_refusal(r);
        }
        let mut report = PollReport {
            at: UnixSecs::new(now),
            took: None,
            refused: out.refused,
            error: None,
        };
        let take = out.take.or_else(|| match &held {
            Held::OnlyMemory { memory, .. } => same_again(&trust, memory, rows),
            Held::NoMap | Held::Map(_) => None,
        });
        if let Some((row, map)) = take {
            let epoch = map.epoch;
            match self.install(&trust, row, map) {
                Ok(()) => report.took = Some(epoch),
                Err(e) => {
                    // K5-6: a map this node cannot remember is not taken. Taken in memory only, a restart
                    // forgot its epoch and took an older one Turso still lists; the next poll tries again
                    if self.first_time(format!("{epoch}:unwritten")) {
                        crate::event!(
                            log::Level::Error,
                            "map_refused",
                            "cluster map {} epoch {epoch} not taken: it cannot be remembered ({e}); the next poll tries again",
                            self.cluster
                        );
                    }
                    report.error = Some(format!("the map file could not be written: {e}"));
                }
            }
        }
        *self.last.write().unwrap_or_else(|p| p.into_inner()) = Some(report.clone());
        report
    }

    /// Writes the map down and uses it from then on, in this order.
    fn install(&self, trust: &MapTrust, row: MapRow, map: ClusterMap) -> Result<(), String> {
        let key = trust.rows().iter().find(|k| k.gen == row.key_gen);
        let key = key.ok_or("the row of its map key is gone")?.clone();
        let current = Current::of(row, map, key)?;
        if let Some(d) = &self.dir {
            let file = MapFile {
                memory: current.memory.clone(),
                row: current.row.clone(),
                key: current.key.clone(),
            };
            write_json(&d.join(MAP_FILE), &file)?;
        }
        log::info!(target: "azlin::map", "cluster map {} epoch {} taken (signed by map key g{})", self.cluster, current.map.epoch, current.key.gen);
        *self.held.write().unwrap_or_else(|p| p.into_inner()) = Held::Map(Arc::new(current));
        Ok(())
    }

    /// Whether `key` was not logged yet: what repeats with every poll is one event.
    fn first_time(&self, key: String) -> bool {
        let mut logged = self.logged.lock().unwrap_or_else(|p| p.into_inner());
        if logged.len() >= MAX_LOGGED {
            logged.clear();
        }
        logged.insert(key)
    }

    fn log_refusal(&self, r: &MapRefusal) {
        if !self.first_time(format!("{}:{:?}", r.epoch, r.refusal)) {
            return;
        }
        if event_kind(&r.refusal) == azlin_proto::events::EventKind::MapRefused {
            crate::event!(
                log::Level::Error,
                "map_refused",
                "cluster map {} epoch {} refused: {}",
                self.cluster,
                r.epoch,
                r.refusal
            );
        } else {
            crate::event!(
                log::Level::Warn,
                "map",
                "cluster map {} epoch {} refused: {}",
                self.cluster,
                r.epoch,
                r.refusal
            );
        }
    }

    /// One poll: the map keys, then the newest maps at or above the held epoch (bodies over
    /// [`MAX_BODY`] arrive empty and are refused unparsed). A failed read keeps the map in use.
    pub async fn poll(&self, c: &ControlClient, now: i64) -> PollReport {
        let keys = c
            .query(
                &format!("select * from map_keys order by gen limit {MAX_KEY_ROWS}"),
                vec![],
            )
            .await;
        // the newest rows, not only those from the held epoch on: when Turso's newest is older
        // than what this node holds (a row deleted, a database restored from an old backup), the
        // judge sees it and refuses it with an alert instead of seeing nothing
        let maps = c
            .query(
                &poll_maps_sql(),
                args![MAX_BODY as i64, self.cluster.as_str(), POLL_BUDGET.to_i64()],
            )
            .await;
        let (keys, maps) = match (keys, maps) {
            (Ok(k), Ok(m)) => (k, m),
            (Err(e), _) | (_, Err(e)) => {
                let msg = e.to_string();
                let first = {
                    let last = self.last.read().unwrap_or_else(|p| p.into_inner());
                    last.as_ref().and_then(|l| l.error.as_deref()) != Some(msg.as_str())
                };
                if first {
                    let held = self.memory().map(|m| m.epoch).unwrap_or(0);
                    log::warn!(target: "azlin::map", "cluster map: the poll failed ({msg}); keeping epoch {held}");
                }
                let report = PollReport {
                    at: UnixSecs::new(now),
                    took: None,
                    refused: Vec::new(),
                    error: Some(msg),
                };
                *self.last.write().unwrap_or_else(|p| p.into_inner()) = Some(report.clone());
                return report;
            }
        };
        let keys: Vec<KeyRow> = keys.iter().filter_map(key_row).collect();
        let maps: Vec<MapRow> = maps.iter().map(map_row).collect();
        self.judge(&keys, &maps, now)
    }

    /// For `/admin/status` `cluster_map`: the epoch in use, its hash, and the last poll.
    pub fn status(&self) -> azlin_proto::admin_doc::HeldMap {
        let last = self.last.read().unwrap_or_else(|p| p.into_inner()).clone();
        let root = *self.root.read().unwrap_or_else(|p| p.into_inner());
        let mem = self.memory();
        azlin_proto::admin_doc::HeldMap {
            cluster: self.cluster.clone(),
            epoch: mem.as_ref().map(|m| m.epoch),
            hash: mem.as_ref().map(|m| m.hash.to_string()),
            usable: self.current().is_some(),
            anchored: matches!(root, Root::NodeToml(_)),
            last_poll: last.unwrap_or_default(),
        }
    }
}

/// The map that `memory` is of, when the database lists exactly that one. Its key may have ended since: the map was taken before.
fn same_again(
    trust: &MapTrust,
    memory: &MapMemory,
    rows: &[MapRow],
) -> Option<(MapRow, ClusterMap)> {
    let listed = rows.iter().filter(|r| r.epoch == memory.epoch);
    let mut good = listed.filter_map(|r| Some((r, sign::verify_row(trust, r, i64::MIN).ok()?)));
    good.find(|(row, map)| MapMemory::of(row, map) == *memory)
        .map(|(row, map)| (row.clone(), map))
}

/// The files of the state home at the start, and those that do not read (K5-6). A map file that does not read is not "no map yet": its
/// memory of the newest epoch would be lost, and an older map taken.
struct Files<'a> {
    dir: Option<&'a Path>,
    unreadable: Vec<String>,
}

impl Files<'_> {
    fn read<T: for<'de> Deserialize<'de>>(&mut self, name: &str) -> Read<T> {
        let Some(dir) = self.dir else {
            return Read::Absent;
        };
        let read = read_json_state::<T>(&dir.join(name));
        if let Read::Failed(why) = &read {
            self.unreadable.push(why.clone());
        }
        read
    }
}

/// A poll's read of the maps (args: [`MAX_BODY`], the cluster, [`POLL_BUDGET`]): the newest
/// [`POLL_ROWS`] rows of the cluster, newest first, as long as their bodies add up to the budget,
/// the newest row whatever its size. A body over [`MAX_BODY`] arrives empty (refused unparsed) and
/// counts nothing. Rows past the budget are not read at all: the next poll reads them once the
/// newer ones are taken.
pub(crate) fn poll_maps_sql() -> String {
    format!(
        "select cluster, epoch, case when length(body) <= ?1 then body else '' end as body, hash, key_gen, sig, created_at from (\
         select *, row_number() over (order by epoch desc) as n, \
         sum(case when length(body) <= ?1 then length(body) else 0 end) over (order by epoch desc rows between unbounded preceding and current row) as upto \
         from cluster_maps where cluster = ?2) \
         where n <= {POLL_ROWS} and (n = 1 or upto <= ?3) order by epoch desc"
    )
}

#[cfg(test)]
#[path = "map_tests.rs"]
mod tests;
