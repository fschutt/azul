//! The cluster map as a node sees it. Every control poll reads the operator's map keys and the newest signed maps of the node's cluster
//! from Turso and checks them: a map key that the cluster's root key vouches for, both of its signatures, the epoch, the hash chain
//! (`azlin_cluster_map::sign`). The newest good map is kept in the state home with its epoch and its hash, so deleting rows in Turso, or
//! restoring that database from an old backup, brings no older map back, also not after a restart. A forged or a forked map is refused
//! with an event, and a node without Turso keeps the map it has.
//!
//! **Two valid maps with one number.** A node that has seen both keeps the map it has, takes no later one and deletes nothing
//! ([`MapState::may_delete`]) until a map with the word of the root key says which one counts. It writes that down beside its map, so
//! a restart changes nothing, and neither does a row that has gone from the database.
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
use azlin_proto::placement::mark::MapMark;
use azlin_proto::placement::names::{ClusterName, RootId};
use azlin_proto::placement::open::{SignedMap, SignedSeeds};
use azlin_proto::placement::rows::{key_row, map_row, Walk, FROM_THE_TOP, POLL_BUDGET};
use azlin_proto::placement::sign::{
    self, key_trust, Dispute, Issuer, KeyRow, MapMemory, MapRefusal, MapRow, MapTrust, Refusal,
    MAX_BODY,
};
use azlin_proto::placement::ClusterMap;
use bytes::Bytes;
use serde::{Deserialize, Serialize};

use super::control::read_json_state;
use super::native::pay::Listed;
use super::BuildKind;
use crate::util::http::ControlClient;
use azlin_proto::units::{Secs, UnixSecs};

pub mod prices;

/// The statement that reads a page of the maps.
pub(crate) use azlin_proto::placement::rows::maps_sql as poll_maps_sql;

/// The map this node took last and its memory, in the state home.
pub const MAP_FILE: &str = "cluster-map.json";
/// The root key that a dev build kept because it saw it first.
pub const MAP_PINS_FILE: &str = "map-trust.json";
/// The map-key rows this node trusted, so deleting a newer key's row cannot bring back an older
/// key.
pub const MAP_KEYS_FILE: &str = "map-keys.json";

/// At most this many map-key generations are read per poll.
pub(super) const MAX_KEY_ROWS: usize = 64;
/// At most this many distinct refusals are remembered as already logged; then the memory starts
/// over (a refusal is logged again at most once per this many others).
const MAX_LOGGED: usize = 256;
/// So often an open dispute about two maps is an event again. The watcher pages for the events of the last 24 hours, so the page
/// stays while the dispute is open.
const DISPUTE_AGAIN: Secs = Secs::hours(6);

/// Bytes that a node hands out as they are: whoever gets them checks them himself (`azlin_cluster_map::open`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Signed {
    pub mark: MapMark,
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
    /// The signed bytes would be longer than anybody reads, or the map has the number 0.
    pub fn of(row: MapRow, map: ClusterMap, key: KeyRow) -> Result<Current, String> {
        let memory = MapMemory::of(&row, &map);
        let mark = memory.mark().map_err(|e| e.to_string())?;
        let hand = |bytes: Vec<u8>| {
            Arc::new(Signed {
                mark,
                bytes: bytes.into(),
            })
        };
        let signed = SignedMap::of(&row, &key).to_bytes().map(hand);
        let seeds = SignedSeeds::of(&row, &map, &key).to_bytes().map(hand);
        let signed = signed.map_err(|e| e.to_string())?;
        let seeds = seeds.map_err(|e| e.to_string())?;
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
        /// The rest of the file as it was read. It is written back with the memory.
        copy: Box<(MapRow, KeyRow)>,
    },
    Map(Arc<Current>),
}

impl Held {
    fn memory(&self) -> Option<&MapMemory> {
        match self {
            Held::NoMap => None,
            Held::OnlyMemory { memory, .. } => Some(memory),
            Held::Map(current) => Some(&current.memory),
        }
    }

    /// The same map with `dispute` in its memory; a node without a map has nowhere to keep one.
    fn with_dispute(&self, dispute: Dispute) -> Held {
        let mut held = self.clone();
        match &mut held {
            Held::NoMap => {}
            Held::OnlyMemory { memory, .. } => memory.dispute = Some(dispute),
            Held::Map(current) => Arc::make_mut(current).memory.dispute = Some(dispute),
        }
        held
    }

