//! The write-ahead log of the metadata repository in the bucket: walgit's
//! protocol, blocking, every object sealed.
//!
//! # Objects
//!
//! - **Manifest** (`.azlin/meta/manifest`): the head sequence number, the latest
//!   checkpoint, the log entries after it, the live packs, the objects waiting to be
//!   deleted, and a revision counter. Replaced only by a compare-and-swap on its version:
//!   the one place where devices agree.
//! - **Log entry** (`log/<seq>-<attempt>`): one per publish, immutable: the pack it added
//!   and the ref updates (Push), or the packs a compaction replaced (Compact). The random
//!   attempt id keeps two devices' attempts at the same `seq` apart, so a loser can
//!   remove its own entry and nothing else.
//! - **Pack** (`wal/<name>.pack` + `.idx`, see [`super::pack`]): immutable.
//! - **Checkpoint** (`checkpoints/<seq>-<attempt>`): the refs and the live packs at
//!   `seq`. A device that is behind it starts from it and replays the log after it.
//! - **Lease** (`leases/<purpose>`): who may compact and collect garbage, until when.
//!
//! # Publishing
//!
//! 1. Poll: a conditional GET of the manifest; read the new log entries.
//! 2. The caller builds the publish from the fresh state (and merges there).
//! 3. Write the pack (create-only; an existing one of the same name holds the same
//!    objects), then the log entry `head + 1` (create-only).
//! 4. Swap the manifest from the version polled in 1. Lost (412): remove the own log
//!    entry, poll again, rebuild, retry. Any other error is ambiguous (the swap may have
//!    landed): a fresh read decides by whether the manifest lists the own entry.
//!
//! A pack left behind by a lost swap is not removed by the attempt that lost: its name could be
//! another device's (the same objects), and a later attempt usually needs its objects again. What
//! a store leaves in the bucket (a refused or unanswered publish's entry, pack and index, a lost
//! race's pack) it writes down in a journal that survives a restart ([`MetaStore::keep_leftovers`]),
//! and removes itself once it is old and no manifest names it ([`MetaStore::publish_with`] looks at
//! it at its first publish and then once per two days, never per attempt). Anything else no
//! manifest names is for the sweep over the listing (maintenance only).
//!
//! # Sealing
//!
//! Every object is sealed by the [`Sealer`] with its own key in the bucket as the
//! context: the bucket cannot answer one object with another. It can answer with an
//! older manifest; the revision counter catches that against what this device has
//! seen, and the names of the log entries catch a manifest that went on from an older one
//! ([`MetaError::Rollback`]).

use std::collections::{BTreeMap, HashSet};

use serde::{de::DeserializeOwned, Deserialize, Serialize};

use super::{
    bucket::{Bucket, Fetched, Version},
    keys,
    objects::{ObjectId, Objects},
    pack::{PackIndex, PackWriter, SealedPack},
    MetaError, SealError, Sealer,
};
use crate::time::Stopwatch;

/// The manifest format this code writes and reads.
pub const FORMAT: u32 = 1;

/// The git object format of every repository this code writes.
pub const OBJECT_FORMAT: &str = "sha256";

/// Publish attempts before [`MetaError::Contended`].
pub const DEFAULT_ATTEMPTS: u32 = 16;

/// The name of the lease for compaction and garbage collection.
pub const MAINTENANCE: &str = "maintenance";

/// The longest a lease is believed (seconds).
const LEASE_LONGEST: u64 = 86_400;

/// How long a signed request of a client can still land at the node, in seconds: the node refuses a
/// request whose signing time (`x-amz-date`) is farther than this from ITS clock, either way - the
/// front's `MAX_SKEW_SECS` (azul-apps `iso/crates/azinit/src/s3d/s3/mod.rs`, SigV4's 15 minutes),
/// which [`crate::s3::MAX_CLOCK_SKEW_SECS`] is the client's copy of. A manifest swap that the
/// transport sent again and that waits somewhere on its way (a proxy, a queue of the node) therefore
/// lands within this span of the moment it was signed, or never. THE PREMISE the removal of a
/// leftover rests on ([`MetaStore::clear_leftovers`], X-DELTA-SYNC9-4): a swap that did not land is
/// no longer on its way once a number of these windows have passed - and until then it may still
/// land and name the log entry and the pack the refused try left.
pub(crate) const REQUEST_WINDOW_SECS: u64 = crate::s3::MAX_CLOCK_SKEW_SECS;

/// How many request windows a leftover must have outlived before its store removes it: 192, which is
/// two days - the time the orphan sweep waits before it retires an object and again before it deletes
/// it ([`Maintenance::default`]), and nearly two hundred times the longest a request can wait. A test ties
/// the product to the window (`x_delta_sync9_4_*`).
pub(crate) const LEFTOVER_WINDOWS: u64 = 192;

/// How old a leftover must be before it is removed (seconds): [`LEFTOVER_WINDOWS`] request windows. Judged by
/// the monotonic clock for a key this process wrote down, by the bucket's own dates for a key an earlier run's
/// journal brought; never by the clock of this computer.
pub(crate) const LEFTOVER_MIN_AGE_SECS: u64 = LEFTOVER_WINDOWS * REQUEST_WINDOW_SECS;

/// How often a store looks at its leftovers again, by the monotonic clock (seconds): at its first publish
/// and then once per two days - never per commit attempt (X-DELTA-SYNC9-3).
pub(crate) const LEFTOVER_EVERY_SECS: u64 = 2 * 86_400;

/// How soon a store looks again after a look that could not date what it had brought from an earlier run
/// (the bucket does not say, or could not be asked): an hour.
const LEFTOVER_RETRY_SECS: u64 = 3_600;

/// The most keys one look at the leftovers examines (each costs at most a HEAD and a delete): a longer
/// list is worked through by the next publishes, one look each.
const LEFTOVER_LOOKS: usize = 48;

/// The context the journal of leftovers is sealed with (a file of the device, never an object of the
/// bucket).
const LEFTOVERS_CONTEXT: &str =
    "azul-storage meta: the objects a device's refused publishes left behind";

/// A pack the repository holds.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PackRef {
    /// The keyed-hash name: the objects are `wal/<name>.pack` and `.idx`.
    pub name: String,
    pub objects: u32,
    pub pack_size: u64,
    pub idx_size: u64,
    /// The log entry that added it.
    pub seq: u64,
}

/// Where one log entry is.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LogRef {
    pub seq: u64,
    pub key: String,
}

/// Where the latest checkpoint is.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CheckpointRef {
    pub seq: u64,
    pub key: String,
    /// Seconds since 1970.
    pub created_at: u64,
}

/// An object no longer referenced, deleted by garbage collection once it has
/// been retired long enough for every reader to be done with it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Retired {
    pub key: String,
    /// Seconds since 1970.
    pub at: u64,
}

/// The manifest: the repository's current state, in one small object.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Manifest {
    pub format: u32,
    pub object_format: String,
    /// The last log entry's sequence number (0: nothing published yet).
    pub head_seq: u64,
    /// Counts the manifest's successful writes; never goes back.
    pub revision: u64,
    #[serde(default)]
    pub checkpoint: Option<CheckpointRef>,
    /// The log entries after the checkpoint, ascending and without a gap, up to `head_seq`.
    #[serde(default)]
    pub log: Vec<LogRef>,
    /// The live packs: everything a device needs.
    #[serde(default)]
    pub packs: Vec<PackRef>,
    #[serde(default)]
    pub retired: Vec<Retired>,
    /// The device that wrote this revision.
    pub writer: String,
    /// Seconds since 1970.
    pub updated_at: u64,
}

/// What a log entry did.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum EntryKind {
    /// Added a pack (or none) and moved refs.
    Push,
    /// Replaced packs by one with the same objects; refs unchanged.
    Compact,
}

/// One ref update of a publish. `None` = the ref is absent.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RefUpdate {
    /// `refs/heads/main`.
    pub name: String,
    pub old: Option<String>,
    pub new: Option<String>,
}

/// One entry of the log.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LogEntry {
    pub seq: u64,
    pub kind: EntryKind,
    #[serde(default)]
    pub pack: Option<PackRef>,
    #[serde(default)]
    pub updates: Vec<RefUpdate>,
    /// Compact: the names of the packs it replaced.
    #[serde(default)]
    pub supersedes: Vec<String>,
    pub writer: String,
    /// Seconds since 1970.
    pub created_at: u64,
    #[serde(default)]
    pub message: String,
}

/// The longest a run of deletes goes on without a look at the drive (seconds): a computer that slept in the
/// middle of one looks again before it deletes the rest. The drive may have been put back to an older state
/// meanwhile, which names again what was garbage before.
const LOOK_EVERY: u64 = 60;

/// When the drive was last looked at, by both of this device's clocks: the one that counts on while a
/// computer runs, and the one that a night's sleep moves.
pub(super) struct Looked {
    watch: crate::time::Stopwatch,
    clock: u64,
}

impl Looked {
    pub(super) fn now(clock: u64) -> Looked {
        Looked {
            watch: crate::time::Stopwatch::start(),
            clock,
        }
    }

    pub(super) fn is_old(&self, clock: u64) -> bool {
        self.watch.secs() > LOOK_EVERY || clock.abs_diff(self.clock) > LOOK_EVERY
    }
}

/// The refs and the live packs at `seq`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Checkpoint {
    pub seq: u64,
    pub refs: BTreeMap<String, String>,
    pub packs: Vec<PackRef>,
    pub writer: String,
    pub created_at: u64,
}

/// Who holds a lease, and until when.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Lease {
    pub holder: String,
    pub purpose: String,
    /// Seconds since 1970; 0 = released.
    pub expires_at: u64,
}

/// A lease this device holds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LeaseGuard {
    key: String,
    version: Option<Version>,
    pub purpose: String,
    pub expires_at: u64,
}

/// The repository as a device knows it: the refs after `head_seq`, and the live packs.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RepoState {
    pub head_seq: u64,
    pub revision: u64,
    pub refs: BTreeMap<String, String>,
    pub packs: Vec<PackRef>,
}

/// What a device keeps of its store between runs ([`MetaStore::snapshot`],
/// [`MetaStore::resume`]): the manifest it last saw and its version (so the
/// next poll is a conditional read), the state, and the highest revision seen
/// (so an older manifest is refused after a restart too).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoreSnapshot {
    #[serde(default)]
    pub manifest: Option<Manifest>,
    #[serde(default)]
    pub version: Option<Version>,
    pub state: RepoState,
    pub seen_revision: u64,
}

/// How a device came to the state of the index that it has.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Came {
    /// It read every change since the state before.
    ByTheLog,
    /// The index went on with a checkpoint, and the changes before it are in no log any more. Whether the head goes on
    /// from the one of this device is not known yet.
    PastACheckpoint,
}

/// What a poll found.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SyncReport {
    /// Whether the manifest changed.
    pub changed: bool,
    /// Whether the state was rebuilt from a checkpoint (the device was behind it).
    pub from_checkpoint: bool,
    /// The log entries applied, in order.
    pub entries: Vec<LogEntry>,
}

/// What a device wants to publish, built from the fresh [`RepoState`].
#[derive(Debug, Clone, Default)]
pub struct Publish {
    /// The new objects; `None` or empty for a ref-only change.
    pub pack: Option<PackWriter>,
    pub updates: Vec<RefUpdate>,
    pub message: String,
}

/// A publish that landed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Published {
    pub seq: u64,
    pub pack: Option<PackRef>,
    /// Attempts it took (1 = no other device came first).
    pub attempts: u32,
}

/// What a compaction did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Compacted {
    pub seq: u64,
    pub pack: PackRef,
    pub replaced: Vec<String>,
}

/// The most bytes of packs one compaction folds into one new pack (the sum of the packs it
/// replaces): three quarters of the largest index object a frozen drive takes in one PUT
/// ([`azlin_contract::INDEX_OBJECT_MAX`], 64 MiB), so that the compacted pack is an object the
/// drive's node still takes when the drive is unpaid, and a compaction never holds more than this
/// in memory (AZ-M5).
pub const COMPACT_PACK_MAX: u64 = azlin_contract::INDEX_OBJECT_MAX / 4 * 3;

/// When a maintenance round ([`MetaStore::maintain`]) does what.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Maintenance {
    /// How long the round may hold the lease (seconds). The round extends it before the steps
    /// that need it, so a long round keeps it.
    pub lease_secs: u64,
    /// Fold the live packs from this many on.
    pub compact_at_packs: usize,
    /// The most bytes of packs a compaction folds into one pack ([`COMPACT_PACK_MAX`]): a drive
    /// whose index is bigger keeps several packs, none bigger than this.
    pub compact_max_bytes: u64,
    /// Write a checkpoint from this many log entries after the last one on.
    pub checkpoint_at_entries: usize,
    /// How old an object no manifest names must be before the sweep retires it (seconds).
    pub orphan_age: u64,
    /// How long a retired object waits before it is deleted (seconds).
    pub grace: u64,
}

