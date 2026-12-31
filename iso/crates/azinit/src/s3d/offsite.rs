//! The off-site copy of the one-server stage. While all shards sit in one server, a fire, a theft
//! or a cancelled contract would lose everything; so every committed object is copied, as the
//! ciphertext the server holds, to another provider's WebDAV storage, minutes behind. Any server
//! that speaks WebDAV (RFC 4918 class 1) will do: the client probes for it, asks only what the
//! standard has every server answer, and copes with the quirks of servers in the field. The
//! copy is not part of the ack rule.
//!
//! The leader's copier follows the object versions in log order with a cursor, reads each through
//! the normal read path and uploads it with a small JSON sidecar (bucket, key, version, headers).
//! A version leaves the copy only when the server's own retention purged it, so the copy outlives
//! a mistaken or malicious delete for as long as the retention keeps it. The newest verified Raft
//! snapshot goes along when the node has a new one, and the copier asks the node for one when the
//! copy's is an hour old (a restore takes its deletions from it: [`snapshot_due`]). The cursor is
//! written into the copy itself, so a new leader, or
//! a server restored from the copy, goes on from there. The lag (the age of the oldest version not
//! copied yet) is in `/admin/status`; above an hour it is an `offsite_lag` event the watcher
//! pages on.
//!
//! The copy also brings back what the server lost: [`repair_object`] reads a lost chunk's 4 MiB
//! range from the copy, checks it against the chunk's BLAKE3 and writes all six shards anew;
//! [`restore`] writes every live object of the copy into a new server through the normal write
//! path, so they get fresh chunks and placement.
//!
//! Layout of the copy, under the target's base URL: one directory per metadata group,
//! `groups/<generation>-<group id>/`, and the root for the groups from before the ids
//! (generation 0). Inside each: `objects/<bucket id>/<version / 10000>/<version>-<key hash>.obj`
//! (and `.json` beside it), `meta/snap-<index>.db` (and `.json`), `cursor.json`. Keys never
//! appear in names. Versions are the group's log indexes, so they compare only within a group.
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

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use azlin_proto::admin_doc::{
    OffsiteStatus, RestoreReport, RestoreState, Shortfall, ShortfallKind,
};
use azlin_proto::events::EventKind;
use azlin_proto::ingest::bucket_id;
use azlin_proto::node_toml::OffsiteToml;
use azlin_proto::outcome::Read;
use azlin_proto::raft::{
    ExemptReason, ObjectMeta, QuotaCheck, RaftRequest, RaftResponse, CHUNK_SIZE, MAX_OBJECT_SIZE,
    MAX_PARTS,
};
use azlin_proto::units::{ByteSize, ChunkCount, Millis, Secs, UnixSecs};
use azlin_registry::{RegistryRead, StoreError};
use bytes::Bytes;
use futures::{Stream, StreamExt};
use serde::{Deserialize, Serialize};
use serde_json::json;

mod client;
mod dav;
mod files;
pub mod journal;
mod layout;
mod newest;
mod orders;
pub mod program;
mod way;

use files::{Counts, Files, Lost};
use newest::{DirNumber, NewestIndex};

pub use client::DavClient;
#[cfg(test)]
use dav::{idle_bounded, Limits, SLOWEST_RATE, SMALL, TRANSFER_IDLE, TRANSFER_SLACK};
use dav::{secs_text, Placed};
pub use dav::{shown_url, Capabilities, DavError};

use super::map::MayDelete;
use super::meta::db::{ChunkUse, PurgeRow, VersionCursor, VersionRow};
use super::meta::registry::issue::Leads;
use super::meta::sm::VerifiedSnapshot;
use super::native::names::what_lies_at;
use super::placed::BodyWritten;
use super::placed::Trash;
use super::raft::clock::TimeSays;
use super::restore::start::BeganWith;
use super::{Node, NodeError};
use crate::util::durable::Volatile;
use crate::util::now;

/// A lag above this pages the operator.
pub const LAG_ALERT: Secs = Secs::hours(1);
/// Versions and purges one round handles.
const BATCH: usize = 64;
/// The copy keeps the newest 48 snapshots, which are two days, and beside them the last one of each day
/// ([`KEEP_DAYS`]).
const KEEP_SNAPSHOTS: usize = 48;
/// For how many days the copy keeps the last snapshot of the day. Example: somebody notices on Friday that a program has broken the rows since
/// Monday. The storage can go back to the last snapshot of Sunday.
const KEEP_DAYS: usize = 30;
/// The newest snapshot of the copy is at most this old while the node applies entries: the copier
/// asks the node to cut one when it is older and entries were applied since (REVIEW28
/// X-DELTA-NODE-DATA-4). Whatever people did after it is lost with the servers: the rows of accounts, team
/// logs and heads are in the snapshot alone, so this is an hour. The node's own cadence, one snapshot per
/// 50,000 log entries (raft/mod.rs `snapshot_policy`), is weeks at a quiet cluster's traffic. When it cuts
/// more often than each hour, the copy takes the next one that is an hour younger.
pub const SNAPSHOT_EVERY: Secs = Secs::hours(1);
/// How long the copier waits before it asks the node for a snapshot again: the node builds one in
/// its own time.
pub const SNAPSHOT_ASK_EVERY: Secs = Secs::mins(15);
/// How many asks in a row that left the node's snapshot where it was make the copier say the node
/// accepts the ask and cuts nothing ([`CopyState::snapshot_idle_asks`], X-DELTA-OFFSITE4-3): the node
/// answers Ok once it has the command, and a build that fails after (a full disk, a quick check) leaves
/// its snapshot where it was, so an Ok is no cut. Two asks that left it are at least half an hour of the
/// node's time, longer than a build of a large meta.db takes.
pub const SNAPSHOT_IDLE_ASKS: u32 = 2;
/// The copier's cursor in the copy.
const CURSOR: &str = "cursor.json";
/// The copier's state on this server, in the metadata group's directory.
pub const STATE_FILE: &str = "offsite.json";
/// A snapshot on its way into the copy, sealed, beside the snapshots (M28).
const SEALING_FILE: &str = "offsite-sealing.tmp";
/// Rounds in a row the target may refuse one version while it answers other requests (a file size
/// limit, a path rule) before the version is set aside and the copy goes on past it (R17).
const TARGET_TRIES: u32 = 3;
/// The longest a set-aside version waits between two tries (R18).
const RETRY_MAX_SECS: i64 = 6 * 3600;
/// The largest cursor or snapshot sidecar read back, and what a version's sidecar holds besides
/// its chunk list.
const SMALL_MAX: ByteSize = ByteSize::mib(4);
/// The most one chunk adds to a version's sidecar: `{"len":4294967295,"blake3":"<64 hex>"},`
/// is 92 bytes.
pub const CHUNK_HASH_JSON: ByteSize = ByteSize::new(96);
/// The largest version sidecar read back (K8-2): [`SMALL_MAX`] for everything but the chunk
/// list, and [`CHUNK_HASH_JSON`] for each chunk the largest object can have (5 TiB in 10,000
/// parts: 1,320,720 chunks, about 127 MB). The sidecar's chunk list grows with the object (R42);
/// a fixed 4 MiB cap refused the sidecar of every object over about 180 GB, and the restore
/// stopped at its bucket.
pub const SIDECAR_MAX: ByteSize = sidecar_max(ChunkCount::most_in(
    MAX_OBJECT_SIZE,
    ByteSize::new(CHUNK_SIZE.to_usize() as u64),
    MAX_PARTS,
));
/// The largest sidecar of a version of `chunks` chunks.
pub const fn sidecar_max(chunks: ChunkCount) -> ByteSize {
    SMALL_MAX.saturating_add(CHUNK_HASH_JSON.saturating_mul(chunks.get()))
}
/// Lost chunks one call of [`repair_lost`] brings back at most; the PG engine names the rest
/// again at its next pass.
const REPAIR_PER_CALL: usize = 16;
/// A lost chunk the copy could not give back is asked for again after this long even while the
/// copy stands still ([`ask_again`]).
pub const REPAIR_AGAIN_SECS: azlin_proto::units::Secs = azlin_proto::units::Secs::new(600);
/// Entries [`Offsite::tried`] keeps at most.
const REPAIR_TRIED_MAX: usize = 4096;
/// [`Offsite::tried`] on this server, in its state home: a restart does not search the metadata
/// for every lost chunk again, nor fill the repair's slots with chunks the copy cannot give back
/// (K4-6).
pub const TRIED_FILE: &str = "offsite-tried.json";
/// The longest [`TRIED_FILE`] read ([`REPAIR_TRIED_MAX`] entries of about 100 bytes).
const TRIED_FILE_MAX: u64 = 4 << 20;
/// Rows of `objects` one page of the search for a lost chunk's object reads under the metadata
/// lock; the search yields between pages.
const SCAN_PAGE: usize = 2000;
/// The longest one round copies before it publishes where it stands and goes on in the next, so
/// the lag and the cursor stay current while a slow target works off a backlog.
const ROUND_TIME: Duration = Duration::from_secs(20);
/// node_config's key for the lag that raises `offsite_lag` (seconds; [`LAG_ALERT`] when
/// unset). Tests set it low to see the alert within minutes.
pub const LAG_ALERT_KEY: &str = "offsite_lag_alert_secs";
/// How long a purged version stays in the copy after the server purged it (REVIEW28 B4-5). The
/// copier used to delete it within the hour, so a wrong purge (a bucket's retention wrapped, a
/// ban lifted too late, a stale control state) was gone from the copy before anyone could look,
/// and the copy was all that was left. The server's purge log keeps its rows for 30 days, so the
/// grace stays below that ([`PURGE_GRACE_MAX`]): a copier that is down for longer than the
/// difference misses purges, a leak in the safe direction. Erasure reaches the copy this much
/// later (node_config [`PURGE_GRACE_KEY`] changes it per environment; 0 is at once).
pub const PURGE_GRACE: Secs = Secs::new(14 * 86_400);
/// The longest a node_config row may make the grace.
pub const PURGE_GRACE_MAX: Secs = Secs::new(20 * 86_400);
const _: () = assert!(
    PURGE_GRACE_MAX.get() < super::meta::db::PURGE_LOG_SECS.get(),
    "the purge log keeps its rows longer than the grace"
);
/// node_config: the grace in seconds (0: purges leave the copy at once; clamped to
/// [`PURGE_GRACE_MAX`]).
pub const PURGE_GRACE_KEY: &str = "offsite_purge_grace_secs";
/// node_config `true`: no purge is applied to the copy until the row is removed (an operator who
/// sees a purge that was not meant stops the copy's deletions before the grace ends).
pub const PURGE_HOLD_KEY: &str = "offsite_purge_hold";
/// node_config: how many purged versions may wait to leave the copy before the node says so (an
/// hourly error event); 0 turns the notice off.
pub const PURGE_BURST_KEY: &str = "offsite_purge_burst";
/// The default of [`PURGE_BURST_KEY`]: a drive of a few thousand versions is a normal cancellation.
pub const PURGE_BURST: u64 = 10_000;
/// How long a version stays set aside (the target refuses it, or it does not read here) before the
/// node says the copy lacks it (REVIEW28 B4-3). Set aside, the cursor passes it: the lag stays 0,
/// the audit skips it, and nothing else told the operator that the copy was incomplete.
pub const SET_ASIDE_ALERT: Secs = Secs::hours(6);
/// node_config: the hours-long wait in seconds ([`SET_ASIDE_ALERT`] when unset; 0 turns the
/// notice off).
pub const SET_ASIDE_ALERT_KEY: &str = "offsite_unreadable_alert_secs";
/// The pause between rounds when the copy is caught up, and after an error. The copy's lag is
/// the window a disaster loses, and a round with nothing new costs one local query, so it looks
/// often.
const IDLE: Duration = Duration::from_secs(5);
const AFTER_ERROR: Duration = Duration::from_secs(60);

/// An object's bytes on their way to or from the copy.
pub type BodyStream = Pin<Box<dyn Stream<Item = Result<Bytes, NodeError>> + Send>>;

/// A short, fixed-width hash of a bucket and key: names in the copy never carry keys.
pub fn key_hash(bucket: &str, key: &str) -> String {
    let mut h = blake3::Hasher::new();
    h.update(bucket.as_bytes());
    h.update(&[0]);
    h.update(key.as_bytes());
    azlin_proto::hex(h.finalize().as_bytes().get(..8).unwrap_or_default())
}

/// Where a version's bytes go in the copy.
pub fn object_path(bucket: &str, key: &str, version: u64) -> String {
    format!(
        "objects/{:016x}/{:016}/{version:020}-{}.obj",
        bucket_id(bucket),
        version / 10_000,
        key_hash(bucket, key)
    )
}

/// The JSON beside a file of the copy.
pub fn sidecar_path(path: &str) -> String {
    let stem = path
        .strip_suffix(".obj")
        .or_else(|| path.strip_suffix(".db"))
        .unwrap_or(path);
    format!("{stem}.json")
}

/// Where a metadata snapshot goes in the copy.
pub fn snapshot_path(index: u64) -> String {
    format!("meta/snap-{index:020}.db")
}

/// The age of the oldest version not copied yet; 0 when the copy is caught up (or the version
/// is stamped later than `now`: a clock step back is no lag).
pub fn lag(oldest_pending: Option<i64>, now: i64) -> Secs {
    oldest_pending
        .and_then(|t| Secs::from_i64(now.saturating_sub(t)))
        .unwrap_or(Secs::ZERO)
}

/// What the copy keeps beside each object: enough to put it back under its key.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Sidecar {
    pub bucket: String,
    pub key: String,
    pub version: u64,
    pub size: ByteSize,
    pub etag: String,
    pub content_type: Option<String>,
    pub user_meta: Vec<(String, String)>,
    pub created_at: i64,
    /// As it was when the version was copied; a restore takes newer tombstones from the newest
    /// snapshot in the copy.
    pub deleted_at: Option<i64>,
    pub cache_control: Option<String>,
    pub content_disposition: Option<String>,
    pub content_encoding: Option<String>,
    /// The share that wrote the version and whose cap its bytes count against (S14); none for
    /// the bucket's owner. A restore charges the share again (n34).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub writer: Option<String>,
    /// Its chunks' lengths and BLAKE3s, in order (R42): what a restore checks the bytes against
    /// where the ETag cannot be (a multipart one). Empty for a version whose chunks carry none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub chunks: Vec<ChunkHash>,
}

/// One chunk of a version as its sidecar names it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChunkHash {
    pub len: u32,
    /// Hex BLAKE3 of the chunk's bytes.
    pub blake3: String,
}

/// The chunk hashes of `m` for its sidecar: every chunk's, when every chunk has one and they
/// cover the version; none otherwise.
fn chunk_hashes(m: &ObjectMeta) -> Vec<ChunkHash> {
    let whole = !m.chunks.is_empty()
        && m.chunks.iter().all(|c| c.blake3 != [0u8; 32])
        && m.chunks.iter().map(|c| u64::from(c.len)).sum::<u64>() == m.size.get();
    if !whole {
        return Vec::new();
    }
    m.chunks
        .iter()
        .map(|c| ChunkHash {
            len: c.len,
            blake3: azlin_proto::hex(&c.blake3),
        })
        .collect()
}

/// `body` checked against `chunks` as it streams (R42): the piece that completes a chunk whose
/// BLAKE3 is not the sidecar's, or brings more bytes than the chunks hold, ends it with an error.
fn checked_body(body: BodyStream, chunks: Vec<ChunkHash>, path: String) -> BodyStream {
    let (mut idx, mut in_chunk, mut h) = (0usize, 0u64, blake3::Hasher::new());
    Box::pin(body.map(move |item| {
        let piece = item?;
        let mut rest: &[u8] = &piece;
        while !rest.is_empty() {
            let Some(c) = chunks.get(idx) else {
                return Err(NodeError::Internal(format!(
                    "{path}: more bytes than its chunks in the sidecar"
                )));
            };
            let want = u64::from(c.len).saturating_sub(in_chunk);
            let take = usize::try_from(want).map_or(rest.len(), |w| w.min(rest.len()));
            let (here, later) = rest.split_at(take);
            h.update(here);
            in_chunk = in_chunk.saturating_add(take as u64);
            rest = later;
            if in_chunk == u64::from(c.len) {
                if azlin_proto::hex(h.finalize().as_bytes()) != c.blake3 {
                    return Err(NodeError::Internal(format!(
                        "{path}: chunk {idx} does not match its BLAKE3 in the sidecar: damaged at the provider"
                    )));
                }
                idx += 1;
                in_chunk = 0;
                h = blake3::Hasher::new();
            }
        }
        Ok(piece)
    }))
}

impl Sidecar {
    fn of(row: &VersionRow, m: &ObjectMeta, writer: Option<String>) -> Sidecar {
        Sidecar {
            bucket: row.bucket.clone(),
            key: row.key.clone(),
            version: row.version,
            size: m.size,
            etag: m.etag.clone(),
            content_type: m.content_type.clone(),
            user_meta: m.user_meta.clone(),
            created_at: m.created_at,
            deleted_at: m.deleted_at,
            cache_control: m.cache_control.clone(),
            content_disposition: m.content_disposition.clone(),
            content_encoding: m.content_encoding.clone(),
            writer,
            chunks: chunk_hashes(m),
        }
    }
}

/// Each key's newest version, unless that one is deleted: what a restore puts back.
pub fn newest_live(all: Vec<Sidecar>) -> Vec<Sidecar> {
    let mut newest: BTreeMap<(String, String), Sidecar> = BTreeMap::new();
    for s in all {
        let k = (s.bucket.clone(), s.key.clone());
        match newest.get(&k) {
            Some(have) if have.version >= s.version => {}
            _ => {
                newest.insert(k, s);
            }
        }
    }
    newest
        .into_values()
        .filter(|s| s.deleted_at.is_none())
        .collect()
}

// ---- one copy directory per metadata group ------------------------------------------------------
//
// Object versions are the metadata group's Raft log index, and a group formed anew (a replaced
// server, a server rebuilt from the copy) restarts its log near 1. So each group copies into a
// directory of its own, `groups/<generation>-<id>/`, holding the same layout as the root, and the
// root is the groups from before the ids (generation 0). A copier only ever goes on from its own
// group's cursor; a restore orders the groups by generation and versions within one group.

/// Where the groups of this release keep their copies, under the target's base URL.
const GROUPS: &str = "groups/";

/// One metadata group's place in the copy.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GroupDir {
    /// Its rank among the copy's groups: 0 for the root, then one above the newest at its start.
    pub generation: u64,
    /// The group's id ([`Source::group_id`]); none for the root.
    pub id: Option<String>,
    /// Its directory under the base URL, ending in `/`; empty for the root.
    pub dir: String,
}

impl GroupDir {
    /// The copy's root: the groups from before the ids.
    pub fn legacy() -> GroupDir {
        GroupDir {
            generation: 0,
            id: None,
            dir: String::new(),
        }
    }

    /// Group `id`'s directory at `generation`.
    pub fn named(generation: u64, id: &str) -> GroupDir {
        GroupDir {
            generation,
            id: Some(id.to_string()),
            dir: format!("{GROUPS}{generation:06}-{id}/"),
        }
    }

    /// `000001-<id>`, as `groups/` lists it; anything else is not a group directory.
    fn parse(name: &str) -> Option<GroupDir> {
        let (gen, id) = name.trim_end_matches('/').split_once('-')?;
        let generation: u64 = gen.parse().ok()?;
        (generation > 0 && !id.is_empty() && id.bytes().all(|b| b.is_ascii_alphanumeric()))
            .then(|| GroupDir::named(generation, id))
    }
}

/// The copy's groups, oldest first: the root (generation 0, always listed: a restore finds it
/// empty when no group from before wrote there), then every `groups/` directory.
pub async fn copy_groups(dav: &DavClient) -> Result<Vec<GroupDir>, String> {
    let mut out: Vec<GroupDir> = dav
        .list(GROUPS)
        .await
        .map_err(dav_err)?
        .iter()
        .filter_map(|n| GroupDir::parse(n))
        .collect();
    out.sort_by_key(|g| g.generation);
    out.insert(0, GroupDir::legacy());
    Ok(out)
}

/// The directory group `id` copies into: its own when the copy has one, else a new one a
/// generation above the newest. A group without an id copies into the root.
pub fn dir_for(groups: &[GroupDir], id: Option<&str>) -> GroupDir {
    let Some(id) = id else {
        return GroupDir::legacy();
    };
    if let Some(g) = groups.iter().find(|g| g.id.as_deref() == Some(id)) {
        return g.clone();
    }
    let newest = groups.iter().map(|g| g.generation).max().unwrap_or(0);
    GroupDir::named(newest + 1, id)
}

/// Whether `st` is group `id`'s own state. Another group's cursor counts in another numbering:
/// going on from it would skip this group's versions, so it is refused, loudly.
pub fn check_group(st: &CopyState, id: Option<&str>) -> Result<(), String> {
    if st.group.as_deref() == id {
        return Ok(());
    }
    Err(format!(
        "the copy's cursor belongs to another metadata group ({}, this one is {}): refusing to go on from it",
        st.group.as_deref().unwrap_or("a group from before the ids"),
        id.unwrap_or("a group from before the ids")
    ))
}

/// A group's copy as its copier works on it: the directory, a client inside it, the state.
pub struct GroupCopy {
    /// Where in the copy.
    pub dir: GroupDir,
    /// A client whose base is that directory: the copy's layout below it is the root's.
    pub dav: DavClient,
    /// The copier's state, this group's own.
    pub state: CopyState,
}

/// Whether the copier state `a` stands further along than `b`: its cursor past `b`'s, then a later
/// purge applied, then a later round.
pub fn further(a: &CopyState, b: &CopyState) -> bool {
    let at = |s: &CopyState| {
        (
            s.cursor.version,
            s.cursor.bucket.clone(),
            s.cursor.key.clone(),
            s.purge_seq,
            s.updated_at,
        )
    };
    at(a) > at(b)
}