    /// What stands in [`MAP_FILE`] for it.
    fn file(&self, anew_from: Option<i64>) -> Option<MapFile> {
        let (row, key) = match self {
            Held::NoMap => return None,
            Held::OnlyMemory { copy, .. } => (&copy.0, &copy.1),
            Held::Map(current) => (&current.row, &current.key),
        };
        Some(MapFile {
            memory: self.memory()?.clone(),
            row: row.clone(),
            key: key.clone(),
            anew_from,
        })
    }
}

/// What became of a map that another server offered ([`MapState::offered`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Offered {
    /// It is the map of this server from now on.
    Took(MapMark),
    /// This server uses that one already.
    Same,
    /// This server has a newer one, and the other server may ask for it.
    Older,
    /// It does not count here, or two maps are in dispute.
    Refused(Refusal),
    /// It counts, and the disk of this server did not take it. The map before stays in use, and it may be offered again.
    NotWritten,
}

/// Whether this node may delete a piece or an old copy now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MayDelete {
    Yes,
    /// Two valid maps have one number. By the one that turns out to count, this may be the place where a piece belongs.
    No(Dispute),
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
    /// When the time of everything in the trash started anew ([`MapState::anew_from`]). It stays with the next maps.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    anew_from: Option<i64>,
}

impl MapFile {
    /// The map in the file, checked like one from the database. The time does not count here: a map that was taken while its key still
    /// signed stays the map of the cluster after that key has ended.
    fn checked(self, issuer: Option<&Issuer>) -> Held {
        let MapFile {
            memory, row, key, ..
        } = self;
        let trust = key_trust(issuer, &[], std::slice::from_ref(&key));
        let copy = Box::new((row.clone(), key.clone()));
        let current = sign::verify_taken(&trust, &row)
            .map_err(|refusal| refusal.to_string())
            .and_then(|map| Current::of(row, map, key));
        let why = match current {
            // the file has the dispute that is open, too, and the row says nothing about it
            Ok(current) if current.memory.same_map(&memory) => {
                return Held::Map(Arc::new(Current { memory, ..current }))
            }
            Ok(_) => "it is not the map that was taken".to_string(),
            Err(why) => why,
        };
        Held::OnlyMemory { memory, why, copy }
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
    const fn id(&self) -> Option<RootId> {
        match self {
            Root::NodeToml(id) | Root::FirstSeen(id) => Some(*id),
            Root::NoneSeen | Root::Nobody => None,
        }
    }

    /// Whose word this node believes: the root key's, about the map keys of `cluster` alone. None as well when `cluster` is no name that a
    /// cluster can have: no key signs for such a one.
    fn issuer(&self, cluster: &str) -> Option<Issuer> {
        Some(Issuer {
            root: self.id()?,
            cluster: ClusterName::parse(cluster).ok()?,
        })
    }
}

/// The rows of the map keys this node has trusted, and whether [`MAP_KEYS_FILE`] has them too.
struct KeptKeys {
    rows: Vec<KeyRow>,
    file: KeysFile,
}

/// How a file of the state home stands to what is in memory.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum KeysFile {
    /// It has the same, or this node keeps no files.
    Same,
    /// The last write failed (a full disk): the next poll writes again. Were it left at that, this node would
    /// not know generation 2 of the map key after a restart, and with its row gone from the database generation 1 would
    /// count again. A dispute about two maps would be forgotten in the same way.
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
    /// Whether [`MAP_FILE`] has the dispute that is open. A map itself is written before it is used.
    dispute_file: Mutex<KeysFile>,
    anew_from: RwLock<Option<i64>>,
    /// The map-key rows trusted before ([`MAP_KEYS_FILE`]).
    remembered: RwLock<KeptKeys>,
    /// Held while a map is judged. A poll and a map from another server can come together, and the older of the two must not be
    /// written over the newer one.
    judging: Mutex<()>,
    /// Refusals already logged, so a bad row in Turso is one event, not one per poll.
    logged: Mutex<HashSet<String>>,
    /// Where the next poll goes on when the newest rows of the database are no maps.
    walk: Mutex<Walk>,
    /// The last poll, for `/admin/status`; none before the first one.
    last: RwLock<Option<PollReport>>,
    /// Files that exist but did not read at the start ([`MapState::unreadable_state`]).
    unreadable: Vec<String>,
    /// The prices, which the same map keys sign.
    prices: prices::PriceState,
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
    /// The state from the files in the state home. `cluster` and `root` are the ones that node.toml names: a map key counts when that root
    /// key vouches for it in that cluster. Without a root a dev build keeps the first root that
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
        let (held, anew_from) = match files.read::<MapFile>(MAP_FILE) {
            Read::Found(f) => {
                let anew_from = f.anew_from;
                (f.checked(root.issuer(cluster).as_ref()), anew_from)
            }
            Read::Absent | Read::Failed(_) => (Held::NoMap, None),
        };
        if let Held::OnlyMemory { memory, why, .. } = &held {
            log::error!(target: "azlin::map", "{MAP_FILE}: the copy of map {} does not count ({why}); waiting for the next poll", memory.epoch);
        }
        let unreadable = files.unreadable;
        let trust = key_trust(root.issuer(cluster).as_ref(), &[], &remembered);
        let now = UnixSecs::new(crate::util::now());
        let prices = prices::PriceState::load(dir.clone(), &trust, now);
        MapState {
            cluster: cluster.to_string(),
            root: RwLock::new(root),
            dir,
            held: RwLock::new(held),
            dispute_file: Mutex::new(KeysFile::Same),
            anew_from: RwLock::new(anew_from),
            remembered: RwLock::new(KeptKeys {
                rows: remembered,
                file: KeysFile::Same,
            }),
            judging: Mutex::new(()),
            logged: Mutex::new(HashSet::new()),
            walk: Mutex::new(Walk::default()),
            last: RwLock::new(None),
            unreadable,
            prices,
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
        self.held().memory().cloned()
    }

