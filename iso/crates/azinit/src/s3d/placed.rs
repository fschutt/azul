//! Placed storage on this node: the cluster map decides where shards go, the metadata group
//! commits objects with their shards' receipts.
//!
//! - [`meta_paths`]: where the metadata group keeps its files (the SSD, a mirror of the Raft log).
//! - [`map_group`]: the metadata group is every server of the map, and as many of them vote as it says, of those that may.
//! - [`MapCache`]: the newest verified map, prepared for placing and checking receipts; the shard
//!   RPCs check puts against it.
//! - [`try_open`]: once the map names this server's disks, their shard store opens and the node
//!   serves the shard RPCs and writes and reads placed chunks.
//! - [`write_body`], [`read_part`]: the S3 front's body write and placed read.
//! - [`check_proof`]: the leader's check of a placed commit's receipts before it is logged.
//! - [`care_loop`]: the hourly snapshot, quick check and index copies.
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

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use azlin_proto::ingest::{bucket_id, AckRefusal};
use azlin_proto::node_toml::MetaToml;
use azlin_proto::outcome::{Read, ReadFailed};
use azlin_proto::pghealth::AwayMark;
use azlin_proto::placement::liveness::{self, Liveness, OutSet, Subject};
use azlin_proto::placement::map::{ClusterMap, DiskId, DiskState, ServerState};
use azlin_proto::placement::names::MapHash;
use azlin_proto::placement::sign::Dispute;
use azlin_proto::raft::{
    ChunkRef, LiveFact, ObjectMeta, PartMeta, Proof, QuotaCheck, RaftRequest, RaftResponse,
    SESSION_SECS,
};
use azlin_proto::receipt::Receipt;
use azlin_proto::units::{ByteSize, Secs, UnixSecs};
use bytes::Bytes;
use openraft::BasicNode;
use tokio::time::Instant;

use super::cluster::shards::{MapView, ShardService};
use super::control::Control;
use super::ingest::{self, Placed, StoreShards};
use super::map::{MapState, MayDelete};
use super::pg::check::Known;
use super::pg::unsaved::Freshness;
use super::pg::ClusterView;
use super::raft::ProposeError;
use super::store::shard::index::IndexConfig;
use super::store::shard::{AskDelete, BurnInGate, DiskSpec, ShardConfig, ShardStore};
use super::{Node, NodeError};
use crate::util::now;

/// How often the metadata group snapshots and checks itself, and the disks' indexes are copied.
const CARE_EVERY: Duration = Duration::from_secs(3600);
/// How often a node without its shard store looks at the map again.
const OPEN_EVERY: Duration = Duration::from_secs(10);
/// At most one out-of-cycle map fetch per this many seconds when a request names a newer epoch.
const FETCH_SPACING_SECS: i64 = 5;
/// The volume size of process-mode disks: directories on a developer's machine.
const PROCESS_VOLUME_BYTES: u64 = 64 << 20;

/// Where the metadata group's files are.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MetaPaths {
    /// raft.db, meta.db and the snapshots.
    pub dir: PathBuf,
    /// The Raft log's and the snapshots' second copy, on another device; none on a node with one
    /// data disk and no SSD.
    pub mirror: Option<PathBuf>,
    /// Where the data disks' indexes go: the SSD; none for each index on its own disk.
    pub indexes: Option<PathBuf>,
}

/// The metadata group's files for node.toml's `[meta]` and the mounted data disks (`data`, in
/// label order): on the SSD with the log mirrored on a data disk, or, without an SSD, on one data
/// disk with the mirror on another. Files a disk already holds (`meta/raft.db`,
/// `meta-mirror/raft.db`) stay where they are, whichever disk mounted first: a boot without the
/// disk that held `meta/` opens the mirror (the log comes back from it), never an empty group on
/// the next disk (R01). A disk that cannot be looked at (its stat fails: EIO, EACCES) is not a disk
/// that holds no group files: that is an error, and the start does not go on to put the group on
/// the next disk (X-DELTA-INTEGRITY3-12; `Path::exists` read every failed stat as "none here").
pub fn meta_paths(meta: &MetaToml, data: &[PathBuf]) -> std::io::Result<MetaPaths> {
    let first = data.first().cloned().unwrap_or_default();
    let named_mirror = meta.mirror.as_deref().map(PathBuf::from);
    match meta.dir.as_deref().filter(|d| !d.trim().is_empty()) {
        Some(ssd) => {
            let ssd = Path::new(ssd);
            let mirror_root = match named_mirror {
                Some(m) => m,
                None => first_holding(data, "meta-mirror", None)?
                    .cloned()
                    .unwrap_or(first),
            };
            Ok(MetaPaths {
                dir: ssd.join("meta"),
                mirror: Some(mirror_root.join("meta-mirror")),
                indexes: Some(ssd.join("index")),
            })
        }
        None => {
            let held = first_holding(data, "meta", None)?;
            let mirror = match named_mirror {
                Some(m) => Some(m),
                None => first_holding(data, "meta-mirror", held)?.cloned(),
            };
            let primary = held
                .cloned()
                .or_else(|| data.iter().find(|d| Some(*d) != mirror.as_ref()).cloned())
                .unwrap_or(first);
            let mirror = mirror.or_else(|| data.iter().find(|d| **d != primary).cloned());
            Ok(MetaPaths {
                dir: primary.join("meta"),
                mirror: mirror.map(|m| m.join("meta-mirror")),
                indexes: None,
            })
        }
    }
}

/// The first of `data` (but `skip`) that holds `<sub>/raft.db`; none when every one was looked at and
/// none does; an error when a disk cannot be looked at ([`crate::util::present::present`]).
fn first_holding<'a>(
    data: &'a [PathBuf],
    sub: &str,
    skip: Option<&PathBuf>,
) -> std::io::Result<Option<&'a PathBuf>> {
    for d in data {
        if Some(d) == skip {
            continue;
        }
        let log = d.join(sub).join("raft.db");
        let here = crate::util::present::present(&log).map_err(|e| {
            std::io::Error::new(
                e.kind(),
                format!(
                    "{}: whether this disk holds the metadata group's files is not known: {e}",
                    log.display()
                ),
            )
        })?;
        if here {
            return Ok(Some(d));
        }
    }
    Ok(None)
}

/// The metadata group as the map gives it: every server that it lists and did not remove, at its cluster address, and as many voters
/// as it says, of the servers that may vote, one of each datacenter first ([`ClusterMap::voting`]). A server without a vote has shards
/// too, and only a copy of the metadata tells it which of them a saved file has. A server added after the first map waits for the
/// group's leader to add it, and never forms a group of its own from its one-node block. None when the map lists no server: the block's
/// rows decide then.
pub fn map_group(map: &ClusterMap) -> Option<super::raft::Group> {
    let servers = map.members().map(|s| {
        let addr = s.cluster_addr.clone();
        (u64::from(s.id), BasicNode { addr })
    });
    let voters = map.voting().into_iter().map(u64::from).collect();
    super::raft::Group::new(voters, servers.collect())
}

/// Where to dial a server the block's node rows do not know (another block's, or one the map
/// alone names): its cluster address in the map.
pub fn map_dial(map: &ClusterMap, node: u64) -> Option<String> {
    let id = u32::try_from(node).ok()?;
    map.server(id)
        .map(|s| s.cluster_addr.clone())
        .filter(|a| !a.is_empty())
}

/// Whether the map says that a server was removed. One that it does not list was not: the block's rows
/// speak for it.
pub fn map_removed(map: &ClusterMap, node: u64) -> bool {
    let id = u32::try_from(node).ok();
    match id.and_then(|id| map.server(id)).map(|s| s.state) {
        Some(ServerState::Removed) => true,
        Some(ServerState::Member) | None => false,
    }
}

/// Whether a node that knows its voters or not may vote for `candidate`. One that knows none has no log to hold against the
/// candidate's: it would make a server that was removed the leader, and take over what the group decided before the removal. A
/// removed leader that sends a new server the log needs no vote of it.
pub fn may_vote_for(map: Option<&ClusterMap>, knows_voters: bool, candidate: u64) -> bool {
    knows_voters || !map.is_some_and(|map| map_removed(map, candidate))
}

/// The signing keys of the map's servers, by server: the map is signed with the operator's map key, so
/// it vouches for them as the node rows do. One whose key does not parse is left out.
pub fn map_keys(map: &ClusterMap) -> Vec<(u64, [u8; 32])> {
    map.members()
        .filter_map(|s| {
            let key = azlin_proto::keys::ed::verifying_key_from_b64(&s.sign_pubkey).ok()?;
            Some((u64::from(s.id), key.to_bytes()))
        })
        .collect()
}

/// Whether a liveness report speaks only of the reporter's own disks, and of its own server only
/// to put it into maintenance: what a server that does not lead may report. Other servers and
/// the datacenters are the leader's judgement alone, so a server cut off from the others cannot
/// declare them down.
pub fn own_report_ok(map: &ClusterMap, server: u32, entries: &[(Subject, Liveness)]) -> bool {
    entries.iter().all(|(s, l)| match s {
        Subject::Disk(d) => map.disk(*d).is_some_and(|k| k.server == server),
        Subject::Server(id) => *id == server && matches!(l, Liveness::Maintenance { .. }),
        Subject::Dc(_) => false,
    })
}

/// This server's own maintenance fact while its flag holds (`until`, unix seconds; 0 for none):
/// its report carries it, and once the flag ended or the server restarted (the flag lives in
/// memory) its next report no longer does, which clears it in the group's table.
pub fn own_server(me: u32, until: i64, now: i64) -> Option<(Subject, Liveness)> {
    (until > now).then_some((Subject::Server(me), Liveness::Maintenance { until }))
}

/// The maintenance flags the group's table holds for servers, by server, with their ends.
pub fn maintenance_flags(committed: &[(Subject, Liveness)]) -> BTreeMap<u32, i64> {
    committed
        .iter()
        .filter_map(|(s, l)| match (s, l) {
            (Subject::Server(id), Liveness::Maintenance { until }) => Some((*id, *until)),
            _ => None,
        })
        .collect()
}

/// Updates the leader's `down_since` from its pings (`reach`): a server that answered is up; one
/// that did not is down since it first did not answer this leader, or, when the group's table
/// (`committed`) holds it down already, since the time it says (K4-3). The table is what survives a
/// leader change: before, every new leader counted a dead server from its own first ping, so
/// `SERVER_OUT_SECS` started over at each change and a rolling upgrade of the group, or a leader
/// that crashed in a loop, put the rebuild off for good.
pub fn track_down(
    down_since: &mut BTreeMap<u32, i64>,
    reach: &[(u32, bool)],
    committed: &[(Subject, Liveness)],
    now: i64,
) {
    for (id, ok) in reach {
        if *ok {
            down_since.remove(id);
            continue;
        }
        down_since.entry(*id).or_insert_with(|| {
            committed
                .iter()
                .find_map(|(s, l)| match (s, l) {
                    (Subject::Server(x), Liveness::Down { since, .. }) if x == id => Some(*since),
                    _ => None,
                })
                // a time ahead of this leader's clock counts from now
                .map_or(now, |since| since.min(now))
        });
    }
}