/// Opens `src`'s group in the copy: finds (or names) its directory and its cursor there, and goes
/// on from whichever stands further, the copy's or `local` (this server's saved state, when it is
/// the group's own). K4-14: the local state won before, so a server that led again rewound the copy
/// to its previous term and uploaded every version since once more; it is saved only while
/// leading, so it is behind whenever another server copied meanwhile. None while a group formed by
/// this release waits for its id: it holds no version yet, and it never writes into the root.
/// A cursor of another group in the copy is an error.
pub async fn open_group<S: Source + ?Sized>(
    src: &S,
    root: &DavClient,
    local: Option<CopyState>,
) -> Result<Option<GroupCopy>, String> {
    // K5-5: an id that does not read is no proof of a group from before the ids; read as
    // absent, this group's versions went into the copy's root, which belongs to those groups
    let id = match src.group_id().await {
        Read::Found(id) => Some(id),
        Read::Absent => None,
        Read::Failed(e) => return Err(format!("the metadata group's id does not read: {e}")),
    };
    if id.is_none()
        && src
            .versions_after(&VersionCursor::default(), 1)
            .await?
            .is_empty()
    {
        return Ok(None);
    }
    let groups = copy_groups(root).await?;
    let dir = dir_for(&groups, id.as_deref());
    // the directory is made by the group client's own probe, at the copier's first round
    let dav = root.at(&dir.dir);
    let remote = load_remote_state(&dav).await?;
    if let Some(r) = &remote {
        check_group(r, id.as_deref())?;
    }
    let state = match (local.filter(|s| s.group == id), remote) {
        (Some(l), Some(r)) if further(&r, &l) => r,
        (Some(l), _) => l,
        (None, Some(r)) => r,
        (None, None) => CopyState {
            group: id.clone(),
            ..CopyState::default()
        },
    };
    Ok(Some(GroupCopy { dir, dav, state }))
}

/// The groups a restore reads: `from` (a directory as `[offsite] restore_from` names it, the root
/// as "") and every newer one; all of them without it. An unknown name is an error.
pub fn restore_groups(groups: &[GroupDir], from: Option<&str>) -> Result<Vec<GroupDir>, String> {
    let Some(from) = from else {
        return Ok(groups.to_vec());
    };
    let want = from.trim().trim_end_matches('/');
    let start = groups
        .iter()
        .find(|g| g.dir.trim_end_matches('/') == want)
        .ok_or_else(|| format!("[offsite] restore_from {from}: no such group in the copy"))?;
    Ok(groups
        .iter()
        .filter(|g| g.generation >= start.generation)
        .cloned()
        .collect())
}

/// Each key's newest version across groups, unless deleted: the newer generation first, then the
/// higher version within one generation. Two groups' version numbers never compare: the lost
/// group's high ones never beat the replacement's low ones.
pub fn newest_live_across(all: Vec<(u64, Sidecar)>) -> Vec<(u64, Sidecar)> {
    let mut newest: BTreeMap<(String, String), (u64, Sidecar)> = BTreeMap::new();
    for (g, s) in all {
        let k = (s.bucket.clone(), s.key.clone());
        match newest.get(&k) {
            Some((hg, have)) if (*hg, have.version) >= (g, s.version) => {}
            _ => {
                newest.insert(k, (g, s));
            }
        }
    }
    newest
        .into_values()
        .filter(|(_, s)| s.deleted_at.is_none())
        .collect()
}

/// Where the copier stands; kept on this server and in the copy.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CopyState {
    /// The last version copied.
    pub cursor: VersionCursor,
    /// The last purge applied to the copy.
    pub purge_seq: i64,
    /// The snapshot copied last.
    pub snapshot_index: Option<u64>,
    /// When that snapshot was cut: the node's own cut time when its info file says (a snapshot is as old as
    /// its cut, never its upload: X-DELTA-OFFSITE4-3), else when it went up (this server's clock at the
    /// round). The evidence a restore takes its deletions from is as old as this ([`snapshot_due`], REVIEW28
    /// X-DELTA-NODE-DATA-4).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub snapshot_at: Option<UnixSecs>,
    /// When the snapshots in the copy were cut, as far as the copier has read it. [`thin_out`] goes by it.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub snapshot_cuts: BTreeMap<u64, UnixSecs>,
    /// When the copier last asked the node to cut a snapshot ([`Source::snapshot_now`]), by this
    /// server's clock at the round: for the operator to read. The pacing of the asks is
    /// [`CopyState::snapshot_asked`]'s, never this stamp's (a stamp of a faster clock, or of a
    /// clock that stepped back, blocked every ask until the clock caught up: X-DELTA-NODE5-5).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub snapshot_asked_at: Option<UnixSecs>,
    /// When the copier last asked the node for a snapshot, on the monotonic clock ([`Source::monotonic`]):
    /// a node builds one in its own time, so the next ask waits [`SNAPSHOT_ASK_EVERY`] of it. Not
    /// kept: a start of the copier is a new clock, and asks again at its first round.
    #[serde(skip)]
    pub snapshot_asked: Option<std::time::Instant>,
    /// While the node cannot cut the snapshot the copier asks for: since when (this server's clock)
    /// and what the node answered last. A failed ask was one log line a quarter of an hour and nothing
    /// else; the status, the page and the drill read this (X-DELTA-NODE5-12).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub snapshot_ask_failing: Option<AskFailure>,
    /// Since when the copy holds versions and no snapshot (this server's clock): the want's own age.
    /// The asks may all be accepted and cut nothing (the real ask returns once the node has the command,
    /// and a build that fails after is the node's own), so the age of "no snapshot" is the copy's, never
    /// only the asks' failures (X-DELTA-OFFSITE4-3). A stamp ahead of the clock starts it again.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub held_without_snapshot_since: Option<UnixSecs>,
    /// The node's snapshot index when the copier last asked it for one, and how many asks in a row left
    /// it where it was ([`SNAPSHOT_IDLE_ASKS`] of them: the node accepts the ask and cuts nothing).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub snapshot_asked_index: Option<u64>,
    #[serde(default, skip_serializing_if = "no_asks")]
    pub snapshot_idle_asks: u32,
    /// Totals since the copy began.
    pub copied_objects: u64,
    pub copied_bytes: ByteSize,
    /// The copy's lag at the end of the last attempt ([`live_lag`] reads it at any moment).
    #[serde(default, rename = "lag_secs")]
    pub lag: Secs,
    /// The last round's error, if it failed.
    #[serde(default)]
    pub last_error: Option<String>,
    /// While rounds fail: when the copier last succeeded, or started if it never did. The lag
    /// counts from here too, so a target that refuses everything shows a growing lag even when
    /// nothing new is written. None while rounds succeed.
    #[serde(default)]
    pub failing_since: Option<i64>,
    /// Versions whose bytes could not be read here when their turn came (a lost chunk, a disk
    /// away): set aside so the copy goes on past them, and tried again every round until they
    /// copy. At most [`MAX_SET_ASIDE`].
    #[serde(default)]
    pub unreadable: Vec<SetAside>,
    /// When the last round ended.
    #[serde(default)]
    pub updated_at: i64,
    /// The metadata group whose cursor this is ([`check_group`]); none for the root's groups
    /// from before the ids.
    #[serde(default)]
    pub group: Option<String>,
    /// Where the audit of the copy stands ([`audit`]).
    #[serde(default)]
    pub audit: audit::AuditState,
    /// The last day of which every line about an erased account or a removed device lies beside the copies ([`journal`]), counted from 1970.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub journal_through: Option<u64>,
    /// The version the target refused in the rounds before, and in how many in a row (R17): at
    /// [`TARGET_TRIES`] it is set aside, so the versions after it are copied.
    #[serde(default)]
    pub refused: Option<Refused>,
}

/// Whether no ask left the node's snapshot where it was (the document keeps no count then).
fn no_asks(n: &u32) -> bool {
    *n == 0
}

/// A spell of failed asks for a snapshot ([`CopyState::snapshot_ask_failing`]).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AskFailure {
    /// When the first ask of the spell failed (a stamp ahead of the clock starts the spell again).
    pub since: UnixSecs,
    /// What the node answered the last ask.
    pub error: String,
}

/// A version the target refused, round after round.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Refused {
    pub bucket: String,
    pub key: String,
    pub version: u64,
    /// Rounds in a row.
    pub tries: u32,
}

impl Refused {
    fn is(&self, row: &VersionRow) -> bool {
        self.version == row.version && self.bucket == row.bucket && self.key == row.key
    }
}

/// How long a set-aside version waits after its `tries`-th failed try: [`REPAIR_AGAIN_SECS`],
/// doubling, at most [`RETRY_MAX_SECS`] (R18).
pub fn retry_after(tries: u32) -> i64 {
    let doublings = tries.saturating_sub(1).min(16);
    REPAIR_AGAIN_SECS
        .to_i64()
        .saturating_mul(1i64 << doublings)
        .min(RETRY_MAX_SECS)
}

/// A version the copier could not read, waiting for another try.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SetAside {
    pub bucket: String,
    pub key: String,
    pub version: u64,
    pub size: ByteSize,
    pub created_at: i64,
    /// Why its read failed the last time.
    pub error: String,
    /// When it was first set aside.
    pub since: i64,
    /// The tries that failed; the next waits [`retry_after`] of them (R18).
    #[serde(default)]
    pub tries: u32,
    /// When it is tried again; 0: at the next round.
    #[serde(default)]
    pub next_at: i64,
    /// The target refused it (R17), rather than the read here failing.
    #[serde(default)]
    pub refused: bool,
}

impl SetAside {
    fn row(&self) -> VersionRow {
        VersionRow {
            bucket: self.bucket.clone(),
            key: self.key.clone(),
            version: self.version,
            size: self.size.get(),
            created_at: self.created_at,
            deleted_at: None,
        }
    }
}

/// Versions [`CopyState::unreadable`] holds at most. More unreadable versions than this means the
/// store has lost much more than a disk's worth: the copier then stops at the next one and the
/// lag grows, which pages.
pub const MAX_SET_ASIDE: usize = 1024;

/// Why one version did not copy.
enum CopyFailure {
    /// Its bytes could not be read here: set it aside and go on.
    Source(String),
    /// The target refused or did not answer: the round ends and is tried again.
    Target(String),
    /// It would take the place of a file, and as many files left the copy within the last hour as may
    /// ([`DavError::Later`]): the round ends and is tried again. That says nothing about the version.
    Later(String),
}

impl From<DavError> for CopyFailure {
    fn from(e: DavError) -> CopyFailure {
        match e {
            DavError::Later(why) => CopyFailure::Later(why),
            other => CopyFailure::Target(dav_err(other)),
        }
    }
}

/// What the copy has of a version before it is uploaded.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Held {
    /// Nothing, or a good one. When the cursor was lost, the copier goes over all of them once more, and a good one stays where it is.
    NothingOrGood,
    /// The audit has read it back, and it is damaged. It goes as soon as the new one is there.
    Damaged,
}

/// Uploads one version and its sidecar. A failure of the read is told apart from the target's:
/// the body stream records its first error before the upload breaks off on it.
async fn copy_version<S: Source + ?Sized>(
    src: &S,
    dav: &DavClient,
    row: &VersionRow,
    meta: &ObjectMeta,
    held: Held,
) -> Result<(), CopyFailure> {
    let path = object_path(&row.bucket, &row.key, row.version);
    let read_error: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));
    let seen = read_error.clone();
    let body: BodyStream = Box::pin(src.read(meta).map(move |item| {
        if let Err(e) = &item {
            let mut first = seen.lock().unwrap_or_else(|p| p.into_inner());
            if first.is_none() {
                *first = Some(e.to_string());
            }
        }
        item
    }));
    // the upload goes to a name of its own and takes the version's place only once whole: a
    // WebDAV server may keep what a broken upload sent, and a version copied before (a copier
    // going over it again from an older cursor) must keep its whole copy when this read fails
    let part = layout::part_of(&path);
    let sent = dav.put_stream(&part, body, meta.size).await;
    let broke = read_error.lock().unwrap_or_else(|p| p.into_inner()).take();
    if let Some(e) = broke {
        if let Err(d) = dav.delete(&part).await {
            log::warn!(target: "azlin::offsite", "{part}: the broken upload's rest stays until the next try ({d})");
        }
        return Err(CopyFailure::Source(e));
    }
    sent?;
    match held {
        Held::NothingOrGood => {}
        Held::Damaged => dav.delete(&path).await?,
    }
    let placed = dav.rename(&part, &path).await?;
    let writer = src.writer(row).await.map_err(CopyFailure::Source)?;
    let side = Sidecar::of(row, meta, writer);
    let at = sidecar_path(&path);
    match placed {
        Placed::Now => {}
        Placed::ThereAlready if holds_sidecar(dav, &at, &side).await? => return Ok(()),
        Placed::ThereAlready => {}
    }
    let side = serde_json::to_vec(&side).map_err(|e| CopyFailure::Target(e.to_string()))?;
    Ok(dav.put_meta(&at, &side).await?)
}

/// Whether the copy has this sidecar already. One that is damaged or says something else is written anew. When the version was deleted does not
/// count: a restore reads that in a snapshot, and a copier that begins anew would use up all files that may leave within an hour for it.
async fn holds_sidecar(dav: &DavClient, at: &str, side: &Sidecar) -> Result<bool, DavError> {
    match dav.get_meta(at, SIDECAR_MAX).await {
        Ok(Some(bytes)) => {
            let held = serde_json::from_slice::<Sidecar>(&bytes);
            Ok(held.is_ok_and(|held| {
                let deleted_at = side.deleted_at;
                Sidecar { deleted_at, ..held } == *side
            }))
        }
        Ok(None) | Err(DavError::Damaged(_)) => Ok(false),
        Err(e) => Err(e),
    }
}

/// Tries the set-aside versions that are due again (R18: each waits [`retry_after`] its failed
/// tries, and the round's time limit holds here too): one that copies leaves the list, one that
/// still does not waits longer. A version the target refuses waits its turn again while the
/// target answers; a target that does not answer ends the round, the list kept whole.
async fn retry_set_aside<S: Source + ?Sized>(
    src: &S,
    dav: &DavClient,
    st: &mut CopyState,
    done: &mut RoundDone,
    now: i64,
    started: std::time::Instant,
    limit: Duration,
) -> Result<(), String> {
    let pending = std::mem::take(&mut st.unreadable);
    let mut left = Vec::with_capacity(pending.len());
    let mut rest = pending.into_iter();
    while let Some(mut a) = rest.next() {
        if a.next_at > now || started.elapsed() >= limit {
            left.push(a);
            continue;
        }
        let row = a.row();
        let meta = match src.version(&row).await {
            Ok(Some(m)) => m,
            // purged meanwhile: nothing to copy any more
            Ok(None) => continue,
            Err(e) => {
                left.push(a);
                left.extend(rest);
                st.unreadable = left;
                return Err(e);
            }
        };
        match copy_version(src, dav, &row, &meta, Held::NothingOrGood).await {
            Ok(()) => {
                done.objects += 1;
                done.bytes = done.bytes.saturating_add(meta.size);
                st.copied_objects = st.copied_objects.saturating_add(1);
                st.copied_bytes = st.copied_bytes.saturating_add(meta.size);
            }
            Err(CopyFailure::Source(e)) => {
                a.error = e;
                a.refused = false;
                a.tries = a.tries.saturating_add(1);
                a.next_at = now.saturating_add(retry_after(a.tries));
                left.push(a);
            }
            Err(CopyFailure::Target(e)) if a.refused && dav.answers().await => {
                a.error = e;
                a.tries = a.tries.saturating_add(1);
                a.next_at = now.saturating_add(retry_after(a.tries));
                left.push(a);
            }
            Err(CopyFailure::Target(e) | CopyFailure::Later(e)) => {
                left.push(a);
                left.extend(rest);
                st.unreadable = left;
                return Err(e);
            }
        }
    }
    st.unreadable = left;
    Ok(())
}

/// What one round did.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct RoundDone {
    pub objects: u64,
    pub bytes: ByteSize,
    pub purged: u64,
    /// A full batch: more is waiting.
    pub more: bool,
}

/// What the copier reads: the node's metadata group and read path (tests use a stand-in).
///
/// Every metadata read is async: the node's reads go to the blocking pool through a reader
/// connection, never under the state machine's mutex on a runtime worker (K7-1, K7-6, RF9).
pub trait Source: Send + Sync {
    fn versions_after(
        &self,
        after: &VersionCursor,
        limit: usize,
    ) -> impl std::future::Future<Output = Result<Vec<VersionRow>, String>> + Send;
    /// The version's metadata; None once it was purged.
    fn version(
        &self,
        row: &VersionRow,
    ) -> impl std::future::Future<Output = Result<Option<ObjectMeta>, String>> + Send;
    fn purges_after(
        &self,
        seq: i64,
        limit: usize,
    ) -> impl std::future::Future<Output = Result<Vec<PurgeRow>, String>> + Send;
    /// How long a purged version stays in the copy and whether the copier holds every purge
    /// back now ([`PURGE_GRACE`], [`PURGE_HOLD_KEY`]).
    fn purge_policy(&self) -> impl std::future::Future<Output = (Secs, bool)> + Send {
        async { (PURGE_GRACE, false) }
    }
    /// Whether something may leave the copy now, and from when a purge's grace counts
    /// ([`super::placed::MapCache::trash`]). Every source says it: one that forgot would delete during a dispute.
    fn trash(&self) -> Trash;
    /// How many purges follow `seq` in the log: the versions that wait to leave the copy. An error
    /// when the log cannot be read: "nothing waits" is not what a failed read says (K5).
    fn purges_waiting(
        &self,
        _seq: i64,
    ) -> impl std::future::Future<Output = Result<u64, String>> + Send {
        async { Ok(0) }
    }
    /// The newest snapshot whose bytes match their hash (hashing it: off the runtime's workers), with
    /// the time the node cut it when its info file says (the copy ages it by that, X-DELTA-OFFSITE4-3).
    fn snapshot(&self) -> impl std::future::Future<Output = Option<VerifiedSnapshot>> + Send;
    /// The newest snapshot's index without hashing it: a round hashes only a new one.
    fn snapshot_index(&self) -> impl std::future::Future<Output = Option<u64>> + Send {
        async { self.snapshot().await.and_then(|s| s.index) }
    }
    /// When the newest snapshot was cut, also without hashing it. `None`: this node did not see it.
    fn snapshot_cut_at(&self) -> impl std::future::Future<Output = Option<UnixSecs>> + Send {
        async { None }
    }
    /// The log index this node has applied; none where it cannot say (no core running). The copier
    /// asks for a snapshot only when entries were applied after the copy's newest one.
    fn applied_index(&self) -> impl std::future::Future<Output = Option<u64>> + Send {
        async { None }
    }
    /// Has the node cut a snapshot of its metadata now (REVIEW28 X-DELTA-NODE-DATA-4: the copier's
    /// own trigger, beside the node's cadence of one per 50,000 log entries). It is cut in the
    /// node's time: [`Source::snapshot_index`] shows it once it is there. A source that cannot
    /// cut one (a test's stand-in) says Ok and changes nothing.
    fn snapshot_now(&self) -> impl std::future::Future<Output = Result<(), String>> + Send {
        async { Ok(()) }
    }
    /// The monotonic clock the copier paces its asks for a snapshot on ([`snapshot_due`]); a test
    /// moves it.
    fn monotonic(&self) -> std::time::Instant {
        std::time::Instant::now()
    }
    /// Whether this server's clock cannot be trusted now (its time sync failed: the clock may run
    /// ahead or behind): the retention loop's purge grace is held by it and so is the ask for a
    /// snapshot, whose due time is read off stamps of the same clock (X-DELTA-NODE5-5).
    fn clock_untrusted(&self) -> impl std::future::Future<Output = bool> + Send {
        async { false }
    }
    /// The live bytes the node holds: the audit's pass budget follows it
    /// ([`audit::pass_budget`]); 0 (the floor) where the source cannot say.
    fn stored_bytes(&self) -> impl std::future::Future<Output = ByteSize> + Send {
        async { ByteSize::ZERO }
    }
    /// The version's bytes.
    fn read(&self, meta: &ObjectMeta) -> BodyStream;
    /// The metadata group's id from its founding entry; absent for a group from before the ids,
    /// failed when it does not read (never read as absent: K5-5).
    fn group_id(&self) -> impl std::future::Future<Output = Read<String>> + Send {
        async { Read::Absent }
    }
    /// The share that wrote the version (S14); none for the bucket's owner.
    fn writer(
        &self,
        _row: &VersionRow,
    ) -> impl std::future::Future<Output = Result<Option<String>, String>> + Send {
        async { Ok(None) }
    }
}

impl Source for Node {
    async fn versions_after(
        &self,
        after: &VersionCursor,
        limit: usize,
    ) -> Result<Vec<VersionRow>, String> {
        let after = after.clone();
        self.sm
            .read(move |db| {
                db.versions_after(Some(&after), limit)
                    .map_err(|e| e.to_string())
            })
            .await
    }

    async fn version(&self, row: &VersionRow) -> Result<Option<ObjectMeta>, String> {
        let row = row.clone();
        self.sm
            .read(move |db| {
                db.version(&row.bucket, &row.key, row.version)
                    .map_err(|e| e.to_string())
            })
            .await
    }

    async fn purges_after(&self, seq: i64, limit: usize) -> Result<Vec<PurgeRow>, String> {
        self.sm
            .read(move |db| db.purges_after(seq, limit).map_err(|e| e.to_string()))
            .await
    }

    async fn purge_policy(&self) -> (Secs, bool) {
        let st = self.control.get();
        let grace = st
            .config(PURGE_GRACE_KEY)
            .and_then(|v| v.trim().parse::<u64>().ok())
            .map_or(PURGE_GRACE, |s| Secs::new(s.min(PURGE_GRACE_MAX.get())));
        // a clock that may run ahead ages every purge past its grace: the retention loop's own rule
        let held = st.config(PURGE_HOLD_KEY).is_some_and(|v| v == "true")
            || Source::clock_untrusted(self).await;
        (grace, held)
    }

    fn trash(&self) -> Trash {
        self.maps.trash()
    }

    async fn clock_untrusted(&self) -> bool {
        match self.raft.time().now() {
            // it cannot be compared with the signed time, or it does not fit it
            TimeSays::NotCertain(_) => true,
            TimeSays::Certain(_) => {
                super::netops::time_sync_failed_since(super::netops::status().as_ref()).is_some()
            }
        }
    }

    async fn purges_waiting(&self, seq: i64) -> Result<u64, String> {
        self.sm
            .read(move |db| db.purges_max_seq().map_err(|e| e.to_string()))
            .await
            .map(|max| u64::try_from(max.saturating_sub(seq)).unwrap_or(0))
    }

