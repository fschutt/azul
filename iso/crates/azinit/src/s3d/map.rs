//! The cluster map as a node sees it. Every control poll reads the operator's map keys and the
//! newest signed maps of the node's cluster from Turso, checks them (a trusted map key, the
//! epoch, the hash chain: `azlin_proto::placement::sign::accept`), and keeps the newest good one
//! in the state home with its epoch and hash. Deleting rows in Turso therefore cannot roll a
//! node back, a forged or forked map is refused with an event, and a node without Turso keeps
//! the map it has. Placement uses it from the store and metadata phases on.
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

use azlin_proto::args;
use azlin_proto::control::rows;
use azlin_proto::master::{self, GenerationRow, Pin, Trust};
use azlin_proto::outcome::Read;
use azlin_proto::placement::sign::{
    self, MapMemory, MapRefusal, MapRow, MAX_BODY, POLL_BUDGET, POLL_ROWS,
};
use azlin_proto::placement::ClusterMap;
use serde::{Deserialize, Serialize};

use super::control::read_json_state;
use crate::util::http::ControlClient;
use azlin_proto::units::UnixSecs;

/// The map this node took last and its memory, in the state home.
pub const MAP_FILE: &str = "cluster-map.json";
/// The map keys trusted on first use (dev builds without anchors only).
pub const MAP_PINS_FILE: &str = "map-trust.json";
/// The map-key rows this node trusted, so deleting a newer key's row cannot bring back an older
/// key.
pub const MAP_KEYS_FILE: &str = "map-keys.json";

/// At most this many map-key generations are read per poll.
const MAX_KEY_ROWS: usize = 64;
/// At most this many distinct refusals are remembered as already logged; then the memory starts
/// over (a refusal is logged again at most once per this many others).
const MAX_LOGGED: usize = 256;

/// The map in use.
#[derive(Debug, Clone)]
pub struct Current {
    /// The signed row as Turso had it (what the cache file keeps).
    pub row: MapRow,
    /// Its map, parsed and checked.
    pub map: ClusterMap,
    /// Its epoch and hash: what nothing older or forked may replace.
    pub memory: MapMemory,
}

#[derive(Debug, Serialize, Deserialize)]
struct MapFile {
    /// The file's format version.
    v: u32,
    /// The epoch and hash taken last; kept even when the row no longer checks out.
    memory: MapMemory,
    /// The row itself, so a restart without Turso serves the same map.
    row: MapRow,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct PinsFile {
    /// The file's format version.
    v: u32,
    /// The map keys trusted on first use and after.
    pins: Vec<Pin>,
}

/// What the last poll found, for `/admin/status` and the heartbeat: the admin document's type.
pub type PollReport = azlin_proto::admin_doc::MapPoll;

/// The node's map state.
pub struct MapState {
    /// The cluster whose maps this node reads (node.toml `[map] cluster`).
    cluster: String,
    /// node.toml's `[map] keys`.
    anchors: Vec<Pin>,
    /// Trust on first use is allowed (dev builds only).
    allow_tofu: bool,
    /// The state home, where the files live; None in tests that keep nothing.
    dir: Option<PathBuf>,
    /// The map in use (or only the memory of it, after a cache that no longer checks out).
    current: RwLock<Option<Arc<Current>>>,
    /// The map-key rows trusted before ([`MAP_KEYS_FILE`]).
    remembered: RwLock<Vec<GenerationRow>>,
    /// Refusals already logged, so a bad row in Turso is one event, not one per poll.
    logged: Mutex<HashSet<String>>,
    /// The last poll, for `/admin/status`.
    last: RwLock<PollReport>,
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

/// [`write_json`] with its failure logged: the keys and pins files, written again whenever what
/// this node trusts changes.
fn write_json_logged<T: Serialize>(p: &Path, v: &T) {
    if let Err(e) = write_json(p, v) {
        log::error!(target: "azlin::map", "{e}");
    }
}

/// The `node_events` kind of a refusal: `map_refused` for the ones the watcher pages on
/// (forged signatures, older epochs, forks, broken chains), `map` for the rest (no anchor yet,
/// a key not trusted yet, a body that does not parse).
pub fn event_kind(r: &azlin_proto::placement::sign::Refusal) -> azlin_proto::events::EventKind {
    if r.alerts() {
        azlin_proto::events::EventKind::MapRefused
    } else {
        azlin_proto::events::EventKind::Map
    }
}

/// node.toml's `[map] keys` as pins; an entry that does not parse is an event and is left out.
pub fn anchors(keys: &[String]) -> Vec<Pin> {
    keys.iter()
        .filter_map(|k| match Pin::parse_anchor(k) {
            Ok(p) => Some(p),
            Err(e) => {
                log::error!(target: "azlin::map", "node.toml [map] keys: {e}");
                None
            }
        })
        .collect()
}

impl MapState {
    /// The state from the files in the state home. A cached map whose body no longer
    /// matches its hash is dropped with an event (the disk changed under us); its memory is
    /// kept, so the node still refuses anything older.
    /// [`MapState::load`] as this build allows it: a dev build may pin the first map key it
    /// meets, a release build never ([`super::BUILD`], ARCH27 RF7). What `start` loads.
    pub fn load_as_built(cluster: &str, anchors: Vec<Pin>, dir: Option<PathBuf>) -> MapState {
        MapState::load(cluster, anchors, super::dev_build(), dir)
    }