/// The committed liveness table the leader judges the other servers with this round, and its
/// maintenance flags. A table that does not read gives none, and the leader makes no report that
/// round (K5-4): read as empty, a server in planned maintenance would be judged down, its
/// Maintenance entry overwritten, and a rebuild started for a reboot.
pub fn leader_view(
    committed: Read<Vec<(Subject, Liveness)>>,
) -> Result<(Vec<(Subject, Liveness)>, BTreeMap<u32, i64>), ReadFailed> {
    // the table is a total: never absent; were it, no flags is what it holds
    let table = committed.absent_is(Vec::new())?;
    let flags = maintenance_flags(&table);
    Ok((table, flags))
}

/// The leader's judgement of the other servers from whether they answered its pings: up, or down
/// since they first did not answer (`down_since`); a datacenter whose servers are all down is
/// down since the last of them went. A server whose maintenance flag holds (`maintenance`, from
/// the group's table) stays in maintenance, answering or not, until the flag ends: it is going
/// down on purpose (an upgrade), so nothing is rebuilt for it meanwhile. The leader never judges
/// itself or its own datacenter: it answers, and Raft keeps a leader only with a majority behind
/// it.
pub fn judge_servers(
    map: &ClusterMap,
    leader: u32,
    reach: &[(u32, bool)],
    down_since: &BTreeMap<u32, i64>,
    maintenance: &BTreeMap<u32, i64>,
    now: i64,
) -> Vec<(Subject, Liveness)> {
    let mut out = Vec::new();
    let mut dc_down: BTreeMap<u32, (usize, usize, i64)> = BTreeMap::new();
    let leader_dc = map.server(leader).map(|s| s.dc);
    for s in map.members().filter(|s| s.id != leader) {
        let answered = reach
            .iter()
            .find(|(id, _)| *id == s.id)
            .is_none_or(|(_, ok)| *ok);
        let e = dc_down.entry(s.dc).or_insert((0, 0, 0));
        e.0 += 1;
        if let Some(until) = maintenance.get(&s.id).copied().filter(|u| *u > now) {
            out.push((Subject::Server(s.id), Liveness::Maintenance { until }));
            continue;
        }
        if answered {
            out.push((Subject::Server(s.id), Liveness::Up));
        } else {
            let since = down_since.get(&s.id).copied().unwrap_or(now);
            e.1 += 1;
            e.2 = e.2.max(since);
            out.push((
                Subject::Server(s.id),
                Liveness::Down {
                    since,
                    io_errors: false,
                },
            ));
        }
    }
    for (dc, (servers, down, since)) in dc_down {
        if Some(dc) == leader_dc || servers == 0 {
            continue;
        }
        let state = if down == servers {
            Liveness::Down {
                since,
                io_errors: false,
            }
        } else {
            Liveness::Up
        };
        out.push((Subject::Dc(dc), state));
    }
    out
}

/// [`MapCache::dc_away_since`] of `overlay` under `map` at `now`.
fn dc_away_since(map: &ClusterMap, overlay: &[(Subject, Liveness)], now: i64) -> Option<i64> {
    overlay
        .iter()
        .filter_map(|(s, l)| {
            let rule = liveness::rules_of(map, *s);
            match (rule, *l) {
                (Subject::Dc(_), Liveness::Down { since, .. })
                    if liveness::writes_skip(rule, *l, now) =>
                {
                    Some(since)
                }
                _ => None,
            }
        })
        .min()
}

/// Since when a whole datacenter has not answered, in `overlay` under `map`: the oldest one counted
/// down, whether its writes still wait or already go around it ([`dc_away_since`] is the latter).
/// A server that is the only one of its datacenter is that datacenter ([`liveness::rules_of`]).
/// Planned work (maintenance) is no outage.
fn dc_down_since(map: &ClusterMap, overlay: &[(Subject, Liveness)]) -> Option<i64> {
    overlay
        .iter()
        .filter_map(|(s, l)| match (liveness::rules_of(map, *s), *l) {
            (Subject::Dc(_), Liveness::Down { since, .. }) => Some(since),
            _ => None,
        })
        .min()
}

/// The span since a datacenter was last counted down (`since`, from a monotonic clock), while the
/// cover holds it against the customer-facing S3 alerts ([`azlin_proto::alerts::DC_COVER_SECS`]);
/// none when it never was, or once the cover is over.
fn dc_cover_ago(since: Option<std::time::Duration>) -> Option<azlin_proto::units::Secs> {
    let ago = azlin_proto::units::Secs::from_duration(since?);
    (ago < azlin_proto::alerts::DC_COVER_SECS).then_some(ago)
}

/// The newest verified map with the liveness overlay applied, prepared for placing shards and
/// checking receipts; rebuilt when the epoch or what is out or skipped changes.
pub struct MapCache {
    /// The node's map state (the poll installs new epochs there).
    state: Arc<MapState>,
    /// The control plane, for an out-of-cycle poll when a peer names a newer epoch; none in tests.
    control: Option<Arc<Control>>,
    /// What the writers go around ([`liveness_loop`] keeps it current).
    overlay: Mutex<Overlay>,
    /// The prepared map, with the epoch and the out and skip sets it was built for.
    view: Mutex<Option<PreparedView>>,
    /// When the last out-of-cycle poll was asked for (unix seconds).
    asked: AtomicI64,
    /// When an overlay last showed a whole datacenter down, on the monotonic clock: a step of the
    /// node's wall clock moves neither it nor the span the node reports. Kept in memory only: a
    /// restart forgets it, and the watcher needs only one node of the block with a recent span.
    dc_down_seen: Mutex<Option<std::time::Instant>>,
    /// This server's disks its disk monitor advises draining: new shards are placed as if the
    /// map said they were draining (the PG engine moves their old ones away).
    draining: Mutex<BTreeSet<DiskId>>,
}

/// Who is away, as the writers of this server know it.
struct Overlay {
    /// The metadata group's liveness table as read last.
    table: ClusterView,
    /// [`ClusterView::with_own`] of it and this server's own facts.
    merged: Vec<(Subject, Liveness)>,
    /// Since when nobody has gone away or come back in it. A disk of this server counts too, before the group has it in
    /// its table.
    since: Instant,
}

/// A prepared map and what it was built for: the epoch, the out set, the skip set, the disks
/// advised to drain.
type PreparedView = (u64, OutSet, OutSet, BTreeSet<DiskId>, Arc<Placed>);

/// Whether something may be deleted now, and from when the time counts for what is deleted after a time.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Trash {
    pub may_delete: MayDelete,
    /// After a dispute everything in the trash gets its whole time again, from this moment on ([`MapState::anew_from`]).
    pub anew_from: Option<i64>,
}

/// Whether at `t` less time than `window` has passed since the time of the trash began anew at `anew_from`. Then nothing in it
/// is over yet, whatever its own time says.
pub fn counts_anew(anew_from: Option<i64>, t: i64, window: Secs) -> bool {
    anew_from.is_some_and(|from| t.saturating_sub(from) < window.to_i64())
}

impl Trash {
    /// No dispute, now or before.
    #[cfg(test)]
    pub fn always() -> Trash {
        Trash {
            may_delete: MayDelete::Yes,
            anew_from: None,
        }
    }

    /// Before when something must have come into the trash so that its `window` is over at `t`. Example: a file has 3 of its 30
    /// days left when a dispute begins, and it is settled a week later. Then the file has 30 days again. 0 when nothing in the
    /// trash is over.
    pub fn over_before(&self, t: i64, window: Secs) -> i64 {
        if counts_anew(self.anew_from, t, window) {
            0
        } else {
            t.saturating_sub(window.to_i64())
        }
    }
}

impl MapCache {
    pub fn new(state: Arc<MapState>, control: Option<Arc<Control>>) -> MapCache {
        MapCache {
            state,
            control,
            overlay: Mutex::new(Overlay {
                table: ClusterView::default(),
                merged: Vec::new(),
                since: Instant::now(),
            }),
            view: Mutex::new(None),
            asked: AtomicI64::new(0),
            dc_down_seen: Mutex::new(None),
            draining: Mutex::new(BTreeSet::new()),
        }
    }

    /// Replaces the liveness overlay with [`ClusterView::with_own`] of `view` (the group's table)
    /// and `own` (this server's facts).
    pub fn set_overlay(&self, view: ClusterView, own: &[(Subject, Liveness)]) {
        let merged = view.with_own(own);
        if let Some(cur) = self.state.current() {
            if dc_down_since(&cur.map, &merged).is_some() {
                *self.dc_down_seen.lock().unwrap_or_else(|p| p.into_inner()) =
                    Some(std::time::Instant::now());
            }
        }
        let mut overlay = self.overlay.lock().unwrap_or_else(|p| p.into_inner());
        let away = |entries: &[(Subject, Liveness)]| -> BTreeSet<Subject> {
            let away = entries.iter().filter(|(_, state)| *state != Liveness::Up);
            away.map(|(subject, _)| *subject).collect()
        };
        let same = overlay.table.mark() == view.mark() && away(&overlay.merged) == away(&merged);
        *overlay = Overlay {
            table: view,
            merged,
            since: if same { overlay.since } else { Instant::now() },
        };
    }

    /// The last change of who is away that the writers go by, and since when they have gone by it. None before the table
    /// was read.
    pub fn away_known(&self) -> Option<(AwayMark, Instant)> {
        let overlay = self.overlay.lock().unwrap_or_else(|p| p.into_inner());
        Some((overlay.table.mark()?, overlay.since))
    }

    /// Whether something may be deleted now, or two maps of one number wait for the owner's word
    /// ([`MapState::may_delete`]).
    pub fn may_delete(&self) -> MayDelete {
        self.state.may_delete()
    }

    /// What whoever deletes something after a time goes by. The order of the two reads counts: a map that settles a dispute
    /// writes the moment first from which the time counts anew, and ends the dispute then. Read the other way round, the answer
    /// could be "yes" without that moment, and files that nobody could fetch back would go.
    pub fn trash(&self) -> Trash {
        let may_delete = self.state.may_delete();
        Trash {
            may_delete,
            anew_from: self.state.anew_from(),
        }
    }

    /// The two maps of one number that wait for the owner's word, if there are any
    /// ([`MapState::dispute`]). Until then this server begins no upload.
    pub fn dispute(&self) -> Option<Dispute> {
        self.state.dispute()
    }