    async fn snapshot(&self) -> Option<VerifiedSnapshot> {
        // BLAKE3 of the whole file: seconds per GB, on the blocking pool (K7-6)
        let sm = self.sm.clone();
        tokio::task::spawn_blocking(move || sm.verified_snapshot())
            .await
            .ok()
            .flatten()
    }

    async fn snapshot_index(&self) -> Option<u64> {
        self.sm.snapshot_index()
    }

    async fn snapshot_cut_at(&self) -> Option<UnixSecs> {
        self.sm.snapshot_cut_at()
    }

    async fn applied_index(&self) -> Option<u64> {
        self.raft.metrics().last_applied.map(|l| l.index)
    }

    async fn snapshot_now(&self) -> Result<(), String> {
        self.raft.trigger_snapshot().await
    }

    async fn stored_bytes(&self) -> ByteSize {
        match self.sm.read(|db| db.totals()).await {
            Read::Found((bytes, _)) => ByteSize::new(bytes),
            _ => ByteSize::ZERO,
        }
    }

    async fn group_id(&self) -> Read<String> {
        self.sm.read(|db| db.group_id()).await
    }

    async fn writer(&self, row: &VersionRow) -> Result<Option<String>, String> {
        let row = row.clone();
        self.sm
            .read(move |db| {
                db.writer(&row.bucket, &row.key, row.version)
                    .map_err(|e| e.to_string())
            })
            .await
    }

    fn read(&self, meta: &ObjectMeta) -> BodyStream {
        // the copy reads every object once: it takes the cache's hits but admits nothing
        let rx = super::datapath::read_stream(
            self.self_arc(),
            meta.chunks.clone(),
            0,
            meta.size.get(),
            super::memory::cache::Reader::Background,
        );
        Box::pin(futures::stream::unfold(rx, |mut rx| async move {
            rx.recv().await.map(|item| (item, rx))
        }))
    }
}

fn dav_err(e: DavError) -> String {
    e.to_string()
}

/// What became of a file and its sidecar that are to leave the copy.
enum Gone {
    Now,
    /// As many files left the copy within the last hour as may ([`DavError::Later`]).
    Later,
}

/// Deletes the file at `path`, and its sidecar before it: a file without one is no version to a restore,
/// and a sidecar without its file would be one that got lost. One that is not there is fine, so a second
/// try goes on where the first one ended.
async fn leaves(dav: &DavClient, path: &str) -> Result<Gone, String> {
    for path in [sidecar_path(path), path.to_string()] {
        match dav.delete(&path).await {
            Ok(()) => {}
            Err(DavError::Later(_)) => return Ok(Gone::Later),
            Err(e) => return Err(dav_err(e)),
        }
    }
    Ok(Gone::Now)
}

/// One round of the copier and the lag it reports. A failed round keeps its cursor (what it
/// copied before the failure stays copied) and its error, and the failure counts from the last
/// round that succeeded, or from `since` (when this copier started) if none did.
pub async fn step<S: Source + ?Sized>(
    src: &S,
    dav: &DavClient,
    st: &mut CopyState,
    since: i64,
    now: i64,
) -> Result<RoundDone, String> {
    let res = round(src, dav, st, now).await;
    if let Err(e) = &res {
        st.last_error = Some(e.clone());
        st.failing_since = Some(if st.updated_at > 0 {
            st.updated_at
        } else {
            since
        });
    }
    st.lag = live_lag(src, st, now).await;
    res
}

/// The copy's lag at `now`, read from the copier's cursor: the age of the oldest version not
/// copied yet, and while rounds fail at least the time since the last success. Versions written
/// since the copier's last round count at once.
pub async fn live_lag<S: Source + ?Sized>(src: &S, st: &CopyState, now: i64) -> Secs {
    let pending = match src.versions_after(&st.cursor, 1).await {
        Ok(rows) => lag(rows.first().map(|r| r.created_at), now),
        Err(e) => {
            // the metadata cannot say what waits: the lag of the last attempt stands
            log::warn!(target: "azlin::offsite", "the lag's pending versions: {e}");
            st.lag
        }
    };
    let failing = lag(st.failing_since, now);
    pending.max(failing)
}

/// The copier's state when not even its cursor loads (the copy does not answer): what the copy has
/// is not known, so every version counts as pending, and the failure counts from this server's
/// last success kept in its saved state (`local`, of this group), else from `since` (when this
/// server's copier took its turn). ARCH27 K4: it counted from the round's own start, so a copy
/// that never answered after a restart showed no failure age, and an empty group no lag at all.
pub(crate) async fn unloaded_state<S: Source + ?Sized>(
    src: &S,
    error: &str,
    local: Option<&CopyState>,
    since: i64,
    now: i64,
) -> CopyState {
    let from = local
        .and_then(|l| {
            l.failing_since
                .or((l.updated_at > 0).then_some(l.updated_at))
        })
        .map_or(since, |t| t.min(since));
    let mut state = CopyState {
        last_error: Some(error.to_string()),
        failing_since: Some(from),
        ..CopyState::default()
    };
    state.lag = live_lag(src, &state, now).await;
    state
}

/// Whether a version waits for the copier (written after its cursor); `None` when the metadata
/// cannot say. Unlike the lag, which is an age in whole seconds, this says "the copy has every
/// version" exactly: a version written in the current second waits with a lag of 0.
pub async fn waiting<S: Source + ?Sized>(src: &S, st: &CopyState) -> Option<bool> {
    src.versions_after(&st.cursor, 1)
        .await
        .ok()
        .map(|rows| !rows.is_empty())
}

/// One round: copy the next versions, drop purged ones, upload a new snapshot, write the
/// cursor into the copy.
pub async fn round<S: Source + ?Sized>(
    src: &S,
    dav: &DavClient,
    st: &mut CopyState,
    now: i64,
) -> Result<RoundDone, String> {
    round_within(src, dav, st, now, ROUND_TIME).await
}

/// A round that stops copying versions once `limit` has passed and says there is more; the
/// purges and the snapshot wait for a round with time left.
pub async fn round_within<S: Source + ?Sized>(
    src: &S,
    dav: &DavClient,
    st: &mut CopyState,
    now: i64,
    limit: Duration,
) -> Result<RoundDone, String> {
    let started = std::time::Instant::now();
    let before = st.clone();
    let mut done = RoundDone::default();
    // the target is a WebDAV server the copy can use, its base made (once, and after a conflict)
    dav.ready().await.map_err(dav_err)?;
    if !st.unreadable.is_empty() {
        retry_set_aside(src, dav, st, &mut done, now, started, limit).await?;
    }
    let rows = src.versions_after(&st.cursor, BATCH).await?;
    done.more = rows.len() >= BATCH;
    let mut cut = false;
    for row in rows {
        if started.elapsed() >= limit {
            cut = true;
            done.more = true;
            break;
        }
        // a version purged since it was listed is gone: nothing to copy
        if let Some(meta) = src.version(&row).await? {
            match copy_version(src, dav, &row, &meta, Held::NothingOrGood).await {
                Ok(()) => {
                    done.objects += 1;
                    done.bytes = done.bytes.saturating_add(meta.size);
                    st.copied_objects = st.copied_objects.saturating_add(1);
                    st.copied_bytes = st.copied_bytes.saturating_add(meta.size);
                    if st.refused.as_ref().is_some_and(|r| r.is(&row)) {
                        st.refused = None;
                    }
                }
                Err(CopyFailure::Source(e)) => {
                    if st.unreadable.len() >= MAX_SET_ASIDE {
                        return Err(format!(
                            "version {} of bucket {} cannot be read ({e}), and {MAX_SET_ASIDE} more wait already",
                            row.version, row.bucket
                        ));
                    }
                    crate::event!(
                        log::Level::Error,
                        "offsite_error",
                        "version {} of bucket {} cannot be read here ({e}): set aside, the copy goes on \
                         and tries it again every round",
                        row.version,
                        row.bucket
                    );
                    st.unreadable.push(SetAside {
                        bucket: row.bucket.clone(),
                        key: row.key.clone(),
                        version: row.version,
                        size: ByteSize::new(row.size),
                        created_at: row.created_at,
                        error: e,
                        since: now,
                        tries: 1,
                        next_at: now.saturating_add(retry_after(1)),
                        refused: false,
                    });
                }
                Err(CopyFailure::Later(e)) => return Err(e),
                Err(CopyFailure::Target(e)) => {
                    // a target that does not answer: the round ends, nothing is counted
                    if !dav.answers().await {
                        return Err(e);
                    }
                    // it answers and refuses this one version: after TARGET_TRIES rounds in a row
                    // it is set aside, so the versions after it are copied (R17)
                    let tries = match &st.refused {
                        Some(r) if r.is(&row) => r.tries.saturating_add(1),
                        _ => 1,
                    };
                    if tries < TARGET_TRIES || st.unreadable.len() >= MAX_SET_ASIDE {
                        st.refused = Some(Refused {
                            bucket: row.bucket.clone(),
                            key: row.key.clone(),
                            version: row.version,
                            tries,
                        });
                        return Err(e);
                    }
                    crate::event!(
                        log::Level::Error,
                        "offsite_error",
                        "version {} of bucket {}: the target refused it {tries} rounds in a row ({e}): \
                         set aside, the copy goes on and tries it again later",
                        row.version,
                        row.bucket
                    );
                    st.refused = None;
                    st.unreadable.push(SetAside {
                        bucket: row.bucket.clone(),
                        key: row.key.clone(),
                        version: row.version,
                        size: ByteSize::new(row.size),
                        created_at: row.created_at,
                        error: e,
                        since: now,
                        tries: 1,
                        next_at: now.saturating_add(retry_after(1)),
                        refused: true,
                    });
                }
            }
        }
        st.cursor = row.cursor();
    }
    let purges = if cut {
        Vec::new()
    } else {
        let mut p = src.purges_after(st.purge_seq, BATCH).await?;
        // R13: the purge log is numbered by SQLite's rowid, which starts again at 1 once the
        // 30-day cleanup emptied the table (and a snapshot's VACUUM may renumber it). When nothing
        // follows the cursor and its own row is gone, what the table holds came after such a
        // restart: the log is read again from its start (a purged version deleted twice is
        // harmless). META27's purge sequence keeps the numbering from restarting at all.
        if p.is_empty() && st.purge_seq > 0 {
            let own = src.purges_after(st.purge_seq - 1, 1).await?;
            if own.first().is_none_or(|r| r.seq != st.purge_seq) {
                st.purge_seq = 0;
                p = src.purges_after(0, BATCH).await?;
            }
        }
        p
    };
    // a purge leaves the copy once its grace has passed, never before (REVIEW28 B4-5): the rows
    // are in the order of the log, so the first one not due yet ends this round's purges, and a
    // hold ends them all. A dispute between two maps is a hold too, asked again before each purge, and
    // after it the grace starts anew
    let (grace, hold) = src.purge_policy().await;
    let trash = src.trash();
    let hold = hold || matches!(trash.may_delete, MayDelete::No(_));
    let due = trash.over_before(now, grace);
    for p in purges.into_iter().take_while(|p| !hold && p.at <= due) {
        match src.trash().may_delete {
            MayDelete::Yes => {}
            MayDelete::No(_) => break,
        }
        let path = object_path(&p.bucket, &p.key, p.version);
        // enough files left the copy within this hour: the cursor stays here, and a later round goes on
        if let Gone::Later = leaves(dav, &path).await? {
            break;
        }
        st.purge_seq = p.seq;
        done.purged += 1;
    }
    let mut index = src.snapshot_index().await;
    // the evidence a restore takes its deletions from (REVIEW28 X-DELTA-NODE-DATA-4): a copy that
    // holds objects has a snapshot, and while the node applies entries one no older than
    // SNAPSHOT_EVERY. The node's own cadence is not that; the copier asks, and uploads what the
    // node cut in this round or an earlier one
    // held while this server's clock cannot be trusted: the due time reads stamps of that clock
    // (the purge grace of the same copier is held by the same rule)
    let mono = src.monotonic();
    if !cut
        && !src.clock_untrusted().await
        && snapshot_due(st, src.applied_index().await, UnixSecs::new(now), mono)
    {
        // an ask that left the node's snapshot where the one before it did is counted: the real ask
        // answers Ok once the node has the command, and a build that fails after cuts nothing
        // (X-DELTA-OFFSITE4-3)
        let idle = st.snapshot_asked_at.is_some() && st.snapshot_asked_index == index;
        st.snapshot_idle_asks = if idle {
            st.snapshot_idle_asks.saturating_add(1)
        } else {
            0
        };
        st.snapshot_asked_index = index;
        st.snapshot_asked_at = Some(UnixSecs::new(now));
        st.snapshot_asked = Some(mono);
        match src.snapshot_now().await {
            Ok(()) => {
                index = src.snapshot_index().await;
                if st.snapshot_idle_asks >= SNAPSHOT_IDLE_ASKS {
                    let asks = st.snapshot_idle_asks.saturating_add(1);
                    let held = index.map_or_else(
                        || "is still missing".to_string(),
                        |i| format!("stays at index {i}"),
                    );
                    note_ask_failure(
                        st,
                        UnixSecs::new(now),
                        format!(
                            "the node accepted the ask and cut nothing: its snapshot {held} after {asks} asks"
                        ),
                    );
                } else {
                    st.snapshot_ask_failing = None;
                }
            }
            // the copy goes on without it, and the restore says what it lacks; asked again later,
            // and told: the spell and the node's answer are in the state, which the status, the
            // page and the drill read (X-DELTA-NODE5-12)
            Err(e) => {
                log::warn!(target: "azlin::offsite", "the node could not cut a snapshot for the copy: {e}");
                note_ask_failure(st, UnixSecs::new(now), e);
            }
        }
    }
    // to look at the node's snapshot takes the hash of the whole file, so one that comes too soon is not looked at
    let is_another = index.is_some() && index != st.snapshot_index;
    let is_due = !has_one_of_the_hour(st, UnixSecs::new(now))
        && !src
            .snapshot_cut_at()
            .await
            .is_some_and(|cut_at| has_one_of_the_hour(st, cut_at));
    let next = if !cut && is_another && is_due {
        src.snapshot().await
    } else {
        None
    };
    if let Some(s) = next {
        let cut_at = s.cut_at.map(|cut| UnixSecs::new(cut.get()));
        if !cut_at.is_some_and(|cut_at| has_one_of_the_hour(st, cut_at)) {
            // aged from its cut, never from this upload: a snapshot first seen now may have been cut
            // days ago (a new leader, a copier that was away), and stamped with the round it counted as
            // a fresh one (X-DELTA-OFFSITE4-3)
            let at = snapshot_time(&s, UnixSecs::new(now));
            match upload_snapshot(dav, &s, now).await? {
                Uploaded::Now => {
                    st.snapshot_index = s.index;
                    st.snapshot_at = Some(at);
                    thin_out(dav, st, || src.trash().may_delete).await?;
                    st.snapshot_ask_failing = None;
                    st.snapshot_idle_asks = 0;
                }
                Uploaded::Later => {
                    log::warn!(target: "azlin::offsite", "no snapshot goes into the copy in this round: half a one lies there, and enough files left the copy within the hour");
                }
            }
        }
    }
    // since when the copy holds versions and no snapshot: its own age, whatever the asks answered. It
    // starts with a round that had time for the snapshot ([`round_within`]: a round that ran out of time
    // copying defers it), so the first days of a large copy are no want yet
    let now_at = UnixSecs::new(now);
    if st.snapshot_index.is_some() || st.cursor.version == 0 {
        st.held_without_snapshot_since = None;
    } else if !cut
        && st
            .held_without_snapshot_since
            .is_none_or(|since| now_at.since(since).is_none())
    {
        st.held_without_snapshot_since = Some(now_at);
    }
    let pending = src.versions_after(&st.cursor, 1).await?;
    st.lag = lag(pending.first().map(|r| r.created_at), now);
    let ok = CopyState {
        updated_at: now,
        last_error: None,
        failing_since: None,
        ..st.clone()
    };
    // the round counts as a success once its cursor is in the copy; a round that changed
    // nothing (and follows a success) asks nothing of the target, so the copier may look often
    let changed = ok.cursor != before.cursor
        || ok.purge_seq != before.purge_seq
        || ok.snapshot_index != before.snapshot_index
        || ok.snapshot_ask_failing != before.snapshot_ask_failing
        || ok.held_without_snapshot_since != before.held_without_snapshot_since
        || ok.snapshot_asked_index != before.snapshot_asked_index
        || ok.snapshot_idle_asks != before.snapshot_idle_asks
        || ok.unreadable != before.unreadable
        || before.updated_at == 0
        || before.last_error.is_some();
    if changed {
        let cursor = serde_json::to_vec(&ok).map_err(|e| e.to_string())?;
        dav.put_meta(CURSOR, &cursor).await.map_err(dav_err)?;
    }
    *st = ok;
    Ok(done)
}

/// The spell of asks the node did not deliver a snapshot for goes on or begins: `error` is the node's
/// answer (a refusal, or that it accepted the ask and cut nothing). The spell keeps the `since` of its
/// first note; a stamp ahead of the clock starts it again.
fn note_ask_failure(st: &mut CopyState, now: UnixSecs, error: String) {
    let since = st
        .snapshot_ask_failing
        .as_ref()
        .map(|f| f.since)
        .filter(|since| now.since(*since).is_some())
        .unwrap_or(now);
    st.snapshot_ask_failing = Some(AskFailure { since, error });
}

/// Whether the copy has a snapshot that was cut within the hour ([`SNAPSHOT_EVERY`]) before `at`. A busy node cuts them more often, and each
/// is as large as the whole database.
fn has_one_of_the_hour(st: &CopyState, at: UnixSecs) -> bool {
    // a clock that was set back gives no age, and then the next snapshot is taken
    let age = st.snapshot_at.and_then(|last| at.since(last));
    age.is_some_and(|age| age < SNAPSHOT_EVERY)
}

/// The time a snapshot is aged by: its cut, as the node's info file says, else (a snapshot from before
/// the field, or one the node did not cut itself) `uploaded`, as before (X-DELTA-OFFSITE4-3).
fn snapshot_time(s: &VerifiedSnapshot, uploaded: UnixSecs) -> UnixSecs {
    s.cut_at.map_or(uploaded, |c| UnixSecs::new(c.get()))
}

/// Whether the copier asks the node for a snapshot now (REVIEW28 X-DELTA-NODE-DATA-4), from what
/// the copy's state knows and the node's applied index (`None`: the node cannot say, which reads as
/// "entries were applied"). `now` is this server's wall clock, `mono` its monotonic one:
///
/// | the copy                                     | asked within 15 min | the node                      | ask |
/// |----------------------------------------------|---------------------|-------------------------------|-----|
/// | holds no version                             | any                 | any                           | no  |
/// | holds versions, no snapshot yet              | no                  | any                           | yes |
/// | newest snapshot up 1 h ago or longer         | no                  | applied entries after it, or unknown | yes |
/// | newest snapshot up 1 h ago or longer         | no                  | applied nothing after it      | no  |
/// | newest snapshot up less than 1 h ago         | any                 | any                           | no  |
/// | newest snapshot's time AHEAD of `now`, or none | no                | applied entries after it, or unknown | yes |
/// | any                                          | yes                 | any                           | no  |
///
/// The quarter of an hour is [`CopyState::snapshot_asked`]'s, on `mono`: a stored wall-clock stamp
/// of the last ask blocked the asks for as long as a clock that stepped back, or a leader that
/// took over from a faster one, stayed behind it. A snapshot time ahead of `now` is as old as it
/// can be - a future stamp is stale, never fresh (K21) - so the copier asks again instead of
/// waiting a year for the clock to reach it (X-DELTA-NODE5-5).
pub fn snapshot_due(
    st: &CopyState,
    applied: Option<u64>,
    now: UnixSecs,
    mono: std::time::Instant,
) -> bool {
    if st.cursor.version == 0 {
        return false;
    }
    let asked_lately = st
        .snapshot_asked
        .is_some_and(|at| mono.saturating_duration_since(at) < SNAPSHOT_ASK_EVERY.to_duration());
    if asked_lately {
        return false;
    }
    let Some(newest) = st.snapshot_index else {
        return true;
    };
    let old = st
        .snapshot_at
        .is_none_or(|t| now.since(t).is_none_or(|age| age >= SNAPSHOT_EVERY));
    old && applied.is_none_or(|a| a > newest)
}

/// What the copy's newest snapshot is worth now, as the node judges it for the status, the drill and
/// the page alike (X-DELTA-NODE5-12).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SnapshotJudgement {
    /// How old the newest snapshot is by this server's clock, from its cut (from its upload for one that
    /// carries no cut time); none when there is none, it carries no time, or its time is ahead of the
    /// clock (no age can be had).
    pub age: Option<Secs>,
    /// A restore now would take its deletions from a snapshot too old to call it whole.
    pub stale: bool,
}

/// The one judgement of the copy's newest snapshot, from the copy's state, the node's applied index
/// (`None`: it cannot say, which reads as "entries were applied") and its clock:
///
/// | the copy                                                        | stale |
/// |-----------------------------------------------------------------|-------|
/// | holds no version                                                | no    |
/// | holds versions, no snapshot, for [`SNAPSHOT_STALE`] (whatever the asks answered: the node may accept them and cut nothing, X-DELTA-OFFSITE4-3) | yes |
/// | holds versions, no snapshot, the asks failing for [`SNAPSHOT_STALE`] | yes |
/// | holds versions, no snapshot, any other                          | no (its copier takes the first at its next round) |
/// | a snapshot older than [`SNAPSHOT_STALE`], entries applied since | yes   |
/// | a snapshot with no time or one ahead of the clock, entries applied since | yes (a future stamp is stale, never fresh) |
/// | a snapshot, nothing applied since, whatever its age             | no    |
/// | a snapshot not older than [`SNAPSHOT_STALE`]                    | no    |
pub fn snapshot_judgement(
    st: &CopyState,
    applied: Option<u64>,
    now: UnixSecs,
) -> SnapshotJudgement {
    if st.cursor.version == 0 {
        return SnapshotJudgement {
            age: None,
            stale: false,
        };
    }
    let Some(newest) = st.snapshot_index else {
        let failing = st
            .snapshot_ask_failing
            .as_ref()
            .is_some_and(|f| now.since(f.since).is_some_and(|d| d >= SNAPSHOT_STALE));
        // the copy's own want: for as long as it holds versions and no snapshot, the asks' answers aside
        let held = st
            .held_without_snapshot_since
            .is_some_and(|f| now.since(f).is_some_and(|d| d >= SNAPSHOT_STALE));
        return SnapshotJudgement {
            age: None,
            stale: failing || held,
        };
    };
    let age = st.snapshot_at.and_then(|t| now.since(t));
    let old = age.is_none_or(|a| a > SNAPSHOT_STALE);
    SnapshotJudgement {
        age,
        stale: old && applied.is_none_or(|a| a > newest),
    }
}