impl Default for Maintenance {
    /// Ten minutes of lease; 16 packs of at most [`COMPACT_PACK_MAX`] folded; 64 log entries; a
    /// day for orphans and for the grace.
    fn default() -> Self {
        Maintenance {
            lease_secs: 600,
            compact_at_packs: 16,
            compact_max_bytes: COMPACT_PACK_MAX,
            checkpoint_at_entries: 64,
            orphan_age: 86_400,
            grace: 86_400,
        }
    }
}

/// What a maintenance round did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Maintained {
    /// The objects no manifest named, retired.
    pub swept: usize,
    pub compacted: bool,
    pub checkpointed: bool,
    /// The retired objects deleted.
    pub collected: usize,
}

/// Whether the steps of a maintenance round that are left are worth trying after a step failed
/// with `e`: the storage did not answer, or another device was quicker. A lease that was lost, a
/// repository that does not open or read right, or one that went back in time end the round.
fn round_goes_on(e: &MetaError) -> bool {
    matches!(
        e,
        MetaError::Drive(_)
            | MetaError::Raced { .. }
            | MetaError::Conflict { .. }
            | MetaError::OutcomeUnknown { .. }
            | MetaError::Contended { .. }
    )
}

fn sealed_error(key: &str, e: &SealError) -> MetaError {
    MetaError::Sealed {
        key: key.to_string(),
        reason: e.reason.clone(),
        other_key: e.other_key,
    }
}

fn corrupt(key: &str, reason: impl Into<String>) -> MetaError {
    MetaError::Corrupt {
        key: key.to_string(),
        reason: reason.into(),
    }
}

/// `value` as JSON, sealed by `sealer` with the bucket key `key` as context.
pub(crate) fn seal_json<T: Serialize, S: Sealer + ?Sized>(
    sealer: &S,
    key: &str,
    value: &T,
) -> Result<Vec<u8>, MetaError> {
    let plain = serde_json::to_vec(value).map_err(|e| corrupt(key, e.to_string()))?;
    sealer
        .seal(key.as_bytes(), &plain)
        .map_err(|e| sealed_error(key, &e))
}

/// The JSON value `sealed` holds, opened by `sealer` with the bucket key `key`.
pub(super) fn open_json<T: DeserializeOwned, S: Sealer + ?Sized>(
    sealer: &S,
    key: &str,
    sealed: &[u8],
) -> Result<T, MetaError> {
    let plain = sealer
        .open(key.as_bytes(), sealed)
        .map_err(|e| sealed_error(key, &e))?;
    serde_json::from_slice(&plain).map_err(|e| corrupt(key, e.to_string()))
}

#[cfg(test)]
thread_local! {
    /// A test's narrower writer cap ([`narrow_writable_max`]), for this thread only: no switch of
    /// a shipped build, so nothing outside `cfg(test)` can lower what the writer takes.
    static NARROWED_MAX: std::cell::Cell<Option<u64>> = const { std::cell::Cell::new(None) };
}

/// The most bytes a pack or an index object may weigh when the writer puts it: what every reader
/// takes ([`crate::limits::named::INDEX_OBJECT`]). A test narrows it ([`narrow_writable_max`]), so
/// that a drive of a few hundred files stands for one of 600,000 (X-DELTA-KEYS2-2).
pub(crate) fn writable_max() -> u64 {
    #[cfg(test)]
    {
        if let Some(max) = NARROWED_MAX.with(std::cell::Cell::get) {
            return max;
        }
    }
    crate::limits::named::INDEX_OBJECT.max
}

/// What [`narrow_writable_max`] gives back when it drops.
#[cfg(test)]
#[cfg_attr(not(feature = "encryption"), allow(dead_code))]
pub(crate) struct Narrowed(Option<u64>);

#[cfg(test)]
impl Drop for Narrowed {
    fn drop(&mut self) {
        NARROWED_MAX.with(|cap| cap.set(self.0));
    }
}

/// A test: the writer's cap is `max` bytes on this thread until the guard drops.
#[cfg(test)]
#[cfg_attr(not(feature = "encryption"), allow(dead_code))]
pub(crate) fn narrow_writable_max(max: u64) -> Narrowed {
    Narrowed(NARROWED_MAX.with(|cap| cap.replace(Some(max))))
}

/// What one file of the index adds to the pack that writes it again, at the most (bytes): its
/// pointer (370-476), its entry in its folder's tree (60) and its record in the pack's index (5),
/// rounded up. The one figure a batch of entries is sized by (the commit of X-DELTA-AZDRIVE-KEYS-13
/// counted a drive of some 600,000 files by it). A change of any file of a folder writes the whole
/// tree of the folder again - of its shard, for a folder in shards ([`super::shard`]) - so a batch
/// is sized to a quarter of what a pack may weigh and the rest is left for the trees.
#[cfg(feature = "encryption")]
pub(crate) const ENTRY_PACK_BYTES: u64 = 540;

/// Whether a sealed pack of `pack` bytes with an index of `idx` bytes is one a reader takes: neither
/// is more than an index object may weigh ([`crate::limits::named::INDEX_OBJECT`]).
pub(crate) fn check_writable(pack: usize, idx: usize) -> Result<(), MetaError> {
    let limit = crate::limits::named::INDEX_OBJECT;
    let max = writable_max();
    for (what, len) in [("pack", pack), ("index", idx)] {
        if len as u64 > max {
            return Err(MetaError::Unsupported(format!(
                "a {what} of the drive index of {len} bytes is more than {} may be ({max} bytes): the \
                 change names too many files at once",
                limit.name
            )));
        }
    }
    Ok(())
}

/// Writes a sealed pack and its index (create-only; one of the same name holds
/// the same objects) and says what a manifest holds of it. A pack or an index that is more than
/// an index object may weigh ([`crate::limits::named::INDEX_OBJECT`]) is not written: no reader
/// would take it (the check of the read side refuses it), so a drive that stored it would not
/// open - the write fails instead, and says why.
fn put_sealed_pack<B: Bucket + ?Sized>(
    bucket: &B,
    sealed: SealedPack,
    seq: u64,
) -> Result<PackRef, MetaError> {
    check_writable(sealed.pack.len(), sealed.idx.len())?;
    for (key, bytes) in [
        (keys::pack(&sealed.name), &sealed.pack),
        (keys::idx(&sealed.name), &sealed.idx),
    ] {
        match bucket.create(&key, bytes) {
            Ok(_) | Err(MetaError::Conflict { .. }) => {}
            Err(e) => return Err(e),
        }
    }
    Ok(PackRef {
        name: sealed.name,
        objects: sealed.objects,
        pack_size: sealed.pack.len() as u64,
        idx_size: sealed.idx.len() as u64,
        seq,
    })
}

/// Waits a little before the next attempt after a 409 (another conditional
/// write of the object was in progress): 1 to 2^attempt ms, at most ~64 ms,
/// at random, so racing devices do not meet again.
pub(super) fn back_off(attempt: u32) {
    let ceiling = 1u64 << attempt.min(6);
    let millis = 1 + crate::ids::random_seed() % ceiling;
    std::thread::sleep(std::time::Duration::from_millis(millis));
}

/// 128 random bits as 32 hex digits: an attempt id.
pub(super) fn attempt_id() -> String {
    format!(
        "{:016x}{:016x}",
        crate::ids::random_seed(),
        crate::ids::random_seed()
    )
}

/// Reads a repository's packs (also while a publish is being built).
pub struct Packs<'a, B: Bucket, S: Sealer> {
    bucket: &'a B,
    sealer: &'a S,
}

impl<'a, B: Bucket, S: Sealer> Packs<'a, B, S> {
    /// The packs in `bucket` that are sealed with `sealer`.
    pub(super) fn new(bucket: &'a B, sealer: &'a S) -> Self {
        Packs { bucket, sealer }
    }

    /// Opens the index of `pack`.
    pub fn index(&self, pack: &PackRef) -> Result<PackIndex, MetaError> {
        PackIndex::open(self.sealer, &pack.name, &self.idx_bytes(pack)?)
    }

    /// Reads every object of `pack` into `objects`, each checked against its
    /// id; the ids the pack holds.
    pub fn fetch(&self, pack: &PackRef, objects: &mut Objects) -> Result<Vec<ObjectId>, MetaError> {
        let (idx, bytes) = self.download(pack)?;
        load_pack(self.sealer, &pack.name, &idx, &bytes, objects)
    }

    /// The sealed `.idx` and `.pack` of `pack`, as the bucket holds them (a
    /// device's cache keeps them so, encrypted).
    pub fn download(&self, pack: &PackRef) -> Result<(Vec<u8>, Vec<u8>), MetaError> {
        Ok((self.idx_bytes(pack)?, self.pack_bytes(pack)?))
    }

    /// The sealed `.idx` of `pack`.
    pub fn idx_bytes(&self, pack: &PackRef) -> Result<Vec<u8>, MetaError> {
        self.object(&keys::idx(&pack.name))
    }

    /// The sealed `.pack` of `pack`.
    pub fn pack_bytes(&self, pack: &PackRef) -> Result<Vec<u8>, MetaError> {
        self.object(&keys::pack(&pack.name))
    }

    fn object(&self, key: &str) -> Result<Vec<u8>, MetaError> {
        self.bucket
            .read(key)?
            .map(|(bytes, _)| bytes)
            .ok_or_else(|| corrupt(key, "the manifest names it, but it is missing"))
    }

    /// The sealer that opens the packs.
    #[must_use]
    pub fn sealer(&self) -> &S {
        self.sealer
    }

    #[must_use]
    pub fn bucket(&self) -> &B {
        self.bucket
    }

    /// The sealed bytes of chunk `chunk` of `pack`: one ranged GET (C6).
    pub fn read_chunk(
        &self,
        pack: &PackRef,
        index: &PackIndex,
        chunk: u32,
    ) -> Result<Vec<u8>, MetaError> {
        let key = keys::pack(&pack.name);
        let range = index
            .chunk_range(chunk)
            .ok_or_else(|| corrupt(&key, "a chunk the pack does not have"))?;
        self.bucket.read_range(&key, range)
    }
}

/// Opens the sealed `idx` and reads every object of the sealed `pack` of the
/// pack called `name` into `objects`, each checked; the ids it holds.
pub fn load_pack(
    sealer: &dyn Sealer,
    name: &str,
    idx: &[u8],
    pack: &[u8],
    objects: &mut Objects,
) -> Result<Vec<ObjectId>, MetaError> {
    let index = PackIndex::open(sealer, name, idx)?;
    index.read_into(sealer, pack, objects)?;
    Ok(index.entries().iter().map(|e| e.id).collect())
}

/// The manifest as this device last read or wrote it.
struct Synced {
    manifest: Manifest,
    /// `None` when the bucket did not tell the version of what was written: the next
    /// poll reads the manifest whole.
    version: Option<Version>,
}

/// One device's handle on the repository in a bucket. Every call blocks.
pub struct MetaStore<B: Bucket, S: Sealer> {
    bucket: B,
    sealer: S,
    device: String,
    clock: Box<dyn Fn() -> u64 + Send + Sync>,
    attempts: u32,
    synced: Option<Synced>,
    state: RepoState,
    /// The highest manifest revision this device has seen.
    seen_revision: u64,
    /// The manifest that this device had when the index went on with a checkpoint past it. The log between the two is
    /// gone, so its names do not say whether the index goes on from the state of this device: the commits do, and
    /// [`super::repo::MetaRepo`] asks them before it takes the new head. It stays here until that is settled.
    before_jump: Option<Manifest>,
    /// The objects a publish of THIS store left in the bucket that no manifest named when it ended - the log
    /// entry and the pack (with its index) of an attempt whose swap was refused, got no answer or lost the
    /// race, and the pack of an attempt whose entry was refused ([`MetaStore::note_leftovers`]), oldest first:
    /// [`MetaStore::clear_leftovers`] removes them once they are old and still named by nothing
    /// (X-DELTA-SYNC7-4). Kept across a restart where a journal is attached ([`MetaStore::keep_leftovers`]);
    /// what falls out of the bound is the orphan sweep's.
    leftovers: Vec<Leftover>,
    /// Where the journal of the leftovers is written, each time it changes; `None`: in memory only.
    journal: Option<LeftoverSink>,
    /// When the leftovers are looked at again ([`MetaStore::clear_leftovers_if_due`]); `None`: not yet.
    clear_plan: Option<ClearPlan>,
}

/// The most keys of leftovers a store remembers: a drive that refuses for months does not grow the list without
/// end; what falls out of it is the orphan sweep's.
const LEFTOVERS_KEPT: usize = 4096;

#[cfg(test)]
thread_local! {
    /// A test's narrower bound ([`narrow_leftovers_kept`]), for this thread only: no switch of a shipped build.
    static NARROWED_KEPT: std::cell::Cell<Option<usize>> = const { std::cell::Cell::new(None) };
}

/// The most keys of leftovers a store remembers now ([`LEFTOVERS_KEPT`], or a test's narrower bound).
fn leftovers_kept() -> usize {
    #[cfg(test)]
    {
        if let Some(kept) = NARROWED_KEPT.with(std::cell::Cell::get) {
            return kept;
        }
    }
    LEFTOVERS_KEPT
}