    /// The group's table the overlay was last made of: what the PG engine's views take.
    pub fn cluster_view(&self) -> ClusterView {
        self.overlay
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .table
            .clone()
    }

    /// Replaces the set of this server's disks advised to drain.
    pub fn set_draining(&self, disks: BTreeSet<DiskId>) {
        *self.draining.lock().unwrap_or_else(|p| p.into_inner()) = disks;
    }

    /// The overlay as last set.
    pub fn overlay(&self) -> Vec<(Subject, Liveness)> {
        self.overlay
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .merged
            .clone()
    }

    /// Since when a whole datacenter has not answered, for the oldest one writers go around
    /// ([`liveness::DC_SUBSTITUTE_SECS`] after it went dark): what the node reports so the
    /// watcher pages `dc-loss` (STORAGE-TESTS dc-down-substitutes). None while every datacenter
    /// answers or the wait before substitutes runs.
    pub fn dc_away_since(&self) -> Option<i64> {
        let cur = self.state.current()?;
        dc_away_since(&cur.map, &self.overlay(), now())
    }

    /// How long ago a whole datacenter was last counted down here: at most one look at liveness
    /// while one is, and until [`azlin_proto::alerts::DC_COVER_SECS`] after it answered again;
    /// none before and after. Unlike [`MapCache::dc_away_since`] it does not wait for the writes to
    /// go around the datacenter. What the node reports so the watcher leaves the customer-facing S3
    /// alerts to `dc-loss` during the outage (STORAGE-TESTS dc-down-substitutes). A span, never a
    /// stamp: the watcher judges it on the database's clock (REVIEW28 P2-7).
    pub fn dc_down_ago(&self) -> Option<azlin_proto::units::Secs> {
        dc_cover_ago(
            self.dc_down_seen
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .map(|t| t.elapsed()),
        )
    }

    /// The current map with the overlay at this moment: what is counted out leaves the placement
    /// (a disk with I/O errors at once, a missing one after 10 minutes, a server after an hour),
    /// what writers skip (anything down, or in maintenance) goes to substitutes.
    pub fn view(&self) -> Option<Arc<Placed>> {
        let cur = self.state.current()?;
        let t = now();
        let (out, skip) = {
            let o = self.overlay.lock().unwrap_or_else(|p| p.into_inner());
            (
                liveness::out_set(&cur.map, o.merged.iter(), t),
                liveness::skip_set(&cur.map, o.merged.iter(), t),
            )
        };
        let draining = self
            .draining
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone();
        let mut v = self.view.lock().unwrap_or_else(|p| p.into_inner());
        if let Some((epoch, o, s, d, p)) = v.as_ref() {
            if *epoch == cur.map.epoch && *o == out && *s == skip && *d == draining {
                return Some(p.clone());
            }
        }
        let map = if draining.is_empty() {
            cur.map.clone()
        } else {
            cur.map.with_draining(&draining)
        };
        let p = Arc::new(Placed::with_skip(map, &out, skip.clone()));
        *v = Some((cur.map.epoch, out, skip, draining, p.clone()));
        Some(p)
    }
}

impl ingest::Views for Arc<MapCache> {
    fn view(&self) -> Option<Arc<Placed>> {
        MapCache::view(self)
    }

    fn saw_newer(&self, epoch: u64) -> bool {
        MapView::saw_newer(&**self, epoch);
        true
    }

    fn dispute(&self) -> Option<Dispute> {
        MapCache::dispute(self)
    }
}

impl MapView for MapCache {
    fn current(&self) -> Option<(u64, MapHash)> {
        let cur = self.state.current()?;
        Some((cur.map.epoch, cur.memory.hash))
    }

    fn pg_of(&self, chunk: &[u8; 16]) -> u32 {
        azlin_proto::placement::pg_of(chunk)
    }

    fn may_hold(&self, disk: u32, pg: u32, pos: u8) -> bool {
        // a disk down or in maintenance takes no new shard, even as a position's home
        self.view()
            .is_some_and(|v| !v.skip().disks.contains(&disk) && v.check.may_hold(pg, pos, disk))
    }

    fn saw_newer(&self, epoch: u64) {
        let t = now();
        let last = self.asked.load(Ordering::Relaxed);
        if t.saturating_sub(last) < FETCH_SPACING_SECS {
            return;
        }
        self.asked.store(t, Ordering::Relaxed);
        log::info!(target: "azlin::map", "a peer named map epoch {epoch}: polling Turso now");
        if let Some(c) = self.control.clone() {
            tokio::spawn(async move { c.refresh_now().await });
        }
    }
}

/// The node's placed storage once its disks are open.
pub struct PlacedCtx {
    /// The shards: this server's store, the cluster client for the others.
    pub shards: Arc<StoreShards>,
}

/// A body the S3 front wrote, ready for its commit: placed (with its session and receipts) or
/// through the block path.
#[derive(Debug)]
pub struct BodyWritten {
    /// The chunks in body order.
    pub chunks: Vec<ChunkRef>,
    /// MD5 of the body, hex.
    pub md5: String,
    /// SHA-256 of the body, hex.
    pub sha256: String,
    /// Bytes in the body.
    pub size: ByteSize,
    /// The upload session of a placed write; none for a block write.
    pub session: Option<[u8; 16]>,
    /// The shards' receipts of a placed write.
    pub receipts: Vec<Receipt>,
    /// The quota check the write was opened with; its commit carries the same.
    pub quota: QuotaCheck,
}

impl BodyWritten {
    fn proof(&self) -> Option<Proof> {
        self.session.map(|session| Proof {
            session,
            object: 0,
            receipts: self.receipts.clone(),
            missing: Vec::new(),
            shards: Vec::new(),
            checked: false,
        })
    }

    /// The Raft entry that commits this body as object `key`.
    pub fn put_request(
        &self,
        bucket: String,
        key: String,
        meta: ObjectMeta,
        if_match: Option<String>,
        if_none_match_any: bool,
    ) -> RaftRequest {
        match self.proof() {
            Some(proof) => RaftRequest::Commit {
                bucket,
                key,
                meta,
                if_match,
                if_none_match_any,
                quota: self.quota,
                proof,
            },
            None => RaftRequest::Put {
                bucket,
                key,
                meta,
                if_match,
                if_none_match_any,
                quota: self.quota,
            },
        }
    }

    /// The Raft entry that commits this body as part of a multipart upload.
    pub fn part_request(&self, bucket: String, upload_id: String, part: PartMeta) -> RaftRequest {
        match self.proof() {
            Some(proof) => RaftRequest::PartCommit {
                bucket,
                upload_id,
                part,
                quota: self.quota,
                proof,
            },
            None => RaftRequest::PartPut {
                bucket,
                upload_id,
                part,
                quota: self.quota,
            },
        }
    }

    /// Gives up a body whose commit never happened: a block write's pieces become garbage, a
    /// placed write's session ends and its chunk ids go to the garbage collection.
    pub async fn abort(&self, node: &Node) {
        match self.session {
            None => super::datapath::abort_chunks(node, &self.chunks, Default::default()).await,
            Some(s) => abort_session(node, s).await,
        }
    }
}

async fn abort_session(node: &Node, session: [u8; 16]) {
    abort_session_via(|req| node.propose(req), session).await
}

/// [`abort_session`] over `propose`: the proposal of a SessionAbort, and what is said when it
/// does not come back Ok. The seam [`write_session`]'s tests drive.
async fn abort_session_via<P, PF>(propose: P, session: [u8; 16])
where
    P: FnOnce(RaftRequest) -> PF,
    PF: std::future::Future<Output = Result<RaftResponse, NodeError>>,
{
    let req = RaftRequest::SessionAbort { session, at: 0 };
    match propose(req).await {
        Ok(RaftResponse::Ok) | Ok(RaftResponse::NoSuchSession) => {}
        Ok(other) => {
            log::warn!(target: "azlin::ingest", "session {} abort: {other:?}", azlin_proto::hex(&session))
        }
        // the session then ends when it expires; its chunk ids reach the garbage collection then
        Err(e) => crate::event!(
            log::Level::Warn,
            "ingest",
            "session {} not aborted ({e}); it expires in {} days",
            azlin_proto::hex(&session),
            SESSION_SECS.to_i64() / 86_400
        ),
    }
}

/// How often an open whose answer did not come is tried to be ended ([`end_unknown_open`]).
const END_TRIES: u32 = 6;

/// How many sessions are ended in the background at once (REVIEW28 B3-8). Each is a task that
/// proposes an abort up to [`END_TRIES`] times over about two minutes; past the bound an open that
/// may still apply is left to expire with its session (7 days, and its chunk ids reach the garbage
/// collection then), as the event says. A leader that refuses everything during an election, or
/// is overloaded, no longer makes a queue of retries of its own.
const OPEN_ENDS_MAX: usize = 64;

/// The permits for those background endings: one per task, taken before it is spawned.
pub(crate) struct OpenEnds(tokio::sync::Semaphore);

impl OpenEnds {
    pub(crate) const fn new(max: usize) -> OpenEnds {
        OpenEnds(tokio::sync::Semaphore::const_new(max))
    }

    /// A permit for one more ending, or none at the bound.
    pub(crate) fn try_start(&self) -> Option<tokio::sync::SemaphorePermit<'_>> {
        // collapse-ok: the semaphore is never closed, so an error here is only "no permit left"
        self.0.try_acquire().ok()
    }
}

/// The endings in flight in this process.
static OPEN_ENDS: OpenEnds = OpenEnds::new(OPEN_ENDS_MAX);

/// The answer of a placed write's SessionOpen (`opened`, the proposal): `Ok` when the session is
/// open. An open whose answer was lost may still apply (a forward's answer that never came): `end`
/// takes the session to end it in the background, and it stays ended should it apply later (K2-1).
/// Any other error says nothing was logged, and there is no session to end (REVIEW28 B3-8). The
/// seam `write_body`'s tests drive.
pub(crate) async fn open_session<F>(
    opened: F,
    session: [u8; 16],
    end: impl FnOnce([u8; 16]),
) -> Result<(), NodeError>
where
    F: std::future::Future<Output = Result<RaftResponse, NodeError>>,
{
    match opened.await {
        Ok(RaftResponse::Ok) => Ok(()),
        Ok(RaftResponse::QuotaExceeded) => Err(NodeError::QuotaExceeded),
        Ok(other) => Err(NodeError::Internal(format!(
            "opening an upload session: {other:?}"
        ))),
        Err(e) => {
            if open_error_may_apply(&e) {
                end(session);
            }
            Err(e)
        }
    }
}