/// What the node says when the copy's newest snapshot is too old for a restore to call whole
/// ([`snapshot_judgement`]): none while it is not. An [`EventKind::OffsiteSnapshotStale`] notice (the
/// watcher pages `offsite-snapshot-stale` from it): how old the snapshot is (or that the copy has
/// none), what the node answered the copier's asks for a fresh one, and what a restore would do.
pub fn snapshot_stale_notice(
    st: &CopyState,
    applied: Option<u64>,
    now: UnixSecs,
) -> Option<Notice> {
    let j = snapshot_judgement(st, applied, now);
    j.stale.then(|| {
        let what = match (st.snapshot_index, j.age) {
            (Some(index), Some(age)) => format!(
                "the newest snapshot in the off-site copy (index {index}) is {} h old",
                age.get() / 3600
            ),
            (Some(index), None) => format!(
                "the newest snapshot in the off-site copy (index {index}) has a time this server's clock cannot age"
            ),
            (None, _) => match st.held_without_snapshot_since.and_then(|f| now.since(f)) {
                Some(held) => format!(
                    "the off-site copy has held versions and no snapshot for {} h",
                    held.get() / 3600
                ),
                None => "the off-site copy holds versions and no snapshot".to_string(),
            },
        };
        let ask = st
            .snapshot_ask_failing
            .as_ref()
            .map(|f| format!("; the node could not cut a fresh one: {}", f.error))
            .unwrap_or_default();
        Notice {
            kind: EventKind::OffsiteSnapshotStale,
            text: format!(
                "{what} while the node applied entries since{ask}: a restore would bring back every deletion made since it, and its report could not call it whole (`azctl offsite status` shows the snapshot's age and the last failed ask)"
            ),
        }
    })
}

/// The snapshot's part of the status: its age, whether it is stale, and what the node last answered
/// the copier's ask ([`snapshot_judgement`]); one place for `status` and a test.
pub fn snapshot_status(
    c: &CopyState,
    applied: Option<u64>,
    now: UnixSecs,
) -> (Option<Secs>, Option<bool>, Option<String>) {
    let j = snapshot_judgement(c, applied, now);
    (
        j.age,
        Some(j.stale),
        c.snapshot_ask_failing.as_ref().map(|f| f.error.clone()),
    )
}

/// What became of a snapshot that goes into the copy.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Uploaded {
    /// It is there.
    Now,
    /// Half of it lies there and cannot go now ([`DavError::Later`]). A later round uploads it.
    Later,
}

/// Uploads a verified snapshot with its hash. One that is in the copy already stays as it is: a snapshot is never replaced.
async fn upload_snapshot(
    dav: &DavClient,
    s: &VerifiedSnapshot,
    now: i64,
) -> Result<Uploaded, String> {
    let Some(index) = s.index else {
        return Ok(Uploaded::Now);
    };
    let path = snapshot_path(index);
    match in_the_copy(dav, &path).await? {
        InCopy::Whole => return Ok(Uploaded::Now),
        InCopy::Half => return Ok(Uploaded::Later),
        InCopy::Nothing => {}
    }
    let plain_size = tokio::fs::metadata(&s.path)
        .await
        .map_err(|e| format!("{}: {e}", s.path.display()))?
        .len();
    // sealed (M28) into a file beside the snapshot first: a snapshot can be larger than memory.
    // Its name does not start with `snap-`, so the snapshots' own pruning leaves it alone
    let sealed = match dav.seal_key() {
        Some(key) => {
            let (key, from, to) = (*key, s.path.clone(), s.path.with_file_name(SEALING_FILE));
            let p = path.clone();
            let sealed_to = to.clone();
            tokio::task::spawn_blocking(move || seal::seal_file(&key, &p, &from, &sealed_to))
                .await
                .map_err(|e| e.to_string())??;
            Some(to)
        }
        None => None,
    };
    let source = sealed.clone().unwrap_or_else(|| s.path.clone());
    // to a part first, moved into place once whole: a server that dies mid-upload leaves no
    // torn snapshot under the snapshot's name
    let part = layout::part_of(&path);
    let sent = async {
        let file = tokio::fs::File::open(&source)
            .await
            .map_err(|e| format!("{}: {e}", source.display()))?;
        let size = file.metadata().await.map_err(|e| e.to_string())?.len();
        dav.put_stream(&part, file_stream(file), ByteSize::new(size))
            .await
            .map_err(dav_err)?;
        dav.rename(&part, &path).await.map_err(dav_err)
    }
    .await;
    if let Some(t) = &sealed {
        if let Err(e) = std::fs::remove_file(t) {
            log::warn!(target: "azlin::offsite", "{}: {e}", t.display());
        }
    }
    sent?;
    // `at` is when the node cut the snapshot (what a restore ages its deletions by), `uploaded_at` when it
    // went up (X-DELTA-OFFSITE4-3)
    let at = snapshot_time(s, UnixSecs::new(now)).get();
    let info = json!({ "index": index, "blake3": s.blake3, "size": plain_size, "at": at, "uploaded_at": now });
    dav.put_meta(&sidecar_path(&path), info.to_string().as_bytes())
        .await
        .map_err(dav_err)?;
    let listed = dav.list("meta/").await.map_err(dav_err)?;
    // the parts an upload that broke off left (another index's): they never become snapshots
    let is_part = |at: &str| {
        layout::file(at)
            .is_some_and(|f| f.state == layout::State::Part && f.kind == layout::Kind::Snapshot)
    };
    for stale in listed.iter().map(|name| format!("meta/{name}")) {
        if is_part(&stale) && stale != part {
            match dav.delete(&stale).await {
                Ok(()) => {}
                // the next snapshot takes it away
                Err(DavError::Later(_)) => break,
                Err(e) => return Err(dav_err(e)),
            }
        }
    }
    Ok(Uploaded::Now)
}

/// What of a snapshot is in the copy.
enum InCopy {
    Whole,
    Nothing,
    /// One of its two files, and it cannot go now.
    Half,
}

/// Whether the snapshot at `path` is in the copy. The server that led before can have copied it. When only one of its two files is there, the
/// upload broke off between them, and that one goes.
async fn in_the_copy(dav: &DavClient, path: &str) -> Result<InCopy, String> {
    let listed = dav.list("meta/").await.map_err(dav_err)?;
    let info = sidecar_path(path);
    let has = |path: &str| listed.iter().any(|name| format!("meta/{name}") == path);
    let alone = match (has(path), has(&info)) {
        (false, false) => return Ok(InCopy::Nothing),
        (true, true) => return Ok(InCopy::Whole),
        (true, false) => path,
        (false, true) => info.as_str(),
    };
    match dav.delete(alone).await {
        Ok(()) => Ok(InCopy::Nothing),
        Err(DavError::Later(_)) => Ok(InCopy::Half),
        Err(e) => Err(dav_err(e)),
    }
}

/// Takes the snapshots out of the copy that nobody goes back to ([`old_ones`]). None goes while `may` says that nothing is deleted, and it is
/// asked before each one.
async fn thin_out(
    dav: &DavClient,
    st: &mut CopyState,
    may: impl Fn() -> MayDelete + Send + Sync,
) -> Result<(), String> {
    let listed = dav.list("meta/").await.map_err(dav_err)?;
    let there: Vec<u64> = snapshots_in(listed)
        .iter()
        .filter_map(|n| index_in(n))
        .collect();
    if there.len() <= KEEP_SNAPSHOTS {
        st.snapshot_cuts.retain(|index, _| there.contains(index));
        return Ok(());
    }
    for index in &there {
        if !st.snapshot_cuts.contains_key(index) {
            if let Some(at) = cut_of(dav, *index).await? {
                st.snapshot_cuts.insert(*index, at);
            }
        }
    }
    for old in old_ones(&there, &st.snapshot_cuts) {
        match may() {
            MayDelete::Yes => {}
            MayDelete::No(_) => break,
        }
        if let Gone::Later = leaves(dav, &snapshot_path(old)).await? {
            break;
        }
        st.snapshot_cuts.remove(&old);
    }
    st.snapshot_cuts.retain(|index, _| there.contains(index));
    Ok(())
}

/// Which snapshots go: all but the newest [`KEEP_SNAPSHOTS`] and the last one of each of the newest [`KEEP_DAYS`] days, the oldest first. One
/// without a time goes when it is not among the newest: nobody can say to which day it belongs. The days are counted and not compared with the
/// clock, so none goes too early when the clock runs ahead.
fn old_ones(there: &[u64], cuts: &BTreeMap<u64, UnixSecs>) -> Vec<u64> {
    let there: BTreeSet<u64> = there.iter().copied().collect();
    let mut last_of_days: BTreeMap<i64, u64> = BTreeMap::new();
    for (index, at) in cuts.iter().filter(|(index, _)| there.contains(index)) {
        // the indexes rise, so the last one of a day stays
        last_of_days.insert(at.get().div_euclid(86_400), *index);
    }
    let mut stay: BTreeSet<u64> = there.iter().rev().take(KEEP_SNAPSHOTS).copied().collect();
    stay.extend(last_of_days.into_values().rev().take(KEEP_DAYS));
    there.difference(&stay).copied().collect()
}

/// When the snapshot with this index was cut, by the file beside it. `None`: that file is not there, is damaged, or does not say it.
async fn cut_of(dav: &DavClient, index: u64) -> Result<Option<UnixSecs>, String> {
    let info = match dav
        .get_meta(&sidecar_path(&snapshot_path(index)), SMALL_MAX)
        .await
    {
        Ok(Some(info)) => info,
        Ok(None) | Err(DavError::Damaged(_)) => return Ok(None),
        Err(e) => return Err(dav_err(e)),
    };
    let info: Option<serde_json::Value> = serde_json::from_slice(&info).ok();
    let at = info.as_ref().and_then(|info| info.get("at")?.as_i64());
    Ok(at.map(UnixSecs::new))
}

/// The index in the name of a snapshot.
fn index_in(name: &str) -> Option<u64> {
    name.strip_prefix("snap-")?
        .strip_suffix(".db")?
        .parse()
        .ok()
}

/// The names of the snapshots among the names in `meta/`. The copier makes no other ones, so whatever
/// else lies there is not of the copy.
fn snapshots_in(names: Vec<String>) -> Vec<String> {
    let is_one = |name: &String| {
        layout::file(&format!("meta/{name}"))
            .is_some_and(|f| f.state == layout::State::Whole && f.kind == layout::Kind::Snapshot)
    };
    names.into_iter().filter(is_one).collect()
}

/// A file's bytes as a stream of 1 MiB pieces.
fn file_stream(f: tokio::fs::File) -> BodyStream {
    use tokio::io::AsyncReadExt;
    Box::pin(futures::stream::unfold(Some(f), |f| async move {
        let mut f = f?;
        let mut buf = vec![0u8; 1 << 20];
        match f.read(&mut buf).await {
            Ok(0) => None,
            Ok(n) => {
                buf.truncate(n);
                Some((Ok(Bytes::from(buf)), Some(f)))
            }
            Err(e) => Some((Err(NodeError::Internal(e.to_string())), None)),
        }
    }))
}

/// The cursor the copy holds, for a copier without local state. One that does not parse (torn
/// by a release that wrote it in place, or damaged at the provider) is none: the copy starts again
/// from the first version, writing again what is there already, rather than standing still for
/// good. One that does not open under the key stays an error: a wrong key is the operator's to
/// fix, and starting again would not help.
pub async fn load_remote_state(dav: &DavClient) -> Result<Option<CopyState>, String> {
    let raw = match dav.get_meta(CURSOR, SMALL_MAX).await {
        Ok(raw) => raw,
        // sealed under this key and torn or damaged: as one that does not parse
        Err(DavError::Damaged(e)) => {
            crate::event!(
                log::Level::Error,
                "offsite_error",
                "the copy's {CURSOR} is damaged ({e}): the copy starts again from the first version"
            );
            return Ok(None);
        }
        Err(e) => return Err(dav_err(e)),
    };
    match raw {
        Some(b) => match serde_json::from_slice(&b) {
            Ok(s) => Ok(Some(s)),
            Err(e) => {
                crate::event!(
                    log::Level::Error,
                    "offsite_error",
                    "the copy's {CURSOR} does not read ({e}): the copy starts again from the first version"
                );
                Ok(None)
            }
        },
        None => Ok(None),
    }
}

/// The node's copier and restore, for `/admin/status` and `/admin/offsite`.
#[derive(Default)]
pub struct Offsite {
    /// The copier's state after its last round.
    pub copy: Volatile<Mutex<Option<CopyState>>>,
    /// The running or last restore.
    pub restore: Mutex<RestoreState>,
    /// Lost chunks the PG engine's repair asked the copy for, when, and what came of it
    /// ([`ask_again`]), so a chunk the copy cannot give back is not fetched every pass. At most
    /// [`REPAIR_TRIED_MAX`] entries. Kept in [`TRIED_FILE`] (none in tests).
    pub tried: Mutex<std::collections::HashMap<[u8; 16], Asked>>,
    /// Where [`Offsite::tried`] is kept.
    tried_file: Option<crate::util::durable::DurableFile>,
    /// Where [`Offsite::restore`] is kept ([`RESTORE_FILE`]), and the state and time of its last
    /// write.
    restore_file: Option<crate::util::durable::DurableFile>,
    restore_saved: Volatile<Mutex<(String, i64)>>,
    /// The program that has the login of the target ([`program`]). None: this process has it itself,
    /// on a server of the local test cluster.
    program: Option<Arc<dyn super::node_rows::talk::Opens>>,
    /// One restore of the whole storage is prepared at a time ([`super::restore`]).
    pub begins: tokio::sync::Mutex<()>,
    /// Which lines about erased accounts and removed devices lie in the copy already ([`journal`]).
    pub journal: journal::Told,
}

/// The running or last restore's state on this server, in its state home: a restart in the middle
/// of one no longer forgets it (`azctl offsite restore --wait` waited for a `done` that never came,
/// DURABLE27 round 2). A restore the start finds unfinished is `failed` with an error that says so.
pub const RESTORE_FILE: &str = "offsite-restore.json";
/// A running restore's progress is written at most this often; a change of its state at once.
const RESTORE_SAVE_SECS: i64 = 5;

/// [`TRIED_FILE`].
#[derive(Debug, Default, Serialize, Deserialize)]
struct TriedFile {
    v: u32,
    tried: Vec<TriedEntry>,
}

#[derive(Debug, Serialize, Deserialize)]
struct TriedEntry {
    /// The chunk id, hex.
    chunk: String,
    at: i64,
    outcome: Outcome,
}

impl Offsite {
    /// The node's: [`Offsite::tried`] as the previous run left it in `file` (K4-6). A file that is
    /// not there or does not read starts empty (every lost chunk is asked again, as before).
    pub fn kept_in(file: Option<std::path::PathBuf>) -> Offsite {
        let read: Option<Result<TriedFile, String>> = file.as_deref().and_then(|p| {
            match crate::util::safe_fs::read_regular(p, TRIED_FILE_MAX) {
                Ok(b) => Some(
                    serde_json::from_slice::<TriedFile>(&b)
                        .map_err(|e| format!("{}: does not decode: {e}", p.display())),
                ),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
                Err(e) => Some(Err(format!("{}: {e}", p.display()))),
            }
        });
        let kept = match read {
            Some(Ok(f)) => Some(f),
            Some(Err(why)) => {
                // never a silent empty list: every gone chunk is asked of the copy again
                crate::event!(
                    log::Level::Warn,
                    "offsite_error",
                    "{why}: the lost chunks asked of the copy before the restart are asked again"
                );
                None
            }
            None => None,
        };
        let tried = kept
            .map(|f| {
                f.tried
                    .into_iter()
                    .filter_map(|e| {
                        let id: [u8; 16] = azlin_proto::hex_decode(&e.chunk)?.try_into().ok()?;
                        Some((
                            id,
                            Asked {
                                at: e.at,
                                outcome: e.outcome,
                            },
                        ))
                    })
                    .take(REPAIR_TRIED_MAX)
                    .collect()
            })
            .unwrap_or_default();
        Offsite {
            tried: Mutex::new(tried),
            tried_file: file.map(crate::util::durable::DurableFile::new),
            ..Offsite::default()
        }
    }

    /// The copier loop's turn: whether this server copies now (`may_run`, [`copier_may_run`]). One
    /// that does not drops its copier's state ([`Offsite::stopped_copying`]): what it last saw is no
    /// longer where the copy stands (test review 3).
    pub fn copier_turn(&self, may_run: bool) -> bool {
        if !may_run {
            self.stopped_copying();
        }
        may_run
    }

    /// Where the group's copier stands for the repair of lost chunks ([`repair_lost`]): this
    /// server's copier's state while it copies, else the copier's cursor in the copy (`dav`).
    pub async fn repair_view(&self, dav: &DavClient, needed: bool) -> Option<CopyState> {
        let own = self.copy.lock().unwrap_or_else(|p| p.into_inner()).clone();
        copier_state(own, dav, needed).await
    }

    /// The copy goes through the program that init started beside the store. `opens` makes the
    /// connection of one order.
    pub fn beside(mut self, opens: Option<Arc<dyn super::node_rows::talk::Opens>>) -> Offsite {
        self.program = opens;
        self
    }

    /// Keeps [`Offsite::restore`] in `file`: what it holds is read now, and a restore it says was
    /// running is ended with an error (the restart cut it off; started again it goes on where it
    /// stood).
    pub fn with_restore_file(mut self, file: std::path::PathBuf) -> Offsite {
        let kept = crate::util::safe_fs::read_regular(&file, SMALL_MAX.get())
            .ok()
            .map(|b| serde_json::from_slice::<RestoreState>(&b));
        let found = match kept {
            Some(Ok(v)) => Some(v),
            Some(Err(e)) => {
                crate::event!(
                    log::Level::Warn,
                    "offsite_error",
                    "{}: does not decode ({e}): the last restore's state is not known",
                    file.display()
                );
                None
            }
            None => None,
        };
        let state = found.and_then(|v| match v {
            RestoreState::Idle => None,
            ended @ (RestoreState::Done(_) | RestoreState::Failed { .. }) => Some(ended),
            cut => Some(RestoreState::Failed {
                error: format!(
                    "the restore was cut off by a restart of this server while {}; started again it goes on where it stood",
                    cut.name()
                ),
            }),
        });
        self.restore_file = Some(crate::util::durable::DurableFile::new(file));
        if let Some(v) = state {
            self.set_restore(v);
        }
        self
    }

    /// Sets the restore's state ([`Offsite::restore`]) and keeps it ([`RESTORE_FILE`]): a change
    /// of its `state` at once, its progress at most every [`RESTORE_SAVE_SECS`].
    pub fn set_restore(&self, v: RestoreState) {
        let state = v.name().to_string();
        let body = match serde_json::to_vec(&v) {
            Ok(b) => b,
            Err(e) => {
                log::warn!(target: "azlin::offsite", "the restore's state does not encode: {e}");
                Vec::new()
            }
        };
        *self.restore.lock().unwrap_or_else(|p| p.into_inner()) = v;
        let Some(f) = &self.restore_file else {
            return;
        };
        if body.is_empty() {
            return;
        }
        let t = now();
        let mut saved = self.restore_saved.lock().unwrap_or_else(|p| p.into_inner());
        if saved.0 == state && t.saturating_sub(saved.1) < RESTORE_SAVE_SECS {
            return;
        }
        match f.replace(&body) {
            Ok(()) => *saved = (state, t),
            Err(e) => log::warn!(target: "azlin::offsite", "{}: {e}", f.path().display()),
        }
    }

    /// This server no longer copies (it does not lead, drains or was fenced): its copier's state,
    /// stale from now on, is dropped, so [`copier_state`] reads where the copier stands from the
    /// copy instead of going on from an older cursor (set-aside chunks would read "not yet" again,
    /// the K4-6 starvation).
    pub fn stopped_copying(&self) {
        *self.copy.lock().unwrap_or_else(|p| p.into_inner()) = None;
    }

    /// Writes [`Offsite::tried`] to its file; a failure is logged (a restart asks those chunks
    /// again, as before RF3).
    pub(crate) fn save_tried(&self) {
        let Some(f) = &self.tried_file else {
            return;
        };
        let file = TriedFile {
            v: 1,
            tried: self
                .tried
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .iter()
                .map(|(c, a)| TriedEntry {
                    chunk: azlin_proto::hex(c),
                    at: a.at,
                    outcome: a.outcome,
                })
                .collect(),
        };
        let res = serde_json::to_vec(&file)
            .map_err(std::io::Error::other)
            .and_then(|b| f.replace(&b));
        if let Err(e) = res {
            log::warn!(target: "azlin::offsite", "{}: {e}", f.path().display());
        }
    }

    /// The lost chunks the copy can never give back ([`Outcome::Gone`]): no object version holds
    /// them, or only versions the copier set aside as unreadable here. The PG engine leaves them
    /// out when it picks the lost chunks of a pass (R14), so the ones the copy holds come first.
    pub fn unrecoverable(&self) -> Vec<[u8; 16]> {
        self.tried
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .iter()
            .filter(|(_, a)| a.outcome == Outcome::Gone)
            .map(|(c, _)| *c)
            .collect()
    }
}

/// The HTTP client for the target `cfg` names: it trusts DigiCert's roots, or the
/// roots `[offsite] roots` names, and nothing else. The WebDAV password goes over this connection,
/// so a certificate from any other CA must not be enough to receive it. An error when the roots do
/// not load: then there is no client, never one that trusts the public set instead.
pub fn http_client(
    cfg: &OffsiteToml,
    dns: Option<&crate::util::dns::NodeResolver>,
) -> Result<reqwest::Client, String> {
    let policy = crate::util::trust::TrustPolicy::offsite(&cfg.roots)
        .map_err(|e| format!("[offsite] roots: {e}"))?;
    crate::util::http::try_build_client_trusting(Duration::from_secs(60), dns, &policy)
}