    pub fn load(
        cluster: &str,
        anchors: Vec<Pin>,
        allow_tofu: bool,
        dir: Option<PathBuf>,
    ) -> MapState {
        let mut current = None;
        let mut remembered = Vec::new();
        let mut unreadable = Vec::new();
        if let Some(d) = &dir {
            // K5-6: a map file that does not read is not "no map yet": its memory of the newest
            // epoch would be lost and an older map taken. Recorded; s3d does not start.
            let file = match read_json_state::<MapFile>(&d.join(MAP_FILE)) {
                Read::Found(f) => Some(f),
                Read::Absent => None,
                Read::Failed(e) => {
                    unreadable.push(e);
                    None
                }
            };
            if let Some(f) = file {
                match f.row.parse() {
                    Ok(map)
                        if sign::map_hash_hex(&map) == f.memory.hash
                            && map.epoch == f.memory.epoch =>
                    {
                        current = Some(Arc::new(Current {
                            row: f.row,
                            map,
                            memory: f.memory,
                        }));
                    }
                    Ok(_) | Err(_) => {
                        log::error!(target: "azlin::map", "{}: the cached map does not match its hash; waiting for the next poll", d.join(MAP_FILE).display());
                        // keep the memory alone: an empty body never installs, but it still
                        // refuses older epochs
                        current = Some(Arc::new(Current {
                            row: MapRow {
                                cluster: f.memory.cluster.clone(),
                                epoch: f.memory.epoch,
                                body: String::new(),
                                hash: f.memory.hash.clone(),
                                key_gen: 0,
                                sig: String::new(),
                                created_at: 0,
                            },
                            map: ClusterMap::first(
                                &f.memory.cluster,
                                azlin_proto::placement::Rule::ONE_SERVER,
                                0,
                            ),
                            memory: f.memory,
                        }));
                    }
                }
            }
            remembered = match read_json_state::<Vec<GenerationRow>>(&d.join(MAP_KEYS_FILE)) {
                Read::Found(rows) => rows,
                Read::Absent => Vec::new(),
                // recorded: s3d does not start (K5-6)
                Read::Failed(e) => {
                    unreadable.push(e);
                    Vec::new()
                }
            };
        }
        MapState {
            cluster: cluster.to_string(),
            anchors,
            allow_tofu,
            dir,
            current: RwLock::new(current),
            remembered: RwLock::new(remembered),
            logged: Mutex::new(HashSet::new()),
            last: RwLock::new(PollReport::default()),
            unreadable,
        }
    }