/// Whether the answer of an open that failed (`e`) means the open may still apply, so that the
/// session must be ended: a proposal that was logged and whose answer did not come
/// ([`NodeError::MaybeApplied`]). Every other error says nothing was logged - no leader, a refusal, the
/// protocol gate, a full metadata disk - and a session that never opened needs no ending
/// (REVIEW28 B3-8, ARCH28 RF13 step 4: abort only on `NoAnswer`).
pub(crate) fn open_error_may_apply(e: &NodeError) -> bool {
    azlin_proto::outcome::Classified::failure(e).may_have_applied()
}

/// Ends session `session`, whose open answered with an error that may still apply (K2-1):
/// otherwise it applies after the 503 and holds up to 5 GiB of the drive's quota for the 7 days
/// of a session. Its abort is proposed in the background until it is answered, at most
/// [`END_TRIES`] times. Once every node of the group reads protocol 6 the abort ends the session
/// whether it opened or not, so an open that applies after it is refused and holds nothing;
/// before that an abort that finds no session is tried again, which finds a late open.
fn end_unknown_open(node: &Node, session: [u8; 16]) {
    let Some(permit) = OPEN_ENDS.try_start() else {
        crate::event!(
            log::Level::Warn,
            "ingest",
            "session {}: {OPEN_ENDS_MAX} sessions are being ended already; its open answered with an error and, if it opened, it holds its bytes until it expires in {} days",
            azlin_proto::hex(&session),
            SESSION_SECS.to_i64() / 86_400
        );
        return;
    };
    let node = node.self_arc();
    tokio::spawn(async move {
        let _permit = permit;
        let propose = |req: RaftRequest| {
            let node = node.clone();
            async move { node.propose(req).await }
        };
        let speaks = || {
            let node = node.clone();
            async move { node.raft.speaks(azlin_proto::raft::PROPOSED_PROTOCOL).await }
        };
        if !end_session(session, propose, speaks, END_TRIES).await {
            crate::event!(
                log::Level::Warn,
                "ingest",
                "session {}: its open answered with an error and it was not ended in {END_TRIES} tries; if it opened, it holds its bytes until it expires in {} days",
                azlin_proto::hex(&session),
                SESSION_SECS.to_i64() / 86_400
            );
        }
    });
}

/// [`end_unknown_open`]'s loop, over `propose` (the node's) and `speaks` (whether every node of
/// the group reads protocol 6): the abort is proposed until it is answered Ok, or NoSuchSession
/// under protocol 6 (the session is ended for good then), at most `tries` times, waiting 2 s,
/// then twice as long each time up to a minute. Whether the session was ended.
pub async fn end_session<P, PF, S, SF>(
    session: [u8; 16],
    mut propose: P,
    mut speaks: S,
    tries: u32,
) -> bool
where
    P: FnMut(RaftRequest) -> PF,
    PF: std::future::Future<Output = Result<RaftResponse, NodeError>>,
    S: FnMut() -> SF,
    SF: std::future::Future<Output = bool>,
{
    // 2 s, 4 s .. up to a minute: the node's shared schedule
    let backoff = azlin_proto::retry::Backoff::doubling(
        Duration::from_secs(2),
        Duration::from_secs(60),
        tries,
    );
    for n in 0..tries {
        let req = RaftRequest::SessionAbort { session, at: 0 };
        match propose(req).await {
            Ok(RaftResponse::Ok) => return true,
            Ok(RaftResponse::NoSuchSession) if speaks().await => return true,
            _ => {}
        }
        tokio::time::sleep(backoff.after_failures(n)).await;
    }
    false
}

/// Where a body goes: the placed storage when it is open (`Some`), the block path (`None`) only
/// once the start decided this server has none, and before that nowhere: 503 (K4-7: a write in the
/// first minute landed in the v1 layout outside the placement). [`write_body`]'s first step, and
/// the seam its tests drive.
pub fn write_route<'a>(
    startup: &super::startup::Startup,
    placed: Option<&'a Arc<PlacedCtx>>,
) -> Result<Option<&'a Arc<PlacedCtx>>, NodeError> {
    match placed {
        Some(ctx) => Ok(Some(ctx)),
        None if startup.block_path_decided() => Ok(None),
        None => Err(NodeError::Unavailable(
            "the node is starting: its shard disks are not open yet".into(),
        )),
    }
}

/// The chunk ids a placed write's session may use: enough for `declared` bytes, or for `max_size`
/// when the length is unknown (declared 0), and never more than one entry carries
/// ([`super::raft::MAX_CHUNKS_PER_ENTRY`]): the leader refuses a session over it (the GC derives
/// no more ids from an ended session's nonce), and a body that would need more is cut off at it
/// (TESTREVIEW27 report 5: an empty object's restore asked for 5 TiB's ids and was refused).
pub fn session_chunk_limit(declared: u64, max_size: ByteSize) -> u32 {
    let max_size = max_size.get();
    let wanted = ingest::chunk_limit(if declared > 0 { declared } else { max_size });
    let most = u32::try_from(super::raft::MAX_CHUNKS_PER_ENTRY).unwrap_or(u32::MAX);
    wanted.min(most)
}

/// The bytes a placed write's session holds against the quota while its body is in: the declared
/// length, and for a body of unknown length (`None`: no Content-Length) all it may grow to,
/// `max_size`. A cut upload leaves up to as many shards as [`session_chunk_limit`]'s ids allow, so
/// what the quota holds and what the garbage collection must find are one bound (X-DELTA-EDGE-7:
/// such a body held 0 while its ids were sized for `max_size`). A known empty body (`Some(0)`)
/// holds nothing.
pub fn session_reserve(declared: Option<u64>, max_size: ByteSize) -> ByteSize {
    declared.map_or(max_size, ByteSize::new)
}

/// The SessionOpen a placed write proposes ([`write_body`]): [`session_reserve`] bytes held
/// against `quota` (less the object `replaces` names when it commits) for [`SESSION_SECS`], its
/// chunk ids from `nonce` ([`session_chunk_limit`], by the declared length, `max_size` when it is
/// unknown or 0).
pub fn session_open(
    bucket: &str,
    replaces: Option<&str>,
    declared: Option<u64>,
    max_size: ByteSize,
    quota: QuotaCheck,
    session: [u8; 16],
    nonce: [u8; 32],
) -> RaftRequest {
    RaftRequest::SessionOpen {
        bucket: bucket.to_string(),
        session,
        nonce,
        reserved: session_reserve(declared, max_size).get(),
        chunk_limit: session_chunk_limit(declared.unwrap_or(0), max_size),
        ttl_secs: SESSION_SECS.to_i64(),
        at: 0,
        quota,
        replaces: replaces.map(str::to_string),
    }
}

/// Writes a request body: placed when this server runs placed storage, else through the block
/// path. A placed write opens its session first (holding the body's length against `quota`, or
/// against `share`'s cap for a share's write, less the object `replaces` names when it commits;
/// `declared` is `None` for a body of unknown length, which holds all `max_size` allows,
/// [`session_reserve`]), and aborts it when the body or too many shards fail
/// ([`write_session`]).
#[allow(clippy::too_many_arguments)]
pub async fn write_body<S>(
    node: &Node,
    bucket: &str,
    replaces: Option<&str>,
    declared: Option<u64>,
    quota: QuotaCheck,
    body: S,
    max_size: ByteSize,
    share: Option<&str>,
) -> Result<BodyWritten, NodeError>
where
    S: futures::Stream<Item = Result<Bytes, NodeError>> + Unpin,
{
    let Some(ctx) = write_route(&node.startup, node.placed.get())? else {
        let (chunks, md5, sha256, size) = super::datapath::write_body(node, body, max_size).await?;
        return Ok(BodyWritten {
            chunks,
            md5,
            sha256,
            size,
            session: None,
            receipts: Vec::new(),
            quota,
        });
    };
    if node.maps.view().is_none() {
        return Err(NodeError::Unavailable(
            "this server has no cluster map yet".into(),
        ));
    }
    write_session(
        ctx.shards.clone(),
        node.maps.clone(),
        |req| node.propose(req),
        |s| end_unknown_open(node, s),
        bucket,
        replaces,
        declared,
        quota,
        body,
        max_size,
        share,
    )
    .await
}

/// The placed half of [`write_body`], with what it needs of the node handed in: the shards
/// (`shards`, `views`), the metadata group's `propose`, and what ends a session whose open
/// answered with an error that may still apply (`end_open`). It opens the session, writes the
/// body under it, and aborts the session when the body or its shards fail, so a body that breaks
/// off leaves no hold and its chunk ids go to the garbage collection. The seam the wiring's
/// tests drive: a stage-0 store and an in-memory meta.db stand in for the node (X-DELTA-EDGE T25).
#[allow(clippy::too_many_arguments)]
pub(crate) async fn write_session<T, V, S, P, PF>(
    shards: Arc<T>,
    views: V,
    propose: P,
    end_open: impl FnOnce([u8; 16]),
    bucket: &str,
    replaces: Option<&str>,
    declared: Option<u64>,
    quota: QuotaCheck,
    body: S,
    max_size: ByteSize,
    share: Option<&str>,
) -> Result<BodyWritten, NodeError>
where
    T: ingest::Shards,
    V: ingest::Views + Clone,
    S: futures::Stream<Item = Result<Bytes, NodeError>> + Unpin,
    P: Fn(RaftRequest) -> PF,
    PF: std::future::Future<Output = Result<RaftResponse, NodeError>>,
{
    let mut session = [0u8; 16];
    azlin_proto::random_bytes(&mut session);
    let mut nonce = [0u8; 32];
    azlin_proto::random_bytes(&mut nonce);
    let limit = session_chunk_limit(declared.unwrap_or(0), max_size);
    let open = session_open(bucket, replaces, declared, max_size, quota, session, nonce);
    open_session(propose(super::s3::charged(share, open)), session, end_open).await?;
    // each chunk takes the newest map the node has: a body that spans a new epoch writes its
    // later chunks under it
    match ingest::write_body(shards, views, bucket, nonce, limit, body, max_size).await {
        Ok(w) => Ok(BodyWritten {
            chunks: w.chunks,
            md5: w.md5,
            sha256: w.sha256,
            size: w.size,
            session: Some(session),
            receipts: w.receipts,
            quota,
        }),
        Err(e) => {
            abort_session_via(&propose, session).await;
            Err(e)
        }
    }
}

/// The most chunk refs one Put or Commit entry carries ([`super::raft::MAX_CHUNKS_PER_ENTRY`]):
/// a bigger object (an off-site restore or a copy of a multipart object over 8 GiB) is built as a
/// multipart upload is, its chunks in parts of their own entries, then one small Complete.
pub const ONE_ENTRY_CHUNKS: usize = super::raft::MAX_CHUNKS_PER_ENTRY;
/// The bytes of an object one Commit entry holds when it is written in whole chunks.
pub const ONE_ENTRY_BYTES: azlin_proto::units::ByteSize = azlin_proto::units::ByteSize::new(
    ONE_ENTRY_CHUNKS as u64 * azlin_proto::raft::CHUNK_SIZE.to_usize() as u64,
);
/// The parts [`write_in_parts`] writes a body in: 1024 chunks, well within an entry and a PUT.
pub(crate) const BUILD_PART_BYTES: azlin_proto::units::ByteSize =
    azlin_proto::units::ByteSize::new(4 << 30);