/// What [`narrow_leftovers_kept`] gives back when it drops.
#[cfg(test)]
pub(crate) struct NarrowedKept(Option<usize>);

#[cfg(test)]
impl Drop for NarrowedKept {
    fn drop(&mut self) {
        NARROWED_KEPT.with(|kept| kept.set(self.0));
    }
}

/// A test: the journal keeps `kept` keys at the most on this thread until the guard drops, so that the bound is tried by
/// a few refused publishes and not by fourteen hundred.
#[cfg(test)]
pub(crate) fn narrow_leftovers_kept(kept: usize) -> NarrowedKept {
    NarrowedKept(NARROWED_KEPT.with(|cell| cell.replace(Some(kept))))
}

/// One key a publish of this store left in the bucket.
#[derive(Debug, Clone)]
struct Leftover {
    key: String,
    /// When THIS process wrote it down, by the monotonic clock: it never runs ahead of real time, so the age
    /// it measures is a lower bound. `None` for a key an earlier run's journal brought: its age is the
    /// bucket's to say.
    noted: Option<Stopwatch>,
}

/// Where a store's journal of leftovers goes: handed the sealed bytes of the whole list, best effort - a
/// journal that cannot be written only leaves its keys to the orphan sweep after a restart.
type LeftoverSink = Box<dyn Fn(&[u8]) + Send + Sync>;

/// When a store looks at its leftovers next: `wait_secs` of monotonic time after `since`.
#[derive(Debug, Clone, Copy)]
struct ClearPlan {
    since: Stopwatch,
    wait_secs: u64,
}

/// The journal of the leftovers as it is written (sealed): the keys, oldest first.
#[derive(Debug, Default, Serialize, Deserialize)]
struct LeftoverJournal {
    #[serde(default)]
    keys: Vec<String>,
}

/// What one look at a leftover found.
enum Age {
    /// Old enough, and nothing names it: it goes.
    Old,
    /// Not old enough: it stays, and so does every key after it (the list is in the order the keys were written).
    Young,
    /// The bucket does not hold it: off the list.
    Gone,
    /// Its age or presence could not be told: it stays.
    Unknown,
}

impl<B: Bucket, S: Sealer> MetaStore<B, S> {
    fn new(bucket: B, sealer: S, device: &str) -> Self {
        MetaStore {
            bucket,
            sealer,
            device: device.to_string(),
            clock: Box::new(crate::time::now_unix),
            attempts: DEFAULT_ATTEMPTS,
            synced: None,
            state: RepoState::default(),
            seen_revision: 0,
            before_jump: None,
            leftovers: Vec::new(),
            journal: None,
            clear_plan: None,
        }
    }

    /// Creates the repository in `bucket`; [`MetaError::RepositoryExists`] when
    /// there is one. `device` names this device in what it writes.
    pub fn create(bucket: B, sealer: S, device: &str) -> Result<Self, MetaError> {
        let mut store = MetaStore::new(bucket, sealer, device);
        store.init()?;
        Ok(store)
    }

    /// Writes the first manifest (create-only).
    fn init(&mut self) -> Result<(), MetaError> {
        let manifest = Manifest {
            format: FORMAT,
            object_format: OBJECT_FORMAT.to_string(),
            head_seq: 0,
            revision: 1,
            checkpoint: None,
            log: Vec::new(),
            packs: Vec::new(),
            retired: Vec::new(),
            writer: self.device.clone(),
            updated_at: self.now(),
        };
        let sealed = self.seal(keys::MANIFEST, &manifest)?;
        let version = match self.bucket.create(keys::MANIFEST, &sealed) {
            Ok(version) => version,
            Err(MetaError::Conflict { .. }) => return Err(MetaError::RepositoryExists),
            Err(e) => return Err(e),
        };
        self.seen_revision = manifest.revision;
        self.state.revision = manifest.revision;
        self.synced = Some(Synced { manifest, version });
        Ok(())
    }

    /// Opens the repository in `bucket` and reads it up to its head;
    /// [`MetaError::NoRepository`] when there is none.
    pub fn open(bucket: B, sealer: S, device: &str) -> Result<Self, MetaError> {
        let mut store = MetaStore::new(bucket, sealer, device);
        store.sync()?;
        Ok(store)
    }

    /// [`MetaStore::open`] for a device that knows the repository was at revision `floor`
    /// already (its copy of it, or a record of it): a manifest older than that is
    /// [`MetaError::Rollback`], as for a device that has been in the repository all along. A
    /// device that remembers nothing accepts whatever the bucket serves (`floor` 0).
    pub fn open_above(bucket: B, sealer: S, device: &str, floor: u64) -> Result<Self, MetaError> {
        let mut store = MetaStore::new(bucket, sealer, device);
        store.seen_revision = floor;
        store.sync()?;
        Ok(store)
    }

    /// The highest manifest revision this device has seen: what a bucket must not serve less than.
    #[must_use]
    pub fn seen_revision(&self) -> u64 {
        self.seen_revision
    }

    /// Forgets everything this device knows of the repository - the manifest and its version, the
    /// state and the highest revision seen: the next poll reads the manifest whole and takes the
    /// one the bucket serves, as a device new to the drive does. Only for a restore of the drive
    /// that the token server announced ([`super::repo::MetaRepo::pull`]); a bucket that serves an
    /// older manifest nobody announced stays [`MetaError::Rollback`].
    pub(super) fn forget_state(&mut self) {
        self.synced = None;
        self.state = RepoState::default();
        self.seen_revision = 0;
        self.before_jump = None;
    }

    /// The manifest that this device had before the index went on with a checkpoint past it, until
    /// [`MetaStore::jump_is_settled`]. `None`: every change since is in the log that this device read.
    pub(super) fn before_jump(&self) -> Option<&Manifest> {
        self.before_jump.as_ref()
    }

    /// The head of the index is known to go on from the state of this device.
    pub(super) fn jump_is_settled(&mut self) {
        self.before_jump = None;
    }

    /// Opens the repository, or creates it when the bucket has none (and opens
    /// the one another device created in the same moment).
    pub fn open_or_create(bucket: B, sealer: S, device: &str) -> Result<Self, MetaError> {
        let mut store = MetaStore::new(bucket, sealer, device);
        match store.sync() {
            Ok(_) => {}
            Err(MetaError::NoRepository) => match store.init() {
                Ok(()) => {}
                Err(MetaError::RepositoryExists) => {
                    store.sync()?;
                }
                Err(e) => return Err(e),
            },
            Err(e) => return Err(e),
        }
        Ok(store)
    }

    /// What this device keeps of the store between runs.
    #[must_use]
    pub fn snapshot(&self) -> StoreSnapshot {
        StoreSnapshot {
            manifest: self.synced.as_ref().map(|s| s.manifest.clone()),
            version: self.synced.as_ref().and_then(|s| s.version.clone()),
            state: self.state.clone(),
            seen_revision: self.seen_revision,
        }
    }

    /// The store as [`MetaStore::snapshot`] left it, without a request: the
    /// next [`MetaStore::sync`] is one conditional read.
    pub fn resume(bucket: B, sealer: S, device: &str, snapshot: StoreSnapshot) -> Self {
        let mut store = MetaStore::new(bucket, sealer, device);
        store.synced = snapshot.manifest.map(|manifest| Synced {
            manifest,
            version: snapshot.version,
        });
        store.state = snapshot.state;
        store.seen_revision = snapshot.seen_revision;
        store
    }

    /// Seconds since 1970 by this store's clock.
    #[must_use]
    pub fn now(&self) -> u64 {
        (self.clock)()
    }

    /// Sets the clock (seconds since 1970): the tests' time.
    #[must_use]
    pub fn with_clock(mut self, clock: impl Fn() -> u64 + Send + Sync + 'static) -> Self {
        self.clock = Box::new(clock);
        self
    }

    /// Sets how many publish attempts are made before giving up.
    #[must_use]
    pub fn with_attempts(mut self, attempts: u32) -> Self {
        self.attempts = attempts.max(1);
        self
    }

    /// Keeps the journal of this store's leftovers ([`MetaStore::publish_with`] clears them once they
    /// are old): `saved` is the sealed journal an earlier run left (what does not open with this store's
    /// key, or names an object a publish of this store never writes, is dropped: the orphan sweep finds it),
    /// and `sink` is handed the sealed journal each time the list changes - before the publish that
    /// changed it returns, so a kill right after a refused publish does not lose it. The keys it brings
    /// have no age of this process: the bucket's dates judge them (X-DELTA-SYNC9-2).
    #[must_use]
    pub fn keep_leftovers(
        mut self,
        saved: Option<&[u8]>,
        sink: impl Fn(&[u8]) + Send + Sync + 'static,
    ) -> Self {
        if let Some(sealed) = saved {
            if let Ok(journal) =
                open_json::<LeftoverJournal, S>(&self.sealer, LEFTOVERS_CONTEXT, sealed)
            {
                let mut brought: Vec<Leftover> = journal
                    .keys
                    .into_iter()
                    .filter(|key| is_own_object(key))
                    .map(|key| Leftover { key, noted: None })
                    .collect();
                if brought.len() > leftovers_kept() {
                    brought.drain(..brought.len() - leftovers_kept());
                }
                // What this run has noted already (nothing, at the start) comes after what an earlier run left.
                brought.append(&mut self.leftovers);
                self.leftovers = brought;
            }
        }
        self.journal = Some(Box::new(sink));
        self
    }

    /// The keys of the leftovers, oldest first (a test).
    #[cfg(test)]
    pub(crate) fn leftover_keys(&self) -> Vec<String> {
        self.leftovers.iter().map(|left| left.key.clone()).collect()
    }

    #[must_use]
    pub fn bucket(&self) -> &B {
        &self.bucket
    }

    #[must_use]
    pub fn sealer(&self) -> &S {
        &self.sealer
    }

    #[must_use]
    pub fn device(&self) -> &str {
        &self.device
    }

    /// The state after the last poll or publish.
    #[must_use]
    pub fn state(&self) -> &RepoState {
        &self.state
    }

    /// The manifest after the last poll or publish.
    #[must_use]
    pub fn manifest(&self) -> Option<&Manifest> {
        self.synced.as_ref().map(|s| &s.manifest)
    }

    // ---- sealing ----

    fn seal<T: Serialize>(&self, key: &str, value: &T) -> Result<Vec<u8>, MetaError> {
        seal_json(&self.sealer, key, value)
    }

    fn open_sealed<T: DeserializeOwned>(&self, key: &str, sealed: &[u8]) -> Result<T, MetaError> {
        open_json(&self.sealer, key, sealed)
    }

    fn read_sealed<T: DeserializeOwned>(&self, key: &str) -> Result<T, MetaError> {
        match self.bucket.read(key)? {
            Some((bytes, _)) => self.open_sealed(key, &bytes),
            None => Err(corrupt(key, "the manifest names it, but it is missing")),
        }
    }

    // ---- polling ----

    /// What a missing manifest means. For a device that has seen none, the drive is new. One that has seen a manifest is shown a state older than that:
    /// a new index in its place made the device forget the newest state it knew, and then an old manifest was believed (S0237).
    fn no_manifest(&self) -> MetaError {
        match self.seen_revision {
            0 => MetaError::NoRepository,
            seen => MetaError::Rollback { seen, served: 0 },
        }
    }

    /// Brings the state up to the bucket's manifest: one conditional GET when
    /// nothing changed; else the new log entries (or the checkpoint and the log
    /// after it, for a device behind the checkpoint).
    pub fn sync(&mut self) -> Result<SyncReport, MetaError> {
        let known = self.synced.as_ref().and_then(|s| s.version.clone());
        let (bytes, version) = match known {
            Some(known) => match self.bucket.read_if_changed(keys::MANIFEST, &known)? {
                Fetched::NotModified => return Ok(SyncReport::default()),
                Fetched::Missing => return Err(self.no_manifest()),
                Fetched::Changed { bytes, version } => (bytes, Some(version)),
            },
            None => match self.bucket.read(keys::MANIFEST)? {
                None => return Err(self.no_manifest()),
                Some((bytes, version)) => (bytes, Some(version)),
            },
        };
        let manifest: Manifest = self.open_sealed(keys::MANIFEST, &bytes)?;
        self.adopt(manifest, version)
    }