    /// The map files that exist but did not read or decode at the start (K5-6), and the pins when
    /// they do not read now. s3d does not start while any is listed.
    pub fn unreadable_state(&self) -> Vec<String> {
        let mut out = self.unreadable.clone();
        if let Read::Failed(e) = self.pins() {
            out.push(e);
        }
        out
    }

    /// The map in use; None before the first good map (or when only its memory survived).
    pub fn current(&self) -> Option<Arc<Current>> {
        let c = self
            .current
            .read()
            .unwrap_or_else(|p| p.into_inner())
            .clone()?;
        (!c.row.body.is_empty()).then_some(c)
    }

    /// The newest epoch this node took (even when only its memory survived).
    pub fn memory(&self) -> Option<MapMemory> {
        let c = self.current.read().unwrap_or_else(|p| p.into_inner());
        c.as_ref().map(|c| c.memory.clone())
    }

    fn pins(&self) -> Read<Vec<Pin>> {
        if !self.anchors.is_empty() {
            return Read::Absent;
        }
        match &self.dir {
            Some(d) => read_json_state::<PinsFile>(&d.join(MAP_PINS_FILE)).map(|f| f.pins),
            None => Read::Absent,
        }
    }

    /// The map keys this node trusts, given Turso's `map_keys` rows; remembers what it trusted.
    pub fn trust(&self, rows: &[GenerationRow]) -> Trust {
        let remembered = self
            .remembered
            .read()
            .unwrap_or_else(|p| p.into_inner())
            .clone();
        let merged = master::merge_remembered(&remembered, rows);
        // K5-6: pins that do not read are not "none pinned": no trust on first use again,
        // nothing is trusted until they read (and they are never written over meanwhile)
        let (pins, allow_tofu) = match self.pins() {
            Read::Found(p) => (p, self.allow_tofu),
            Read::Absent => (Vec::new(), self.allow_tofu),
            Read::Failed(e) => {
                log::error!(target: "azlin::map", "{e}: the map pins do not read; no map key is trusted");
                (Vec::new(), false)
            }
        };
        let trust = sign::key_trust(&self.anchors, &pins, &merged, allow_tofu);
        let keep = sign::keys_to_remember(&trust, &merged);
        if let Some(d) = &self.dir {
            if !keep.is_empty() && keep != remembered {
                write_json_logged(&d.join(MAP_KEYS_FILE), &keep);
            }
            if self.anchors.is_empty() && !trust.trusted.is_empty() && trust.trusted != pins {
                write_json_logged(
                    &d.join(MAP_PINS_FILE),
                    &PinsFile {
                        v: 1,
                        pins: trust.trusted.clone(),
                    },
                );
            }
        }
        if !keep.is_empty() {
            *self.remembered.write().unwrap_or_else(|p| p.into_inner()) = keep;
        }
        trust
    }