    /// Whether a piece or an old copy may be deleted now. Whoever deletes asks before each one; it reads one lock and nothing else. The
    /// answer is right from the start on, since [`MapState::load`] reads the dispute with the map. A node without a map deletes: it
    /// has seen no two of them.
    pub fn may_delete(&self) -> MayDelete {
        self.dispute().map_or(MayDelete::Yes, MayDelete::No)
    }

    /// Two valid maps with one number that this node has seen, while nobody with the root key has said which one counts.
    pub fn dispute(&self) -> Option<Dispute> {
        let held = self.held.read().unwrap_or_else(|p| p.into_inner());
        held.memory()?.dispute.clone()
    }

    /// The moment from which the time of everything in the trash counts anew: this node took a map then that settled a dispute, or it had not
    /// seen the maps before it ([`sign::Outcome::anew_from`]). Whoever deletes something after a time counts from the later of
    /// the two, this moment or the thing's own. None: there was no such map.
    pub fn anew_from(&self) -> Option<i64> {
        *self.anew_from.read().unwrap_or_else(|p| p.into_inner())
    }

    /// Opens or ends a dispute without a poll, so that a test can ask what happens during one.
    #[cfg(test)]
    pub(crate) fn set_dispute(&self, dispute: Option<Dispute>) {
        let mut held = self.held.write().unwrap_or_else(|p| p.into_inner());
        match &mut *held {
            Held::NoMap => panic!("a node without a map has no dispute"),
            Held::OnlyMemory { memory, .. } => memory.dispute = dispute,
            Held::Map(current) => Arc::make_mut(current).memory.dispute = dispute,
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

    /// What the operator signed about prices. `NotKnown`: this node has read none yet, or none of what is there counts.
    pub fn prices(&self) -> Known<Listed> {
        self.prices.listed()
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

    /// The root key that this node starts from, and its cluster: the one that node.toml names, or the one that a dev build has kept. It is
    /// there before the first map, and when the copy of the map does not hold. None: nobody named one, and none was seen.
    pub fn starts_from(&self) -> Option<Issuer> {
        let root = *self.root.read().unwrap_or_else(|p| p.into_inner());
        root.issuer(&self.cluster)
    }

    /// The same root key, chosen now if it has to be. A dev build that has seen no root key keeps the first one that vouches in
    /// `rows` for a key of this cluster, and only when it can write it down: after a restart it would take another one.
    fn issuer(&self, rows: &[KeyRow]) -> Option<Issuer> {
        let mut root = self.root.write().unwrap_or_else(|p| p.into_inner());
        match *root {
            Root::NodeToml(_) | Root::FirstSeen(_) | Root::Nobody => root.issuer(&self.cluster),
            Root::NoneSeen => {
                let ours = |issuer: &Issuer| issuer.cluster.as_str() == self.cluster;
                let vouches =
                    |issuer: &Issuer| !key_trust(Some(issuer), &[], rows).trusted().is_empty();
                let mut claimed = rows.iter().filter_map(KeyRow::claimed_issuer);
                let id = claimed.find(|issuer| ours(issuer) && vouches(issuer))?.root;
                if let Some(dir) = &self.dir {
                    if let Err(e) = write_json(&dir.join(MAP_PINS_FILE), &RootFile { root: id }) {
                        log::error!(target: "azlin::map", "the first root key is not taken: {e}");
                        return None;
                    }
                }
                log::warn!(target: "azlin::map", "node.toml names no root key: this dev build keeps the first one it saw, {id}");
                *root = Root::FirstSeen(id);
                root.issuer(&self.cluster)
            }
        }
    }

    /// The map keys this node trusts, given Turso's `map_keys` rows; remembers what it trusted.
    pub fn trust(&self, rows: &[KeyRow]) -> MapTrust {
        let issuer = self.issuer(rows);
        let mut kept = self.remembered.write().unwrap_or_else(|p| p.into_inner());
        let trust = key_trust(issuer.as_ref(), &kept.rows, rows);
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
        let report = self.judged(keys, rows, now, |_| true);
        *self.last.write().unwrap_or_else(|p| p.into_inner()) = Some(report.clone());
        report
    }

    /// The rows of the map keys that this server believes, to go with its map to another server. They are all of them: the generation
    /// that signed the map may be one that the other server has not seen.
    pub fn key_rows(&self) -> Vec<KeyRow> {
        let kept = self.remembered.read().unwrap_or_else(|p| p.into_inner());
        kept.rows.clone()
    }

    /// Judges the map that another server uses, `row`, with the map keys that came along. It counts by the same rules as a row of the
    /// database, so a server that cannot reach the database hears of a new map all the same, and whoever took over a server can make
    /// nobody take a map that the operator did not sign.
    ///
    /// A map with the number of the one in use and other content opens the dispute about the two, as in a poll. An older one is no
    /// event: the other server is behind, and that is its own business.
    pub fn offered(&self, keys: &[KeyRow], row: &MapRow, now: i64) -> Offered {
        if row.cluster != self.cluster {
            return Offered::Refused(Refusal::OtherCluster);
        }
        if let Held::Map(current) = self.held() {
            let memory = &current.memory;
            if (memory.epoch, memory.hash) == (row.epoch, row.hash_of_body()) {
                return Offered::Same;
            }
        }
        let keys = keys.get(..MAX_KEY_ROWS).unwrap_or(keys);
        let rows = std::slice::from_ref(row);
        let report = self.judged(keys, rows, now, |refusal| {
            !matches!(refusal, Refusal::Older { .. })
        });
        if report.error.is_some() {
            return Offered::NotWritten;
        }
        if report.took.is_some() {
            // the number of a map that counts is never 0
            return self
                .memory()
                .and_then(|memory| memory.mark().ok())
                .map_or(Offered::NotWritten, Offered::Took);
        }
        match report.refused.into_iter().next() {
            Some(refused) => Offered::Refused(refused.refusal),
            None => Offered::Older,
        }
    }

    /// Judges `rows`. The refusals for which `counts` says no are neither logged nor in the report.
    fn judged(
        &self,
        keys: &[KeyRow],
        rows: &[MapRow],
        now: i64,
        counts: impl Fn(&Refusal) -> bool,
    ) -> PollReport {
        let _one_at_a_time = self.judging.lock().unwrap_or_else(|p| p.into_inner());
        self.not_ahead(UnixSecs::new(now));
        let trust = self.trust(keys);
        // the held map itself, so a successor's disks and servers are checked against it even when Turso no
        // longer lists the held epoch's row; its memory alone does what it can (X-DELTA-NODE5-11)
        let held = self.held();
        let (memory, map) = match &held {
            Held::NoMap => (None, None),
            Held::OnlyMemory { memory, .. } => (Some(memory), None),
            Held::Map(current) => (Some(&current.memory), Some(&current.map)),
        };
        let mut out = sign::accept_over(&trust, memory, map, &self.cluster, rows, now);
        out.refused.retain(|r| counts(&r.refusal));
        for r in &out.refused {
            self.log_refusal(r, UnixSecs::new(now));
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
            match self.install(&trust, row, map, out.dispute.clone(), out.anew_from) {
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
        if let Some(dispute) = out.dispute {
            self.keep_dispute(dispute);
        }
        report
    }

    /// Corrects [`MapState::anew_from`] when it lies ahead of `now`: this node took the map with a clock that was ahead, e.g. in the year
    /// 2100, and nothing would leave the trash until then. The time starts anew now instead, but not before the date of the map that is
    /// held: a clock that is behind must not make it earlier than the dispute was settled.
    fn not_ahead(&self, now: UnixSecs) {
        let now = now.get();
        let Some(anew_from) = self.anew_from().filter(|from| *from > now) else {
            return;
        };
        let Some(mut file) = self.held().file(None) else {
            return;
        };
        let latest = now.max(file.row.created_at);
        if anew_from <= latest {
            return;
        }
        file.anew_from = Some(latest);
        *self.anew_from.write().unwrap_or_else(|p| p.into_inner()) = file.anew_from;
        let written = self
            .dir
            .as_ref()
            .map(|dir| write_json(&dir.join(MAP_FILE), &file));
        // when it is not written, the next start corrects it again
        if let Some(Err(e)) = written {
            log::error!(target: "azlin::map", "from when the time of the trash counts is not written down: {e}");
        }
    }

    /// From here on nothing is deleted, and it is written down. When the disk does not take it, the dispute counts all the same and
    /// the next poll writes again. Only [`MapState::install`] ends one, with the map that settles it.
    fn keep_dispute(&self, dispute: Dispute) {
        let mut file = self.dispute_file.lock().unwrap_or_else(|p| p.into_inner());
        let held = self.held();
        let known = held.memory().and_then(|memory| memory.dispute.as_ref()) == Some(&dispute);
        if known && *file == KeysFile::Same {
            return;
        }
        let held = held.with_dispute(dispute);
        *self.held.write().unwrap_or_else(|p| p.into_inner()) = held.clone();
        let (Some(dir), Some(kept)) = (&self.dir, held.file(self.anew_from())) else {
            return;
        };
        *file = match write_json(&dir.join(MAP_FILE), &kept) {
            Ok(()) => KeysFile::Same,
            Err(e) => {
                log::error!(target: "azlin::map", "the dispute about two maps is not written down: {e}; the next poll writes it again");
                KeysFile::Behind
            }
        };
    }

    /// Writes the map down and uses it from then on, in this order. `dispute`: the one that is open about a number above it.
    /// `anew_from`: when the time of the trash starts anew with this map.
    fn install(
        &self,
        trust: &MapTrust,
        row: MapRow,
        map: ClusterMap,
        dispute: Option<Dispute>,
        anew_from: Option<i64>,
    ) -> Result<(), String> {
        let key = trust.rows().iter().find(|k| k.gen == row.key_gen);
        let key = key.ok_or("the row of its map key is gone")?.clone();
        let anew_from = anew_from.max(self.anew_from());
        let mut current = Current::of(row, map, key)?;
        current.memory.dispute = dispute;
        let (epoch, key_gen) = (current.map.epoch, current.key.gen);
        let held = Held::Map(Arc::new(current));
        if let (Some(d), Some(file)) = (&self.dir, held.file(anew_from)) {
            write_json(&d.join(MAP_FILE), &file)?;
        }
        log::info!(target: "azlin::map", "cluster map {} epoch {epoch} taken (signed by map key g{key_gen})", self.cluster);
        // the time first: whoever asks between the two still finds the dispute, and deletes nothing
        *self.anew_from.write().unwrap_or_else(|p| p.into_inner()) = anew_from;
        *self.held.write().unwrap_or_else(|p| p.into_inner()) = held;
        *self.dispute_file.lock().unwrap_or_else(|p| p.into_inner()) = KeysFile::Same;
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

    /// Whether `r` is to be logged at `now`: an open dispute again and again, everything else once.
    fn is_new(&self, r: &MapRefusal, now: UnixSecs) -> bool {
        let round = match r.refusal {
            Refusal::Disputed { .. } => now.get().div_euclid(DISPUTE_AGAIN.to_i64()),
            Refusal::NoTrustedKey
            | Refusal::Unsigned
            | Refusal::UntrustedKey { .. }
            | Refusal::BadSignature { .. }
            | Refusal::RetiredKey { .. }
            | Refusal::NotItsUse { .. }
            | Refusal::NewerRelease { .. }
            | Refusal::BadBody { .. }
            | Refusal::HashMismatch
            | Refusal::WrongRow { .. }
            | Refusal::OtherRoot
            | Refusal::OtherCluster
            | Refusal::Older { .. }
            | Refusal::AllGone { .. }
            | Refusal::Fork { .. }
            | Refusal::BadSettlement { .. }
            | Refusal::BrokenChain { .. }
            | Refusal::BadTransition { .. }
            | Refusal::DroppedDisk { .. }
            | Refusal::ServerBack { .. }
            | Refusal::DroppedServer { .. }
            | Refusal::OtherKeys { .. }
            | Refusal::OlderFormats { .. }
            | Refusal::LowerKeyNumbers { .. }
            | Refusal::DroppedKeyNumbers { .. } => 0,
        };
        self.first_time(format!("{}:{round}:{:?}", r.epoch, r.refusal))
    }

    fn log_refusal(&self, r: &MapRefusal, now: UnixSecs) {
        if !self.is_new(r, now) {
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

    /// The rows for one look at the maps: the newest page, and one page more when no row of the newest one can be a map ([`Walk`]). `page`
    /// reads the page whose highest number is the given one.
    ///
    /// It asks for the newest rows and not only for those from the held epoch on: when the newest one is older than what this node holds,
    /// because a row was deleted or the database was restored from an old backup, [`MapState::judge`] sees that and says so.
    async fn read_maps<E, F>(
        &self,
        keys: &[KeyRow],
        now: i64,
        page: impl Fn(i64) -> F,
    ) -> Result<Vec<MapRow>, E>
    where
        F: std::future::Future<Output = Result<Vec<MapRow>, E>>,
    {
        let trust = self.trust(keys);
        let memory = self.memory();
        let found = |rows: &[MapRow]| {
            let may_be = |row: &MapRow| sign::may_be_newest(&trust, memory.as_ref(), row, now);
            rows.iter().any(|row| may_be(row).is_ok())
        };
        let mut rows = page(FROM_THE_TOP).await?;
        let mut walk = *self.walk.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(top) = walk.second_page(&rows, found(&rows)) {
            let second = page(top).await?;
            walk.read(&second, found(&second));
            rows.extend(second);
        }
        *self.walk.lock().unwrap_or_else(|p| p.into_inner()) = walk;
        Ok(rows)
    }

    /// One poll: the map keys, then the maps. A failed read keeps the map in use.
    pub async fn poll(&self, c: &ControlClient, now: i64) -> PollReport {
        let page = |top: i64| async move {
            let args = args![
                MAX_BODY as i64,
                self.cluster.as_str(),
                POLL_BUDGET.to_i64(),
                top
            ];
            let rows = c.query(&poll_maps_sql(), args).await?;
            Ok::<Vec<MapRow>, azlin_proto::hrana::HranaError>(rows.iter().map(map_row).collect())
        };
        let read = async {
            let keys = format!("select * from map_keys order by gen limit {MAX_KEY_ROWS}");
            let keys = c.query(&keys, vec![]).await?;
            let keys: Vec<KeyRow> = keys.iter().filter_map(key_row).collect();
            let maps = self.read_maps(&keys, now, page).await?;
            Ok::<_, azlin_proto::hrana::HranaError>((keys, maps))
        };
        let (keys, maps) = match read.await {
            Ok(both) => both,
            Err(e) => {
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
        let report = self.judge(&keys, &maps, now);
        let trust = self.trust(&keys);
        for line in self.prices.poll(c, &trust, UnixSecs::new(now)).await {
            if self.first_time(format!("prices {line}")) {
                log::warn!(target: "azlin::map", "{line}");
            }
        }
        report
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
            dispute: mem.as_ref().and_then(|m| m.dispute.clone()),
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
    let mut good = listed.filter_map(|r| Some((r, sign::verify_taken(trust, r).ok()?)));
    good.find(|(row, map)| MapMemory::of(row, map).same_map(memory))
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

#[cfg(test)]
#[path = "map_tests.rs"]
mod tests;