    /// Checks `manifest` and moves the state to it.
    fn adopt(&mut self, manifest: Manifest, version: Option<Version>) -> Result<SyncReport, MetaError> {
        check_manifest(&manifest)?;
        if manifest.revision < self.seen_revision {
            return Err(MetaError::Rollback {
                seen: self.seen_revision,
                served: manifest.revision,
            });
        }
        let unchanged = self
            .synced
            .as_ref()
            .is_some_and(|s| s.manifest == manifest);
        let mut report = SyncReport {
            changed: !unchanged,
            ..SyncReport::default()
        };
        if !self.follows(&manifest)? {
            return Err(MetaError::Rollback {
                seen: self.seen_revision,
                served: manifest.revision,
            });
        }
        let first_in_log = manifest.checkpoint.as_ref().map_or(0, |c| c.seq) + 1;
        let mut state = self.state.clone();
        if manifest.head_seq > state.head_seq && state.head_seq + 1 < first_in_log {
            // Behind the checkpoint: start from it.
            let cp_ref = manifest
                .checkpoint
                .clone()
                .ok_or_else(|| corrupt(keys::MANIFEST, "a log that does not start at 1"))?;
            let checkpoint: Checkpoint = self.read_sealed(&cp_ref.key)?;
            if checkpoint.seq != cp_ref.seq {
                return Err(corrupt(&cp_ref.key, "a checkpoint of another sequence number"));
            }
            state.head_seq = checkpoint.seq;
            state.refs = checkpoint.refs;
            report.from_checkpoint = true;
        }
        let from = state.head_seq;
        for log_ref in manifest.log.iter().filter(|r| r.seq > from) {
            let entry: LogEntry = self.read_sealed(&log_ref.key)?;
            if entry.seq != log_ref.seq {
                return Err(corrupt(&log_ref.key, "a log entry of another sequence number"));
            }
            apply(&mut state, &entry, &log_ref.key)?;
            report.entries.push(entry);
        }
        state.packs = manifest.packs.clone();
        state.revision = manifest.revision;
        self.seen_revision = manifest.revision;
        self.state = state;
        if report.from_checkpoint && self.before_jump.is_none() {
            self.before_jump = self.synced.take().map(|synced| synced.manifest);
        }
        self.synced = Some(Synced { manifest, version });
        Ok(report)
    }

    /// Whether `manifest` goes on from the state this device has. A drive that was put back from a copy and
    /// changed since can be at the same number as this device, or above it, with other changes before that
    /// number. A device that took its next changes for a continuation would commit on top of a head the drive
    /// does not have, and after that nobody could read the log any more.
    ///
    /// The name of a log entry holds a random id, so the entry of this device's head says which it is. An entry
    /// leaves a manifest only into a checkpoint; one that stands at this device's head has to have its refs.
    fn follows(&self, manifest: &Manifest) -> Result<bool, MetaError> {
        let at = self.state.head_seq;
        let entry_at = |manifest: &Manifest| -> Option<String> {
            let entry = manifest.log.iter().find(|entry| entry.seq == at);
            entry.map(|entry| entry.key.clone())
        };
        let Some(synced) = self.synced.as_ref().filter(|_| at > 0) else {
            return Ok(manifest.head_seq >= at);
        };
        if manifest.head_seq < at {
            return Ok(false);
        }
        if let Some(entry) = entry_at(manifest) {
            return Ok(entry_at(&synced.manifest) == Some(entry));
        }
        match &manifest.checkpoint {
            Some(checkpoint) if checkpoint.seq == at => {
                let known = synced.manifest.checkpoint.as_ref();
                if known.is_some_and(|known| known.key == checkpoint.key) {
                    return Ok(true);
                }
                let checkpoint: Checkpoint = self.read_sealed(&checkpoint.key)?;
                Ok(checkpoint.refs == self.state.refs)
            }
            // A checkpoint after this device's head: the state is read from there, and the commits say whether it goes
            // on from here (`before_jump`).
            _ => Ok(true),
        }
    }

    // ---- packs ----

    /// Writes the sealed pack and its index (create-only) and says what the manifest will hold of it. The
    /// pack has a new name every time, also when the same objects were packed before: a garbage collection
    /// that is deleting the earlier one, or a delete of it that a proxy held for hours, never meets this one
    /// (AZ-M9: the name was the keyed hash of the objects, and only a pack that was listed as retired just
    /// then got another).
    ///
    /// A pack or an index that went up and whose attempt then failed (the index refused after the pack
    /// went up, a lost answer) is written down as a leftover before the error is handed on - the entry
    /// that would name it is not even tried (X-DELTA-SYNC9-2).
    pub(super) fn put_pack(&mut self, writer: &PackWriter, seq: u64) -> Result<PackRef, MetaError> {
        let name = writer.salted_name(&self.sealer, attempt_id().as_bytes());
        let sealed = writer.seal_as(&self.sealer, &name)?;
        // Refused before a byte goes up: nothing to write down.
        check_writable(sealed.pack.len(), sealed.idx.len())?;
        let objects = [keys::pack(&sealed.name), keys::idx(&sealed.name)];
        match put_sealed_pack(&self.bucket, sealed, seq) {
            Ok(pack) => Ok(pack),
            Err(e) => {
                self.note_keys(objects);
                Err(e)
            }
        }
    }

    /// Opens the index of `pack`.
    pub fn pack_index(&self, pack: &PackRef) -> Result<PackIndex, MetaError> {
        self.packs().index(pack)
    }

    /// Reads every object of `pack` into `objects`, each checked against its id.
    pub fn fetch_pack(&self, pack: &PackRef, objects: &mut Objects) -> Result<(), MetaError> {
        self.packs().fetch(pack, objects).map(|_| ())
    }