/// Builds object `key` of `bucket` from `meta`'s chunks, committed already (a copy's: they are the
/// source's), when they are more than one entry carries: MultipartCreate, one PartPut per
/// [`ONE_ENTRY_CHUNKS`] chunks, then the small MultipartComplete, whose answer comes back. The
/// object gets the multipart ETag of those parts, as S3 gives an object copied in parts, and the
/// upload's content type and user metadata. An upload that does not end in a Written is aborted.
#[allow(clippy::too_many_arguments)]
pub async fn put_in_parts(
    node: &Node,
    share: Option<&str>,
    bucket: &str,
    key: &str,
    meta: &ObjectMeta,
    if_match: Option<String>,
    if_none_match_any: bool,
    quota: QuotaCheck,
) -> Result<RaftResponse, NodeError> {
    let upload_id = create_upload(
        node,
        bucket,
        key,
        meta.content_type.clone(),
        meta.user_meta.clone(),
    )
    .await?;
    let mut parts = Vec::new();
    for (i, chunks) in meta.chunks.chunks(ONE_ENTRY_CHUNKS).enumerate() {
        let number = u32::try_from(i.saturating_add(1)).unwrap_or(u32::MAX);
        let etag = chunks_etag(chunks);
        let part = PartMeta {
            number,
            size: azlin_proto::units::ByteSize::new(chunks.iter().map(|c| u64::from(c.len)).sum()),
            etag: etag.clone(),
            chunks: chunks.to_vec(),
            at: now(),
        };
        let put = RaftRequest::PartPut {
            bucket: bucket.to_string(),
            upload_id: upload_id.clone(),
            part,
            quota,
        };
        match node.propose(super::s3::charged(share, put)).await {
            Ok(RaftResponse::Written { .. }) => parts.push((number, etag)),
            other => {
                abort_upload(node, bucket, &upload_id).await;
                return other;
            }
        }
    }
    complete_upload(
        node,
        share,
        bucket,
        key,
        &upload_id,
        parts,
        if_match,
        if_none_match_any,
        quota,
        false,
    )
    .await
}

/// Writes a body of `size` bytes as object `key` of `bucket` in parts of their own entries, as
/// [`put_in_parts`] builds a copy: each part of [`BUILD_PART_BYTES`] written in its own session
/// and committed (PartCommit), then the small MultipartComplete, whose answer comes back. For a
/// body too big for one Commit entry ([`ONE_ENTRY_BYTES`]): an off-site restore of an object over
/// 8 GiB. The sessions are not charged to `share`; the parts and the object are. The object gets
/// the multipart ETag of these parts. An upload that does not end in a Written is aborted.
/// `absent_only`: the object is completed only while the key has no version at all, a deleted
/// one included ([`RaftRequest::PutIfAbsent`], the off-site restore's, ST-34).
#[allow(clippy::too_many_arguments)]
pub async fn write_in_parts<S>(
    node: &Node,
    share: Option<&str>,
    bucket: &str,
    key: &str,
    size: ByteSize,
    content_type: Option<String>,
    user_meta: Vec<(String, String)>,
    quota: QuotaCheck,
    body: &mut S,
    if_none_match_any: bool,
    absent_only: bool,
) -> Result<RaftResponse, NodeError>
where
    S: futures::Stream<Item = Result<Bytes, NodeError>> + Unpin,
{
    let upload_id = create_upload(node, bucket, key, content_type, user_meta).await?;
    let mut parts = Vec::new();
    let mut carry: Option<Bytes> = None;
    let mut left = size.get();
    let mut number = 0u32;
    while left > 0 {
        number = number.saturating_add(1);
        let want = left.min(BUILD_PART_BYTES.get());
        let part_body = TakeBytes {
            inner: &mut *body,
            carry: &mut carry,
            left: want,
        };
        let written = match write_body(
            node,
            bucket,
            None,
            Some(want),
            quota,
            part_body,
            ByteSize::new(want),
            None,
        )
        .await
        {
            Ok(w) => w,
            Err(e) => {
                abort_upload(node, bucket, &upload_id).await;
                return Err(e);
            }
        };
        if written.size != ByteSize::new(want) {
            written.abort(node).await;
            abort_upload(node, bucket, &upload_id).await;
            return Err(NodeError::Body(format!(
                "part {number}: {} bytes, {want} expected",
                written.size.get()
            )));
        }
        let part = PartMeta {
            number,
            size: written.size,
            etag: written.md5.clone(),
            chunks: written.chunks.clone(),
            at: now(),
        };
        let commit = written.part_request(bucket.to_string(), upload_id.clone(), part);
        match node.propose(super::s3::charged(share, commit)).await {
            Ok(RaftResponse::Written { .. }) => parts.push((number, written.md5.clone())),
            // the commit closed the part's session either way
            Ok(other) => {
                abort_upload(node, bucket, &upload_id).await;
                return Ok(other);
            }
            Err(e) => {
                written.abort(node).await;
                abort_upload(node, bucket, &upload_id).await;
                return Err(e);
            }
        }
        left = left.saturating_sub(want);
    }
    complete_upload(
        node,
        share,
        bucket,
        key,
        &upload_id,
        parts,
        None,
        if_none_match_any,
        quota,
        absent_only,
    )
    .await
}

/// Opens the multipart upload an object built in parts goes through; its id.
async fn create_upload(
    node: &Node,
    bucket: &str,
    key: &str,
    content_type: Option<String>,
    user_meta: Vec<(String, String)>,
) -> Result<String, NodeError> {
    let upload_id = azlin_proto::random_id("u_");
    let create = RaftRequest::MultipartCreate {
        bucket: bucket.to_string(),
        key: key.to_string(),
        upload_id: upload_id.clone(),
        content_type,
        user_meta,
        at: now(),
    };
    match node.propose(create).await? {
        RaftResponse::Ok => Ok(upload_id),
        other => Err(NodeError::Internal(format!("opening an upload: {other:?}"))),
    }
}

/// Completes an upload of `parts`; anything but a Written aborts it. `absent_only`: only while
/// the key has no version at all ([`RaftRequest::PutIfAbsent`]).
#[allow(clippy::too_many_arguments)]
async fn complete_upload(
    node: &Node,
    share: Option<&str>,
    bucket: &str,
    key: &str,
    upload_id: &str,
    parts: Vec<(u32, String)>,
    if_match: Option<String>,
    if_none_match_any: bool,
    quota: QuotaCheck,
    absent_only: bool,
) -> Result<RaftResponse, NodeError> {
    let complete = RaftRequest::MultipartComplete {
        bucket: bucket.to_string(),
        key: key.to_string(),
        upload_id: upload_id.to_string(),
        parts,
        at: now(),
        if_match,
        if_none_match_any,
        quota,
    };
    let complete = super::s3::charged(share, complete);
    let complete = if absent_only {
        RaftRequest::PutIfAbsent {
            inner: Box::new(complete),
        }
    } else {
        complete
    };
    let r = node.propose(complete).await;
    if !matches!(r, Ok(RaftResponse::Written { .. })) {
        abort_upload(node, bucket, upload_id).await;
    }
    r
}

/// Ends an upload an object built in parts did not complete; its parts' chunks go as garbage.
async fn abort_upload(node: &Node, bucket: &str, upload_id: &str) {
    let req = RaftRequest::MultipartAbort {
        bucket: bucket.to_string(),
        upload_id: upload_id.to_string(),
        at: now(),
    };
    match node.propose(req).await {
        Ok(RaftResponse::Ok) | Ok(RaftResponse::NoSuchUpload) => {}
        // the retention tick aborts what is left of it after its window
        other => log::warn!(target: "azlin::ingest", "upload {upload_id} abort: {other:?}"),
    }
}

/// An ETag for a part of committed chunks, which has no bytes of its own to hash: the MD5 of
/// its chunks' ids and hashes.
fn chunks_etag(chunks: &[ChunkRef]) -> String {
    let mut b = Vec::with_capacity(chunks.len().saturating_mul(48));
    for c in chunks {
        b.extend_from_slice(&c.id);
        b.extend_from_slice(&c.blake3);
    }
    azlin_proto::hex(&azlin_proto::s3req::md5_digest(&b))
}

/// The next `left` bytes of `inner` as a stream of their own: what a piece of `inner` holds past
/// them waits in `carry` for the next part.
struct TakeBytes<'a, S> {
    inner: &'a mut S,
    carry: &'a mut Option<Bytes>,
    left: u64,
}

impl<S> futures::Stream for TakeBytes<'_, S>
where
    S: futures::Stream<Item = Result<Bytes, NodeError>> + Unpin,
{
    type Item = Result<Bytes, NodeError>;

    fn poll_next(
        self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<Option<Self::Item>> {
        use std::task::Poll;
        let this = self.get_mut();
        if this.left == 0 {
            return Poll::Ready(None);
        }
        let mut piece = match this.carry.take() {
            Some(b) => b,
            None => match futures::Stream::poll_next(std::pin::Pin::new(&mut *this.inner), cx) {
                Poll::Ready(Some(Ok(b))) => b,
                other => return other,
            },
        };
        // at most `left`, which then fits a usize
        let take = usize::try_from(this.left).map_or(piece.len(), |l| l.min(piece.len()));
        if piece.len() > take {
            *this.carry = Some(piece.split_off(take));
        }
        this.left = this.left.saturating_sub(take as u64);
        Poll::Ready(Some(Ok(piece)))
    }
}

/// Bytes `from .. from + len` of a placed chunk.
pub async fn read_part(
    node: &Node,
    chunk: &ChunkRef,
    from: usize,
    len: usize,
) -> Result<Bytes, NodeError> {
    let ctx = node.placed.get().ok_or_else(|| {
        NodeError::Unavailable("a placed chunk, and this server runs no placed storage yet".into())
    })?;
    let view = node
        .maps
        .view()
        .ok_or_else(|| NodeError::Unavailable("this server has no cluster map yet".into()))?;
    ingest::read_part(&ctx.shards, &view, chunk, from, len).await
}

/// At the leader, before a placed commit is logged: its receipts must save every chunk under the
/// newest map this server has. While two maps are in dispute nothing is confirmed. The receipts are
/// then dropped from the entry, the positions without one recorded, and the proof marked checked.
/// Whatever a forwarding server set is ignored: the check always runs here. A change that brings no
/// shards (a delete, a rename) has no proof and goes on during a dispute.
pub fn check_proof(maps: &MapCache, req: &mut RaftRequest) -> Result<(), ProposeError> {
    let Some((bucket, chunks, proof)) = req.proof_mut() else {
        return Ok(());
    };
    proof.checked = false;
    proof.missing.clear();
    proof.shards.clear();
    if let Some(dispute) = maps.dispute() {
        return Err(ProposeError::NotProposed(ingest::writes_wait(&dispute)));
    }
    let Some(view) = maps.view() else {
        return Err(ProposeError::NotProposed(
            "the leader has no cluster map yet".into(),
        ));
    };
    match view
        .check
        .commit_shards(bucket_id(bucket), chunks, &proof.receipts)
    {
        Ok((missing, shards)) => {
            proof.missing = missing;
            proof.shards = shards;
            proof.receipts = Vec::new();
            proof.checked = true;
            Ok(())
        }
        Err(AckRefusal::NewerEpoch { receipt, .. }) => {
            maps.saw_newer(receipt);
            Err(ProposeError::NotProposed(format!(
                "receipts of map epoch {receipt}: fetching it"
            )))
        }
        Err(e) => {
            crate::event!(
                log::Level::Warn,
                "receipt_refused",
                "a commit to {bucket} was refused: {e}"
            );
            Err(ProposeError::NotProposed(e.to_string()))
        }
    }
}

/// Why placed storage did not open ([`try_open`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NotOpened {
    /// The map names data disks of this server (their tags) and none of them is mounted here: the
    /// server serves no shard, a real outage (`disks_missing`, paged).
    NoneMounted(Vec<String>),
    /// Anything else, in words.
    Failed(String),
}