/// A client for the target of `cfg`. When a program beside the store has the login, every order goes there, and `http` is not asked.
fn client_through(
    cfg: &OffsiteToml,
    program: Option<&Arc<dyn super::node_rows::talk::Opens>>,
    http: impl FnOnce() -> Result<reqwest::Client, String>,
) -> Result<DavClient, String> {
    match program {
        Some(opens) => DavClient::beside(cfg, opens.clone()),
        None => DavClient::new(cfg, http()?),
    }
}

/// The node's client for `[offsite]`, or why there is none.
fn make_client(node: &Node) -> Result<DavClient, String> {
    let cfg = &node.cfg.offsite;
    client_through(cfg, node.offsite.program.as_ref(), || {
        http_client(cfg, Some(&node.dns))
    })
}

/// The node's client for `[offsite]`, when one is configured.
pub fn client(node: &Node) -> Option<DavClient> {
    node.cfg.offsite.url.as_ref()?;
    match make_client(node) {
        Ok(c) => Some(c),
        Err(e) => {
            crate::event!(log::Level::Error, "offsite_error", "{e}");
            None
        }
    }
}

fn load_local(node: &Node) -> Option<CopyState> {
    let p = node.meta_paths.dir.join(STATE_FILE);
    let b = std::fs::read(&p).ok()?;
    match serde_json::from_slice(&b) {
        Ok(s) => Some(s),
        Err(e) => {
            log::warn!(target: "azlin::offsite", "{}: {e}", p.display());
            None
        }
    }
}

fn save_local(node: &Node, st: &CopyState) {
    let p = node.meta_paths.dir.join(STATE_FILE);
    let res = serde_json::to_vec(st)
        .map_err(std::io::Error::other)
        .and_then(|b| crate::util::durable::DurableFile::new(&p).replace(&b));
    if let Err(e) = res {
        log::warn!(target: "azlin::offsite", "{}: {e}", p.display());
    }
}

/// A node without an off-site client says so every hour while it leads its metadata group:
/// an absent copy never lags, so `offsite_lag` would stay quiet forever, and at one server that
/// copy is the only backup (the watcher pages `offsite-missing`).
/// Whether this server copies now (or reports a missing copy): it leads its metadata group, is not
/// draining, and is still in its block. A fenced server (its row gone after a replace) must not
/// write into the copy its replacement restores from.
pub(crate) fn copier_may_run(draining: bool, leader: bool, removed: bool) -> bool {
    leader && !draining && !removed
}

async fn missing_loop(node: Arc<Node>) {
    loop {
        let draining = node.draining.load(std::sync::atomic::Ordering::Relaxed);
        if copier_may_run(
            draining,
            node.raft.is_leader().await,
            node.control.removed(),
        ) {
            crate::event!(
                log::Level::Error,
                "offsite_missing",
                "no off-site copy is configured ([offsite] in node.toml): a lost server loses every customer's data"
            );
        }
        tokio::time::sleep(Duration::from_secs(3600)).await;
    }
}

/// A notice of the copier's hourly look at what the copy lacks (REVIEW28 B4-3, B4-5;
/// X-DELTA-NODE-DATA-1): the paged kind it goes out under, which the watcher opens a page from, and
/// its words. The words name no key and no bucket.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Notice {
    pub kind: EventKind,
    pub text: String,
}

/// What the node says when versions have been set aside for `after` or longer: none while the
/// oldest has waited less. An [`EventKind::OffsiteUnreadable`] notice (the watcher pages
/// `offsite-unreadable` from it: it was an `offsite_error`, an Info kind nothing reads), with the
/// count, the bytes, the oldest's version and size as the first example, and the first reason.
pub fn unreadable_notice(st: &CopyState, now: UnixSecs, after: Secs) -> Option<Notice> {
    let oldest = st.unreadable.iter().min_by_key(|a| a.since)?;
    let waited = now.get().saturating_sub(oldest.since);
    if waited < after.to_i64() {
        return None;
    }
    let bytes = st
        .unreadable
        .iter()
        .fold(ByteSize::ZERO, |t, a| t.saturating_add(a.size));
    let refused = st.unreadable.iter().filter(|a| a.refused).count();
    Some(Notice {
        kind: EventKind::OffsiteUnreadable,
        text: format!(
            "{} version(s) ({} bytes) are set aside and not in the off-site copy, the oldest for {} h; \
             {refused} of them the target refuses; the first: version {} ({} bytes); the first reason: {}",
            st.unreadable.len(),
            bytes.get(),
            waited / 3600,
            oldest.version,
            oldest.size.get(),
            oldest.error.chars().take(200).collect::<String>()
        ),
    })
}

/// What the node says when many purged versions wait to leave the copy: none while `waiting` is
/// within `limit` (0 turns it off). An [`EventKind::OffsitePurgeBurst`] notice (the watcher pages
/// `offsite-purge-burst` from it), with the count, the grace, how old the oldest waiting purge is
/// (`oldest`: none when it did not read) and the way to stop the copy's deletions.
pub fn purge_burst_notice(
    waiting: u64,
    limit: u64,
    grace: Secs,
    oldest: Option<Secs>,
) -> Option<Notice> {
    (limit > 0 && waiting > limit).then(|| Notice {
        kind: EventKind::OffsitePurgeBurst,
        text: format!(
            "{waiting} purged versions wait to leave the off-site copy (it keeps them {} days \
             more){}; if this purge was not meant, stop the copy's deletions now: \
             `azctl node-config {PURGE_HOLD_KEY} true`",
            grace.get() / 86_400,
            oldest
                .map(|a| format!(", the oldest purged {} h ago", a.get() / 3600))
                .unwrap_or_default()
        ),
    })
}

/// How many purges wait to leave the copy; none when the log does not read, said: a count that
/// failed is not a 0 (K5), neither for the status ("cannot say") nor for the burst notice.
async fn waiting_purges<S: Source + ?Sized>(src: &S, seq: i64) -> Option<u64> {
    match src.purges_waiting(seq).await {
        Ok(n) => Some(n),
        Err(e) => {
            log::warn!(target: "azlin::offsite", "the purges waiting to leave the copy do not read: {e}");
            None
        }
    }
}

/// Says `notice` as an event of its kind at error level: the logger turns the target
/// `azlin::<kind>` into the `node_events` row the watcher reads.
fn say_notice(notice: &Notice) {
    let target = format!("azlin::{}", notice.kind.as_str());
    log::log!(target: target.as_str(), log::Level::Error, "{}", notice.text);
}

/// How often one of the copier's notices is said again while it holds: once an hour.
pub const NOTICE_EVERY: Secs = Secs::hours(1);

/// Whether a notice last said at `last` (this server's clock; none: never) is due again at `t`: once
/// an hour, and at once when `last` is ahead of `t` (a clock that stepped back: a stamp from the future
/// is stale, never fresh - the notice is said too often rather than not at all).
pub fn notice_due(t: UnixSecs, last: Option<UnixSecs>) -> bool {
    last.is_none_or(|last| t.since(last).is_none_or(|age| age >= NOTICE_EVERY))
}

/// When the copier last said each of its hourly notices (this server's clock; none: never).
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Said {
    pub lag: Option<UnixSecs>,
    pub burst: Option<UnixSecs>,
    pub aside: Option<UnixSecs>,
    pub snapshot: Option<UnixSecs>,
}

/// What the round's notices read from node_config (read once a round by the loop: the knobs are the
/// node's, the decisions are [`say_round_notices`]'s).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NoticeKnobs {
    /// The lag above which `offsite_lag` is said ([`LAG_ALERT_KEY`]).
    pub lag_alert: Secs,
    /// The waiting purges above which `offsite_purge_burst` is said; 0 turns it off.
    pub purge_burst: u64,
    /// How long a version waits set aside before `offsite_unreadable` is said; 0 turns it off.
    pub set_aside: Secs,
}

impl NoticeKnobs {
    /// The knobs as the node's control state holds them now.
    fn read(node: &Node) -> NoticeKnobs {
        let st = node.control.get();
        let knob = |key: &str| st.config(key).and_then(|v| v.trim().parse::<u64>().ok());
        NoticeKnobs {
            lag_alert: knob(LAG_ALERT_KEY)
                .filter(|s| *s > 0)
                .map_or(LAG_ALERT, Secs::new),
            purge_burst: knob(PURGE_BURST_KEY).unwrap_or(PURGE_BURST),
            set_aside: knob(SET_ASIDE_ALERT_KEY).map_or(SET_ASIDE_ALERT, Secs::new),
        }
    }
}

/// What the copier says after a round, at most once an hour each ([`notice_due`]): the lag above its
/// limit (`offsite_lag`), many purges waiting to leave the copy, versions set aside for hours, and a
/// snapshot too old for a restore to call whole; the last three only while `keep` (the state holds a
/// real cursor), the snapshot's only while this clock can be trusted. The loop calls it once a round
/// and so does the test: deleting a `say_notice` of it is red (X-DELTA-NODE5-13 b: the loop's calls
/// were entered by no test, and B4-3 would have been open again with every test green).
pub async fn say_round_notices<S: Source + ?Sized>(
    src: &S,
    knobs: &NoticeKnobs,
    state: &CopyState,
    keep: bool,
    t: UnixSecs,
    said: &mut Said,
) {
    if state.lag > knobs.lag_alert && notice_due(t, said.lag) {
        crate::event!(
            log::Level::Error,
            "offsite_lag",
            "the off-site copy is {} s behind (more than {} s){}",
            state.lag.get(),
            knobs.lag_alert.get(),
            state
                .last_error
                .as_deref()
                .map(|e| format!("; the last round failed: {e}"))
                .unwrap_or_default()
        );
        said.lag = Some(t);
    }
    // many purges waiting to leave the copy: an event, at most once an hour (not a key in it)
    if keep && notice_due(t, said.burst) && knobs.purge_burst > 0 {
        // a count that does not read is no 0: said, and asked again next round
        if let Some(waiting) = waiting_purges(src, state.purge_seq).await {
            let grace = src.purge_policy().await.0;
            // the oldest purge waiting is the notice's example; a read that failed leaves
            // the example out (the count is known)
            let oldest = match src.purges_after(state.purge_seq, 1).await {
                Ok(rows) => rows
                    .first()
                    .and_then(|p| Secs::from_i64(t.get().saturating_sub(p.at))),
                Err(e) => {
                    log::warn!(target: "azlin::offsite", "the oldest purge waiting does not read: {e}");
                    None
                }
            };
            if let Some(n) = purge_burst_notice(waiting, knobs.purge_burst, grace, oldest) {
                say_notice(&n);
                said.burst = Some(t);
            }
        }
    }
    // versions set aside for hours are not in the copy: an event, at most once an hour
    // (REVIEW28 B4-3; not a key in it)
    if keep && notice_due(t, said.aside) && knobs.set_aside.get() > 0 {
        if let Some(n) = unreadable_notice(state, t, knobs.set_aside) {
            say_notice(&n);
            said.aside = Some(t);
        }
    }
    // the copy's newest snapshot is too old for a restore to call whole while the node applies
    // entries: an event, at most once an hour (X-DELTA-NODE5-12); held while this clock cannot be
    // trusted, as the ask for a fresh one is
    if keep && notice_due(t, said.snapshot) && !src.clock_untrusted().await {
        let applied = src.applied_index().await;
        if let Some(n) = snapshot_stale_notice(state, applied, t) {
            say_notice(&n);
            said.snapshot = Some(t);
        }
    }
}

/// The leader copies; the others wait. A failed round is an `offsite_error` event (each error
/// once until the copier recovers) and is tried again after a pause; a lag above node_config's
/// [`LAG_ALERT_KEY`] (an hour by default) is an `offsite_lag` event, at most once an hour. The
/// state is published after every attempt, a failed one too, so the status always shows the lag.
pub async fn copier_loop(node: Arc<Node>) {
    if node.cfg.offsite.url.is_none() {
        return missing_loop(node).await;
    }
    // a target that cannot be used (its URL carries credentials, or they would go over plain
    // http) fails every round as a target that does not answer does: the status, the check and
    // the lag alert show it
    let dav = make_client(&node);
    let mut st: Option<CopyState> = None;
    // this group's directory in the copy, opened with `st`
    let mut group_dav: Option<DavClient> = None;
    // when this server's copier started copying (it leads); the lag of a copier that never
    // succeeded counts from here
    let mut started: Option<i64> = None;
    let mut said = String::new();
    let mut told = Said::default();
    let mut pause = IDLE;
    loop {
        tokio::time::sleep(pause).await;
        pause = IDLE;
        let draining = node.draining.load(std::sync::atomic::Ordering::Relaxed);
        let may_run = copier_may_run(
            draining,
            node.raft.is_leader().await,
            node.control.removed(),
        );
        if !node.offsite.copier_turn(may_run) {
            // another server copies; its cursor is in the copy when this one leads again
            st = None;
            started = None;
            continue;
        }
        let t = now();
        let since = *started.get_or_insert(t);
        // the group's founding entry may land after the copier's start: a state of another
        // group (or none) is put aside and the group's own copy opened anew
        // unread (K5-5): no round; the state is kept, the next round reads again
        let gid = match Source::group_id(&*node).await {
            Read::Found(id) => Some(id),
            Read::Absent => None,
            Read::Failed(e) => {
                log::warn!(target: "azlin::offsite", "the metadata group's id does not read ({e}); no copy round");
                continue;
            }
        };
        if st.as_ref().is_some_and(|s| s.group != gid) {
            st = None;
            group_dav = None;
        }
        let loaded = match (&dav, st.take(), group_dav.take()) {
            (Err(e), _, _) => Err(e.clone()),
            (Ok(_), Some(s), Some(d)) => Ok(Some((s, d))),
            (Ok(root), _, _) => open_group(&*node, root, load_local(&node))
                .await
                .map(|g| g.map(|g| (g.state, g.dav)))
                .map_err(|e| format!("the copy's cursor: {e}")),
        };
        let loaded = match loaded {
            // a new group (no id, no version yet), before its founding entry: nothing to copy
            // yet. The bootstrap proposes the entry; a founder that went down before it landed
            // is covered here, by the group's leader (the first entry applied wins)
            Ok(None) => {
                let id = azlin_proto::hex(&azlin_proto::random_vec(8));
                if let Err(e) = node
                    .propose(azlin_proto::raft::RaftRequest::FoundGroup { id })
                    .await
                {
                    log::info!(target: "azlin::offsite", "the group's founding entry: {e}");
                }
                continue;
            }
            Ok(Some(x)) => Ok(x),
            Err(e) => Err(e),
        };
        // `keep`: the state holds a real cursor, so the next round goes on from it
        let (state, outcome, keep) = match loaded {
            Ok((mut state, gdav)) => {
                // first the few lines that say who is out: a backlog of files can take days
                let lines =
                    journal::round(&node, &gdav, state.journal_through, UnixSecs::new(t)).await;
                let r = match step(&*node, &gdav, &mut state, since, t).await {
                    // the audit works between rounds, never while a backlog waits
                    Ok(done) if !done.more => {
                        audit::step(&*node, &gdav, &mut state, t, &audit::Plan::of(&node))
                            .await
                            .map(|_| false)
                            .map_err(|e| format!("the audit of the copy: {e}"))
                    }
                    other => other.map(|done| done.more),
                };
                group_dav = Some(gdav);
                let r = match lines {
                    Ok(through) => {
                        state.journal_through = through;
                        r
                    }
                    Err(why) => {
                        state.last_error.get_or_insert_with(|| why.clone());
                        r.and(Err(why))
                    }
                };
                (state, r, true)
            }
            Err(e) => {
                let local = load_local(&node).filter(|l| l.group == gid);
                let state = unloaded_state(&*node, &e, local.as_ref(), since, t).await;
                (state, Err(e), false)
            }
        };
        match outcome {
            Ok(more) => {
                if more {
                    pause = Duration::from_millis(10);
                }
                said.clear();
            }
            Err(e) => {
                if e != said {
                    crate::event!(log::Level::Error, "offsite_error", "the off-site copy: {e}");
                    said = e;
                }
                pause = AFTER_ERROR;
            }
        }
        let knobs = NoticeKnobs::read(&node);
        say_round_notices(&*node, &knobs, &state, keep, UnixSecs::new(t), &mut told).await;
        if keep {
            save_local(&node, &state);
        }
        *node.offsite.copy.lock().unwrap_or_else(|p| p.into_inner()) = Some(state.clone());
        if keep {
            st = Some(state);
        }
    }
}

/// Proposes the founding entry of a group this server just formed: a random id, which
/// [`open_group`] keys the group's copy directory by. The first founding entry applied wins, so
/// a second founder changes nothing. It waits for the new group's first leader (proposals before
/// one exists fail); a group that has its id already is left alone.
pub async fn found_group(node: Arc<Node>) {
    for _ in 0..90 {
        match Source::group_id(&*node).await {
            Read::Found(_) => return,
            Read::Absent => {}
            // unread (K5-5): no founding entry beside an id that may be there; read again
            Read::Failed(e) => {
                log::warn!(target: "azlin::offsite", "the metadata group's id does not read ({e}); again in 2 s");
                tokio::time::sleep(Duration::from_secs(2)).await;
                continue;
            }
        }
        let id = azlin_proto::hex(&azlin_proto::random_vec(8));
        match node
            .propose(azlin_proto::raft::RaftRequest::FoundGroup { id })
            .await
        {
            Ok(_) => return,
            Err(e) => {
                log::info!(target: "azlin::offsite", "the group's founding entry: {e}; again in 2 s")
            }
        }
        tokio::time::sleep(Duration::from_secs(2)).await;
    }
    crate::event!(
        log::Level::Error,
        "offsite_error",
        "the new metadata group has no id after 3 minutes: its off-site copy waits for one"
    );
}

/// A client inside this server's group's directory: a repair reads versions of its own group's
/// numbering. The root for a group from before the ids.
async fn own_group(node: &Node, root: &DavClient) -> Result<DavClient, String> {
    let groups = copy_groups(root).await?;
    // unread (K5-5): no directory, never the root's numbering for this group's versions
    let id = Source::group_id(node)
        .await
        .map(Some)
        .absent_is(None)
        .map_err(|e| format!("the metadata group's id does not read: {e}"))?;
    Ok(root.at(&dir_for(&groups, id.as_deref()).dir))
}

/// `/admin/status` `store_v1.offsite` and `/admin/offsite`.
pub async fn status(node: &Node) -> OffsiteStatus {
    let copy = node
        .offsite
        .copy
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .clone();
    let restore = node
        .offsite
        .restore
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .clone();
    let (lag_secs, waiting_now) = match copy.as_ref() {
        Some(c) => (Some(live_lag(node, c, now()).await), waiting(node, c).await),
        None => (None, None),
    };
    let (purges_waiting, purge_hold) = match copy.as_ref() {
        // a count that does not read is "cannot say" (None), never 0
        Some(c) => (
            waiting_purges(node, c.purge_seq).await,
            Some(
                Source::purge_policy(node).await.1
                    || matches!(node.maps.may_delete(), MayDelete::No(_)),
            ),
        ),
        None => (None, None),
    };
    let (snapshot_age_secs, snapshot_stale, snapshot_ask_error) = match copy.as_ref() {
        Some(c) => snapshot_status(c, Source::applied_index(node).await, UnixSecs::new(now())),
        None => (None, None, None),
    };
    OffsiteStatus {
        target: node.cfg.offsite.url.as_deref().map(shown_url),
        lag_secs,
        waiting: waiting_now,
        last_error: copy.as_ref().and_then(|c| c.last_error.clone()),
        copied_objects: copy.as_ref().map(|c| c.copied_objects),
        copied_bytes: copy.as_ref().map(|c| c.copied_bytes),
        snapshot_index: copy.as_ref().and_then(|c| c.snapshot_index),
        snapshot_age_secs,
        snapshot_stale,
        snapshot_ask_error,
        unreadable: copy.as_ref().map(|c| c.unreadable.len() as u64),
        unreadable_since: copy
            .as_ref()
            .and_then(|c| c.unreadable.iter().map(|a| a.since).min())
            .map(UnixSecs::new),
        unreadable_bytes: copy.as_ref().map(|c| {
            c.unreadable
                .iter()
                .fold(ByteSize::ZERO, |t, a| t.saturating_add(a.size))
        }),
        refused: copy
            .as_ref()
            .map(|c| c.unreadable.iter().filter(|a| a.refused).count() as u64),
        purges_waiting,
        purge_hold,
        updated_at: copy.as_ref().map(|c| UnixSecs::new(c.updated_at)),
        audit: copy.as_ref().map(|c| audit::status(&c.audit)),
        restore,
    }
}

/// Puts back the chunks of `bucket`/`key` (its newest version) that no longer read, from the
/// copy: each lost chunk's range is read from the copy, checked against the chunk's BLAKE3 and
/// written as six new shards. `/admin/offsite/repair`.
pub async fn repair_object(
    node: &Node,
    bucket: &str,
    key: &str,
) -> Result<serde_json::Value, String> {
    let root = client(node).ok_or("no [offsite] url")?;
    let dav = own_group(node, &root).await?;
    let ctx = node
        .placed
        .get()
        .ok_or("this server runs no placed storage")?;
    let view = node.maps.view().ok_or("no cluster map")?;
    let (b, k) = (bucket.to_string(), key.to_string());
    let meta = node
        .sm
        .read(move |db| db.object(&b, &k, true))
        .await
        .map_err(|e| e.to_string())?
        .ok_or("no such object")?;
    let (mut fine, mut repaired) = (0u64, 0u64);
    let mut offset = 0u64;
    for c in &meta.chunks {
        let len = u64::from(c.len);
        if c.is_placed()
            && super::ingest::read_chunk(&ctx.shards, &view, c)
                .await
                .is_err()
        {
            let at = ChunkUse {
                bucket: bucket.to_string(),
                key: key.to_string(),
                version: meta.version,
                offset,
                chunk: c.clone(),
            };
            repair_chunk(&dav, ctx, &view, &at).await?;
            repaired += 1;
        } else {
            fine += 1;
        }
        offset = offset.saturating_add(len);
    }
    Ok(json!({ "version": meta.version, "chunks_fine": fine, "chunks_repaired": repaired }))
}

/// Why the copy did not give a chunk back.
enum Miss {
    /// The copy does not hold the version.
    NotInCopy(String),
    /// The target failed, the range did not match, or the write here failed.
    Other(String),
}

impl From<Miss> for String {
    fn from(m: Miss) -> String {
        match m {
            Miss::NotInCopy(e) | Miss::Other(e) => e,
        }
    }
}