    /// The repository's packs, to read.
    #[must_use]
    pub fn packs(&self) -> Packs<'_, B, S> {
        Packs {
            bucket: &self.bucket,
            sealer: &self.sealer,
        }
    }

    // ---- publishing ----

    /// Publishes what `build` makes of the fresh state: a pack, ref updates.
    /// `build` runs once per attempt, after the poll that brought the other
    /// devices' entries (this is where the caller merges); `Ok(None)` from it
    /// publishes nothing. On a lost swap the attempt's log entry is removed and
    /// the next attempt starts with a poll.
    pub fn publish<F>(&mut self, mut build: F) -> Result<Option<Published>, MetaError>
    where
        F: FnMut(&RepoState) -> Result<Option<Publish>, MetaError>,
    {
        self.publish_with(|state, _| build(state))
    }

    /// [`MetaStore::publish`] whose `build` can also read the packs the fresh
    /// state names (the other devices' objects, to merge with).
    pub fn publish_with<F>(&mut self, mut build: F) -> Result<Option<Published>, MetaError>
    where
        F: FnMut(&RepoState, &Packs<'_, B, S>) -> Result<Option<Publish>, MetaError>,
    {
        self.publish_after(|state, packs, _| build(state, packs))
    }

    /// [`MetaStore::publish_with`] whose `build` also hears how this device came to the fresh state.
    pub(super) fn publish_after<F>(&mut self, mut build: F) -> Result<Option<Published>, MetaError>
    where
        F: FnMut(&RepoState, &Packs<'_, B, S>, Came) -> Result<Option<Publish>, MetaError>,
    {
        for attempt in 1..=self.attempts {
            self.sync()?;
            if attempt == 1 {
                // BEFORE the first byte of this publish goes up: a drive whose allowance the leftovers
                // used refuses the pack, and only their removal makes room again (X-DELTA-SYNC9-2).
                self.clear_leftovers_if_due();
            }
            let packs = Packs {
                bucket: &self.bucket,
                sealer: &self.sealer,
            };
            let came = if self.before_jump.is_some() { Came::PastACheckpoint } else { Came::ByTheLog };
            let Some(publish) = build(&self.state, &packs, came)? else {
                return Ok(None);
            };
            for update in &publish.updates {
                let actual = self.state.refs.get(&update.name).cloned();
                if actual != update.old {
                    return Err(MetaError::RefConflict {
                        name: update.name.clone(),
                        expected: update.old.clone(),
                        actual,
                    });
                }
            }
            let seq = self.state.head_seq + 1;
            let pack = match &publish.pack {
                Some(writer) if !writer.is_empty() => match self.put_pack(writer, seq) {
                    Ok(pack) => Some(pack),
                    Err(MetaError::Raced { .. }) => {
                        back_off(attempt);
                        continue;
                    }
                    Err(e) => return Err(e),
                },
                _ => None,
            };
            let entry = LogEntry {
                seq,
                kind: EntryKind::Push,
                pack: pack.clone(),
                updates: publish.updates.clone(),
                supersedes: Vec::new(),
                writer: self.device.clone(),
                created_at: self.now(),
                message: publish.message.clone(),
            };
            let committed = self.commit_entry(&entry, |manifest| {
                if let Some(pack) = &pack {
                    manifest.packs.push(pack.clone());
                }
            });
            match committed {
                Ok(true) => {
                    return Ok(Some(Published {
                        seq,
                        pack,
                        attempts: attempt,
                    }))
                }
                Ok(false) => {}
                Err(MetaError::Raced { .. }) => back_off(attempt),
                Err(e) => return Err(e),
            }
        }
        Err(MetaError::Contended {
            attempts: self.attempts,
        })
    }

    /// Writes `entry` at `head + 1` and swaps the manifest to include it (and
    /// what `change` does to it). `Ok(false)` when another device swapped first
    /// (the entry is removed again).
    fn commit_entry(
        &mut self,
        entry: &LogEntry,
        change: impl FnOnce(&mut Manifest),
    ) -> Result<bool, MetaError> {
        let synced = self
            .synced
            .as_ref()
            .ok_or(MetaError::NoRepository)?;
        let known = synced.version.clone();
        let base = synced.manifest.clone();
        let log_key = keys::log(entry.seq, &attempt_id());
        let sealed_entry = self.seal(&log_key, entry)?;
        match self.bucket.create(&log_key, &sealed_entry) {
            // The key holds this attempt's random id, so nobody else writes it: a conflict is
            // this very create, sent again after its answer was lost.
            Ok(_) | Err(MetaError::Conflict { .. }) => {}
            // The entry may have landed, and the pack and its index went up before it: nothing names
            // any of them, and this attempt ends here (X-DELTA-SYNC9-2).
            Err(e) => {
                self.note_leftovers(Some(&log_key), entry.pack.as_ref());
                return Err(e);
            }
        }

        let mut next = base;
        next.head_seq = entry.seq;
        next.revision += 1;
        next.log.push(LogRef {
            seq: entry.seq,
            key: log_key.clone(),
        });
        next.writer = self.device.clone();
        next.updated_at = self.now();
        change(&mut next);
        match self.swap_manifest(&next, known.as_deref()) {
            Ok(version) => {
                let mut state = self.state.clone();
                apply(&mut state, entry, &log_key)?;
                state.packs = next.packs.clone();
                state.revision = next.revision;
                self.state = state;
                self.seen_revision = next.revision;
                self.synced = Some(Synced {
                    manifest: next,
                    version,
                });
                Ok(true)
            }
            Err(lost @ (MetaError::Conflict { .. } | MetaError::Raced { .. })) => {
                // Another device swapped first - or this very swap landed, its answer got lost
                // and the request, sent again, met the version it had made. A fresh read
                // decides.
                let names_entry =
                    |manifest: &Manifest| manifest.log.iter().any(|r| r.key == log_key);
                // A 412 carried the version the swap was made from: reading it again is no answer.
                let refused_at = matches!(lost, MetaError::Conflict { .. })
                    .then_some(known.as_deref())
                    .flatten();
                match self.swap_landed(names_entry, refused_at)? {
                    Some(true) => Ok(true),
                    // A lost race: nothing names the entry, and nobody else writes its key. The
                    // pack of this attempt stays - the next attempt builds another - and is written
                    // down for the clearing of leftovers.
                    Some(false) if matches!(lost, MetaError::Conflict { .. }) => {
                        let _ = self.bucket.remove(&log_key);
                        self.note_leftovers(None, entry.pack.as_ref());
                        Ok(false)
                    }
                    // A race (409) may be this swap itself, still under way: the entry stays
                    // (one nothing names is only space; a named one removed would break the
                    // repository) and the publish is tried again.
                    Some(false) => {
                        self.note_leftovers(Some(&log_key), entry.pack.as_ref());
                        Ok(false)
                    }
                    // The bucket cannot be read: the swap may have landed (its repeat met its
                    // own version) or lost. The conflict is no answer to hand on - a caller
                    // that took it for "refused for good" would delete the data object the
                    // manifest may now name (AZ-M1). The entry stays too.
                    None => {
                        self.note_leftovers(Some(&log_key), entry.pack.as_ref());
                        Err(MetaError::OutcomeUnknown {
                            key: keys::MANIFEST.to_string(),
                        })
                    }
                }
            }
            Err(e) => {
                // The swap may have landed and only the answer got lost.
                let names_entry =
                    |manifest: &Manifest| manifest.log.iter().any(|r| r.key == log_key);
                match self.swap_landed(names_entry, None)? {
                    Some(true) => Ok(true),
                    // Named by no manifest as read now - and the entry STAYS, whatever the error
                    // says. A refusal for policy (a frozen drive, a quota, an expired session)
                    // is the answer of the LAST request the transport sent; the first one may be
                    // on its way to the bucket still and land after this read, and a manifest
                    // that names a log entry that was removed breaks the whole repository
                    // (X-DELTA-SYNC6-2, the same flaw as AZ-M1). An entry nothing names is only
                    // space: the orphan sweep collects it after the grace. Only a 412 (above) is
                    // final - a conditional write that met a newer version can never land.
                    // ARCH30-5: Refused is minted for a leaf's first and only attempt (A3).
                    //
                    // What it leaves is written down, and this store removes it itself once it is old
                    // and nothing names it ([`MetaStore::clear_leftovers`]): a drive that refuses
                    // every swap is tried again by every pass, and each try's entry, pack and index
                    // spend the allowance a frozen drive keeps for its owner's next commit
                    // (X-DELTA-SYNC7-4) - a sweep cannot free them, it is a swap itself.
                    _ => {
                        self.note_leftovers(Some(&log_key), entry.pack.as_ref());
                        Err(e)
                    }
                }
            }
        }
    }

    /// Writes down the objects a publish left in the bucket that no manifest named when it ended: the log
    /// entry (when it stays) and the pack and index of the attempt ([`MetaStore::clear_leftovers`]).
    fn note_leftovers(&mut self, entry: Option<&str>, pack: Option<&PackRef>) {
        let mut found: Vec<String> = entry.map(str::to_string).into_iter().collect();
        if let Some(pack) = pack {
            found.push(keys::pack(&pack.name));
            found.push(keys::idx(&pack.name));
        }
        self.note_keys(found);
    }

    /// Writes `found` down at the end of the list (a key that is on it already stays where it is), keeps the
    /// list within [`LEFTOVERS_KEPT`] and the journal up to date.
    fn note_keys(&mut self, found: impl IntoIterator<Item = String>) {
        let noted = Stopwatch::start();
        let mut added = false;
        for key in found {
            if self.leftovers.iter().any(|left| left.key == key) {
                continue;
            }
            self.leftovers.push(Leftover {
                key,
                noted: Some(noted),
            });
            added = true;
        }
        if self.leftovers.len() > leftovers_kept() {
            let extra = self.leftovers.len() - leftovers_kept();
            self.leftovers.drain(..extra);
        }
        if added {
            self.write_journal();
        }
    }

    /// Hands the sealed journal to where it is kept.
    fn write_journal(&self) {
        let Some(sink) = &self.journal else {
            return;
        };
        let journal = LeftoverJournal {
            keys: self.leftovers.iter().map(|left| left.key.clone()).collect(),
        };
        // collapse-ok: a journal that cannot be sealed or written only leaves the keys to the orphan sweep
        // after a restart; the list in memory is the one this run works from.
        if let Ok(sealed) = seal_json(&self.sealer, LEFTOVERS_CONTEXT, &journal) {
            sink(&sealed);
        }
    }

    /// [`MetaStore::clear_leftovers`] when it is time: the first time this store publishes with leftovers on its
    /// list (a start), then once per [`LEFTOVER_EVERY_SECS`] of monotonic time - or sooner, after a look that was cut
    /// short or could not date what an earlier run brought. A list with nothing on it costs nothing, a look that is
    /// not due costs nothing, and no attempt of a publish repeats it (X-DELTA-SYNC9-3).
    fn clear_leftovers_if_due(&mut self) {
        if self.leftovers.is_empty() {
            return;
        }
        if self
            .clear_plan
            .is_some_and(|plan| plan.since.secs() < plan.wait_secs)
        {
            return;
        }
        let wait_secs = self.clear_leftovers();
        self.clear_plan = Some(ClearPlan {
            since: Stopwatch::start(),
            wait_secs,
        });
    }

    /// Removes the objects earlier publishes of this store left behind ([`MetaStore::note_leftovers`]) that are
    /// old and that no manifest names - for the sweep's own reason, by its own rule, and without the swap the
    /// sweep needs: a drive that refuses commits refuses that swap too, and a delete is what such a drive still
    /// takes. The manifest is the one this publish has just polled, so a key it names is not ours any more and
    /// goes off the list unharmed, as does a key the bucket does not hold.
    ///
    /// # What makes it safe: the age
    ///
    /// A leftover is removed only when it is [`LEFTOVER_MIN_AGE_SECS`] old - [`LEFTOVER_WINDOWS`] times
    /// [`REQUEST_WINDOW_SECS`], the time a signed request can still land at the node. The late request is the
    /// only way a manifest comes to name a leftover after the poll: a swap the transport sent again, refused
    /// for policy, whose first request lands later (X-DELTA-SYNC6-2) and makes a manifest that names the entry
    /// and the pack. Against it the poll is no guard (its snapshot is as old as the attempt), the age alone
    /// is: once the request cannot be on its way any longer, nothing can name the key but a writer of the
    /// same objects (a pack is named by the keyed hash of them; a user's commit carries its device and its
    /// second, and a compaction runs in a store of its own that keeps no list). What a node that did not keep
    /// its window would do is pinned by a test.
    ///
    /// The age is told by clocks that cannot run ahead: for a key THIS process wrote down, the monotonic time
    /// since (it can only be too short; no clock of the computer or the bucket decides, and a bucket that dates
    /// nothing does not matter); for a key an earlier run's journal brought, the bucket's own dates - how far
    /// it is older than the newest object this store knows of (the manifest, the last key of the list), which
    /// is a lower bound of the bucket's time. The first key that is not old ends the look: the list is in the
    /// order the keys were written. A key whose age or presence cannot be told, or whose delete is refused,
    /// stays on the list. At most [`LEFTOVER_LOOKS`] keys are looked at; the wait until the next look says
    /// whether more are due.
    fn clear_leftovers(&mut self) -> u64 {
        let Some(synced) = self.synced.as_ref() else {
            return LEFTOVER_RETRY_SECS;
        };
        let mut named = live_keys(&synced.manifest);
        named.extend(synced.manifest.retired.iter().map(|r| r.key.clone()));
        let newest = self.leftovers.last().map(|left| left.key.clone());
        let mut bucket_now: Option<Option<u64>> = None;
        let before = self.leftovers.len();
        let mut wait = LEFTOVER_EVERY_SECS;
        let mut kept: Vec<Leftover> = Vec::new();
        let mut looked = 0;
        // Whether this look took a key off the list: if it did and more are waiting, the next publish goes on.
        let mut progress = false;
        let mut rest = std::mem::take(&mut self.leftovers).into_iter();
        while let Some(left) = rest.next() {
            if named.contains(&left.key) {
                progress = true;
                continue;
            }
            if looked == LEFTOVER_LOOKS {
                wait = if progress { 0 } else { LEFTOVER_RETRY_SECS };
                kept.push(left);
                kept.extend(rest.by_ref());
                break;
            }
            looked += 1;
            let age = match left.noted {
                Some(noted) if noted.secs() >= LEFTOVER_MIN_AGE_SECS => Age::Old,
                Some(_) => Age::Young,
                None => {
                    let now =
                        *bucket_now.get_or_insert_with(|| self.bucket_time(newest.as_deref()));
                    match now {
                        Some(now) => self.age_by_the_bucket(&left.key, now),
                        None => {
                            wait = wait.min(LEFTOVER_RETRY_SECS);
                            Age::Unknown
                        }
                    }
                }
            };
            match age {
                Age::Old => {
                    if self.bucket.remove(&left.key).is_err() {
                        kept.push(left);
                    } else {
                        progress = true;
                    }
                }
                Age::Gone => progress = true,
                Age::Unknown => kept.push(left),
                Age::Young => {
                    kept.push(left);
                    kept.extend(rest.by_ref());
                    break;
                }
            }
        }
        self.leftovers = kept;
        if self.leftovers.len() != before {
            self.write_journal();
        }
        wait
    }

    /// What time the bucket has, as far as this store can know: the later of the dates of the manifest and
    /// of `newest` (the last key of the list) - objects the bucket dated when it took them, so the time now is
    /// at least that. `None` when the bucket tells neither.
    fn bucket_time(&self, newest: Option<&str>) -> Option<u64> {
        let dated = |key: &str| self.bucket.modified_of(key).ok().flatten();
        let manifest = dated(keys::MANIFEST);
        let newest = newest.and_then(dated);
        manifest.max(newest)
    }

    /// Whether the key an earlier run left is old by the bucket's dates against `bucket_now`: one HEAD (and
    /// a second to tell a key that is not there from one the bucket does not date).
    fn age_by_the_bucket(&self, key: &str, bucket_now: u64) -> Age {
        match self.bucket.modified_of(key) {
            Ok(Some(at)) if at.saturating_add(LEFTOVER_MIN_AGE_SECS) <= bucket_now => Age::Old,
            Ok(Some(_)) => Age::Young,
            Ok(None) => match self.bucket.exists(key) {
                Ok(false) => Age::Gone,
                Ok(true) | Err(_) => Age::Unknown,
            },
            Err(_) => Age::Unknown,
        }
    }

    /// Whether the manifest in the bucket now is one this device's swap made (`mine` says so);
    /// it is adopted then. `None` when [`read_back_manifest`] has nothing to believe - the one rule
    /// of what a read-back of the manifest says, which [`swap_outcome`] asks too. After a swap whose
    /// outcome is unknown this decides, never the swap's own error.
    ///
    /// `refused_at` is the version a swap that was REFUSED (412) carried: a conditional write that met another
    /// version means the manifest was not at the version the swap was made from, so a read that serves that very
    /// version again is a replica or a cache that lags, not a manifest that did not move - no word about the swap
    /// (`None`: the entry or the checkpoint stays, and the caller says the outcome is unknown, X-DELTA-SYNC8-4).
    fn swap_landed(
        &mut self,
        mine: impl Fn(&Manifest) -> bool,
        refused_at: Option<&str>,
    ) -> Result<Option<bool>, MetaError> {
        let Some((bytes, version)) = read_back_manifest(&self.bucket) else {
            return Ok(None);
        };
        if refused_at == Some(version.as_str()) {
            return Ok(None);
        }
        let Ok(manifest) = self.open_sealed::<Manifest>(keys::MANIFEST, &bytes) else {
            return Ok(None);
        };
        if !mine(&manifest) {
            return Ok(Some(false));
        }
        self.adopt(manifest, Some(version))?;
        Ok(Some(true))
    }

    /// Replaces the manifest from `known` (or creates it when this device has
    /// never seen a version: only right after a create whose version was not told).
    fn swap_manifest(
        &self,
        next: &Manifest,
        known: Option<&str>,
    ) -> Result<Option<Version>, MetaError> {
        let sealed = self.seal(keys::MANIFEST, next)?;
        match known {
            Some(known) => self.bucket.replace(keys::MANIFEST, &sealed, known),
            None => Err(MetaError::Conflict {
                key: keys::MANIFEST.to_string(),
            }),
        }
    }

    // ---- checkpoints ----

    /// Writes a checkpoint at the head and points the manifest at it; the log
    /// entries and the checkpoint it replaces are retired. A device behind it
    /// starts from it.
    pub fn checkpoint(&mut self) -> Result<CheckpointRef, MetaError> {
        for attempt in 1..=self.attempts {
            self.sync()?;
            let synced = self.synced.as_ref().ok_or(MetaError::NoRepository)?;
            if synced
                .manifest
                .checkpoint
                .as_ref()
                .is_some_and(|c| c.seq == self.state.head_seq)
            {
                if let Some(existing) = synced.manifest.checkpoint.clone() {
                    return Ok(existing);
                }
            }
            let now = self.now();
            let checkpoint = Checkpoint {
                seq: self.state.head_seq,
                refs: self.state.refs.clone(),
                packs: self.state.packs.clone(),
                writer: self.device.clone(),
                created_at: now,
            };
            let key = keys::checkpoint(checkpoint.seq, &attempt_id());
            let sealed = self.seal(&key, &checkpoint)?;
            match self.bucket.create(&key, &sealed) {
                // A random attempt id: a conflict is this create, sent again.
                Ok(_) | Err(MetaError::Conflict { .. }) => {}
                Err(MetaError::Raced { .. }) => {
                    back_off(attempt);
                    continue;
                }
                Err(e) => return Err(e),
            }
            let cp_ref = CheckpointRef {
                seq: checkpoint.seq,
                key: key.clone(),
                created_at: now,
            };
            let mut next = synced.manifest.clone();
            let known = synced.version.clone();
            for old in std::mem::take(&mut next.log) {
                next.retired.push(Retired { key: old.key, at: now });
            }
            if let Some(old) = next.checkpoint.replace(cp_ref.clone()) {
                next.retired.push(Retired { key: old.key, at: now });
            }
            next.revision += 1;
            next.writer = self.device.clone();
            next.updated_at = now;
            match self.swap_manifest(&next, known.as_deref()) {
                Ok(version) => {
                    self.seen_revision = next.revision;
                    self.state.revision = next.revision;
                    self.synced = Some(Synced {
                        manifest: next,
                        version,
                    });
                    return Ok(cp_ref);
                }
                Err(lost) => {
                    // As in a publish: the swap may have landed with its answer lost; only a
                    // manifest that does not name the checkpoint lets the race be lost.
                    let names = |manifest: &Manifest| {
                        manifest.checkpoint.as_ref().is_some_and(|c| c.key == key)
                    };
                    let refused_at = matches!(lost, MetaError::Conflict { .. })
                        .then_some(known.as_deref())
                        .flatten();
                    match (self.swap_landed(names, refused_at)?, &lost) {
                        (Some(true), _) => return Ok(cp_ref),
                        (Some(false), MetaError::Conflict { .. }) => {
                            let _ = self.bucket.remove(&key);
                        }
                        (Some(false), MetaError::Raced { .. }) => back_off(attempt),
                        // Unreadable now: the swap may have landed or lost - not a conflict.
                        (None, MetaError::Conflict { .. } | MetaError::Raced { .. }) => {
                            return Err(MetaError::OutcomeUnknown {
                                key: keys::MANIFEST.to_string(),
                            })
                        }
                        _ => return Err(lost),
                    }
                }
            }
        }
        Err(MetaError::Contended {
            attempts: self.attempts,
        })
    }

    // ---- leases ----

    /// Takes the lease for `purpose` for `ttl` seconds: when nobody holds it,
    /// when it expired, or when this device holds it already.
    pub fn acquire_lease(&mut self, purpose: &str, ttl: u64) -> Result<LeaseGuard, MetaError> {
        let key = keys::lease(purpose);
        let now = self.now();
        let lease = Lease {
            holder: self.device.clone(),
            purpose: purpose.to_string(),
            expires_at: now + ttl,
        };
        let sealed = self.seal(&key, &lease)?;
        let written = match self.bucket.read(&key)? {
            None => self.bucket.create(&key, &sealed),
            Some((bytes, version)) => {
                let current: Lease = self.open_sealed(&key, &bytes)?;
                // A lease of more than a day is nobody's: the clock of whoever took it was ahead, and a
                // drive that waited for it would never be tidied again. (The lease only saves double work.)
                let held = current.expires_at > now
                    && current.expires_at <= now.saturating_add(LEASE_LONGEST);
                if held && current.holder != self.device {
                    return Err(MetaError::LeaseHeld {
                        holder: current.holder,
                        expires_at: current.expires_at,
                    });
                }
                self.bucket.replace(&key, &sealed, &version)
            }
        };
        match written {
            Ok(version) => Ok(LeaseGuard {
                key,
                version,
                purpose: purpose.to_string(),
                expires_at: lease.expires_at,
            }),
            Err(MetaError::Conflict { .. }) => {
                // Another device took it in between.
                let holder = match self.bucket.read(&key)? {
                    Some((bytes, _)) => self.open_sealed::<Lease>(&key, &bytes)?,
                    None => lease,
                };
                Err(MetaError::LeaseHeld {
                    holder: holder.holder,
                    expires_at: holder.expires_at,
                })
            }
            Err(e) => Err(e),
        }
    }

    /// The version of this device's own lease in the bucket: the guard's, or
    /// (when the bucket did not tell it) the one read now, if the lease there is
    /// still this device's.
    fn own_lease_version(&self, guard: &LeaseGuard) -> Result<Version, MetaError> {
        if let Some(version) = &guard.version {
            return Ok(version.clone());
        }
        let lost = |holder: String, expires_at: u64| MetaError::LeaseHeld { holder, expires_at };
        match self.bucket.read(&guard.key)? {
            Some((bytes, version)) => {
                let current: Lease = self.open_sealed(&guard.key, &bytes)?;
                if current.holder == self.device && current.expires_at == guard.expires_at {
                    Ok(version)
                } else {
                    Err(lost(current.holder, current.expires_at))
                }
            }
            None => Err(lost(String::new(), 0)),
        }
    }

    /// Extends the lease to `ttl` seconds from now; [`MetaError::LeaseHeld`]
    /// when it was lost (it expired and another device took it).
    pub fn renew_lease(&mut self, guard: &mut LeaseGuard, ttl: u64) -> Result<(), MetaError> {
        let version = self.own_lease_version(guard)?;
        let lease = Lease {
            holder: self.device.clone(),
            purpose: guard.purpose.clone(),
            expires_at: self.now() + ttl,
        };
        let sealed = self.seal(&guard.key, &lease)?;
        match self.bucket.replace(&guard.key, &sealed, &version) {
            Ok(version) => {
                guard.version = version;
                guard.expires_at = lease.expires_at;
                Ok(())
            }
            Err(MetaError::Conflict { .. }) => Err(MetaError::LeaseHeld {
                holder: String::new(),
                expires_at: 0,
            }),
            Err(e) => Err(e),
        }
    }

    /// Gives the lease back (it expires now). Losing it in the meantime is fine.
    pub fn release_lease(&mut self, guard: LeaseGuard) -> Result<(), MetaError> {
        let Ok(version) = self.own_lease_version(&guard) else {
            return Ok(());
        };
        let lease = Lease {
            holder: self.device.clone(),
            purpose: guard.purpose.clone(),
            expires_at: 0,
        };
        let sealed = self.seal(&guard.key, &lease)?;
        match self.bucket.replace(&guard.key, &sealed, &version) {
            Ok(_) | Err(MetaError::Conflict { .. }) => Ok(()),
            Err(e) => Err(e),
        }
    }

    // ---- maintenance (under the lease) ----

    /// Folds every live pack into one (under `guard`): the objects stay, the old
    /// packs are retired. `Ok(None)` when there is at most one pack.
    pub fn compact(&mut self, guard: &LeaseGuard) -> Result<Option<Compacted>, MetaError> {
        self.compact_within(guard, u64::MAX)
    }

    /// [`MetaStore::compact`] of the smallest packs whose bytes add up to `max_bytes` at most: the
    /// pack it makes is never bigger than that (and holds that much in memory at most). A pack
    /// that is bigger than `max_bytes` itself is left as it is; `Ok(None)` when fewer than two
    /// packs fit together (AZ-M5: a repository of a few hundred MiB was folded into one pack a
    /// frozen drive's node refuses, and read whole by every device that opened it).
    pub fn compact_within(
        &mut self,
        guard: &LeaseGuard,
        max_bytes: u64,
    ) -> Result<Option<Compacted>, MetaError> {
        self.check_guard(guard)?;
        for attempt in 1..=self.attempts {
            self.sync()?;
            let mut by_size = self.state.packs.clone();
            by_size.sort_by_key(|pack| (pack.pack_size, pack.seq));
            let mut total = 0u64;
            let mut old = Vec::new();
            for pack in by_size {
                match total.checked_add(pack.pack_size) {
                    Some(sum) if sum <= max_bytes => {
                        total = sum;
                        old.push(pack);
                    }
                    _ => break,
                }
            }
            if old.len() < 2 {
                return Ok(None);
            }
            let mut objects = Objects::new();
            for pack in &old {
                self.fetch_pack(pack, &mut objects)?;
            }
            let mut writer = PackWriter::new();
            let ids: Vec<_> = objects.ids().copied().collect();
            for id in &ids {
                writer.add_from(&objects, id)?;
            }
            let seq = self.state.head_seq + 1;
            let pack = match self.put_pack(&writer, seq) {
                Ok(pack) => pack,
                Err(MetaError::Raced { .. }) => {
                    back_off(attempt);
                    continue;
                }
                Err(e) => return Err(e),
            };
            let replaced: Vec<String> = old.iter().map(|p| p.name.clone()).collect();
            let entry = LogEntry {
                seq,
                kind: EntryKind::Compact,
                pack: Some(pack.clone()),
                updates: Vec::new(),
                supersedes: replaced.clone(),
                writer: self.device.clone(),
                created_at: self.now(),
                message: String::new(),
            };
            let now = self.now();
            let new_pack = pack.clone();
            let gone = replaced.clone();
            let committed = self.commit_entry(&entry, move |manifest| {
                manifest.packs.retain(|p| !gone.contains(&p.name));
                // The same objects can come out under a name the manifest has.
                if !manifest.packs.iter().any(|p| p.name == new_pack.name) {
                    manifest.packs.push(new_pack);
                }
                for name in &gone {
                    manifest.retired.push(Retired {
                        key: keys::pack(name),
                        at: now,
                    });
                    manifest.retired.push(Retired {
                        key: keys::idx(name),
                        at: now,
                    });
                }
            });
            let committed = match committed {
                Ok(committed) => committed,
                Err(MetaError::Raced { .. }) => {
                    back_off(attempt);
                    continue;
                }
                Err(e) => return Err(e),
            };
            if committed {
                return Ok(Some(Compacted {
                    seq,
                    pack,
                    replaced,
                }));
            }
        }
        Err(MetaError::Contended {
            attempts: self.attempts,
        })
    }

    /// Deletes what was retired at least `grace` seconds ago (under `guard`):
    /// every device that read the older manifest has had time to finish.
    /// Returns how many objects were due.
    ///
    /// In three steps. A swap that fences (a collection that read an older manifest cannot go on)
    /// and takes back from `retired` what a manifest names again (the pack of a slow writer
    /// that a sweep took for an orphan). Then the deletes, while the due objects are STILL listed
    /// as retired: a writer that meets one of their names takes the object for one on its way out
    /// and uploads its own under another name ([`MetaStore::put_pack`]). Then a swap that drops
    /// what was deleted from the list; one that is lost leaves the names listed for the next
    /// round, and an object the storage would not delete stays listed for it too.
    pub fn collect_garbage(&mut self, guard: &LeaseGuard, grace: u64) -> Result<usize, MetaError> {
        self.check_guard(guard)?;
        for attempt in 1..=self.attempts {
            self.sync()?;
            let synced = self.synced.as_ref().ok_or(MetaError::NoRepository)?;
            let now = self.now();
            // A retired object the manifest names again (the pack of a slow writer
            // that a sweep took for an orphan) is kept and no longer retired.
            let live = live_keys(&synced.manifest);
            let (named, retired): (Vec<Retired>, Vec<Retired>) = synced
                .manifest
                .retired
                .iter()
                .cloned()
                .partition(|r| live.contains(&r.key));
            let (due, keep): (Vec<Retired>, Vec<Retired>) =
                retired.into_iter().partition(|r| r.at + grace <= now);
            if due.is_empty() && named.is_empty() {
                return Ok(0);
            }
            let mut next = synced.manifest.clone();
            let known = synced.version.clone();
            next.retired = keep.iter().chain(due.iter()).cloned().collect();
            next.revision += 1;
            next.writer = self.device.clone();
            next.updated_at = now;
            match self.swap_manifest(&next, known.as_deref()) {
                Ok(version) => {
                    self.seen_revision = next.revision;
                    self.state.revision = next.revision;
                    self.synced = Some(Synced {
                        manifest: next,
                        version,
                    });
                    // No manifest names them any more: deleting them is safe, and
                    // one that stays behind is only space.
                    let mut gone: Vec<String> = Vec::new();
                    let looked = Looked::now(self.now());
                    for retired in &due {
                        // What is left when the look is old, or a delete was refused, stays listed for the
                        // next round.
                        if looked.is_old(self.now()) || self.bucket.remove(&retired.key).is_err() {
                            break;
                        }
                        gone.push(retired.key.clone());
                    }
                    self.forget_retired(&gone);
                    return Ok(due.len());
                }
                Err(MetaError::Conflict { .. }) => {}
                Err(MetaError::Raced { .. }) => back_off(attempt),
                Err(e) => return Err(e),
            }
        }
        Err(MetaError::Contended {
            attempts: self.attempts,
        })
    }

    /// Drops `gone` - objects that were deleted - from the list of retired objects. Best effort: a
    /// swap that is lost leaves them listed, and the next collection lists them again (deleting an
    /// object that is not there is nothing).
    fn forget_retired(&mut self, gone: &[String]) {
        if gone.is_empty() {
            return;
        }
        for attempt in 1..=self.attempts {
            if self.sync().is_err() {
                return;
            }
            let Some(synced) = self.synced.as_ref() else {
                return;
            };
            if !synced
                .manifest
                .retired
                .iter()
                .any(|r| gone.contains(&r.key))
            {
                return;
            }
            let mut next = synced.manifest.clone();
            let known = synced.version.clone();
            next.retired.retain(|r| !gone.contains(&r.key));
            next.revision += 1;
            next.writer = self.device.clone();
            next.updated_at = self.now();
            match self.swap_manifest(&next, known.as_deref()) {
                Ok(version) => {
                    self.seen_revision = next.revision;
                    self.state.revision = next.revision;
                    self.synced = Some(Synced {
                        manifest: next,
                        version,
                    });
                    return;
                }
                Err(MetaError::Conflict { .. }) => {}
                Err(MetaError::Raced { .. }) => back_off(attempt),
                Err(_) => return,
            }
        }
    }

    /// Under `guard`: swaps the manifest for the same one a revision higher, but only while it is
    /// still the revision `expected`, the one the reclaimer read the drive at. That is the fence of a reclaimer: when this returns, nobody
    /// published since it read, and whoever publishes from now on meets a manifest that moved.
    /// [`MetaError::Conflict`] when the manifest is not at `expected` (the reads are old: nothing
    /// may be deleted from them); [`MetaError::OutcomeUnknown`] when the swap's landing cannot be
    /// told. Returns the revision the manifest is at now.
    pub fn stamp(
        &mut self,
        guard: &LeaseGuard,
        expected: u64,
    ) -> Result<u64, MetaError> {
        self.check_guard(guard)?;
        self.sync()?;
        let synced = self.synced.as_ref().ok_or(MetaError::NoRepository)?;
        if synced.manifest.revision != expected {
            return Err(MetaError::Conflict {
                key: keys::MANIFEST.to_string(),
            });
        }
        let known = synced.version.clone();
        let mut next = synced.manifest.clone();
        next.revision += 1;
        next.writer = self.device.clone();
        next.updated_at = self.now();
        match self.swap_manifest(&next, known.as_deref()) {
            Ok(version) => {
                self.seen_revision = next.revision;
                self.state.revision = next.revision;
                let revision = next.revision;
                self.synced = Some(Synced {
                    manifest: next,
                    version,
                });
                Ok(revision)
            }
            Err(lost) => {
                // As in a publish: the swap may have landed with its answer lost. It is this very manifest then,
                // not another one this device wrote meanwhile (an app writes under the same id).
                let revision = next.revision;
                let mine = |manifest: &Manifest| *manifest == next;
                match self.swap_landed(mine, None)? {
                    Some(true) => Ok(revision),
                    Some(false) => Err(match lost {
                        MetaError::Raced { .. } => MetaError::Conflict {
                            key: keys::MANIFEST.to_string(),
                        },
                        other => other,
                    }),
                    None => Err(MetaError::OutcomeUnknown {
                        key: keys::MANIFEST.to_string(),
                    }),
                }
            }
        }
    }

    /// The lease is still this device's: not expired by this device's clock,
    /// and the bucket's lease is still the one the guard took (not released,
    /// not taken over). The lease only saves double work: every change of the
    /// manifest is a swap anyway.
    /// One maintenance round under the lease - `None` when another device holds it (the work
    /// is that device's): the orphan sweep (where the bucket can list), compaction from
    /// `compact_at_packs` live packs on, a checkpoint from `checkpoint_at_entries` log entries
    /// on, the garbage collection; then the lease goes back. A device runs it now and then,
    /// idle and on mains power.
    pub fn maintain(&mut self, rules: &Maintenance) -> Result<Option<Maintained>, MetaError> {
        let mut guard = match self.acquire_lease(MAINTENANCE, rules.lease_secs) {
            Ok(guard) => guard,
            Err(MetaError::LeaseHeld { .. }) => return Ok(None),
            Err(e) => return Err(e),
        };
        let done = self.maintain_under(&mut guard, rules);
        let released = self.release_lease(guard);
        let done = done?;
        released?;
        Ok(Some(done))
    }

    /// The steps of a round, each when it is due. They do not hang on each other: a compaction
    /// that fails (the storage did not answer, another device was quicker) does not keep the
    /// checkpoint and the collection from running, and the first failure is the round's answer
    /// when they are done. The lease is extended before the steps that hold it, so a round that
    /// takes longer than the lease still ends under it; a lease that is lost ends the round.
    fn maintain_under(
        &mut self,
        guard: &mut LeaseGuard,
        rules: &Maintenance,
    ) -> Result<Maintained, MetaError> {
        let swept = match self.sweep_orphans(guard, rules.orphan_age) {
            Ok(swept) => swept,
            Err(MetaError::Unsupported(_)) => 0,
            Err(e) => return Err(e),
        };
        self.sync()?;
        let mut failed: Option<MetaError> = None;
        let mut compacted = false;
        if self.state.packs.len() >= rules.compact_at_packs.max(2) {
            self.renew_lease(guard, rules.lease_secs)?;
            match self.compact_within(guard, rules.compact_max_bytes) {
                Ok(done) => compacted = done.is_some(),
                Err(e) if round_goes_on(&e) => failed = Some(e),
                Err(e) => return Err(e),
            }
        }
        let entries = self.synced.as_ref().map_or(0, |s| s.manifest.log.len());
        let mut checkpointed = false;
        if entries >= rules.checkpoint_at_entries.max(1) {
            match self.checkpoint() {
                Ok(_) => checkpointed = true,
                Err(e) if round_goes_on(&e) => {
                    failed.get_or_insert(e);
                }
                Err(e) => return Err(e),
            }
        }
        self.renew_lease(guard, rules.lease_secs)?;
        let collected = match self.collect_garbage(guard, rules.grace) {
            Ok(collected) => collected,
            Err(e) if round_goes_on(&e) => {
                failed.get_or_insert(e);
                0
            }
            Err(e) => return Err(e),
        };
        match failed {
            Some(e) => Err(e),
            None => Ok(Maintained {
                swept,
                compacted,
                checkpointed,
                collected,
            }),
        }
    }

    /// Finds what no manifest names - the packs of lost swaps, the log entries
    /// and checkpoints of writers that crashed between their write and their
    /// swap - and retires it (under `guard`): [`MetaStore::collect_garbage`]
    /// deletes it once its grace time has passed, unless a manifest names it by
    /// then. Only objects at least `min_age` seconds old count (by the bucket's
    /// dates, where it has them): a writer may be between its pack and its swap
    /// right now. The repository's one listing of its own folders, for
    /// maintenance; the number of objects retired.
    pub fn sweep_orphans(&mut self, guard: &LeaseGuard, min_age: u64) -> Result<usize, MetaError> {
        self.check_guard(guard)?;
        for attempt in 1..=self.attempts {
            self.sync()?;
            let now = self.now();
            let mut listed = Vec::new();
            for dir in [keys::WAL_DIR, keys::LOG_DIR, keys::CHECKPOINT_DIR] {
                listed.extend(self.bucket.list_keys(dir)?);
            }
            let synced = self.synced.as_ref().ok_or(MetaError::NoRepository)?;
            let mut known = live_keys(&synced.manifest);
            known.extend(synced.manifest.retired.iter().map(|r| r.key.clone()));
            let orphans: Vec<String> = listed
                .into_iter()
                .filter(|listed| !known.contains(&listed.key))
                .filter(|listed| listed.modified.is_none_or(|at| at + min_age <= now))
                .map(|listed| listed.key)
                .collect();
            if orphans.is_empty() {
                return Ok(0);
            }
            let mut next = synced.manifest.clone();
            let version = synced.version.clone();
            next.retired
                .extend(orphans.iter().map(|key| Retired { key: key.clone(), at: now }));
            next.revision += 1;
            next.writer = self.device.clone();
            next.updated_at = now;
            match self.swap_manifest(&next, version.as_deref()) {
                Ok(version) => {
                    self.seen_revision = next.revision;
                    self.state.revision = next.revision;
                    self.synced = Some(Synced {
                        manifest: next,
                        version,
                    });
                    return Ok(orphans.len());
                }
                Err(MetaError::Conflict { .. }) => {}
                Err(MetaError::Raced { .. }) => back_off(attempt),
                Err(e) => return Err(e),
            }
        }
        Err(MetaError::Contended {
            attempts: self.attempts,
        })
    }

    fn check_guard(&self, guard: &LeaseGuard) -> Result<(), MetaError> {
        if guard.expires_at <= self.now() {
            return Err(MetaError::LeaseHeld {
                holder: String::new(),
                expires_at: guard.expires_at,
            });
        }
        match self.bucket.read(&guard.key)? {
            Some((bytes, _)) => {
                let current: Lease = self.open_sealed(&guard.key, &bytes)?;
                if current.holder == self.device && current.expires_at == guard.expires_at {
                    Ok(())
                } else {
                    Err(MetaError::LeaseHeld {
                        holder: current.holder,
                        expires_at: current.expires_at,
                    })
                }
            }
            None => Err(MetaError::LeaseHeld {
                holder: String::new(),
                expires_at: 0,
            }),
        }
    }
}

/// What [`reseal`] did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Resealed {
    /// Whether this call made the switch (`false`: there was no repository, or it was
    /// switched already by a call that stopped later).
    pub switched: bool,
    /// The objects sealed with the old key that were deleted.
    pub removed: usize,
}