impl std::fmt::Display for NotOpened {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            NotOpened::NoneMounted(tags) => write!(
                f,
                "the map names {} data disks of this server ({}) and none of them is mounted here: it serves no shard, stays not ready and refuses writes until one mounts",
                tags.len(),
                tags.join(", ")
            ),
            NotOpened::Failed(why) => write!(f, "{why}"),
        }
    }
}

/// How often a lasting [`NotOpened::NoneMounted`] is reported again: the page is an event that
/// closes a day after its last report.
pub const NONE_MOUNTED_AGAIN_SECS: i64 = 12 * 3600;

/// What [`placed_loop`] said about placed storage not opening: what, and when.
#[derive(Debug, Default)]
pub struct Said {
    last: Option<(NotOpened, i64)>,
}

impl Said {
    /// Reports `e` at `now` when it is news, or a lasting outage due again
    /// ([`NONE_MOUNTED_AGAIN_SECS`]): a map whose disks none mount is the `disks_missing` event
    /// (DURABLE27 round 2: it was a `shard_disk` line said once, which pages nobody, while the
    /// server refused every write); anything else a `shard_disk` error.
    pub fn report(&mut self, e: &NotOpened, now: i64) {
        let due = match &self.last {
            Some((said, at)) if said == e => {
                matches!(e, NotOpened::NoneMounted(_))
                    && now.saturating_sub(*at) >= NONE_MOUNTED_AGAIN_SECS
            }
            _ => true,
        };
        if !due {
            return;
        }
        match e {
            NotOpened::NoneMounted(_) => {
                crate::event!(log::Level::Error, "disks_missing", "placed storage: {e}")
            }
            NotOpened::Failed(_) => {
                crate::event!(log::Level::Error, "shard_disk", "placed storage: {e}")
            }
        }
        self.last = Some((e.clone(), now));
    }
}

/// Opens the shard store once the map names this server's disks and they are mounted here:
/// each map disk is matched to a local data disk by its tag. Sets the shard RPCs' service and
/// the node's placed storage. True once open.
pub fn try_open(node: &Node) -> Result<bool, NotOpened> {
    if node.placed.get().is_some() {
        return Ok(true);
    }
    let Some(cur) = node.control.map().and_then(|m| m.current()) else {
        return Ok(false);
    };
    let me = u32::try_from(node.node_id)
        .map_err(|_| NotOpened::Failed("a node id above u32".to_string()))?;
    let mine: Vec<_> = cur
        .map
        .disks
        .iter()
        .filter(|d| d.server == me && d.state != DiskState::Out)
        .collect();
    if mine.is_empty() {
        return Ok(false);
    }
    let process_mode = super::platform::Platform::current().is_process();
    let local = local_disks(node);
    let mut specs = Vec::new();
    let mut unmatched = Vec::new();
    let mut unmatched_tags = Vec::new();
    for d in mine {
        match local.iter().find(|(t, _)| *t == d.tag) {
            Some((_, dir)) => specs.push(disk_spec(node, d.id, dir.clone(), d.tag.clone())),
            None => {
                unmatched.push(d.id);
                unmatched_tags.push(d.tag.clone());
            }
        }
    }
    if !unmatched.is_empty() {
        crate::event!(
            log::Level::Warn,
            "shard_disk",
            "map disks {unmatched:?} of this server are not mounted here"
        );
    }
    if specs.is_empty() {
        return Err(NotOpened::NoneMounted(unmatched_tags));
    }
    let cfg = ShardConfig {
        volume_bytes: if process_mode {
            PROCESS_VOLUME_BYTES
        } else {
            ShardConfig::default().volume_bytes
        },
        // sparse files would make a directory's usage look full
        preallocate: !process_mode,
        // a disk takes shards only with this node's passed burn-in marker for its tag
        burnin: BurnInGate::Node(node.node_id),
        // each index connection's page cache, sized by the memory budget
        index: IndexConfig {
            cache_kib: node.memory.index_cache_kib,
        },
        ..ShardConfig::default()
    };
    // every disk opens on a thread of its own; a slow one (an index rebuilt from its volumes)
    // joins the store when it is done instead of keeping the others closed
    let store = ShardStore::open_shared(
        specs,
        node.store_keys.identity(),
        node.store.faults.clone(),
        cfg,
        AskDelete::of({
            let maps = node.maps.clone();
            move || maps.may_delete()
        }),
    )
    .map_err(|e| NotOpened::Failed(e.to_string()))?;
    let svc = Arc::new(ShardService {
        store: store.clone(),
        map: node.maps.clone(),
    });
    // both are set once, here; a second caller finds them set and stops above
    let _ = node.shards.set(svc);
    let ctx = Arc::new(PlacedCtx {
        shards: Arc::new(StoreShards {
            me,
            store,
            cluster: Some(node.cluster.clone()),
        }),
    });
    let _ = node.placed.set(ctx);
    crate::event!(
        log::Level::Warn,
        "placed",
        "placed storage on: map epoch {}, {} disks",
        cur.map.epoch,
        node.placed
            .get()
            .map_or(0, |p| p.shards.store.disk_ids().len())
    );
    Ok(true)
}

/// The disks the map gives server `me` that the shard store should open now: in or draining
/// (the states that hold shards), matched to a local data disk by its tag in `local`, and not
/// `known` to the store (open, or taken out on purpose by a compaction or a returning disk's
/// open). Returns them as (id, directory, tag), and the placed disks not mounted here.
pub fn new_disks(
    map: &ClusterMap,
    me: u32,
    local: &[(String, PathBuf)],
    known: &dyn Fn(DiskId) -> bool,
) -> (Vec<(DiskId, PathBuf, String)>, Vec<DiskId>) {
    let mut open = Vec::new();
    let mut unmatched = Vec::new();
    for d in map.disks.iter().filter(|d| d.server == me) {
        if !matches!(d.state, DiskState::In | DiskState::Draining) || known(d.id) {
            continue;
        }
        match local.iter().find(|(t, _)| *t == d.tag) {
            Some((_, dir)) => open.push((d.id, dir.clone(), d.tag.clone())),
            None => unmatched.push(d.id),
        }
    }
    (open, unmatched)
}

/// This node's data disks by tag: the block store's directories, tagged as the inventory tags
/// them (the serial's keyed hash; the directory in process mode).
fn local_disks(node: &Node) -> Vec<(String, PathBuf)> {
    let process_mode = super::platform::Platform::current().is_process();
    node.store
        .disks()
        .iter()
        .filter_map(|d| {
            super::inventory::data_disk_tag(&node.store_keys, &d.dir, process_mode)
                .map(|t| (t, d.dir.clone()))
        })
        .collect()
}

/// A shard disk's spec: its index on the SSD when the node has one (an index left by a disk
/// wiped since is removed first).
fn disk_spec(node: &Node, id: DiskId, dir: PathBuf, tag: String) -> DiskSpec {
    let index = node
        .meta_paths
        .indexes
        .as_ref()
        .map(|i| i.join(format!("disk-{id}.db")));
    if let Some(ix) = &index {
        forget_stale_index(&dir, ix);
    }
    DiskSpec {
        id,
        dir,
        index,
        tag,
    }
}

/// Opens the disks the current map gave this server since placed storage opened (filled bays,
/// a replacement disk): see [`new_disks`]. A disk whose burn-in is running is left to it. Each
/// open is an event, and the PG engine is woken so the backfill onto it starts. Returns the
/// disks opened.
pub async fn open_new_disks(node: &Arc<Node>) -> Vec<DiskId> {
    let (Some(svc), Some(cur)) = (
        node.shards.get(),
        node.control.map().and_then(|m| m.current()),
    ) else {
        return Vec::new();
    };
    let Ok(me) = u32::try_from(node.node_id) else {
        return Vec::new();
    };
    let local = local_disks(node);
    let store = svc.store.clone();
    let known = |id: DiskId| store.known(id);
    let (todo, _) = new_disks(&cur.map, me, &local, &known);
    let mut opened = Vec::new();
    for (id, dir, tag) in todo {
        let label = dir
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_default();
        if node.burnins.running(&label) {
            continue;
        }
        let spec = disk_spec(node, id, dir, tag);
        let store = svc.store.clone();
        let res = tokio::task::spawn_blocking(move || store.attach(&spec)).await;
        match res {
            Ok(Ok(())) => {
                super::status::status_event(
                    azlin_proto::events::EventKind::ShardDisk,
                    format!(
                        "map disk {id} ({label}) opened: map epoch {} gives it to this server",
                        cur.map.epoch
                    ),
                );
                opened.push(id);
            }
            Ok(Err(e)) => crate::event!(
                log::Level::Error,
                "shard_disk",
                "map disk {id} ({label}) does not open: {e}"
            ),
            Err(e) => {
                log::warn!(target: "azlin::shard_disk", "map disk {id}: the open's thread: {e}")
            }
        }
    }
    if !opened.is_empty() {
        node.pg.repair_now(None);
    }
    opened
}