/// Brings one chunk back from the copy: its range of the version that holds it, checked against
/// the chunk's BLAKE3, written as six new shards (a home that still holds its shard keeps it).
async fn repair_chunk(
    dav: &DavClient,
    ctx: &super::placed::PlacedCtx,
    view: &Arc<super::ingest::Placed>,
    at: &ChunkUse,
) -> Result<(), Miss> {
    let path = object_path(&at.bucket, &at.key, at.version);
    let c = &at.chunk;
    let end = at.offset.saturating_add(u64::from(c.len)).saturating_sub(1);
    let bytes = dav
        .get(
            &path,
            Some((at.offset, end)),
            ByteSize::new(u64::from(c.len)),
        )
        .await
        .map_err(|e| Miss::Other(dav_err(e)))?
        .ok_or_else(|| Miss::NotInCopy(format!("{path} is not in the copy")))?;
    if blake3::hash(&bytes).as_bytes() != &c.blake3 {
        return Err(Miss::Other(format!(
            "chunk {} from the copy does not match its BLAKE3",
            azlin_proto::hex(&c.id)
        )));
    }
    super::ingest::write_chunk(&ctx.shards, view, bucket_id(&at.bucket), c.id, bytes)
        .await
        .map_err(|e| Miss::Other(e.to_string()))?;
    crate::event!(
        log::Level::Warn,
        "offsite_repair",
        "chunk {} of {}/{} came back from the off-site copy",
        azlin_proto::hex(&c.id),
        at.bucket,
        at.key
    );
    Ok(())
}

/// When a lost chunk was asked of the copy, and what came of it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Asked {
    pub at: i64,
    pub outcome: Outcome,
}

/// What asking the copy for a lost chunk came to, and so when it is asked again (R14).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    /// The fetch failed (the target, a range that did not match its hash): asked again after
    /// [`REPAIR_AGAIN_SECS`].
    Failed,
    /// The copier had not copied the newest version that holds it yet: asked again once its
    /// cursor passed `version` (a chunk written just before its disks died is in the copy a round
    /// later), and after [`REPAIR_AGAIN_SECS`] at the latest.
    NotYet { version: u64 },
    /// No object version holds it (the garbage of a deleted object, a write that never
    /// committed), or only versions the copier set aside as unreadable here: never asked again
    /// ([`Offsite::unrecoverable`]).
    Gone,
}

/// Whether a chunk asked of the copy at `asked` is asked for again at `now`, the copier's cursor
/// standing at version `copied_through`.
pub fn ask_again(asked: Asked, now: i64, copied_through: u64) -> bool {
    // a stamp from the future (a clock that stepped back) is no wait that began: asked again (D11, X-DELTA-NODE-INIT-26)
    let waited = crate::util::stamp::due(
        UnixSecs::<azlin_proto::units::NodeClock>::new(asked.at),
        UnixSecs::new(now),
        REPAIR_AGAIN_SECS,
    );
    match asked.outcome {
        Outcome::Failed => waited,
        Outcome::NotYet { version } => copied_through >= version || waited,
        Outcome::Gone => false,
    }
}

/// What came of one lost chunk ([`repair_lost`]), from the versions that hold it (`holders`), the
/// ones the copier set aside as unreadable here and where its cursor stands: back (`None`), gone,
/// waiting for the copier to pass its newest holder, or failed.
pub fn outcome_of(
    back: bool,
    holders: &[u64],
    set_aside: &[u64],
    copied_through: u64,
) -> Option<Outcome> {
    if back {
        return None;
    }
    let live: Vec<u64> = holders
        .iter()
        .copied()
        .filter(|v| !set_aside.contains(v))
        .collect();
    let Some(newest) = live.iter().copied().max() else {
        return Some(Outcome::Gone);
    };
    // the copier has not passed its newest holder: the copy holds it a round after it has
    if newest > copied_through {
        return Some(Outcome::NotYet { version: newest });
    }
    Some(Outcome::Failed)
}

/// Where the group's copier stands, for the repair of lost chunks on any server: this server's
/// copier's state (`own`) when it copies and finished a round, else the cursor the copier keeps in
/// the copy (`dav`, the group's directory), read only when there is something to ask (`needed`).
/// None when neither is known: every holder then counts as not copied yet.
pub async fn copier_state(
    own: Option<CopyState>,
    dav: &DavClient,
    needed: bool,
) -> Option<CopyState> {
    match own {
        Some(c) => Some(c),
        None if !needed => None,
        None => match load_remote_state(dav).await {
            Ok(c) => c,
            Err(e) => {
                log::warn!(target: "azlin::offsite", "the copier's cursor in the copy: {e}");
                None
            }
        },
    }
}

/// The PG engine's lost chunks (below 4 of 6, by group) brought back from the copy: the object
/// versions that hold them are found in the metadata, each chunk's range is fetched from the
/// copy and written as six new shards. At most [`REPAIR_PER_CALL`] chunks a call, each asked for
/// at most once in [`REPAIR_AGAIN_SECS`]. Returns how many came back. Without an off-site copy
/// there is nothing to ask; the `piece_lost` event has told the operator already.
pub async fn repair_lost(node: &Node, lost: &[(u32, [u8; 16])]) -> u64 {
    let (Some(root), Some(ctx), Some(view)) = (client(node), node.placed.get(), node.maps.view())
    else {
        return 0;
    };
    let dav = match own_group(node, &root).await {
        Ok(d) => d,
        Err(e) => {
            log::warn!(target: "azlin::offsite", "the copy's groups: {e}");
            return 0;
        }
    };
    let t = now();
    // where the copier stands, and the versions it set aside as unreadable here (never copied):
    // this server's copier's state when it copies, else the copier's in the copy (K4-6: every
    // other server, and the leader before its first round, classed the set-aside versions' chunks
    // "not yet" instead of gone, and they took the lost slots of every pass)
    let copier = node.offsite.repair_view(&dav, !lost.is_empty()).await;
    let (copied_through, set_aside): (u64, Vec<u64>) = copier
        .as_ref()
        .map(|c| {
            (
                c.cursor.version,
                c.unreadable.iter().map(|a| a.version).collect(),
            )
        })
        .unwrap_or_default();
    let wanted: Vec<[u8; 16]> = {
        let mut tried = node.offsite.tried.lock().unwrap_or_else(|p| p.into_inner());
        tried.retain(|_, asked| !ask_again(*asked, t, copied_through));
        let wanted: Vec<[u8; 16]> = lost
            .iter()
            .map(|(_, c)| *c)
            .filter(|c| !tried.contains_key(c))
            .take(REPAIR_PER_CALL)
            .collect();
        for c in &wanted {
            if tried.len() < REPAIR_TRIED_MAX {
                tried.insert(
                    *c,
                    Asked {
                        at: t,
                        outcome: Outcome::Failed,
                    },
                );
            }
        }
        wanted
    };
    if wanted.is_empty() {
        node.offsite.save_tried();
        hand_unrecoverable(node);
        return 0;
    }
    let mut uses: Vec<ChunkUse> = Vec::new();
    let mut after = 0i64;
    loop {
        let want = wanted.clone();
        let page = node
            .sm
            .read(move |db| db.versions_holding(&want, after, SCAN_PAGE))
            .await;
        match page {
            Ok((hits, next)) => {
                uses.extend(hits);
                match next {
                    Some(n) => after = n,
                    None => break,
                }
            }
            Err(e) => {
                crate::event!(
                    log::Level::Error,
                    "offsite_error",
                    "the search for the objects of {} lost chunks: {e}",
                    wanted.len()
                );
                return 0;
            }
        }
        if wanted.iter().all(|c| uses.iter().any(|u| u.chunk.id == *c)) {
            break;
        }
        tokio::task::yield_now().await;
    }
    let mut back = 0u64;
    for c in &wanted {
        let mut errors = Vec::new();
        let mut done = false;
        let holders: Vec<u64> = uses
            .iter()
            .filter(|u| u.chunk.id == *c)
            .map(|u| u.version)
            .collect();
        // newest versions first: the copy may still lack an old version purged since; a version
        // set aside as unreadable here was never copied
        for u in uses
            .iter()
            .rev()
            .filter(|u| u.chunk.id == *c && !set_aside.contains(&u.version))
        {
            match repair_chunk(&dav, ctx, &view, u).await {
                Ok(()) => {
                    done = true;
                    break;
                }
                Err(Miss::NotInCopy(e) | Miss::Other(e)) => errors.push(e),
            }
        }
        // what came of it decides when it is asked again (R14)
        {
            let mut tried = node.offsite.tried.lock().unwrap_or_else(|p| p.into_inner());
            match outcome_of(done, &holders, &set_aside, copied_through) {
                None => {
                    tried.remove(c);
                }
                Some(outcome) => {
                    if let Some(a) = tried.get_mut(c) {
                        a.outcome = outcome;
                    }
                }
            }
        }
        if done {
            back = back.saturating_add(1);
        } else if holders.is_empty() {
            log::info!(target: "azlin::offsite", "lost chunk {}: no object version holds it (deleted, or a write that never committed): nothing to bring back", azlin_proto::hex(c));
        } else if errors.is_empty() {
            log::info!(target: "azlin::offsite", "lost chunk {}: only versions the copier set aside as unreadable here hold it, and the copy never got them", azlin_proto::hex(c));
        } else {
            crate::event!(
                log::Level::Error,
                "offsite_error",
                "lost chunk {}: the off-site copy could not give it back: {}",
                azlin_proto::hex(c),
                errors.join("; ")
            );
        }
    }
    node.offsite.save_tried();
    hand_unrecoverable(node);
    back
}

/// Hands the PG engine the lost chunks the copy can never give back ([`Offsite::unrecoverable`]),
/// so it names the others for the repair first (R14; the engine's half is
/// `PgEngine::set_unrecoverable`).
fn hand_unrecoverable(node: &Node) {
    node.pg
        .set_unrecoverable(node.offsite.unrecoverable().into_iter().collect());
}

/// What fetching and checking one snapshot came to ([`good_snapshot`]).
#[derive(Debug, PartialEq, Eq)]
enum SnapCheck {
    /// Downloaded to `local`, opened, and its BLAKE3 is the one its `.json` names; `taken_at` is
    /// the time its `.json` says it was taken.
    Good { taken_at: Option<UnixSecs> },
    /// The provider's copy is wrong (no `.json`, torn, damaged): pass over it, an older one may be
    /// fine.
    Bad(String),
}

/// Why a fetch from the copy failed: the target's answer, a body that broke off on the way, or
/// this server's own disk.
#[derive(Debug)]
enum FetchErr {
    Dav(DavError),
    Broke(String),
    Local(String),
}

impl std::fmt::Display for FetchErr {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            FetchErr::Dav(e) => write!(f, "{e}"),
            FetchErr::Broke(e) | FetchErr::Local(e) => write!(f, "{e}"),
        }
    }
}

impl FetchErr {
    /// Worth asking again: the target did not answer, timed out or broke the body off, or said
    /// 408, 425, 429 or a 5xx. A refusal, a missing key or a full disk of ours stay what they are.
    fn transient(&self) -> bool {
        match self {
            FetchErr::Dav(DavError::Http(_)) | FetchErr::Broke(_) => true,
            FetchErr::Dav(DavError::Status { status, .. }) => {
                matches!(*status, 408 | 425 | 429 | 500..=504)
            }
            _ => false,
        }
    }
}

/// A fetch from the copy tried up to three times while the target is at fault for now (the first
/// again after 5 s, the second after 30 s, divided in a test by the client's [`Limits`]). A
/// restore that passed over a snapshot because the provider said 503 once took the deletions of
/// an older one, and reported itself whole (REVIEW28 B4-2).
async fn retry_fetch<T, Fut>(dav: &DavClient, mut f: impl FnMut() -> Fut) -> Result<T, FetchErr>
where
    Fut: std::future::Future<Output = Result<T, FetchErr>>,
{
    let mut waits = [dav.limits.of(Secs::new(5)), dav.limits.of(Secs::new(30))].into_iter();
    loop {
        match f().await {
            Err(e) if e.transient() => match waits.next() {
                Some(wait) => {
                    log::warn!(target: "azlin::offsite", "the copy did not give the file ({e}): asking again in {}", secs_text(wait));
                    tokio::time::sleep(wait).await;
                }
                None => return Err(e),
            },
            other => return other,
        }
    }
}

/// Which snapshot of a group says what was deleted.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum SnapshotOf {
    /// The newest one that checks.
    #[default]
    Newest,
    /// This one and no other: the rows of the storage are those of this snapshot. Example: the operator went back to Sunday, because a program
    /// with a fault deleted Anna's files on Monday. The files that she had on Sunday come back, whatever a later snapshot says about them.
    TheRows(u64),
}

/// What a restore found of one group's snapshots ([`pick_snapshot`]).
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct SnapshotPick {
    /// Which one was looked for.
    pub of: SnapshotOf,
    /// The index of the snapshot that checks, downloaded to `local`.
    pub index: Option<u64>,
    /// How many snapshots the copy lists.
    pub listed: usize,
    /// The snapshots passed over before it, as `name: why`.
    pub passed_over: Vec<String>,
    /// When the chosen snapshot was taken, by its `.json`.
    pub taken_at: Option<UnixSecs>,
}

/// The newest snapshot in the copy that checks, downloaded to `local` (opened when sealed): its
/// `.json` is there and the bytes give the BLAKE3 it names. A snapshot without it, torn (a server
/// that died mid-upload before the parts) or damaged is passed over for the next older one, each
/// said. A snapshot that could not be fetched (the provider's error after its retries, a body that
/// broke off, a full disk here, a key that is not the file's) is not passed over: it stops the
/// restore, which an older snapshot would answer with a wrong set of deletions and a report of a
/// whole restore (REVIEW28 B4-2). Of [`SnapshotOf::TheRows`] only that one is looked at, and when it
/// does not check, the restore stops.
pub(crate) async fn pick_snapshot(
    dav: &DavClient,
    of: SnapshotOf,
    local: &std::path::Path,
) -> Result<SnapshotPick, String> {
    let mut snaps = snapshots_in(dav.list("meta/").await.map_err(dav_err)?);
    snaps.sort();
    let mut pick = SnapshotPick {
        of,
        listed: snaps.len(),
        ..SnapshotPick::default()
    };
    match of {
        SnapshotOf::Newest => {}
        SnapshotOf::TheRows(index) => {
            let began = "the storage began with this snapshot, and no other one fits its rows";
            let taken_at = fetch_snapshot(dav, index, local).await;
            pick.taken_at = taken_at.map_err(|why| format!("{why} ({began})"))?;
            pick.index = Some(index);
            return Ok(pick);
        }
    }
    while let Some(name) = snaps.pop() {
        let at = format!("meta/{name}");
        match good_snapshot(dav, &at, local)
            .await
            .map_err(|e| format!("snapshot {at}: {e}"))?
        {
            SnapCheck::Good { taken_at } => {
                pick.index = Some(
                    name.trim_start_matches("snap-")
                        .trim_end_matches(".db")
                        .parse()
                        .map_err(|_| format!("{name}: no index"))?,
                );
                pick.taken_at = taken_at;
                return Ok(pick);
            }
            SnapCheck::Bad(why) => {
                crate::event!(
                    log::Level::Warn,
                    "offsite_error",
                    "the restore passes over snapshot {at}: {why}"
                );
                pick.passed_over.push(format!("{name}: {why}"));
            }
        }
    }
    Ok(pick)
}

/// [`pick_snapshot`]'s index.
#[cfg(test)]
async fn newest_good_snapshot(
    dav: &DavClient,
    local: &std::path::Path,
) -> Result<Option<u64>, String> {
    Ok(pick_snapshot(dav, SnapshotOf::Newest, local).await?.index)
}

/// Fetches the snapshot with this index into `to`, opened.
///
/// # Errors
/// It did not come, or it is damaged.
///
/// Caller: the server that begins a storage which comes back ([`super::restore`]).
pub(crate) async fn fetch_snapshot(
    dav: &DavClient,
    index: u64,
    to: &std::path::Path,
) -> Result<Option<UnixSecs>, String> {
    let at = snapshot_path(index);
    match good_snapshot(dav, &at, to).await? {
        SnapCheck::Good { taken_at } => Ok(taken_at),
        SnapCheck::Bad(why) => Err(format!("snapshot {at}: {why}")),
    }
}

/// Whether the snapshot at `at` checks; downloaded (and opened) to `local` when it does. `Bad`
/// is the provider's copy being wrong; `Err` is everything else: the fetch failed after its
/// retries, the file could not be written here, the key is not the file's.
async fn good_snapshot(
    dav: &DavClient,
    at: &str,
    local: &std::path::Path,
) -> Result<SnapCheck, String> {
    let side = sidecar_path(at);
    let info = match retry_fetch(dav, || async {
        dav.get_meta(&side, SMALL_MAX).await.map_err(FetchErr::Dav)
    })
    .await
    {
        Ok(Some(info)) => info,
        Ok(None) => {
            return Ok(SnapCheck::Bad(
                "no .json beside it: its upload did not finish".into(),
            ))
        }
        Err(FetchErr::Dav(DavError::Damaged(e))) => {
            return Ok(SnapCheck::Bad(format!("its .json is damaged: {e}")))
        }
        Err(e) => return Err(e.to_string()),
    };
    let info: serde_json::Value = match serde_json::from_slice(&info) {
        Ok(v) => v,
        Err(e) => return Ok(SnapCheck::Bad(format!("its .json: {e}"))),
    };
    let Some(want) = info
        .get("blake3")
        .and_then(|b| b.as_str())
        .map(str::to_string)
    else {
        return Ok(SnapCheck::Bad("its .json names no BLAKE3".into()));
    };
    let taken_at = info
        .get("at")
        .and_then(serde_json::Value::as_i64)
        .map(UnixSecs::new);
    // its time limit counts from its size as stored (sealed or not); one from before the size
    // was written gets the largest
    let size = info
        .get("size")
        .and_then(serde_json::Value::as_u64)
        .map_or(ByteSize::tib(1), |n| ByteSize::new(seal::sealed_len(n)));
    // the request and the body are one fetch: a body that breaks off is asked for again
    let fetched = retry_fetch(dav, || async {
        match dav.get_stream(at, size).await.map_err(FetchErr::Dav)? {
            None => Ok(false),
            Some(body) => download_to(local, body).await.map(|()| true),
        }
    })
    .await;
    match fetched {
        Ok(true) => {}
        Ok(false) => return Ok(SnapCheck::Bad("it vanished".into())),
        Err(FetchErr::Dav(DavError::Damaged(e))) => return Ok(SnapCheck::Bad(e)),
        Err(e) => return Err(e.to_string()),
    }
    // a sealed snapshot (M28) opens into a file of its own, which takes the download's place
    let opened = local.with_extension("open");
    let (key, from, to, path, plain) = (
        dav.seal_key().copied(),
        local.to_path_buf(),
        opened.clone(),
        at.to_string(),
        dav.plain_files(),
    );
    let hashed = tokio::task::spawn_blocking(move || -> Result<String, seal::SealFileError> {
        if seal::open_file(key.as_ref(), &path, &from, &to, plain)? {
            crate::util::durable::rename_synced(&to, &from)
                .map_err(|e| seal::SealFileError::Io(format!("{}: {e}", from.display())))?;
        }
        super::meta::sm::file_blake3(&from).map_err(|e| seal::SealFileError::Io(e.to_string()))
    })
    .await
    .map_err(|e| e.to_string())?;
    let hashed = match hashed {
        Ok(h) => h,
        // damaged, or a plain file where every file is sealed: the provider's copy is wrong
        Err(seal::SealFileError::Seal(seal::SealError::Damaged(e) | seal::SealError::Plain(e))) => {
            return Ok(SnapCheck::Bad(e))
        }
        // the key is not the file's, or this server cannot read and write its files
        Err(e) => return Err(e.to_string()),
    };
    if hashed != want {
        return Ok(SnapCheck::Bad(format!(
            "its bytes give BLAKE3 {hashed}, its .json says {want}"
        )));
    }
    Ok(SnapCheck::Good { taken_at })
}

/// A group of the copy as a restore reads it: its client, its generation, and its newest
/// snapshot that checks ([`newest_good_snapshot`]), downloaded to this server once: its index and
/// file.
struct RestoreGroup {
    generation: u64,
    /// What a report calls the group: its directory in the copy, `root` for the groups from
    /// before the ids.
    name: String,
    dav: DavClient,
    snapshot: Option<(u64, std::path::PathBuf)>,
    /// What the snapshot's live objects are compared with the copy by (REVIEW28 B4-4); none: no
    /// comparison (no snapshot, or one too old for it).
    check: Option<Reconcile>,
}

/// The terms on which a group's snapshot is compared with the copy (REVIEW28 B4-4).
struct Reconcile {
    /// The versions up to this one the copier had copied when the server was lost: the copy's
    /// cursor, or the snapshot's own index where the copy has no cursor to read. Later ones are
    /// the copier's lag, not missing.
    upto: u64,
    /// The versions the copier set aside: the copy lacks them, and the report says why.
    set_aside: Vec<SetAside>,
}

/// The deletions of a group's snapshot applied to `sides`: a version the snapshot has as deleted
/// is deleted, one it lacks was purged by then and stays out (`Some(0)`). Versions after the
/// snapshot keep what their sidecar says.
async fn apply_tombstones(
    snapshot: &Option<(u64, std::path::PathBuf)>,
    sides: &mut [Sidecar],
) -> Result<(), String> {
    let Some((index, path)) = snapshot else {
        return Ok(());
    };
    let (index, path) = (*index, path.clone());
    let keys: Vec<(String, String, u64)> = sides
        .iter()
        .filter(|s| s.version <= index)
        .map(|s| (s.bucket.clone(), s.key.clone(), s.version))
        .collect();
    if keys.is_empty() {
        return Ok(());
    }
    let found = tokio::task::spawn_blocking(move || -> Result<_, String> {
        let db = super::meta::db::MetaDb::open_reader(&path).map_err(|e| e.to_string())?;
        let mut out: BTreeMap<(String, String, u64), Option<i64>> = BTreeMap::new();
        for k in keys {
            let deleted = db.deleted_at(&k.0, &k.1, k.2).map_err(|e| e.to_string())?;
            out.insert(k, deleted.unwrap_or(Some(0)));
        }
        Ok(out)
    })
    .await
    .map_err(|e| e.to_string())??;
    for s in sides.iter_mut().filter(|s| s.version <= index) {
        if let Some(d) = found.get(&(s.bucket.clone(), s.key.clone(), s.version)) {
            s.deleted_at = *d;
        }
    }
    Ok(())
}