/// Seals the repository in `bucket` under `new` from now on, in place of `old` (a key
/// rotation; `device` writes, `now` dates).
///
/// 1. Every live object is read with `old` and written again with `new`: the objects in one
///    pack (its name is new too - a pack's name is a keyed hash), the refs in a checkpoint at
///    the head.
/// 2. **The switch:** the manifest is swapped (compare-and-swap) for one sealed with `new` that
///    names only those, everything the old one named listed as retired. Before it the
///    repository opens with `old`, after it with `new`; never with neither. Losing the swap to
///    another device starts again from 1.
/// 3. The objects sealed with `old` are deleted - what the old manifest named and what it had
///    retired - and the lease; then the manifest stops listing them.
///
/// Run again after a stop at any point, it finishes: a manifest that opens with `new` is past
/// the switch, and 3 runs (again). Objects a crashed writer left behind are the orphan sweep's.
/// A bucket without a repository has nothing to re-seal.
///
/// **What the swap's answer decides** (X-DELTA-SYNC4-1: a conflict or a lost answer is no proof
/// that the swap did not land - the transport sends a conditional write again after it was done
/// and the repeat meets the version it made - and the checkpoint the manifest then names is the
/// ONLY holder of the refs; step 3 then deletes the only other copy). Nothing is deleted on the
/// answer's word; the manifest is read back:
///
/// | answer | read-back | the new checkpoint | the old objects |
/// |---|---|---|---|
/// | success | - | stays | deleted once the new set is proven whole |
/// | any, or none | names this call's checkpoint | stays | deleted once the new set is proven whole |
/// | 412 | another manifest (the old key's, or another writer's) | removed: a refused conditional write cannot land later | stay |
/// | 412 | the very manifest the swap carried (a replica that lags: a 412 says it had moved) | stays: [`MetaError::OutcomeUnknown`] | stay |
/// | 409 (under way) | another manifest | stays: this swap may still land; an orphan is only space | stay |
/// | an error of unknown certainty (a timeout) | another manifest | stays, same reason | stay |
/// | a refusal for policy (frozen, over quota, an expired session) | another manifest | stays: it is the answer of the last request sent, the first may still land (X-DELTA-SYNC6-2) | stay |
/// | any | cannot be read | stays | stay: [`MetaError::OutcomeUnknown`] |
pub fn reseal<B: Bucket + ?Sized, O: Sealer, N: Sealer>(
    bucket: &B,
    old: &O,
    new: &N,
    device: &str,
    now: u64,
) -> Result<Resealed, MetaError> {
    'attempts: for attempt in 1..=DEFAULT_ATTEMPTS {
        let Some((bytes, version)) = bucket.read(keys::MANIFEST)? else {
            return Ok(Resealed::default());
        };
        if let Ok(manifest) = open_json::<Manifest, N>(new, keys::MANIFEST, &bytes) {
            let whole = prove_new_set(bucket, new, &manifest)?;
            let removed = remove_old(bucket, new, manifest, Some(version), device, now, &whole)?;
            return Ok(Resealed {
                switched: false,
                removed,
            });
        }
        let manifest: Manifest = open_json(old, keys::MANIFEST, &bytes)?;
        check_manifest(&manifest)?;
        // The repository as the old key reads it: the refs at the head, every object.
        let store = MetaStore::open(bucket, old, device)?;
        if store.state().revision != manifest.revision {
            continue;
        }
        let head = store.state().head_seq;
        // Pack by pack: each live pack is read, sealed again under `new` as ONE pack of its own and
        // dropped from memory. The objects of all of them in one new pack held the whole index in
        // memory, made a pack of the size of the index (a drive of some 600,000 files: more than
        // an index object may weigh, which no reader takes, and more than a frozen drive's node
        // takes in one PUT), and a repository the compaction keeps in several packs came out as
        // one (X-DELTA-AZDRIVE-KEYS-13).
        let mut packs: Vec<PackRef> = Vec::new();
        for old_pack in &store.state().packs {
            let mut objects = Objects::new();
            store.fetch_pack(old_pack, &mut objects)?;
            if objects.is_empty() {
                continue;
            }
            let mut writer = PackWriter::new();
            let ids: Vec<ObjectId> = objects.ids().copied().collect();
            for id in &ids {
                writer.add_from(&objects, id)?;
            }
            match put_sealed_pack(bucket, writer.seal(new)?, head) {
                // Two packs of the same objects are one pack under the new key.
                Ok(pack) => {
                    if !packs.iter().any(|kept| kept.name == pack.name) {
                        packs.push(pack);
                    }
                }
                Err(MetaError::Raced { .. }) => {
                    back_off(attempt);
                    continue 'attempts;
                }
                Err(e) => return Err(e),
            }
        }
        let checkpoint = Checkpoint {
            seq: head,
            refs: store.state().refs.clone(),
            packs: packs.clone(),
            writer: device.to_string(),
            created_at: now,
        };
        let checkpoint_key = keys::checkpoint(head, &attempt_id());
        match bucket.create(&checkpoint_key, &seal_json(new, &checkpoint_key, &checkpoint)?) {
            Ok(_) => {}
            Err(MetaError::Raced { .. }) => {
                back_off(attempt);
                continue;
            }
            Err(e) => return Err(e),
        }
        let mut retired = manifest.retired.clone();
        for key in live_keys(&manifest) {
            if key != keys::MANIFEST {
                retired.push(Retired { key, at: now });
            }
        }
        let next = Manifest {
            format: FORMAT,
            object_format: OBJECT_FORMAT.to_string(),
            head_seq: head,
            revision: manifest.revision + 1,
            checkpoint: Some(CheckpointRef {
                seq: head,
                key: checkpoint_key.clone(),
                created_at: now,
            }),
            log: Vec::new(),
            packs,
            retired,
            writer: device.to_string(),
            updated_at: now,
        };
        let sealed = seal_json(new, keys::MANIFEST, &next)?;
        match bucket.replace(keys::MANIFEST, &sealed, &version) {
            Ok(version) => {
                let whole = prove_new_set(bucket, new, &next)?;
                let removed = remove_old(bucket, new, next, version, device, now, &whole)?;
                return Ok(Resealed {
                    switched: true,
                    removed,
                });
            }
            Err(lost @ (MetaError::Conflict { .. } | MetaError::Raced { .. })) => {
                // Another device swapped first - or this very swap landed, its answer got lost
                // and the request, sent again, met the version it had made (a 412), or is still
                // under way (a 409). A fresh read decides; no answer of the swap does - and the read of the
                // very version a refused swap carried is no answer either (a replica that lags).
                let refused_at =
                    matches!(lost, MetaError::Conflict { .. }).then_some(version.as_str());
                match swap_outcome(bucket, old, new, &checkpoint_key, refused_at) {
                    Swap::Landed(landed, version) => {
                        let whole = prove_new_set(bucket, new, &landed)?;
                        let removed =
                            remove_old(bucket, new, *landed, version, device, now, &whole)?;
                        return Ok(Resealed {
                            switched: true,
                            removed,
                        });
                    }
                    // A lost race: nothing names the checkpoint and a conditional write that
                    // answered 412 cannot land later.
                    Swap::Absent if matches!(lost, MetaError::Conflict { .. }) => {
                        // collapse-ok: a checkpoint nothing names is only space; a delete the
                        // storage refuses leaves it for the orphan sweep.
                        let _ = bucket.remove(&checkpoint_key);
                    }
                    // A race (409) may be this swap itself, still under way: the checkpoint
                    // stays (one nothing names is only space, a named one removed would break the
                    // repository) and the attempt is made again.
                    Swap::Absent => back_off(attempt),
                    // The bucket cannot be read: the swap may have landed or lost. The conflict is
                    // no answer to hand on, and nothing is deleted on a guess (AZ-M1).
                    Swap::Unknown => {
                        return Err(MetaError::OutcomeUnknown {
                            key: keys::MANIFEST.to_string(),
                        })
                    }
                }
            }
            Err(e) => {
                // The swap may have landed and only its answer got lost: a fresh read decides.
                match swap_outcome(bucket, old, new, &checkpoint_key, None) {
                    Swap::Landed(landed, version) => {
                        let whole = prove_new_set(bucket, new, &landed)?;
                        let removed =
                            remove_old(bucket, new, *landed, version, device, now, &whole)?;
                        return Ok(Resealed {
                            switched: true,
                            removed,
                        });
                    }
                    // A timeout, a lost connection - or a refusal for policy (a frozen drive, a
                    // quota, an expired session): the answer is the LAST request's the transport
                    // sent, and the first may be on its way to the bucket still; a read that
                    // comes before it lands says "not switched", and a checkpoint removed on
                    // that word leaves a manifest that names nothing (X-DELTA-SYNC6-2). The
                    // checkpoint stays; the next run finds the swap landed or lost, and an orphan
                    // is only space for the sweep. Only a 412 (above) is final.
                    // ARCH30-5: Refused is minted for a leaf's first and only attempt (A3).
                    Swap::Absent | Swap::Unknown => {}
                }
                return Err(e);
            }
        }
    }
    Err(MetaError::Contended {
        attempts: DEFAULT_ATTEMPTS,
    })
}