    /// Judges one poll's rows: refusals become events (each once), a good newer map is saved
    /// and installed.
    pub fn judge(&self, keys: &[GenerationRow], rows: &[MapRow], now: i64) -> PollReport {
        let trust = self.trust(keys);
        let held = self.memory();
        // the held map itself, so a successor's disk moves are checked against it even when
        // Turso no longer lists the held epoch's row
        let held_map = self.current();
        let out = sign::accept_over(
            &trust,
            held.as_ref(),
            held_map.as_ref().map(|c| &c.map),
            // the generation that signed the held map: a retired key's next epoch is refused whatever
            // this node's clock says (X-DELTA-EDGE-10). When only the memory of the map is held the
            // memory's own generation does the same (`accept_over` reads it: X-DELTA-NODE5-11)
            held_map.as_ref().map(|c| c.row.key_gen),
            &self.cluster,
            rows,
            now,
        );
        for r in &out.refused {
            self.log_refusal(r);
        }
        let mut report = PollReport {
            at: UnixSecs::new(now),
            took: None,
            refused: out.refused,
            error: None,
        };
        if let Some((row, map)) = out.take {
            // the memory carries the generation that signed the map: when the cached body stops matching
            // its hash and only the memory is left, the chain's generation still never goes back
            // (X-DELTA-NODE5-11)
            let memory = MapMemory {
                cluster: self.cluster.clone(),
                epoch: map.epoch,
                hash: sign::map_hash_hex(&map),
                key_gen: Some(row.key_gen),
            };
            // K5-6: a map this node cannot remember is not taken. Taken in memory only, a restart
            // forgot its epoch and took an older one Turso still lists; the next poll tries again
            let remembered = match &self.dir {
                Some(d) => write_json(
                    &d.join(MAP_FILE),
                    &MapFile {
                        v: 1,
                        memory: memory.clone(),
                        row: row.clone(),
                    },
                ),
                None => Ok(()),
            };
            if let Err(e) = remembered {
                self.event_once(
                    &format!("{}:unwritten", map.epoch),
                    format!(
                        "cluster map {} epoch {} not taken: it cannot be remembered ({e}); the next poll tries again",
                        self.cluster, map.epoch
                    ),
                );
                report.error = Some(format!("the map file could not be written: {e}"));
                *self.last.write().unwrap_or_else(|p| p.into_inner()) = report.clone();
                return report;
            }
            log::info!(target: "azlin::map", "cluster map {} epoch {} taken (signed by map key g{})", self.cluster, map.epoch, row.key_gen);
            report.took = Some(map.epoch);
            *self.current.write().unwrap_or_else(|p| p.into_inner()) =
                Some(Arc::new(Current { row, map, memory }));
        }
        *self.last.write().unwrap_or_else(|p| p.into_inner()) = report.clone();
        report
    }

    /// A `map_refused` event (the watcher pages on it), once per `key` while it repeats.
    fn event_once(&self, key: &str, msg: String) {
        {
            let mut logged = self.logged.lock().unwrap_or_else(|p| p.into_inner());
            if logged.len() >= MAX_LOGGED {
                logged.clear();
            }
            if !logged.insert(key.to_string()) {
                return;
            }
        }
        crate::event!(log::Level::Error, "map_refused", "{msg}");
    }

    fn log_refusal(&self, r: &MapRefusal) {
        let key = format!("{}:{:?}", r.epoch, r.refusal);
        {
            let mut logged = self.logged.lock().unwrap_or_else(|p| p.into_inner());
            if logged.len() >= MAX_LOGGED {
                logged.clear();
            }
            if !logged.insert(key) {
                return;
            }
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
                    last.error.as_deref() != Some(msg.as_str())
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
                *self.last.write().unwrap_or_else(|p| p.into_inner()) = report.clone();
                return report;
            }
        };
        let keys: Vec<GenerationRow> = keys.iter().filter_map(rows::row_generation).collect();
        let maps: Vec<MapRow> = maps
            .iter()
            .map(|r| MapRow {
                cluster: r.str("cluster"),
                epoch: u64::try_from(r.i64("epoch")).unwrap_or(0),
                body: r.str("body"),
                hash: r.str("hash"),
                key_gen: u32::try_from(r.i64("key_gen")).unwrap_or(u32::MAX),
                sig: r.str("sig"),
                created_at: r.i64("created_at"),
            })
            .collect();
        self.judge(&keys, &maps, now)
    }

    /// For `/admin/status` `cluster_map`: the epoch in use, its hash, and the last poll.
    pub fn status(&self) -> azlin_proto::admin_doc::HeldMap {
        let last = self.last.read().unwrap_or_else(|p| p.into_inner()).clone();
        let mem = self.memory();
        azlin_proto::admin_doc::HeldMap {
            cluster: self.cluster.clone(),
            epoch: mem.as_ref().map(|m| m.epoch),
            hash: mem.as_ref().map(|m| m.hash.clone()),
            usable: self.current().is_some(),
            anchored: !self.anchors.is_empty(),
            last_poll: last,
        }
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