/// The buckets with a live object in the snapshot at `path`.
async fn live_buckets_of(path: std::path::PathBuf) -> Result<Vec<String>, String> {
    tokio::task::spawn_blocking(move || {
        super::meta::db::MetaDb::open_reader(&path)
            .and_then(|db| db.live_buckets())
            .map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

/// What `g`'s snapshot has live in `bucket` that the copy does not hold, added to `list` as
/// shortfalls of the group (REVIEW28 B4-4; the restore used to compare survivors with survivors):
/// a key whose live version, up to the copier's cursor, is neither in `index` (this bucket
/// directory's newest version of each key over the copy's groups; none: the copy has no directory
/// for it) at that version or a later one, nor held by a later generation. A version the copier
/// set aside is a [`ShortfallKind::VersionsSetAside`] and says since when and why, any other is
/// [`ShortfallKind::ObjectsMissing`]. The lines hold the key's hash and never the key.
async fn reconcile_bucket(
    g: &RestoreGroup,
    bucket: &str,
    index: Option<(&NewestIndex, DirNumber)>,
    list: Vec<Shortfall>,
) -> Result<Vec<Shortfall>, String> {
    let (Some((_, path)), Some(check)) = (&g.snapshot, &g.check) else {
        return Ok(list);
    };
    let (path, upto, generation) = (path.clone(), check.upto, g.generation);
    let (bucket, group) = (bucket.to_string(), g.name.clone());
    // (key hash, version) of each set-aside version of this bucket: since when, and why
    let aside: HashMap<(u64, u64), (i64, String)> = check
        .set_aside
        .iter()
        .filter(|a| a.bucket == bucket)
        .filter_map(|a| {
            let k = u64::from_str_radix(&key_hash(&a.bucket, &a.key), 16).ok()?;
            Some((
                (k, a.version),
                (a.since, a.error.chars().take(120).collect()),
            ))
        })
        .collect();
    let newest = index.map(|(index, dir)| (index.clone(), dir));
    tokio::task::spawn_blocking(move || -> Result<Vec<Shortfall>, String> {
        let db = super::meta::db::MetaDb::open_reader(&path).map_err(|e| e.to_string())?;
        let mut list = list;
        let mut after = String::new();
        loop {
            let page = db
                .live_keys_page(&bucket, upto, &after, RESTORE_PAGE)
                .map_err(|e| e.to_string())?;
            let Some((last, _)) = page.last() else {
                break;
            };
            after = last.clone();
            for (key, version) in &page {
                let k = u64::from_str_radix(&key_hash(&bucket, key), 16)
                    .map_err(|e| e.to_string())?;
                let have = match &newest {
                    Some((index, dir)) => index.version_of(*dir, k)?,
                    None => None,
                };
                let want = (
                    i64::try_from(generation).unwrap_or(i64::MAX),
                    i64::try_from(*version).unwrap_or(i64::MAX),
                );
                if have.is_some_and(|h| h >= want) {
                    continue;
                }
                match aside.get(&(k, *version)) {
                    Some((since, error)) => Shortfall::record(
                        &mut list,
                        ShortfallKind::VersionsSetAside,
                        Some(&group),
                        format!(
                            "{bucket}: key {k:016x} version {version}: set aside by the copier since {}: {error}",
                            azlin_proto::time::rfc3339(*since)
                        ),
                    ),
                    None => Shortfall::record(
                        &mut list,
                        ShortfallKind::ObjectsMissing,
                        Some(&group),
                        format!(
                            "{bucket}: key {k:016x} version {version}: live in the group's snapshot, not in the copy"
                        ),
                    ),
                }
            }
            if page.len() < RESTORE_PAGE {
                break;
            }
        }
        Ok(list)
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Writes `body` to the file `path`, synced. A body that breaks off is the target's fault
/// ([`FetchErr::Broke`]); a file that cannot be made or written is this server's
/// ([`FetchErr::Local`]).
async fn download_to(path: &std::path::Path, mut body: BodyStream) -> Result<(), FetchErr> {
    use tokio::io::AsyncWriteExt;
    let local = |e: std::io::Error| FetchErr::Local(format!("{}: {e}", path.display()));
    let mut f = tokio::fs::File::create(path).await.map_err(local)?;
    while let Some(piece) = body.next().await {
        let piece = piece.map_err(|e| FetchErr::Broke(e.to_string()))?;
        f.write_all(&piece).await.map_err(local)?;
    }
    f.sync_all().await.map_err(local)
}

/// The sidecars of the bucket directory `b` in one group's copy, read [`RESTORE_PARALLEL`] at once
/// (R44: one GET at a time is a day's restore for a million objects), and the sidecars that
/// could not be read as `path: why`: each one costs its object, which the restore's report counts
/// as failed (ARCH27 K5-10: they were logged and passed over, and the report said 0 failed).
/// The restore itself reads a bucket in pages ([`NewestIndex`]); this is the whole directory.
#[cfg(test)]
async fn bucket_sidecars(dav: &DavClient, b: &str) -> Result<(Vec<Sidecar>, Vec<String>), String> {
    let mut paths = Vec::new();
    for group in dav.list(&format!("objects/{b}/")).await.map_err(dav_err)? {
        let dir = format!("objects/{b}/{group}/");
        for name in dav.list(&dir).await.map_err(dav_err)? {
            if name.ends_with(".json") {
                paths.push(((), format!("{dir}{name}")));
            }
        }
    }
    let (read, mut unread, gone) = read_sidecars(dav, paths).await?;
    unread.extend(
        gone.into_iter()
            .map(|p| format!("{p}: listed by the copy, answered 404")),
    );
    Ok((read.into_iter().map(|(_, s)| s).collect(), unread))
}

/// The sidecars at `paths` in `dav`'s copy, each with what came with its path, read
/// [`RESTORE_PARALLEL`] at once; the ones that could not be read as `path: why`; and the paths the
/// copy lists and the provider answers 404 for (REVIEW28 B4-4: they were passed over, and the
/// report counted what survived).
async fn read_sidecars<T>(
    dav: &DavClient,
    paths: Vec<(T, String)>,
) -> Result<(Vec<(T, Sidecar)>, Vec<String>, Vec<String>), String> {
    let mut reads = futures::stream::iter(paths.into_iter().map(|(tag, path)| async move {
        let got = dav.get_meta(&path, SIDECAR_MAX).await;
        (tag, path, got)
    }))
    .buffered(RESTORE_PARALLEL);
    let (mut sides, mut unread, mut gone) = (Vec::new(), Vec::new(), Vec::new());
    while let Some((tag, path, got)) = reads.next().await {
        let raw = match got {
            Ok(Some(raw)) => raw,
            // listed and not there: an object the copy has no more
            Ok(None) => {
                gone.push(path);
                continue;
            }
            Err(DavError::Damaged(e)) => {
                crate::event!(
                    log::Level::Error,
                    "offsite_error",
                    "the restore passes over {path}: {e}"
                );
                unread.push(format!("{path}: {e}"));
                continue;
            }
            Err(e) => return Err(dav_err(e)),
        };
        match serde_json::from_slice::<Sidecar>(&raw) {
            Ok(s) => sides.push((tag, s)),
            Err(e) => {
                crate::event!(
                    log::Level::Error,
                    "offsite_error",
                    "the restore passes over {path}: it does not read as a sidecar: {e}"
                );
                unread.push(format!("{path}: not a sidecar: {e}"));
            }
        }
    }
    Ok((sides, unread, gone))
}

/// A sidecar's name in the copy, `<version>-<key hash>.json` ([`object_path`]): its version and
/// its key's hash. None for any other name.
pub fn sidecar_name(name: &str) -> Option<(u64, u64)> {
    let (version, hash) = name.strip_suffix(".json")?.split_once('-')?;
    if hash.len() != 16 {
        return None;
    }
    Some((version.parse().ok()?, u64::from_str_radix(hash, 16).ok()?))
}

/// Keys a restore reads and writes per page of [`NewestIndex`].
const RESTORE_PAGE: usize = 1000;

/// Objects a restore writes at once (R44): the round trips to the provider and the writes here
/// overlap, a small server is not flooded.
const RESTORE_PARALLEL: usize = 8;

/// Writes every live object of the copy into this server through the normal write path (a new
/// server after the old one was lost): each key's newest version over the copy's groups (the
/// newer generation first, then the version within it; [`newest_live_across`]), tombstones taken
/// from each group's newest snapshot that checks, and for the group that the rows came from from the
/// snapshot that they came from ([`SnapshotOf`]). `[offsite] restore_from` starts it at a named
/// group. The parts of the repositories come first and the contents after them ([`files`]), one
/// bucket directory at a time, [`RESTORE_PARALLEL`] objects at once (R44). A deleted file of a space
/// comes back deleted. Progress goes into `/admin/offsite` (writing at the start of each bucket
/// directory and every 100 objects); returns the totals.
///
/// Only the leader of the metadata group does it: the word that a write belongs to a restore
/// counts from nobody else ([`super::seal_entry`]).
pub async fn restore(node: Arc<Node>) -> Result<RestoreReport, String> {
    if !node.raft.is_leader().await {
        return Err(match node.raft.leader().await {
            Some(leader) => {
                format!("server {leader} leads the metadata group: order the restore there")
            }
            None => "the metadata group has no leader now: order the restore again when it has one"
                .into(),
        });
    }
    // The first request reads. The login in the recovery kit of the operator can only read, so a check that writes a file would stop a
    // restore although the whole copy is there.
    let root = client(&node).ok_or("no [offsite] url")?;
    let progress = |v: RestoreState| node.offsite.set_restore(v);
    let from = node.cfg.offsite.restore_from.clone();
    let dir = node.meta_paths.dir.clone();
    // the operator's word (a signed node_config row) that a group whose snapshot cannot be
    // trusted may be restored all the same
    let is_set = |key: &str| {
        let config = node.control.get();
        config.config(key).is_some_and(|v| v == "true")
    };
    let began_with = node.sm.read(BeganWith::of).await;
    let began_with = began_with.map_err(|why| why.to_string())?;
    let options = RestoreOptions {
        began_with: began_with.as_ref(),
        accept_unverified_deletions: is_set(ACCEPT_UNVERIFIED_KEY),
        accept_lost_files: is_set(ACCEPT_LOST_KEY),
    };
    restore_with(&node, &root, from.as_deref(), options, &dir, &progress).await
}

/// What the operator allows a restore (REVIEW28 B4-2).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct RestoreOptions<'a> {
    /// The snapshot that the rows of this storage came from.
    pub began_with: Option<&'a BeganWith>,
    /// Restore a group whose deletions no snapshot of the copy can tell: every deletion since
    /// each object was copied comes back (and the report says so).
    pub accept_unverified_deletions: bool,
    /// The files that cannot be written back are lost: the spaces of their accounts are whole without them.
    pub accept_lost_files: bool,
}

impl RestoreOptions<'_> {
    /// The snapshot of the group in `directory` that says what was deleted.
    fn snapshot_of(self, directory: &str) -> SnapshotOf {
        let began = self.began_with.filter(|began| began.directory == directory);
        began.map_or(SnapshotOf::Newest, |began| SnapshotOf::TheRows(began.index))
    }

    /// The option as the verdict takes it.
    fn accept(self) -> Accept {
        if self.accept_unverified_deletions {
            Accept::DeletionsMayComeBack
        } else {
            Accept::No
        }
    }

    const fn lost(self) -> Lost {
        if self.accept_lost_files {
            Lost::Accepted
        } else {
            Lost::NotAccepted
        }
    }
}

/// The node_config knob that sets [`RestoreOptions::accept_lost_files`]. As long as it is not set, a server that misses a file of such an account
/// says that the storage is still coming back.
pub const ACCEPT_LOST_KEY: &str = "offsite_accept_lost_files";

/// The node_config knob that sets [`RestoreOptions::accept_unverified_deletions`]
/// (`azctl node-config offsite_accept_unverified_deletions true`, then the restore again).
pub const ACCEPT_UNVERIFIED_KEY: &str = "offsite_accept_unverified_deletions";

/// How much older than the copy's last round the snapshot a restore takes its deletions from may
/// be before the report says so: three times [`SNAPSHOT_EVERY`], in which the copier takes the next
/// one while the node applies entries (REVIEW28 X-DELTA-NODE-DATA-4). When no snapshot comes for so
/// long, the operator hears of it.
pub const SNAPSHOT_STALE: Secs = azlin_proto::admin_doc::SNAPSHOT_STALE;
const _: () = assert!(
    SNAPSHOT_STALE.get() >= 2 * SNAPSHOT_EVERY.get(),
    "a copy whose snapshot is refreshed hourly must not read as stale between two refreshes"
);

/// Whether the operator accepts a restore of a group whose deletions no snapshot can tell.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Accept {
    /// A group with objects and no snapshot that checks stops the restore.
    No,
    /// Restore it all the same: every deletion since each object was copied comes back, and the
    /// report says so (node_config [`ACCEPT_UNVERIFIED_KEY`]).
    DeletionsMayComeBack,
}

/// What a group's evidence means for its restore (REVIEW28 B4-2, X-DELTA-NODE-DATA-4): the verdict
/// of [`restore_verdict`], whole, not whole or unknown.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Verdict {
    /// The group holds no object, or its snapshot is no older than the copy's last round by more
    /// than [`SNAPSHOT_STALE`]: the deletions are as well known as a copy can tell them.
    Whole,
    /// The restore goes on and its report is not whole: the line says why (the deletions it takes
    /// are doubtful, or it takes none).
    NotWhole(String),
    /// The restore stops: what was deleted cannot be known now. The look at the snapshots failed
    /// (the target did not answer, a body broke off, a disk or a key of ours), or the copy holds
    /// objects and no snapshot that checks and the operator did not accept that.
    Unknown(String),
}

/// The one judgement of a group's deletions, over what the restore gathered (REVIEW28 B4-2,
/// X-DELTA-NODE-DATA-4; ARCH29 C8 judge 5). `look`: what looking at the group's snapshots came to
/// ([`pick_snapshot`]; `Failed` when a fetch failed after its retries, a body broke off, a disk of
/// ours or a key was wrong: a failed read is no damaged snapshot and no absent one). `copy`: what
/// the copy says of its own last round (None: its cursor does not read as one). `has_objects`: the
/// group lists objects.
///
/// | the group            | the look                                      | the copy / accept                   | verdict |
/// |----------------------|-----------------------------------------------|-------------------------------------|---------|
/// | any                  | failed                                        | any                                 | Unknown |
/// | holds no object      | any but failed                                | any                                 | Whole   |
/// | holds objects        | no snapshot checks (none listed, none named, torn, damaged) | accept No             | Unknown |
/// | holds objects        | no snapshot checks                            | accept DeletionsMayComeBack         | NotWhole |
/// | holds objects        | the snapshot that the rows came from ([`SnapshotOf::TheRows`]) | any              | Whole: what was deleted after it comes back, as the operator ordered |
/// | holds objects        | a snapshot checks; the copy's state does not read, or the snapshot has no time, or the copy names a newer one than the one that checks | any | NotWhole |
/// | holds objects        | a snapshot checks, taken AFTER the copy's last round | any                           | NotWhole |
/// | holds objects        | a snapshot checks, taken within [`SNAPSHOT_STALE`] of the copy's last round | any   | Whole: the deletions made since it, up to that long, come back and the report says so |
/// | holds objects        | a snapshot checks, older than that            | any                                 | NotWhole |
///
/// A young copy that holds objects and no snapshot used to be silent (it was "none listed and none
/// ever named"): every deletion since each object was copied came back with a whole report. The
/// copier takes the first snapshot at its next round now ([`snapshot_due`]), so that copy is
/// short-lived and the restore says so. What a snapshot records as deleted stays deleted whatever
/// its age (a deletion is never undone); its age only decides whether the report may call the
/// restore whole.
pub(crate) fn restore_verdict(
    group: &str,
    look: &Read<SnapshotPick>,
    copy: Option<&CopyState>,
    has_objects: bool,
    accept: Accept,
) -> Verdict {
    // no look at all reads as a copy with no snapshot
    let nothing = SnapshotPick::default();
    let pick = match look {
        // before the objects are looked at: a group that lists none may have lost its directory,
        // which only its snapshot can say (REVIEW28 B4-4), and the snapshot did not read
        Read::Failed(why) => {
            return Verdict::Unknown(format!(
                "group {group}: {why}: nothing is known of what was deleted since the objects were copied; the copy may be fine, run the restore again when the target answers"
            ))
        }
        Read::Found(pick) => pick,
        Read::Absent => &nothing,
    };
    if !has_objects {
        return Verdict::Whole;
    }
    match pick.index {
        None => {
            // a snapshot the copy says it took is missing; a young copy has none yet (its copier
            // takes the first at its next round); or none that was listed checks
            let named = copy.and_then(|c| c.snapshot_index);
            let why = if pick.listed == 0 && named.is_none() {
                "the copy holds objects and no snapshot of it yet: its copier takes one at its next round, try again in a minute".to_string()
            } else if pick.listed == 0 {
                format!(
                    "the copy's cursor names snapshot {} and none is listed",
                    named.unwrap_or_default()
                )
            } else if pick.passed_over.is_empty() {
                format!("{} listed, none checks", pick.listed)
            } else {
                pick.passed_over.join("; ")
            };
            match accept {
                Accept::DeletionsMayComeBack => Verdict::NotWhole(format!(
                    "{group}: no snapshot checks ({why}): every deletion since an object was copied comes back"
                )),
                Accept::No => Verdict::Unknown(format!(
                    "group {group}: no snapshot of the copy checks ({why}): the restore would bring back everything deleted since each object was copied; to accept that, set node_config {ACCEPT_UNVERIFIED_KEY} to true and run the restore again"
                )),
            }
        }
        Some(index) => {
            match pick.of {
                SnapshotOf::Newest => {}
                SnapshotOf::TheRows(_) => return Verdict::Whole,
            }
            // the age of the deletions the snapshot records is the snapshot's time against the copy's
            // last round: where either is not known, or the copy names a newer snapshot than the
            // one that checks, the restore is not called whole (X-DELTA-NODE5-7)
            let not_whole = |why: String| Verdict::NotWhole(format!("{group}: {why}"));
            let Some(copy) = copy else {
                return not_whole(format!(
                    "the copy's own state does not read, so the age of snapshot {index} against its last round is not known: deletions made since it may come back"
                ));
            };
            if let Some(newer) = copy.snapshot_index.filter(|n| *n > index) {
                return not_whole(format!(
                    "the copy's cursor names snapshot {newer} and the newest that checks is {index}: the newer one is gone from the copy or damaged, and the deletions made since {index} come back"
                ));
            }
            let Some(taken) = pick.taken_at else {
                return not_whole(format!(
                    "snapshot {index} carries no time in its .json (one from an older release), so its age against the copy's last round is not known: deletions made since it may come back"
                ));
            };
            match copy.updated_at.checked_sub(taken.get()) {
                // taken AFTER the copy's last round by the time their two stamps say: one of them
                // is of a clock that was wrong, and an age that cannot be had is no whole (a
                // saturating difference read it as 0, fresh: X-DELTA-NODE5-5)
                Some(diff) if diff < 0 => not_whole(format!(
                    "snapshot {index}'s time is after the copy's last round: its age cannot be told, and deletions made since it may come back"
                )),
                Some(late) if late > SNAPSHOT_STALE.to_i64() => not_whole(format!(
                    "deletions are taken from snapshot {index}, {} h older than the copy's last round",
                    late / 3600
                )),
                _ => Verdict::Whole,
            }
        }
    }
}

/// The snapshots a restore downloaded, removed when it ends by whatever way (a snapshot is as
/// large as meta.db, on the metadata SSD).
#[derive(Default)]
struct Downloaded(Vec<std::path::PathBuf>);

impl Downloaded {
    fn add(&mut self, p: &std::path::Path) {
        self.0.push(p.to_path_buf());
    }
}

impl Drop for Downloaded {
    fn drop(&mut self) {
        for p in &self.0 {
            for f in [p.clone(), p.with_extension("open")] {
                match std::fs::remove_file(&f) {
                    Ok(()) => {}
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                    Err(e) => log::warn!(target: "azlin::offsite", "{}: {e}", f.display()),
                }
            }
        }
    }
}

/// [`restore`] into `target` (this server, or a test's), from the copy at `root`, starting at
/// group `restore_from`, downloading snapshots into `local_dir`, its progress said to `progress`.
pub(crate) async fn restore_with<T: RestoreTarget>(
    target: &T,
    root: &DavClient,
    restore_from: Option<&str>,
    options: RestoreOptions<'_>,
    local_dir: &std::path::Path,
    progress: &(dyn Fn(RestoreState) + Send + Sync),
) -> Result<RestoreReport, String> {
    let listing = std::time::Instant::now();
    progress(RestoreState::Listing);
    let groups = restore_groups(&copy_groups(root).await?, restore_from)?;
    // each group's newest snapshot that checks, downloaded once, and the bucket directories over
    // all the groups; the downloads are removed whichever way the restore ends
    let mut downloaded = Downloaded::default();
    let mut gs: Vec<RestoreGroup> = Vec::with_capacity(groups.len());
    let mut dirs: std::collections::BTreeSet<String> = std::collections::BTreeSet::new();
    let mut unverified: Vec<String> = Vec::new();
    let mut passed_over: Vec<String> = Vec::new();
    // what the restore could not put back or verify, by kind and group (RF34; REVIEW28 B4-4)
    let mut shortfalls: Vec<Shortfall> = Vec::new();
    // the earliest last round of the groups that hold objects: what the report's "whole" line measures its
    // bound from (X-DELTA-OFFSITE4-2)
    let mut last_round: Option<i64> = None;
    let mut rows_of: Option<UnixSecs> = None;
    let mut is_a_copy = false;
    for (i, g) in groups.iter().enumerate() {
        let dav = root.at(&g.dir);
        let local = local_dir.join(format!("restore-snapshot-{i}.db"));
        downloaded.add(&local);
        let group = if g.dir.is_empty() {
            "root"
        } else {
            g.dir.as_str()
        };
        // what the look at the group's snapshots came to: a fetch that failed is a failed read,
        // never a damaged snapshot passed over for an older one (REVIEW28 B4-2)
        let look = Read::total(pick_snapshot(&dav, options.snapshot_of(&g.dir), &local).await);
        let listed = dav.list("objects/").await.map_err(dav_err)?;
        // what the copy says of its own last round and snapshot: a snapshot the copy names and
        // does not list, or one far behind its last round, is not a snapshot to trust
        let copy = load_remote_state(&dav).await?;
        is_a_copy |= copy.is_some() || !listed.is_empty();
        if let (Some(c), false) = (copy.as_ref(), listed.is_empty()) {
            last_round = Some(last_round.map_or(c.updated_at, |r| r.min(c.updated_at)));
        }
        let verdict = restore_verdict(
            group,
            &look,
            copy.as_ref(),
            !listed.is_empty(),
            options.accept(),
        );
        if let Verdict::Unknown(why) = verdict {
            return Err(why);
        }
        let pick = match look {
            Read::Found(pick) => pick,
            Read::Absent => SnapshotPick::default(),
            // the verdict said Unknown for it above
            Read::Failed(why) => return Err(format!("group {group}: {why}")),
        };
        match pick.of {
            SnapshotOf::Newest => {}
            SnapshotOf::TheRows(_) => rows_of = pick.taken_at,
        }
        passed_over.extend(pick.passed_over.iter().map(|w| format!("{group}: {w}")));
        if let Verdict::NotWhole(note) = verdict {
            unverified.push(note);
        }
        let snapshot = pick.index.map(|index| (index, local));
        // the snapshot's live objects are compared with the copy (REVIEW28 B4-4), unless the
        // snapshot is so much older than the copy's last round that a key deleted and purged
        // since would read as missing: a purge leaves the copy PURGE_GRACE after it happened
        let older = copy
            .as_ref()
            .map(|c| c.updated_at)
            .zip(pick.taken_at.map(UnixSecs::get))
            .map(|(round, taken)| round.saturating_sub(taken))
            .filter(|late| *late > PURGE_GRACE.to_i64());
        let check = match (&snapshot, older) {
            (None, _) => None,
            (Some(_), Some(late)) => {
                Shortfall::record(
                    &mut shortfalls,
                    ShortfallKind::SnapshotOlderThanCopy,
                    Some(group),
                    format!(
                        "its snapshot is {} days older than the copy's last round: its live \
                         objects were not compared with the copy",
                        late / 86_400
                    ),
                );
                None
            }
            (Some((index, _)), None) => Some(Reconcile {
                upto: copy
                    .as_ref()
                    .map_or(*index, |c| c.cursor.version.min(*index)),
                set_aside: copy
                    .as_ref()
                    .map(|c| c.unreadable.clone())
                    .unwrap_or_default(),
            }),
        };
        dirs.extend(listed);
        gs.push(RestoreGroup {
            generation: g.generation,
            name: group.to_string(),
            dav,
            snapshot,
            check,
        });
    }
    // A folder that is not there lists nothing, like an empty one. Without this a wrong address would end as a restore of everything there is.
    if !is_a_copy {
        return Err(format!(
            "there is no copy at {}: no state of a copier, and no object. Is it the right address?",
            shown_url(root.target())
        ));
    }
    // the buckets each group's snapshot has live objects in, by the directory they have in the
    // copy (REVIEW28 B4-4)
    let mut live_dirs: BTreeMap<String, Vec<(usize, String)>> = BTreeMap::new();
    for (gi, g) in gs.iter().enumerate() {
        let (Some((_, path)), Some(_)) = (&g.snapshot, &g.check) else {
            continue;
        };
        for name in live_buckets_of(path.clone()).await? {
            live_dirs
                .entry(format!("{:016x}", bucket_id(&name)))
                .or_default()
                .push((gi, name));
        }
    }
    let listing_ms = ms_since(listing);
    let index = NewestIndex::create(local_dir.join("restore-newest.db"))?;
    let mut files = Files::new(target, &gs, index, progress, shortfalls);
    files.write(&dirs, &live_dirs).await?;
    let waiting = files.all_accounts(options.lost()).await?;
    let writing_ms = files.writing_ms();
    let buckets = files.buckets();
    let Files {
        counts:
            Counts {
                done,
                total,
                bytes,
                kept,
                ..
            },
        failed,
        shortfalls,
        ..
    } = files;
    drop(downloaded);
    let failed_n = failed.len();
    if waiting > 0 {
        // Without this word the operator would only see some failed files, and not that people still wait.
        crate::event!(
            log::Level::Error,
            "offsite_error",
            "the off-site restore is not over for {waiting} accounts: a file of theirs could not be written back, and they hear that the storage is still coming back. Run the restore again, or say with node_config {ACCEPT_LOST_KEY} that these files are lost and run it once more"
        );
    }
    let unverified_n = unverified.len();
    let report = RestoreReport {
        done,
        total,
        bytes: ByteSize::new(bytes),
        kept,
        failed,
        buckets,
        listing_ms: Millis::new(listing_ms),
        writing_ms: Millis::new(writing_ms),
        unverified,
        passed_over,
        shortfalls,
        last_round: last_round.map(UnixSecs::new),
        rows_of: rows_of.map(UnixSecs::on),
        // `failed_total` stays 0: `failed` lists every failure here
        ..Default::default()
    };
    progress(RestoreState::Done(report.clone()));
    // a restore is what a disaster ends with: it reaches node_events either way. One event per
    // kind and group with the count, never one per object and never a key (RF34)
    let mut short = 0usize;
    for s in report.shortfalls.iter().filter(|s| s.kind.blocks_whole()) {
        short += 1;
        crate::event!(
            log::Level::Error,
            "offsite_error",
            "the off-site restore: {} {}{}",
            s.count,
            s.kind.what(),
            s.group
                .as_deref()
                .map(|g| format!(" (group {g})"))
                .unwrap_or_default()
        );
    }
    if unverified_n > 0 {
        // names a group, never a key
        crate::event!(
            log::Level::Error,
            "offsite_error",
            "the off-site restore ended with {unverified_n} group(s) whose deletions are unverified: {}",
            report.unverified.join("; ")
        );
    } else if failed_n > 0 {
        crate::event!(
            log::Level::Error,
            "offsite_error",
            "the off-site restore put back {done} of {total} objects; {failed_n} failed (each logged)"
        );
    } else if short == 0 {
        super::status::status_event(
            azlin_proto::events::EventKind::OffsiteRepair,
            format!("the off-site restore put back {done} objects ({bytes} bytes) from the copy; {kept} keys had a version already and kept it"),
        );
    }
    Ok(report)
}

/// What a restore did with one key.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Restored {
    /// The copy's version is current now.
    Written,
    /// The key has a version already (a client wrote it while the restore ran, or a restore run
    /// before put it back): it stays, the copy's older one is not written over it. Or the registry
    /// knows more than the copy: the file was erased, or its account was.
    Newer,
}

/// Marks a restore as starting in `state` unless one runs (R15): checked and set under one lock,
/// so of two requests at once exactly one claims it. Whether this one did.
pub fn claim_restore(state: &std::sync::Mutex<RestoreState>) -> bool {
    let mut st = state.lock().unwrap_or_else(|p| p.into_inner());
    if st.running() {
        return false;
    }
    *st = RestoreState::Starting;
    true
}

/// Starts the restore unless one runs (`POST /admin/offsite/restore`). Its state says running
/// before it is spawned, set under the lock that checked it, so two requests at once never both
/// start one.
pub fn start_restore(node: &Arc<Node>) -> bool {
    if !claim_restore(&node.offsite.restore) {
        return false;
    }
    // kept at once: a restart from here on ends it with an error instead of forgetting it
    node.offsite.set_restore(RestoreState::Starting);
    let n = node.clone();
    tokio::spawn(async move {
        if let Err(error) = restore(n.clone()).await {
            crate::event!(log::Level::Error, "offsite_error", "restore: {error}");
            // a restore that stopped is Failed, never "done" (ARCH27 K5-12: the backup drill and
            // the R44 check read a done state without its error as a whole restore)
            n.offsite.set_restore(RestoreState::Failed { error });
        }
    });
    true
}

/// Milliseconds since `t`.
fn ms_since(t: std::time::Instant) -> u64 {
    u64::try_from(t.elapsed().as_millis()).unwrap_or(u64::MAX)
}

/// Where a restore writes its keys: this server ([`Node`], through its write path and Raft), or
/// a test's in-memory metadata. The steps only: what a restore does with them, the checks and
/// the commit, is [`restore_write`], the same for both.
pub(crate) trait RestoreTarget: Send + Sync {
    /// Whether `bucket`/`key` has any version here, live or deleted.
    fn has_version(
        &self,
        bucket: &str,
        key: &str,
    ) -> impl std::future::Future<Output = Result<bool, String>> + Send;
    /// Whether every node of the group reads protocol 6: the commit then goes as a
    /// [`RaftRequest::PutIfAbsent`].
    fn absent_only(&self) -> impl std::future::Future<Output = bool> + Send;
    /// The share the restored `s` is charged to (n34); none: the bucket owner's.
    fn charge(&self, s: &Sidecar) -> impl std::future::Future<Output = Option<String>> + Send;
    /// Writes `body` (the copy's bytes of `s`) declaring `declared` bytes and taking at most
    /// `max_size`, under `quota`, ready for its commit.
    fn write_body(
        &self,
        s: &Sidecar,
        declared: u64,
        max_size: ByteSize,
        quota: QuotaCheck,
        body: BodyStream,
    ) -> impl std::future::Future<Output = Result<BodyWritten, String>> + Send;
    /// Writes and commits `body` as `s` in parts of their own entries (an object over one
    /// Commit entry, [`super::placed::write_in_parts`]): the completion's answer.
    fn write_in_parts(
        &self,
        s: &Sidecar,
        share: Option<&str>,
        quota: QuotaCheck,
        body: BodyStream,
        absent_only: bool,
    ) -> impl std::future::Future<Output = Result<RaftResponse, String>> + Send;
    /// Whether this server leads the group. Only then its writes count as those of a restore.
    fn leads(&self) -> impl std::future::Future<Output = bool> + Send;
    /// Reads rows of the registry, all from one moment.
    fn look<R: Send + 'static>(
        &self,
        rows: impl FnOnce(&dyn RegistryRead) -> Result<R, StoreError> + Send + 'static,
    ) -> impl std::future::Future<Output = Result<R, String>> + Send;
    /// Gives up a written body whose commit never happened.
    fn abort(&self, written: &BodyWritten) -> impl std::future::Future<Output = ()> + Send;
    /// Proposes `req` through Raft: its answer.
    fn propose(
        &self,
        req: RaftRequest,
    ) -> impl std::future::Future<Output = Result<RaftResponse, String>> + Send;
}