/// The manifest as a read-back after a swap whose answer is not the truth may believe it: its sealed
/// bytes and version, or `None` when nothing of it can be believed - the bucket cannot be read now, or
/// it says there is no manifest. THE derivation of that rule (X-DELTA-SYNC7-7: `MetaStore::swap_landed`,
/// for a commit and a checkpoint, and [`swap_outcome`], for the rotation, each wrote it, and disagreed
/// about a missing manifest): nobody removes the manifest, so "no such object" is a lagging replica, a
/// cache or a bucket that lost it - not to be believed with the removal of a log entry or a checkpoint
/// the manifest may name, nor with the delete of the old key's objects.
fn read_back_manifest<B: Bucket + ?Sized>(bucket: &B) -> Option<(Vec<u8>, Version)> {
    match bucket.read(keys::MANIFEST) {
        Ok(Some(found)) => Some(found),
        Ok(None) | Err(_) => None,
    }
}

/// What a read of the manifest says about the swap of [`reseal`] after it answered anything but
/// success.
enum Swap {
    /// The manifest opens with the new key and names this call's checkpoint: the swap landed,
    /// whatever it answered. The manifest and its version.
    Landed(Box<Manifest>, Option<Version>),
    /// A manifest that does not name the checkpoint - the old key's still, or another writer's
    /// of the new key: nothing of this call is in it.
    Absent,
    /// The manifest could not be read, or opens with neither key: nobody knows.
    Unknown,
}