/// An index on the SSD outlives its disk: a disk wiped by a burn-in (or a new disk under a
/// reused file name) has no shard directory id any more, and its old index would name shards
/// that are gone. Such an index is removed before the disk opens, so the store builds a new one
/// from what the disk holds.
///
/// Only a look that says "not there" is a disk that was wiped: `Path::exists` is false for EIO and
/// EACCES as well, and a controller that hiccuped at the first open removed the index of every disk of
/// the server at once, each to be rebuilt from its volumes (about a day for 16 TB, the disk serving
/// nothing meanwhile). A look that failed keeps the index and says so (X-DELTA-NODE2-6).
fn forget_stale_index(dir: &Path, index: &Path) {
    let id_file =
        super::store::shard::volume::shard_dir(dir).join(super::store::shard::DISK_ID_FILE);
    match std::fs::metadata(&id_file) {
        // the disk is there with its id: the index is its own
        Ok(_) => return,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => {
            crate::event!(
                log::Level::Error,
                "shard_index",
                "{}: the disk's id file could not be looked at ({e}): its index {} is kept",
                dir.display(),
                index.display()
            );
            return;
        }
    }
    match std::fs::metadata(index) {
        Ok(_) => {}
        // nothing to remove
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return,
        Err(e) => {
            crate::event!(
                log::Level::Error,
                "shard_index",
                "the index {} of {} could not be looked at ({e}): it is left as it is",
                index.display(),
                dir.display()
            );
            return;
        }
    }
    match super::store::shard::index::remove(index) {
        Ok(()) => crate::event!(
            log::Level::Warn,
            "shard_index",
            "{} names no disk id any more (wiped or new): its old index {} was removed",
            dir.display(),
            index.display()
        ),
        Err(e) => crate::event!(
            log::Level::Error,
            "shard_index",
            "the stale index {} of {} could not be removed: {e}",
            index.display(),
            dir.display()
        ),
    }
}

/// Opens placed storage as soon as the map allows it, and from then on the disks later maps
/// give this server ([`open_new_disks`]).
/// Whether this server's writes take the block path for good, as far as the start can tell: the
/// map in use names no shard disk of it, or it never had a map (a block cluster). A map whose
/// cached copy did not check out (only its memory is left) decides nothing until the next poll.
pub fn block_path_is_mine(map: Option<&super::map::MapState>, me: u32) -> bool {
    let Some(m) = map else {
        return true;
    };
    match m.current() {
        Some(cur) => !cur
            .map
            .disks
            .iter()
            .any(|d| d.server == me && d.state != DiskState::Out),
        None => m.memory().is_none(),
    }
}

pub async fn placed_loop(node: Arc<Node>) {
    let mut said = Said::default();
    loop {
        // the open reads every disk's index (and may wait a minute for slow ones): off the async
        // threads, which also serve Raft and /health
        let n = node.clone();
        let opened = tokio::task::spawn_blocking(move || try_open(&n))
            .await
            .unwrap_or_else(|e| Err(NotOpened::Failed(format!("the open's thread: {e}"))));
        match opened {
            Ok(true) => {
                node.startup.placed_decided();
                break;
            }
            Ok(false) => {
                let me = u32::try_from(node.node_id).unwrap_or(u32::MAX);
                if block_path_is_mine(node.control.map().map(|m| &**m), me) {
                    node.startup.placed_decided();
                }
            }
            Err(e) => said.report(&e, crate::util::now()),
        }
        tokio::time::sleep(OPEN_EVERY).await;
    }
    loop {
        tokio::time::sleep(OPEN_EVERY).await;
        if !node.draining.load(Ordering::Relaxed) {
            open_new_disks(&node).await;
        }
    }
}

/// The metadata group's side of the check (`/admin/pg/check`, the hourly codeword audit): a
/// placed chunk's length and BLAKE3 from its chunk list, and the shards its commit acknowledged.
/// The receipts themselves are not kept (their signatures were checked at the commit); the
/// acknowledged position, disk and hash are what the check compares the disks with.
pub struct MetaCatalog {
    /// The node's state machine (a clone: it shares meta.db).
    sm: super::meta::StateMachine,
    /// For [`Catalog::freshness`](super::pg::check::Catalog::freshness): how far this server is, and how far the others
    /// are.
    raft: Arc<super::raft::RaftNode>,
    cluster: Arc<super::cluster::Client>,
    me: u64,
}

/// Why something that is missing in this server's copy is not called missing.
const COPY_BEHIND: &str = "this server's copy of the metadata is not up to date";

/// So long the other members of the group may take to say how far they are. A pass of the repair waits for it.
const HOW_FAR_WAIT: Duration = Duration::from_secs(1);
/// So long this server may then take to get there.
const CATCH_UP_WAIT: Duration = Duration::from_secs(1);

impl MetaCatalog {
    pub fn new(node: &Node) -> MetaCatalog {
        MetaCatalog::of(
            node.node_id,
            node.sm.clone(),
            node.raft.clone(),
            node.cluster.clone(),
        )
    }

    pub(crate) fn of(
        me: u64,
        sm: super::meta::StateMachine,
        raft: Arc<super::raft::RaftNode>,
        cluster: Arc<super::cluster::Client>,
    ) -> MetaCatalog {
        MetaCatalog {
            sm,
            raft,
            cluster,
            me,
        }
    }

    /// Whether "not there" in this server's copy counts: only while the copy moves with the group. A server that was taken
    /// out of it does not know what was saved since.
    fn moves(&self) -> bool {
        match self.raft.own_copy() {
            super::raft::OwnCopy::UpToDate => true,
            super::raft::OwnCopy::Behind | super::raft::OwnCopy::NotKnown => false,
        }
    }

    /// Whether every file that was saved before this question is in this server's copy. The leader applies a commit
    /// before it says "saved", and it is one of the voters, so this server asks each of them how far it is and waits
    /// until it is there itself ([`newest`](super::pg::unsaved::newest), [`has_all`](super::pg::unsaved::has_all)). It
    /// also waits for the end of its own log: after a power cut of all servers that may be further than what they applied.
    async fn how_fresh(&self) -> Freshness {
        let m = self.raft.metrics();
        if m.running_state.is_err() {
            return Freshness::MayBeBehind;
        }
        // a server without a vote never led, so nobody asks it, and it may be away
        let voters: BTreeSet<u64> = m.membership_config.voter_ids().collect();
        let member = m.membership_config.nodes().any(|(id, _)| *id == self.me);
        if !member || !m.current_leader.is_some_and(|id| voters.contains(&id)) {
            return Freshness::MayBeBehind;
        }
        let term = m.current_term;
        let others = voters.into_iter().filter(|id| *id != self.me);
        let asked = others.map(|id| async move {
            let said = self.cluster.ping(id).await;
            said.ok().and_then(|ping| super::raft::PeerRaft::of(&ping))
        });
        let said = tokio::time::timeout(HOW_FAR_WAIT, futures::future::join_all(asked)).await;
        let newest = said
            .ok()
            .and_then(|said| super::pg::unsaved::newest(term, said));
        let Some(newest) = newest else {
            return Freshness::MayBeBehind;
        };
        let newest = m.last_log_index.map_or(newest, |end| end.max(newest));
        let there = async {
            while !super::pg::unsaved::has_all(self.raft.metrics().last_applied, term, newest) {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        };
        match tokio::time::timeout(CATCH_UP_WAIT, there).await {
            Ok(()) => Freshness::UpToDate,
            Err(_) => Freshness::MayBeBehind,
        }
    }
}

impl super::pg::check::Catalog for MetaCatalog {
    fn freshness(&self) -> futures::future::BoxFuture<'_, Freshness> {
        Box::pin(self.how_fresh())
    }

    fn chunk(&self, chunk: &[u8; 16]) -> futures::future::BoxFuture<'_, Read<(u32, [u8; 32])>> {
        let chunk = *chunk;
        Box::pin(async move {
            match self.known(&chunk).await {
                Known::Is(read) => read,
                Known::NotYet => Read::Failed(COPY_BEHIND.into()),
            }
        })
    }

    fn known<'a>(&'a self, chunk: &'a [u8; 16]) -> futures::future::BoxFuture<'a, Known> {
        let chunk = *chunk;
        Box::pin(async move {
            // asked before the read: a copy that gets there after it says nothing about what was read
            let moves = self.moves();
            match self.sm.read(move |db| db.chunk(&chunk)).await {
                Read::Found(c) if c.is_placed() => Known::Is(Read::Found((c.len, c.blake3))),
                Read::Failed(e) => Known::Is(Read::Failed(e)),
                // a row of the block store is no commit of a placement group
                Read::Found(_) | Read::Absent if moves => Known::Is(Read::Absent),
                Read::Found(_) | Read::Absent => Known::NotYet,
            }
        })
    }

    fn receipts(&self, chunk: &[u8; 16]) -> futures::future::BoxFuture<'_, Read<Vec<Receipt>>> {
        let chunk = *chunk;
        let moves = self.moves();
        let read = self.sm.read(move |db| {
            db.chunk(&chunk).and_then(|c| {
                db.chunk_shards(&chunk).map(|shards| {
                    shards
                        .into_iter()
                        .map(|(pos, disk, blake3)| Receipt {
                            epoch: c.epoch,
                            bucket: 0,
                            chunk,
                            pos,
                            disk,
                            len: c.piece_len,
                            blake3,
                            sig: [0; 64],
                        })
                        .collect()
                })
            })
        });
        Box::pin(async move {
            match read.await {
                Read::Absent if !moves => Read::Failed(COPY_BEHIND.into()),
                read => read,
            }
        })
    }
}

/// A server reports again at least this often, so its report also says that it lives.
const LIVENESS_AGAIN_SECS: i64 = 300;

/// Keeps the metadata group's liveness table and this node's overlay current. Every server
/// reports its own disks as its engine sees them (failed, missing, in maintenance) when that
/// changes, and every few minutes anyway; the leader adds its judgement of the other servers and
/// the datacenters from its pings. The overlay the placement uses is the group's table with this
/// server's own disks as it sees them this moment. It looks every [`Intervals::liveness`]
/// (`super::Intervals`): 10 s on a release, 2 s on a dev build, whose servers drain for seconds.
pub async fn liveness_loop(node: Arc<Node>) {
    let mut turns = LivenessTurns::default();
    // the first look at once: the node does not serve before its overlay holds the group's table
    let mut first = true;
    loop {
        if !first {
            tokio::time::sleep(Duration::from_secs(node.intervals().liveness)).await;
        }
        first = false;
        liveness_turn(&*node, &mut turns, now()).await;
    }
}

/// What [`liveness_turn`] keeps between turns.
#[derive(Debug, Default)]
pub(crate) struct LivenessTurns {
    /// The facts last reported, and when.
    sent: Option<(Vec<LiveFact>, i64)>,
    /// On the leader: since when each other server has not answered.
    down_since: BTreeMap<u32, i64>,
}