/// Writes one key back from the copy, only where the key has no version here at all, live or
/// deleted: the endpoint may serve while the restore runs, and a client's newer write must stay;
/// a key a client deleted after a restore put it back (or while this one runs) is newer than the
/// copy and stays deleted, so a second restore never brings deleted keys back. A run that
/// stopped half way goes on where it was, as the keys it wrote are passed over.
async fn restore_one<T: RestoreTarget>(
    t: &T,
    dav: &DavClient,
    s: &Sidecar,
) -> Result<Restored, String> {
    if t.has_version(&s.bucket, &s.key).await? {
        return Ok(Restored::Newer);
    }
    let path = object_path(&s.bucket, &s.key, s.version);
    let body = dav
        .get_stream(&path, s.size)
        .await
        .map_err(dav_err)?
        .ok_or_else(|| format!("{path} is not in the copy"))?;
    // the chunks' hashes check what the ETag cannot (a multipart one, R42); a sidecar from
    // before them has only the ETag
    let body = if s.chunks.is_empty() {
        body
    } else {
        checked_body(body, s.chunks.clone(), path.clone())
    };
    restore_write(t, s, &path, body).await
}

/// Writes `body` (the copy's bytes of `s`, from `path`) as the key's version, only where the key
/// has no version then: the normal write path, the commit through Raft.
///
/// The version check runs on the target's state machine before the download ([`restore_one`])
/// and again just before the commit is proposed. Once every node of the group reads protocol 6
/// the commit goes as a [`RaftRequest::PutIfAbsent`], which checks it again in its own apply, in
/// log order: a client's delete committed between the last check and the commit (or not applied
/// yet here, on a follower) no longer lets the deleted key come back (ST-34). Before that, the
/// commit's If-None-Match: * (live versions only) leaves that window open.
pub(crate) async fn restore_write<T: RestoreTarget>(
    t: &T,
    s: &Sidecar,
    path: &str,
    body: BodyStream,
) -> Result<Restored, String> {
    let absent_only = t.absent_only().await;
    let of_a_space = what_lies_at(&s.bucket, &s.key).is_some();
    if of_a_space && !absent_only {
        // The older entry does not ask whether the file was erased since.
        return Err(format!(
            "{path}: not every server of the group has said that it reads protocol 6; run the restore again later"
        ));
    }
    // The operator's restore brings back what the drive held, whatever its quota is now. Only the leader may write that (K12-1).
    let quota = QuotaCheck::Exempt(ExemptReason::OffsiteRestore);
    if s.size.get() > super::placed::ONE_ENTRY_BYTES.get() {
        if of_a_space {
            // It would lose the mark that says which bytes it has. No device can send one that large.
            return Err(format!(
                "{path}: {} bytes are more than an object of a space can have",
                s.size.get()
            ));
        }
        // more chunks than one Commit entry carries: written and committed in parts, as a
        // multipart upload is (the object gets the multipart ETag of these parts). Its
        // version check is the one before the download.
        let share = t.charge(s).await;
        let r = t
            .write_in_parts(s, share.as_deref(), quota, body, absent_only)
            .await
            .map_err(|e| format!("{path}: {e}"))?;
        return match r {
            RaftResponse::Written { .. } => Ok(Restored::Written),
            RaftResponse::PreconditionFailed => Ok(Restored::Newer),
            other => Err(format!("{path}: commit: {other:?}")),
        };
    }
    // the session sized by the object's own length: an empty one too (TESTREVIEW27 report 5)
    let (declared, max_size) = restore_sizes(s);
    let written = t.write_body(s, declared, max_size, quota, body).await?;
    if written.size != s.size || (written.md5 != s.etag && !s.etag.contains('-')) {
        t.abort(&written).await;
        return Err(format!(
            "{path}: {} bytes with MD5 {} back, the copy says {} and {}",
            written.size.get(),
            written.md5,
            s.size.get(),
            s.etag
        ));
    }
    // a client may have written or deleted the key while the bytes came: checked again
    // right before the commit, so the window left is the commit's own (ST-34)
    match t.has_version(&s.bucket, &s.key).await {
        Ok(false) => {}
        Ok(true) => {
            t.abort(&written).await;
            return Ok(Restored::Newer);
        }
        Err(e) => {
            t.abort(&written).await;
            return Err(e);
        }
    }
    let meta = ObjectMeta {
        version: 0,
        size: written.size,
        // a multipart object keeps its ETag
        etag: s.etag.clone(),
        content_type: s.content_type.clone(),
        user_meta: s.user_meta.clone(),
        created_at: now(),
        chunks: written.chunks.clone(),
        cache_control: s.cache_control.clone(),
        content_disposition: s.content_disposition.clone(),
        content_encoding: s.content_encoding.clone(),
        // The entry writes the object, and hides it again when it was deleted (`restore::file`).
        deleted_at: s.deleted_at,
    };
    let share = t.charge(s).await;
    let commit = super::s3::charged(
        share.as_deref(),
        written.put_request(s.bucket.clone(), s.key.clone(), meta, None, true),
    );
    let commit = restore_commit(commit, absent_only);
    match t.propose(commit).await {
        Ok(RaftResponse::Written { .. }) => Ok(Restored::Written),
        // the commit closed the upload session: its chunks go as garbage
        Ok(RaftResponse::PreconditionFailed) => Ok(Restored::Newer),
        Ok(other) => Err(format!("commit: {other:?}")),
        Err(e) => {
            t.abort(&written).await;
            Err(e)
        }
    }
}

/// The restore writes on this server (on the `Arc` the restore holds): its write path, its
/// Raft, its state machine.
impl RestoreTarget for Arc<Node> {
    async fn has_version(&self, bucket: &str, key: &str) -> Result<bool, String> {
        let (b, k) = (bucket.to_string(), key.to_string());
        self.sm
            .read(move |db| db.object(&b, &k, true))
            .await
            .map(|v| v.is_some())
            .map_err(|e| e.to_string())
    }

    async fn absent_only(&self) -> bool {
        self.raft.speaks(azlin_proto::raft::PAGED_PROTOCOL).await
    }

    async fn charge(&self, s: &Sidecar) -> Option<String> {
        restore_charge(self, s).await
    }

    async fn write_body(
        &self,
        s: &Sidecar,
        declared: u64,
        max_size: ByteSize,
        quota: QuotaCheck,
        body: BodyStream,
    ) -> Result<BodyWritten, String> {
        super::placed::write_body(
            self,
            &s.bucket,
            None,
            Some(declared),
            quota,
            body,
            max_size,
            None,
        )
        .await
        .map_err(|e| e.to_string())
    }

    async fn write_in_parts(
        &self,
        s: &Sidecar,
        share: Option<&str>,
        quota: QuotaCheck,
        body: BodyStream,
        absent_only: bool,
    ) -> Result<RaftResponse, String> {
        let mut body = body;
        super::placed::write_in_parts(
            self,
            share,
            &s.bucket,
            &s.key,
            s.size,
            s.content_type.clone(),
            s.user_meta.clone(),
            quota,
            &mut body,
            true,
            absent_only,
        )
        .await
        .map_err(|e| e.to_string())
    }

    async fn leads(&self) -> bool {
        self.raft.is_leader().await
    }

    async fn look<R: Send + 'static>(
        &self,
        rows: impl FnOnce(&dyn RegistryRead) -> Result<R, StoreError> + Send + 'static,
    ) -> Result<R, String> {
        let read = Leads::look(self.as_ref(), rows).await;
        read.map_err(|why| why.to_string())
    }

    async fn abort(&self, written: &BodyWritten) {
        written.abort(self).await
    }

    async fn propose(&self, req: RaftRequest) -> Result<RaftResponse, String> {
        Node::propose(self, req).await.map_err(|e| e.to_string())
    }
}

/// What a restore's write of `s` declares and the most it takes (the session's size): exactly the
/// object's length, so an empty object opens a session of one chunk id, not one sized for the
/// largest object (which the leader refuses as over one entry, TESTREVIEW27 report 5).
pub(crate) fn restore_sizes(s: &Sidecar) -> (u64, ByteSize) {
    (s.size.get(), s.size)
}

/// A restore's commit of one key as the node proposes it: once every node of the group reads
/// protocol 6 (`absent_only`) a [`RaftRequest::PutIfAbsent`], which checks in its own apply that
/// the key has no version at all, deleted ones included (ST-34); the commit as it is before.
pub(crate) fn restore_commit(commit: RaftRequest, absent_only: bool) -> RaftRequest {
    if absent_only {
        RaftRequest::PutIfAbsent {
            inner: Box::new(commit),
        }
    } else {
        commit
    }
}

/// The share a restored version is charged to (n34): the share that wrote it, while that share's
/// grant is live and writable and the version fits in its cap; else none, and it is the bucket
/// owner's, as the bytes of a share that is no longer live are. A restore must bring every
/// object back, so it never lets a cap refuse one.
async fn restore_charge(node: &Node, s: &Sidecar) -> Option<String> {
    let share = s.writer.as_deref()?;
    let st = node.control.get();
    let grant = st.share_grant(share).filter(|g| g.writable())?;
    // unread: the owner's, as for a share that is no longer live; the restore brings it back
    let (b, sh) = (s.bucket.clone(), share.to_string());
    let held = match node.sm.read(move |db| db.share_held(&b, &sh)).await {
        Read::Found(h) => h,
        Read::Absent | Read::Failed(_) => return None,
    };
    let cap = grant.cap_bytes.get();
    (held.saturating_add(s.size.get()) <= cap).then(|| share.to_string())
}

#[cfg(test)]
#[path = "offsite_tests.rs"]
pub(super) mod tests;

#[cfg(test)]
#[path = "review27/offsite.rs"]
mod review27;

#[path = "offsite_audit.rs"]
pub mod audit;

#[path = "offsite_seal.rs"]
pub mod seal;

/// Whether the copy holds the newest version of `bucket`/`key`: one byte of its file is asked
/// for, in this server's group directory (versions number within a group). `path` is the file
/// under the target's base URL. `POST /admin/offsite/locate`; `present` is null when this node
/// has no `[offsite]` url or the target did not answer (then `detail` says so).
pub async fn locate_object(
    node: &Node,
    bucket: &str,
    key: &str,
) -> Result<azlin_proto::admin_doc::OffsiteLocate, String> {
    let (b, k) = (bucket.to_string(), key.to_string());
    let meta = node
        .sm
        .read(move |db| db.object(&b, &k, true))
        .await
        .map_err(|e| e.to_string())?
        .ok_or("no such object")?;
    let Some(root) = client(node) else {
        return Ok(azlin_proto::admin_doc::OffsiteLocate {
            target: None,
            version: meta.version,
            path: None,
            present: None,
            detail: "this node has no [offsite] url".into(),
        });
    };
    let path = object_path(bucket, key, meta.version);
    // a server of this release copies into its group's directory, never into the root
    let (dir, present, detail) = match copy_groups(&root).await {
        // unread (K5-5): not looked for, never looked for in the root's numbering
        Ok(groups) => match Source::group_id(node).await.map(Some).absent_is(None) {
            Ok(id) => {
                let dir = dir_for(&groups, id.as_deref()).dir;
                match root
                    .at(&dir)
                    .get(&path, Some((0, 0)), ByteSize::new(1))
                    .await
                {
                    Ok(Some(_)) => (dir, Some(true), String::new()),
                    Ok(None) => (dir, Some(false), String::new()),
                    Err(e) => (dir, None, e.to_string()),
                }
            }
            Err(e) => (
                String::new(),
                None,
                format!("the metadata group's id does not read: {e}"),
            ),
        },
        Err(e) => (String::new(), None, e),
    };
    Ok(azlin_proto::admin_doc::OffsiteLocate {
        target: Some(root.target().to_string()),
        version: meta.version,
        path: Some(format!("{dir}{path}")),
        present,
        detail,
    })
}