/// Asks the bucket whether the swap that made the manifest `next` - the one naming
/// `checkpoint_key` - landed. After a swap whose outcome is unknown this decides, never the swap's
/// own error (X-DELTA-SYNC4-1, as `MetaStore::swap_landed` does for a commit).
fn swap_outcome<B: Bucket + ?Sized, O: Sealer, N: Sealer>(
    bucket: &B,
    old: &O,
    new: &N,
    checkpoint_key: &str,
    refused_at: Option<&str>,
) -> Swap {
    let Some((bytes, version)) = read_back_manifest(bucket) else {
        return Swap::Unknown;
    };
    // A swap that was refused (412) carried the version `refused_at`: a read that serves it again is a replica that
    // lags, and says nothing of whether the swap landed (X-DELTA-SYNC8-4).
    if refused_at == Some(version.as_str()) {
        return Swap::Unknown;
    }
    match open_json::<Manifest, N>(new, keys::MANIFEST, &bytes) {
        Ok(manifest)
            if manifest
                .checkpoint
                .as_ref()
                .is_some_and(|c| c.key == checkpoint_key) =>
        {
            Swap::Landed(Box::new(manifest), Some(version))
        }
        Ok(_) => Swap::Absent,
        Err(_) => match open_json::<Manifest, O>(old, keys::MANIFEST, &bytes) {
            Ok(_) => Swap::Absent,
            Err(_) => Swap::Unknown,
        },
    }
}

/// The proof that everything a manifest of the new key names is in the bucket and the checkpoint
/// opens with the new key: what step 3 of [`reseal`] rests on, for it deletes the only other copy of
/// the repository. Made by [`prove_new_set`] only (the field is private).
struct NewSet(());

/// Reads what `manifest` (sealed with `new`) names and says whether the new set is whole: the
/// checkpoint opens with `new` and is the manifest's, and every pack, index, log entry the manifest
/// names is there. A set that is not whole is no ground to delete the old one (X-DELTA-SYNC4-1: a
/// checkpoint a lost answer once removed left the old objects the only readable copy).
fn prove_new_set<B: Bucket + ?Sized, N: Sealer>(
    bucket: &B,
    new: &N,
    manifest: &Manifest,
) -> Result<NewSet, MetaError> {
    let Some(checkpoint) = manifest.checkpoint.as_ref() else {
        return Err(corrupt(
            keys::MANIFEST,
            "the re-sealed index names no checkpoint, so the objects of the old key are kept",
        ));
    };
    let Some((bytes, _)) = bucket.read(&checkpoint.key)? else {
        return Err(corrupt(
            &checkpoint.key,
            "the new checkpoint is missing from the storage, so the objects of the old key are kept",
        ));
    };
    let held: Checkpoint = open_json(new, &checkpoint.key, &bytes)?;
    if held.seq != checkpoint.seq {
        return Err(corrupt(
            &checkpoint.key,
            "the new checkpoint is not the one the manifest names, so the objects of the old key are kept",
        ));
    }
    for key in live_keys(manifest) {
        if key == keys::MANIFEST || key == checkpoint.key {
            continue;
        }
        if !bucket.exists(&key)? {
            return Err(corrupt(
                &key,
                "the new index names it and the storage has it not, so the objects of the old key are kept",
            ));
        }
    }
    Ok(NewSet(()))
}

/// Step 3 of [`reseal`]: deletes what `manifest` (sealed with `new`, past the switch) lists
/// as retired - the objects sealed with the old key - and a lease the new key does not open,
/// then swaps the manifest for one that lists none of them (a lost swap leaves them listed;
/// garbage collection drops the names of objects that are gone). An object that cannot be
/// deleted stops it: run again, it goes on. Only with the proof that the new set is whole
/// (`_whole`): the old objects are the only other copy.
fn remove_old<B: Bucket + ?Sized, N: Sealer>(
    bucket: &B,
    new: &N,
    manifest: Manifest,
    version: Option<Version>,
    device: &str,
    now: u64,
    _whole: &NewSet,
) -> Result<usize, MetaError> {
    let mut removed = 0;
    for retired in &manifest.retired {
        bucket.remove(&retired.key)?;
        removed += 1;
    }
    let lease = keys::lease(MAINTENANCE);
    if let Some((bytes, _)) = bucket.read(&lease)? {
        if open_json::<Lease, N>(new, &lease, &bytes).is_err() {
            bucket.remove(&lease)?;
            removed += 1;
        }
    }
    if let (false, Some(version)) = (manifest.retired.is_empty(), version) {
        let mut next = manifest;
        next.retired.clear();
        next.revision += 1;
        next.writer = device.to_string();
        next.updated_at = now;
        let sealed = seal_json(new, keys::MANIFEST, &next)?;
        match bucket.replace(keys::MANIFEST, &sealed, &version) {
            Ok(_) | Err(MetaError::Conflict { .. } | MetaError::Raced { .. }) => {}
            Err(e) => return Err(e),
        }
    }
    Ok(removed)
}

/// Whether `key` is an object a publish of a store writes: a log entry or a pack's object, a plain key
/// ([`crate::key::check_key`]). What a journal of leftovers may name, and nothing else - not the manifest, not
/// a lease, not a data object.
fn is_own_object(key: &str) -> bool {
    (key.starts_with(keys::LOG_DIR) || key.starts_with(keys::WAL_DIR))
        && crate::key::check_key(key).is_ok()
}

/// Every key the manifest names: itself, the live packs and their indexes, the
/// log entries, the checkpoint.
pub(super) fn live_keys(manifest: &Manifest) -> HashSet<String> {
    let mut live = HashSet::new();
    live.insert(keys::MANIFEST.to_string());
    for pack in &manifest.packs {
        live.insert(keys::pack(&pack.name));
        live.insert(keys::idx(&pack.name));
    }
    live.extend(manifest.log.iter().map(|entry| entry.key.clone()));
    if let Some(checkpoint) = &manifest.checkpoint {
        live.insert(checkpoint.key.clone());
    }
    live
}

/// A manifest this code can work with: its format, and a log without gaps from
/// the checkpoint to the head.
pub(super) fn check_manifest(manifest: &Manifest) -> Result<(), MetaError> {
    let key = keys::MANIFEST;
    if manifest.format != FORMAT {
        return Err(corrupt(key, format!("manifest format {}", manifest.format)));
    }
    if manifest.object_format != OBJECT_FORMAT {
        return Err(corrupt(
            key,
            format!("the object format {}", manifest.object_format),
        ));
    }
    let base = manifest.checkpoint.as_ref().map_or(0, |c| c.seq);
    if base > manifest.head_seq {
        return Err(corrupt(key, "a checkpoint after the head"));
    }
    let mut expected = base + 1;
    for entry in &manifest.log {
        if entry.seq != expected || !entry.key.starts_with(keys::LOG_DIR) {
            return Err(corrupt(key, "a log with a gap"));
        }
        expected += 1;
    }
    if expected != manifest.head_seq + 1 {
        return Err(corrupt(key, "a log that does not reach the head"));
    }
    Ok(())
}

/// Applies one entry to the state. A Push whose old values do not match is a
/// damaged log: its writer checked them against this very state.
fn apply(state: &mut RepoState, entry: &LogEntry, key: &str) -> Result<(), MetaError> {
    if entry.seq != state.head_seq + 1 {
        return Err(corrupt(key, "a log entry out of sequence"));
    }
    if entry.kind == EntryKind::Push {
        for update in &entry.updates {
            if state.refs.get(&update.name) != update.old.as_ref() {
                return Err(corrupt(key, format!("an update of {} from another value", update.name)));
            }
            match &update.new {
                Some(new) => {
                    state.refs.insert(update.name.clone(), new.clone());
                }
                None => {
                    state.refs.remove(&update.name);
                }
            }
        }
    }
    state.head_seq = entry.seq;
    Ok(())
}