/// What a liveness turn needs of the node ([`Node`] is the only production side); a test brings
/// its own (TESTREVIEW27: nothing showed that a node whose report waits for a leader still gets
/// its first overlay).
pub(crate) trait LivenessSide: Sync {
    fn draining(&self) -> bool;
    /// The map in use.
    fn current(&self) -> Option<Arc<super::map::Current>>;
    /// This server's id in the map.
    fn me(&self) -> Option<u32>;
    /// This server's disks and its own maintenance as it sees them at `t`.
    fn own(&self, map: &ClusterMap, me: u32, t: i64) -> Vec<(Subject, Liveness)>;
    /// The group's committed liveness table, and the last change of who is away in it; failed when one of the two does
    /// not read (K5-4).
    fn committed(&self) -> futures::future::BoxFuture<'_, Read<ClusterView>>;
    /// Installs the overlay: [`ClusterView::with_own`] of `view` and `own`.
    fn set_overlay(&self, view: ClusterView, own: &[(Subject, Liveness)]);
    /// The start-up's mark that the first overlay is in.
    fn overlay_seen(&self);
    fn is_leader(&self) -> futures::future::BoxFuture<'_, bool>;
    /// Whether each of `servers` answers a ping.
    fn reaches(&self, servers: Vec<u32>) -> futures::future::BoxFuture<'_, Vec<(u32, bool)>>;
    fn propose(&self, req: RaftRequest) -> futures::future::BoxFuture<'_, Result<(), String>>;
}

impl LivenessSide for Node {
    fn draining(&self) -> bool {
        self.draining.load(Ordering::Relaxed)
    }

    fn current(&self) -> Option<Arc<super::map::Current>> {
        self.control.map().and_then(|m| m.current())
    }

    fn me(&self) -> Option<u32> {
        u32::try_from(self.node_id).ok()
    }

    fn own(&self, map: &ClusterMap, me: u32, t: i64) -> Vec<(Subject, Liveness)> {
        match self.shards.get() {
            Some(svc) => {
                self.pg
                    .own_liveness(map, me, &svc.store, azlin_proto::units::UnixSecs::new(t))
            }
            None => Vec::new(),
        }
    }

    fn committed(&self) -> futures::future::BoxFuture<'_, Read<ClusterView>> {
        Box::pin(self.sm.read(|db| {
            // The mark first. A change that is written between the two reads is then in the table and not in the mark, so
            // this server says that it knows less than it does, and an update waits for the next look.
            db.away_mark().and_then(|mark| {
                db.liveness()
                    .map(|table| ClusterView::committed(table, mark))
            })
        }))
    }

    fn set_overlay(&self, view: ClusterView, own: &[(Subject, Liveness)]) {
        self.maps.set_overlay(view, own);
        if let Some(cur) = self.control.map().and_then(|m| m.current()) {
            let away =
                super::pg::plan::away_disks(&cur.map, &self.maps.overlay(), UnixSecs::new(now()));
            self.pg.saw_away(away, &cur.map);
        }
    }

    fn overlay_seen(&self) {
        self.startup.overlay_seen();
    }

    fn is_leader(&self) -> futures::future::BoxFuture<'_, bool> {
        Box::pin(self.raft.is_leader())
    }

    fn reaches(&self, servers: Vec<u32>) -> futures::future::BoxFuture<'_, Vec<(u32, bool)>> {
        Box::pin(async move {
            let pings = futures::future::join_all(
                servers.iter().map(|id| self.cluster.ping(u64::from(*id))),
            )
            .await;
            servers
                .iter()
                .zip(pings)
                .map(|(id, r)| (*id, r.is_ok()))
                .collect()
        })
    }

    fn propose(&self, req: RaftRequest) -> futures::future::BoxFuture<'_, Result<(), String>> {
        Box::pin(async move {
            Node::propose(self, req)
                .await
                .map(|_| ())
                .map_err(|e| e.to_string())
        })
    }
}

/// One look at liveness at `t`: this server's own facts go into the overlay first, from the
/// group's table as it stands (a proposal below can wait for a leader for minutes, and the node
/// does not serve before its first overlay); the leader judges the other servers; the report is
/// proposed when it changed or is due again; the overlay is installed again with what it committed.
pub(crate) async fn liveness_turn<S: LivenessSide + ?Sized>(
    side: &S,
    turns: &mut LivenessTurns,
    t: i64,
) {
    if side.draining() {
        return;
    }
    let Some(cur) = side.current() else {
        // no map, nothing to look at: a block cluster serves without an overlay
        side.overlay_seen();
        return;
    };
    let Some(me) = side.me() else {
        return;
    };
    let own = side.own(&cur.map, me, t);
    // the start-up's mark that the overlay is in is made only when it is: a table that did not
    // read leaves the overlay as it was, and a node marked ready on it took every other server of
    // the group for up and placed on one counted out for hours (B3-6)
    if install_overlay(side, &own).await {
        side.overlay_seen();
    }
    let mut report = own.clone();
    if side.is_leader().await {
        let others: Vec<u32> = cur
            .map
            .members()
            .map(|s| s.id)
            .filter(|id| *id != me)
            .collect();
        let reach = side.reaches(others).await;
        // The table is read AFTER the pings: they take up to a ping timeout for a server that is
        // down, and a maintenance flag a server committed meanwhile (it enters maintenance for its
        // upgrade) is in the table now and not in the one read before them. The report is applied
        // after this read and replaces the entries it carries, so judging with the older table
        // overwrote the flag with `Up` and the draining server never said it again (B3-5).
        // K5-4: an unread table is not an empty one (see leader_view).
        let (table, flags) = match leader_view(side.committed().await.map(|v| v.table().to_vec())) {
            Ok(v) => v,
            Err(e) => {
                log::warn!(target: "azlin::liveness", "the liveness table does not read ({e}); no report this round");
                return;
            }
        };
        track_down(&mut turns.down_since, &reach, &table, t);
        report.extend(judge_servers(
            &cur.map,
            me,
            &reach,
            &turns.down_since,
            &flags,
            t,
        ));
    } else {
        turns.down_since.clear();
    }
    let facts: Vec<LiveFact> = report.iter().copied().map(LiveFact::from).collect();
    let due = match &turns.sent {
        Some((f, at)) => *f != facts || t.saturating_sub(*at) >= LIVENESS_AGAIN_SECS,
        None => true,
    };
    if due {
        let req = RaftRequest::Liveness {
            reporter: me,
            at: 0,
            entries: facts.clone(),
        };
        match side.propose(req).await {
            Ok(()) => turns.sent = Some((facts, t)),
            Err(e) => log::debug!(target: "azlin::liveness", "liveness report: {e}"),
        }
    }
    // again, with what this report committed (the mark was made by the first)
    install_overlay(side, &own).await;
}

/// The overlay the placement uses: [`ClusterView::with_own`] of the group's committed table and
/// this server's own facts (`own`) as it sees them this moment. Whether it was installed: a table
/// that does not read installs nothing, and the caller then does not say the overlay is in.
async fn install_overlay<S: LivenessSide + ?Sized>(side: &S, own: &[(Subject, Liveness)]) -> bool {
    // unread: the overlay stays as it was (read as empty, every other server would look up)
    let committed = match side.committed().await {
        Read::Found(view) => view,
        Read::Absent => ClusterView::default(),
        Read::Failed(e) => {
            log::warn!(target: "azlin::liveness", "the liveness table does not read ({e}); the overlay stays as it was");
            return false;
        }
    };
    side.set_overlay(committed, own);
    true
}

/// Every hour: a Raft snapshot (verified, so the off-site copy has a fresh one), SQLite's quick
/// check of meta.db (a problem marks it for restoring at the next start), and a copy of every
/// disk's index onto its own disk.
pub async fn care_loop(node: Arc<Node>) {
    loop {
        tokio::time::sleep(CARE_EVERY).await;
        if node.draining.load(Ordering::Relaxed) {
            continue;
        }
        if matches!(node.raft.is_initialized().await, Ok(true)) {
            if let Err(e) = node.raft.trigger_snapshot().await {
                crate::event!(
                    log::Level::Error,
                    "meta_corrupt",
                    "the hourly snapshot failed: {e}"
                );
            }
        }
        let sm = node.sm.clone();
        let _ = tokio::task::spawn_blocking(move || sm.heal_snapshots()).await;
        let sm = node.sm.clone();
        let checked = tokio::task::spawn_blocking(move || sm.quick_check()).await;
        match checked {
            Ok(Ok(problems)) if problems.is_empty() => {}
            Ok(Ok(problems)) => {
                let marker = node.meta_paths.dir.join(super::meta::sm::RECOVER_FILE);
                let marked =
                    crate::util::durable::DurableFile::new(&marker).replace(b"quick check\n");
                crate::event!(
                    log::Level::Error,
                    "meta_corrupt",
                    "meta.db fails its quick check ({}); the next start restores it from the newest verified snapshot ({})",
                    problems.join("; "),
                    match marked {
                        Ok(()) => "marked".to_string(),
                        Err(e) => format!("the mark could not be written: {e}"),
                    }
                );
            }
            Ok(Err(e)) => log::warn!(target: "azlin::meta", "quick check: {e}"),
            Err(e) => log::warn!(target: "azlin::meta", "quick check: {e}"),
        }
        if let Some(p) = node.placed.get() {
            p.shards.store.copy_indexes().await;
        }
    }
}

/// `/admin/status` `store_v1`: the map epoch, the shard disks, the metadata group's files.
pub async fn status(node: &Node) -> azlin_proto::admin_doc::StoreV1 {
    let offsite = super::offsite::status(node).await;
    azlin_proto::admin_doc::StoreV1 {
        map_epoch: node.maps.current().map(|(e, _)| e),
        placed: node.placed.get().is_some(),
        disks: node.placed.get().map(|p| p.shards.store.stats()),
        meta: azlin_proto::admin_doc::MetaFiles {
            primary: node.meta_paths.dir.display().to_string(),
            mirror: node
                .meta_paths
                .mirror
                .as_ref()
                .map(|m| m.display().to_string()),
            copies: node.meta_log.status(),
            snapshots: node.sm.snapshots(),
        },
        offsite,
        // the delete queues' last pass here (M31)
        gc: node.gc.status(),
        // what this node counts up, down or in maintenance (disks, servers, datacenters): the
        // group's table with this server's own disks as it sees them now
        liveness: node
            .maps
            .overlay()
            .into_iter()
            .map(|(subject, state)| azlin_proto::admin_doc::LivenessEntry { subject, state })
            .collect(),
    }
}

#[cfg(test)]
#[path = "placed_tests.rs"]
pub(crate) mod tests;
