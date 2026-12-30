//! What goes through the metadata group's Raft log: metadata only, never file bytes.
//!
//! The leader stamps `created_at` / `at` into every entry before appending it, so every node applies the
//! same `LastModified`. Conditional writes are checked at apply time, in log order. Anything the
//! apply step depends on (quota, retention windows) travels inside the entry, so applying is
//! deterministic on every node.
//!
//! Two kinds of chunks exist side by side until the block code goes: block chunks name a locator
//! per slot, placed chunks (`epoch > 0`) name no disk at all, because the cluster map's placement
//! says where their shards are. A placed write commits with a [`Proof`]: the receipts of its
//! shards, which the leader checks and drops before the entry is logged.

use serde::{Deserialize, Serialize};

use crate::placement::liveness::{Liveness, Subject};
use crate::receipt::Receipt;

pub use azlin_contract::StoredBytes;

/// What a write is checked against when it applies. The leader sets it from its control state
/// before the entry is logged, so every node applies the same check. There is no "0 means no
/// quota": a write goes unchecked only when it says why.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum QuotaCheck {
    /// The bucket's quota. The write is refused when it would take the bucket's stored bytes and
    /// the parts of its unfinished uploads past it.
    Enforce(StoredBytes),
    /// No check, for a write the operator ordered.
    Exempt(ExemptReason),
}

/// Why a write goes past the quota check.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ExemptReason {
    /// A restore from the off-site copy: it brings back what the drive held, whatever its quota
    /// is now.
    OffsiteRestore,
}

impl QuotaCheck {
    /// The check for a bucket whose control row has `quota_bytes`; a bucket this node does not
    /// know, or a quota below zero, has room for nothing.
    pub fn of_quota(quota: Option<crate::units::ByteSize>) -> QuotaCheck {
        QuotaCheck::Enforce(StoredBytes(quota.unwrap_or_default().get()))
    }

    /// Whether a write is refused: the bucket holds `held` bytes, the write adds `adding` and
    /// frees `freeing` (the version or the part it replaces).
    pub fn refuses(self, held: u64, adding: u64, freeing: u64) -> bool {
        match self {
            QuotaCheck::Enforce(StoredBytes(quota)) => {
                held.saturating_add(adding).saturating_sub(freeing) > quota
            }
            QuotaCheck::Exempt(_) => false,
        }
    }
}

/// Where one piece lives: `(disk label, volume, offset, length, BLAKE3)` (§4.5).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Locator {
    pub disk: String,
    pub volume: u32,
    pub offset: u64,
    pub len: u32,
    pub blake3: [u8; 32],
}

/// One 4 MiB chunk. A block chunk has `pieces[slot]`, the locator on the node in that slot (None =
/// missing); piece `j` sits in slot `(j + rot) mod n`, so `rot` makes the chunk self-describing for
/// repair. A placed chunk has no pieces: its id names its placement group, and the map names the
/// group's disks.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChunkRef {
    pub id: [u8; 16],
    /// Bytes of object data in this chunk (the last chunk may be shorter).
    pub len: u32,
    /// Bytes per piece (the padded shard size).
    pub piece_len: u32,
    /// Block chunks only: how far the pieces are rotated over the slots.
    pub rot: u8,
    /// Block chunks only: where each piece is; empty for a placed chunk.
    pub pieces: Vec<Option<Locator>>,
    /// BLAKE3 of the chunk's bytes, for placed chunks: every rebuild and every decoded read checks
    /// its result against it, so a wrong parity shard shows up instead of spreading. Zero for
    /// block chunks (their pieces carry their own hashes).
    pub blake3: [u8; 32],
    /// The map epoch the chunk was placed under, a hint for readers whose map is newer; 0 marks a
    /// block chunk.
    pub epoch: u64,
}

impl ChunkRef {
    /// A placed chunk of `len` bytes: no locators, the shard length its 4+2 code gives.
    pub fn placed(id: [u8; 16], len: u32, blake3: [u8; 32], epoch: u64) -> ChunkRef {
        let shard = crate::shard::shard_len(len as usize, crate::placement::DATA_SHARDS);
        ChunkRef {
            id,
            len,
            // a shard is at most a quarter of a 4 MiB chunk plus padding, far below u32::MAX
            piece_len: u32::try_from(shard).unwrap_or(u32::MAX),
            rot: 0,
            pieces: Vec::new(),
            blake3,
            epoch: epoch.max(1),
        }
    }

    /// Whether the map places this chunk (no locators); block chunks have epoch 0.
    pub fn is_placed(&self) -> bool {
        self.epoch > 0
    }

    pub fn missing_slots(&self) -> impl Iterator<Item = usize> + '_ {
        self.pieces
            .iter()
            .enumerate()
            .filter(|(_, p)| p.is_none())
            .map(|(i, _)| i)
    }
    pub fn present(&self) -> usize {
        self.pieces.iter().filter(|p| p.is_some()).count()
    }
    pub fn piece_for_slot(&self, slot: usize) -> usize {
        let n = self.pieces.len();
        (slot + n - (self.rot as usize % n)) % n
    }
    pub fn slot_for_piece(&self, piece: usize) -> usize {
        (piece + self.rot as usize) % self.pieces.len()
    }
}

/// Object metadata as stored in `meta.db` and returned to the S3 layer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct ObjectMeta {
    /// Set by the state machine: the log index of the write (monotonic, unique per block).
    pub version: u64,
    pub size: crate::units::ByteSize,
    pub etag: String,
    pub content_type: Option<String>,
    pub user_meta: Vec<(String, String)>,
    /// Commit time (unix seconds), stamped by the leader: the S3 `LastModified`.
    pub created_at: i64,
    pub chunks: Vec<ChunkRef>,
    pub cache_control: Option<String>,
    pub content_disposition: Option<String>,
    pub content_encoding: Option<String>,
    /// The time this version was deleted or overwritten (tombstone, D38), `None` while current.
    pub deleted_at: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PartMeta {
    pub number: u32,
    pub size: crate::units::ByteSize,
    pub etag: String,
    pub chunks: Vec<ChunkRef>,
    pub at: i64,
}

/// What a placed write brings to its commit: the session its chunk ids come from and the
/// receipts of its shards. The leader checks the receipts against the map (five per chunk on
/// candidate disks, the datacenter limit), records which positions had none, then empties
/// `receipts` and sets `checked` before the entry is logged, so the log stays small and every
/// voter applies the same thing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct Proof {
    /// The upload session the chunk ids come from; the commit ends it and frees its reservation.
    pub session: [u8; 16],
    /// Which object of the session this is (0 for an ingest server's write): chunk i must have
    /// the id `ingest::chunk_id(nonce, object, i)`, so the cleanup of a failed session finds
    /// every chunk it could have written.
    pub object: u32,
    /// The shards' receipts as the writer collected them; empty once the leader checked them.
    pub receipts: Vec<Receipt>,
    /// Chunks saved with a position missing: (chunk id, bitmap of the positions without a
    /// receipt). Filled by the leader; the repair takes them from the `degraded` table.
    pub missing: Vec<([u8; 16], u8)>,
    /// Each chunk's saved shards as the valid receipts name them (position, disk, BLAKE3).
    /// Filled by the leader; meta.db keeps them for the check that compares the disks with what
    /// was acknowledged.
    pub shards: Vec<([u8; 16], Vec<crate::ingest::ShardRecord>)>,
    /// Set by the leader after the check. Apply refuses a placed commit without it, so no path
    /// around the check can commit unproven chunks.
    pub checked: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum RaftRequest {
    Put {
        bucket: String,
        key: String,
        meta: ObjectMeta,
        if_match: Option<String>,
        if_none_match_any: bool,
        /// The leader stamps the bucket's quota from its control state.
        quota: QuotaCheck,
    },
    Delete {
        bucket: String,
        key: String,
        at: i64,
        if_match: Option<String>,
    },
    MultipartCreate {
        bucket: String,
        key: String,
        upload_id: String,
        content_type: Option<String>,
        user_meta: Vec<(String, String)>,
        at: i64,
    },
    PartPut {
        bucket: String,
        upload_id: String,
        part: PartMeta,
        /// A part's bytes count against the quota until its upload ends.
        quota: QuotaCheck,
    },
    MultipartComplete {
        bucket: String,
        key: String,
        upload_id: String,
        parts: Vec<(u32, String)>,
        at: i64,
        if_match: Option<String>,
        if_none_match_any: bool,
        quota: QuotaCheck,
    },
    MultipartAbort {
        bucket: String,
        upload_id: String,
        at: i64,
    },
    /// A repaired or relocated piece (§5): the chunk's locator for `slot` changes.
    PieceRelocated {
        chunk_id: [u8; 16],
        slot: u32,
        locator: Option<Locator>,
    },
    BucketPurge {
        bucket: String,
        at: i64,
    },
    /// Restore deleted or overwritten versions (D38): the latest version of each key under `prefix`
    /// as of `as_of` becomes current again.
    Restore {
        bucket: String,
        prefix: String,
        as_of: i64,
        at: i64,
    },
    /// Retention tick proposed by the leader once a day (and in tests on demand): tombstones older
    /// than the bucket's window are purged, uploads older than `uploads_before` aborted, tombstones
    /// older than `cold_before` flagged cold. Never purges earlier than the window allows (D48).
    Retention {
        at: i64,
        uploads_before: i64,
        cold_before: i64,
        /// `(bucket, purge_before)`: tombstones with `deleted_at < purge_before` go.
        purge: Vec<(String, i64)>,
    },
    /// Pieces of cold chunks moved into cold volumes by the node in `slot`.
    ColdMoved {
        slot: u32,
        moves: Vec<([u8; 16], Locator)>,
    },
    /// No-op entry (leadership, linearizable reads in tests).
    Noop,
    /// Opens an upload session for a placed write: the nonce its chunk ids come from, bytes held
    /// against the quota until it commits, aborts or expires, and how many chunk ids it may use
    /// (so an expired session's possible chunks can be found again for cleanup).
    SessionOpen {
        bucket: String,
        session: [u8; 16],
        nonce: [u8; 32],
        reserved: u64,
        chunk_limit: u32,
        /// How long it stays open after `at`.
        ttl_secs: i64,
        at: i64,
        /// The leader stamps the bucket's quota; the open sessions' bytes count against it.
        quota: QuotaCheck,
        /// The key the write replaces when it commits: the session holds only what it adds over
        /// that version, so a full drive can still rewrite an object of the same size.
        #[serde(default)]
        replaces: Option<String>,
    },
    /// Ends a session without a commit (the body broke off, too few shards were saved): its chunk
    /// ids become orphans for the garbage collection.
    SessionAbort {
        session: [u8; 16],
        at: i64,
    },
    /// An object written in placed storage: what `Put` carries, plus the proof.
    Commit {
        bucket: String,
        key: String,
        meta: ObjectMeta,
        if_match: Option<String>,
        if_none_match_any: bool,
        quota: QuotaCheck,
        proof: Proof,
    },
    /// One part of a multipart upload written in placed storage.
    PartCommit {
        bucket: String,
        upload_id: String,
        part: PartMeta,
        quota: QuotaCheck,
        proof: Proof,
    },
    /// What a server knows about liveness: a server reports its own disks (from its engine's
    /// overlay), the leader its judgement of the other servers and the datacenters. A report
    /// replaces what the same reporter said before; a reporting server is up.
    Liveness {
        reporter: u32,
        at: i64,
        entries: Vec<LiveFact>,
    },
    /// The metadata group's founding entry: the random id a new group is known by, which keeps
    /// its off-site copy apart from every other group's (versions are log indexes, and a new
    /// group's restart near 1). The first one applied wins; later ones change nothing.
    FoundGroup {
        id: String,
    },
    /// A write through a share (S14): `inner` is a `Put`, `Commit`, `MultipartComplete`,
    /// `SessionOpen`, `PartPut` or `PartCommit` whose bytes count against share `share` (what its
    /// grantee pays for), never against the bucket owner's quota, and must fit in `cap_bytes`:
    /// the grant's cap, filled in by the leader from its control state. Appended last, so the
    /// entries before it keep their encoding.
    Charged {
        share: String,
        cap_bytes: u64,
        inner: Box<RaftRequest>,
    },
    /// The garbage collection's end of its delete queues (M31, planning/architecture.md §2.16): the rows of
    /// `deletes` (chunks nobody references, refcount 0) and `orphans` (sessions that ended
    /// without a commit) queued before `before` go. Every server dropped their shards long
    /// before (it does so within minutes of the row); a server that was down all that time
    /// keeps strays for the Bloom sweep. The leader proposes it alone, from its own clock.
    /// Protocol 2.
    GcDone {
        before: i64,
    },
    /// The disks a server's disk monitor advises draining (REVIEW27 R07): every server's PG
    /// engine and writers treat them as draining, so the groups another server acts for move
    /// their positions off them too, before the signed map marks them. A report replaces what
    /// its reporter said before; an empty one withdraws it. Only the reporter's own disks.
    /// Protocol 3.
    DrainAdvice {
        reporter: u32,
        at: i64,
        disks: Vec<u32>,
    },
    /// A bucket move's sweep after its switch (OD21): the key's current version is deleted, as
    /// [`RaftRequest::Delete`] deletes it, only while it is the mover's copy - its user metadata
    /// names [`MOVED_META`], which only the operator's credential writes ([`moved_copy`]). A
    /// client's write on the new block is never taken for it, whatever its time: answered
    /// `PreconditionFailed` and kept. Protocol 4.
    DeleteMoved {
        bucket: String,
        key: String,
        at: i64,
    },
    /// A bucket move's late write after its switch (OD21): `inner` (a Put, Commit or
    /// MultipartComplete of one key) is applied only while the key's current version is the
    /// mover's copy ([`moved_copy`]), checked in this same entry, else `PreconditionFailed`: a
    /// client's write in between, whatever its bytes, is never overwritten, and a key deleted
    /// since stays deleted. Protocol 5.
    PutIfMoved {
        inner: Box<RaftRequest>,
    },
    /// An entry as the leader logs it once every node of the group reads protocol 6 (RF4):
    /// `inner` under the request id its first proposer drew, with the server that proposed it
    /// (`from`, 0 where the connection proved nobody) and the leader's time, both filled in by
    /// the leader. One request id applies once: the same entry proposed again (a forward retried
    /// after a timeout or an election, an operator's restore proposed again by a new leader) or
    /// applied late gets the first answer and changes nothing (K2-3, K2-4). Apply checks
    /// `inner`'s [`Origin`] against `from` (K12-1); an abort of a session not open yet ends it
    /// for good (K2-1). Protocol 6.
    Proposed {
        id: [u8; 16],
        from: u64,
        at: i64,
        inner: Box<RaftRequest>,
    },
    /// One page of a bucket's purge (K7-2): at most `limit` of its versions (in key and version
    /// order), then, once none is left, its uploads and its counters, as [`RaftRequest::BucketPurge`]
    /// purges them in one entry. That one entry held every replica's apply mutex for minutes and
    /// all its rows in memory at once; a replica that ran out of memory applied it again after its
    /// restart, a crash loop on every node. The leader proposes pages until one says nothing is
    /// left. Protocol 6.
    PurgeBucketPage {
        bucket: String,
        at: i64,
        limit: u32,
    },
    /// One page of the retention tick (K7-2): what [`RaftRequest::Retention`] does, at most `limit`
    /// rows of it all told (versions purged, versions flagged cold, uploads aborted, sessions
    /// ended, purge log rows dropped). Protocol 6.
    RetentionPage {
        at: i64,
        uploads_before: i64,
        cold_before: i64,
        purge: Vec<(String, i64)>,
        limit: u32,
    },
    /// One page of a restore (K7-2): what [`RaftRequest::Restore`] does, for at most `limit` keys
    /// of `prefix` in key order after `after` (none: from the first). Protocol 6.
    RestorePage {
        bucket: String,
        prefix: String,
        as_of: i64,
        at: i64,
        after: Option<String>,
        limit: u32,
    },
    /// An off-site restore's write of one key (ST-34): `inner` (a Put, Commit or
    /// MultipartComplete of that key) applies only while the key has no version at all, live or
    /// deleted, checked in this same entry; else `PreconditionFailed` (a placed commit's session
    /// ends then). The restore's own check runs before its commit is proposed, and a client's
    /// delete committed in between let If-None-Match: * (which sees live versions only) pass, so
    /// the deleted key came back. Protocol 6.
    PutIfAbsent {
        inner: Box<RaftRequest>,
    },
    /// The piece of `slot` marked missing, as [`RaftRequest::PieceRelocated`] with no locator
    /// does, only while the chunk keeps at least `k` other locators (the block's layout, which
    /// the leader fills in), checked in apply; else `PreconditionFailed` and nothing changes.
    /// The leader's own check reads meta.db before the entry and keeps its marks in flight in
    /// memory: two marks of one chunk across a leader change both passed it and left the chunk
    /// below k (ARCH27 PATTERN keep-k). The leader sets `k` whoever proposed it. Protocol 7.
    PieceMissing {
        chunk_id: [u8; 16],
        slot: u32,
        k: u32,
    },
    /// Several entries in one: the leader puts the ones together that came in the same moment, so
    /// that they cost one write to the disks of the group and not one each. Every one of them is
    /// complete, with its request id and its time, and gets an answer of its own, in the same
    /// order ([`RaftResponse::Batch`]). One that is refused does not stop the others.
    ///
    /// Only the leader makes one. Another batch inside it is refused, and so is the second write
    /// of one object: the version of an object is the number of its entry, and both would have
    /// the same. Protocol 8.
    Batch {
        requests: Vec<RaftRequest>,
    },
    /// An order of the registry of accounts, and the change of objects that belongs to it: both
    /// are written or none. Example: a phone sends the next entry of a drive in the same second in
    /// which it is taken out of the account. Its entry and the row that says how far the drive has
    /// come are there together, or neither is.
    ///
    /// `order` is a command of azlin-registry in the bytes of that crate. It builds on this one,
    /// so its types cannot stand here. The objects are changed only after the registry said yes.
    /// The answer is [`RaftResponse::Registry`], or the answer about the objects alone when they
    /// could not be changed. Protocol 9.
    Registry {
        from: OrderFrom,
        at: i64,
        /// What the servers say about `at`. The leader writes both.
        sure: Sure,
        order: Vec<u8>,
        objects: Option<Box<RaftRequest>>,
    },
    /// `inner`, which somebody asked for, and by which right. The server that he talks to looked
    /// that right up before it took his question. Here it is looked up again, in the step in which
    /// `inner` applies: whoever was taken out in between changes nothing, and the answer is
    /// [`RaftResponse::RightGone`]. What a server does for itself, such as clearing away an upload
    /// that nobody finished, does not stand in one of these.
    ///
    /// `by` has the bytes of azlin-registry, as `order` in [`RaftRequest::Registry`]. Protocol 9.
    Asked {
        by: Vec<u8>,
        inner: Box<RaftRequest>,
    },
}

/// Who may have the leader log an order of the registry ([`RaftRequest::Registry`]). It has to say
/// the same as the order itself, or the order is refused where it applies.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum OrderFrom {
    /// Somebody asked a server for it, or a service did. Any server of the group passes it on.
    Somebody,
    /// The cluster itself: its regular work and the keys of the group. Only the leader's own
    /// counts.
    Leader,
}

/// Whether the servers of the group agree on the time that stands in an entry.
///
/// An entry whose time is not agreed neither begins nor ends a wait. Everything else in it counts, so a cluster that
/// cannot ask for the time goes on saving files.
///
/// Example: a thief has Anna's paper code and asks for a new device, which takes 48 hours so that she can say no. He
/// cuts the servers off from the time servers and sends them a false time. The files go on, and his device waits.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Sure {
    /// More than half of the voters say that this time has passed, by clocks that fit the signed time.
    Agreed,
    /// They do not, or too few of them know how late it is.
    NotAgreed,
}

/// The service's own object metadata (the contract's): `x-amz-meta-azlin-...` names, which only
/// the operator's credential writes ([`is_service_metadata`]), among them the mark a bucket
/// move's copy carries ([`MOVED_HEADER`]).
pub use azlin_contract::{is_service_metadata, MOVED_HEADER, SERVICE_METADATA_PREFIX};

/// The user metadata name of a bucket move's copy as the store keeps it: [`MOVED_HEADER`]
/// without its `x-amz-meta-`, its value the move's knob (`<src>:<time>:<dst>`, for whoever reads
/// it). Only the operator's credential writes it: the S3 front drops the service's metadata from
/// everyone else's PUT, copy and multipart upload, so an object that carries it was written by a
/// mover ([`RaftRequest::DeleteMoved`]).
pub const MOVED_META: &str = "azlin-moved";

/// The header of a DeleteObject that is a move's sweep: the front proposes
/// [`RaftRequest::DeleteMoved`] for it, and only from the operator's credential.
pub const IF_MOVED_HEADER: &str = "x-azlin-if-moved";

/// Whether user metadata marks a mover's copy ([`MOVED_META`], in any case).
pub fn moved_copy(user_meta: &[(String, String)]) -> bool {
    user_meta
        .iter()
        .any(|(k, _)| k.eq_ignore_ascii_case(MOVED_META))
}

/// One liveness fact as the Raft log carries it. The placement's own types are tagged for JSON,
/// which the log's binary encoding cannot read back, so the log has these plain twins.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct LiveFact {
    pub subject: LiveSubject,
    pub state: LiveState,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum LiveSubject {
    Disk(u32),
    Server(u32),
    Dc(u32),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum LiveState {
    Up,
    Down { since: i64, io_errors: bool },
    Maintenance { until: i64 },
}

impl From<(Subject, Liveness)> for LiveFact {
    fn from((s, l): (Subject, Liveness)) -> LiveFact {
        LiveFact {
            subject: match s {
                Subject::Disk(d) => LiveSubject::Disk(d),
                Subject::Server(v) => LiveSubject::Server(v),
                Subject::Dc(d) => LiveSubject::Dc(d),
            },
            state: match l {
                Liveness::Up => LiveState::Up,
                Liveness::Down { since, io_errors } => LiveState::Down { since, io_errors },
                Liveness::Maintenance { until } => LiveState::Maintenance { until },
            },
        }
    }
}

impl LiveFact {
    /// The fact in the placement's types.
    pub fn pair(&self) -> (Subject, Liveness) {
        let s = match self.subject {
            LiveSubject::Disk(d) => Subject::Disk(d),
            LiveSubject::Server(v) => Subject::Server(v),
            LiveSubject::Dc(d) => Subject::Dc(d),
        };
        let l = match self.state {
            LiveState::Up => Liveness::Up,
            LiveState::Down { since, io_errors } => Liveness::Down { since, io_errors },
            LiveState::Maintenance { until } => Liveness::Maintenance { until },
        };
        (s, l)
    }
}

/// How far the group's leader time may be ahead of a leader's clock and still be stamped
/// (K8-8). Within it a new leader whose clock is a little behind stamps the group's time, so the
/// times in the log never go back; past it one of the clocks is wrong (the time sync alert says
/// which) and the leader stamps its own rather than carry a wrong time forward for good.
pub const LEADER_TIME_LEAD_MAX: i64 = 600;

/// The time a leader stamps into an entry (K8-8): its clock `now`, but no earlier than the
/// group's leader time `floor` (the latest time an applied entry carries) while that is at most
/// [`LEADER_TIME_LEAD_MAX`] ahead.
pub fn leader_stamp(now: i64, floor: i64) -> i64 {
    if floor > now && floor.saturating_sub(now) <= LEADER_TIME_LEAD_MAX {
        floor
    } else {
        now
    }
}

/// Who may have the leader log an entry: the authority table (RF4, K12), one row per variant
/// ([`RaftRequest::origin`]). The leader checks it where a peer's proposal comes in
/// (`/rpc/propose`), and apply checks it again from a [`RaftRequest::Proposed`] entry's `from`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Origin {
    /// The leader's own ticks: retention, a cancelled bucket's purge, the GC's end of its
    /// queues, the group's founding entry, a no-op. Never from a peer.
    Leader,
    /// An order the operator gave and the leader carries out: a restore request the token
    /// server signed and the leader reads from the control plane. Never from a peer.
    Operator,
    /// A server speaking for itself: only the server the entry names may send it.
    Reporter(Speaker),
    /// Only the server that opened the upload session the entry names: its commit, its abort.
    Opener([u8; 16]),
    /// A client's write or a reader's finding: any server of the group forwards it.
    Member,
}

/// The server a report speaks for ([`Origin::Reporter`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Speaker {
    /// The server in this slot of the block (the block store's slots).
    Slot(u32),
    /// The server with this node id.
    Server(u32),
}

/// The Raft protocol this build speaks: every [`RaftRequest`] variant it reads, as its number.
/// A variant's encoding never changes (the golden fixtures in `tests/raft_golden_tests.rs` pin
/// each one); a new shape is a new variant, appended last, with this raised by one and the
/// variant given the new number in [`RaftRequest::protocol`] (OD20, M48).
///
/// 1: every variant up to [`RaftRequest::Charged`]. 2: [`RaftRequest::GcDone`].
/// 3: [`RaftRequest::DrainAdvice`]. 4: [`RaftRequest::DeleteMoved`]. 5:
/// [`RaftRequest::PutIfMoved`]. 6: [`RaftRequest::Proposed`], [`RaftRequest::PurgeBucketPage`],
/// [`RaftRequest::RetentionPage`], [`RaftRequest::RestorePage`] (RF4), [`RaftRequest::PutIfAbsent`]
/// (ST-34). 7: [`RaftRequest::PieceMissing`]. 8: [`RaftRequest::Batch`]. 9:
/// [`RaftRequest::Registry`], [`RaftRequest::Asked`].
pub const PROTOCOL: u32 = 9;

/// The protocol of [`RaftRequest::Registry`] and [`RaftRequest::Asked`].
pub const REGISTRY_PROTOCOL: u32 = 9;

/// The protocol of [`RaftRequest::Batch`]: a leader puts entries together once every node of the
/// group speaks it, and logs each one alone before.
pub const BATCH_PROTOCOL: u32 = 8;

/// The protocol of [`RaftRequest::PieceMissing`]: a leader logs a missing mark as one once every
/// node of the group speaks it, and as a `PieceRelocated` before.
pub const KEEP_K_PROTOCOL: u32 = 7;

/// The protocol of [`RaftRequest::Proposed`]: a leader puts its entries under their request ids
/// once every node of the group speaks it, and proposes them as they are before.
pub const PROPOSED_PROTOCOL: u32 = 6;

/// The protocol of the paged purge, retention and restore entries (K7-2): a leader proposes them
/// once every node of the group speaks it, and the whole entries before.
pub const PAGED_PROTOCOL: u32 = 6;

/// How long a request id answers again with its first answer ([`RaftRequest::Proposed`]): as
/// long as an upload session stays open, far past any retry or late apply.
pub const REQUEST_TTL_SECS: crate::units::Secs = SESSION_SECS;

/// A request id drawn at random, for an entry proposed once.
pub fn new_request_id() -> [u8; 16] {
    let mut id = [0u8; 16];
    crate::random_bytes(&mut id);
    id
}

/// The request id of an entry that stands for a thing with an id of its own (`what`, e.g. an
/// operator's restore request): every proposer, every leader, derives the same, so the thing
/// applies once however often it is proposed (K2-4).
pub fn request_id_of(what: &str) -> [u8; 16] {
    let mut h = blake3::Hasher::new();
    h.update(b"azlin raft request id\0");
    h.update(what.as_bytes());
    let hash = h.finalize();
    let mut id = [0u8; 16];
    for (d, b) in id.iter_mut().zip(hash.as_bytes()) {
        *d = *b;
    }
    id
}

/// The request id the leader logs `inner` under ([`RaftRequest::Proposed`]), from the id `id`
/// its proposer `from` sent: a server's entry gets an id within that server's own space (the
/// proposer the connection proved), so no server can take another's id first, and none can take
/// an id the leader derives for an entry only it proposes (an operator's restore,
/// [`request_id_of`]): those keep the id they came with, as only the leader logs them.
pub fn scoped_request_id(id: [u8; 16], from: u64, inner: &RaftRequest) -> [u8; 16] {
    if matches!(inner.origin(), Origin::Leader | Origin::Operator) {
        return id;
    }
    let mut h = blake3::Hasher::new();
    h.update(b"azlin raft request id of a server\0");
    h.update(&from.to_be_bytes());
    h.update(&id);
    let hash = h.finalize();
    let mut out = [0u8; 16];
    for (d, b) in out.iter_mut().zip(hash.as_bytes()) {
        *d = *b;
    }
    out
}

/// The protocol a bucket move's switch and sweep need on every node of both blocks: DeleteMoved
/// and PutIfMoved (OD21). A move waits for it before its freeze.
pub const MOVE_PROTOCOL: u32 = 5;
const _: () = assert!(
    MOVE_PROTOCOL <= PROTOCOL,
    "a move needs no protocol a node does not speak"
);

/// The protocol of a node that does not say which one it speaks: every release before the
/// version gate reads the variants up to [`RaftRequest::Charged`].
pub const PROTOCOL_BASE: u32 = 1;

/// Whether a leader may propose an entry that needs protocol `need`: every node of the group
/// (`members`, voters and learners: each one applies it) must speak at least that much.
/// `speaks` says what a member said (none: it did not say yet, [`PROTOCOL_BASE`]). Why not,
/// otherwise.
pub fn protocol_gate(
    need: u32,
    members: impl IntoIterator<Item = u64>,
    speaks: impl Fn(u64) -> Option<u32>,
) -> Result<(), String> {
    if need <= PROTOCOL_BASE {
        return Ok(());
    }
    let behind: Vec<String> = members
        .into_iter()
        .filter_map(|m| match speaks(m) {
            Some(p) if p < need => Some(format!("node {m} speaks {p}")),
            // a member nobody heard speaks the base protocol, and the text says that is a guess
            None => Some(format!("node {m} has not said which protocol it speaks")),
            Some(_) => None,
        })
        .collect();
    if behind.is_empty() {
        return Ok(());
    }
    Err(format!(
        "this entry needs Raft protocol {need} and not every node of the group runs a release that reads it ({}): it is refused until every one does (upgrade them all first)",
        behind.join(", ")
    ))
}

impl RaftRequest {
    pub fn bucket(&self) -> Option<&str> {
        match self {
            RaftRequest::Put { bucket, .. }
            | RaftRequest::Delete { bucket, .. }
            | RaftRequest::DeleteMoved { bucket, .. }
            | RaftRequest::MultipartCreate { bucket, .. }
            | RaftRequest::PartPut { bucket, .. }
            | RaftRequest::MultipartComplete { bucket, .. }
            | RaftRequest::MultipartAbort { bucket, .. }
            | RaftRequest::BucketPurge { bucket, .. }
            | RaftRequest::Restore { bucket, .. }
            | RaftRequest::SessionOpen { bucket, .. }
            | RaftRequest::Commit { bucket, .. }
            | RaftRequest::PartCommit { bucket, .. }
            | RaftRequest::PurgeBucketPage { bucket, .. }
            | RaftRequest::RestorePage { bucket, .. } => Some(bucket),
            RaftRequest::Charged { inner, .. }
            | RaftRequest::PutIfMoved { inner }
            | RaftRequest::PutIfAbsent { inner }
            | RaftRequest::Asked { inner, .. }
            | RaftRequest::Proposed { inner, .. } => inner.bucket(),
            RaftRequest::Registry { objects, .. } => objects.as_ref()?.bucket(),
            _ => None,
        }
    }

    /// The object key a write names: the key it writes or deletes, or the one an upload session
    /// replaces. None for an entry of no single key (a part names its upload, not a key).
    /// Every variant is named here (no `_` arm): a new one does not compile until it says
    /// whether it names a key, which a share's write is checked against (K12-1).
    pub fn key(&self) -> Option<&str> {
        match self {
            RaftRequest::Put { key, .. }
            | RaftRequest::Delete { key, .. }
            | RaftRequest::DeleteMoved { key, .. }
            | RaftRequest::MultipartCreate { key, .. }
            | RaftRequest::MultipartComplete { key, .. }
            | RaftRequest::Commit { key, .. } => Some(key),
            RaftRequest::SessionOpen { replaces, .. } => replaces.as_deref(),
            RaftRequest::Charged { inner, .. }
            | RaftRequest::PutIfMoved { inner }
            | RaftRequest::PutIfAbsent { inner }
            | RaftRequest::Asked { inner, .. }
            | RaftRequest::Proposed { inner, .. } => inner.key(),
            RaftRequest::Registry { objects, .. } => objects.as_ref()?.key(),
            // a part and an upload's abort name their upload (its key is in meta.db's uploads)
            RaftRequest::PartPut { .. }
            | RaftRequest::PartCommit { .. }
            | RaftRequest::MultipartAbort { .. } => None,
            // whole buckets, prefixes, chunks, sessions, servers: no single key
            RaftRequest::PieceRelocated { .. }
            | RaftRequest::BucketPurge { .. }
            | RaftRequest::Restore { .. }
            | RaftRequest::Retention { .. }
            | RaftRequest::ColdMoved { .. }
            | RaftRequest::Noop
            | RaftRequest::SessionAbort { .. }
            | RaftRequest::Liveness { .. }
            | RaftRequest::FoundGroup { .. }
            | RaftRequest::GcDone { .. }
            | RaftRequest::DrainAdvice { .. }
            | RaftRequest::PurgeBucketPage { .. }
            | RaftRequest::RetentionPage { .. }
            | RaftRequest::RestorePage { .. }
            | RaftRequest::PieceMissing { .. } => None,
            // each entry in it names its own
            RaftRequest::Batch { .. } => None,
        }
    }

    /// What the entry asks for, without what the leader fills in (its time, the quota it stamps,
    /// a share's cap, the checked receipts): BLAKE3 of that. One request id answers only the
    /// entry it was drawn for (RF4): the same entry proposed again has the same fingerprint,
    /// another one under that id has another.
    pub fn fingerprint(&self) -> [u8; 32] {
        let mut bare = self.clone();
        bare.stamp(0, Sure::NotAgreed);
        if let Some((_, quota)) = bare.quota_mut() {
            *quota = QuotaCheck::Enforce(StoredBytes(0));
        }
        if let Some((_, _, proof)) = bare.proof_mut() {
            proof.receipts.clear();
            proof.missing.clear();
            proof.shards.clear();
            proof.checked = false;
        }
        bare.zero_caps();
        let bytes = postcard::to_allocvec(&bare).unwrap_or_default();
        *blake3::hash(&bytes).as_bytes()
    }

    /// A share's cap set to 0 wherever it is (the leader fills it from the grant).
    fn zero_caps(&mut self) {
        match self {
            RaftRequest::Charged {
                cap_bytes, inner, ..
            } => {
                *cap_bytes = 0;
                inner.zero_caps();
            }
            RaftRequest::PutIfMoved { inner }
            | RaftRequest::PutIfAbsent { inner }
            | RaftRequest::Asked { inner, .. }
            | RaftRequest::Proposed { inner, .. } => inner.zero_caps(),
            RaftRequest::Registry {
                objects: Some(objects),
                ..
            } => objects.zero_caps(),
            _ => {}
        }
    }

    /// The variant's name, for refusals and events.
    pub fn kind(&self) -> &'static str {
        match self {
            RaftRequest::Put { .. } => "Put",
            RaftRequest::Delete { .. } => "Delete",
            RaftRequest::MultipartCreate { .. } => "MultipartCreate",
            RaftRequest::PartPut { .. } => "PartPut",
            RaftRequest::MultipartComplete { .. } => "MultipartComplete",
            RaftRequest::MultipartAbort { .. } => "MultipartAbort",
            RaftRequest::PieceRelocated { .. } => "PieceRelocated",
            RaftRequest::BucketPurge { .. } => "BucketPurge",
            RaftRequest::Restore { .. } => "Restore",
            RaftRequest::Retention { .. } => "Retention",
            RaftRequest::ColdMoved { .. } => "ColdMoved",
            RaftRequest::Noop => "Noop",
            RaftRequest::SessionOpen { .. } => "SessionOpen",
            RaftRequest::SessionAbort { .. } => "SessionAbort",
            RaftRequest::Commit { .. } => "Commit",
            RaftRequest::PartCommit { .. } => "PartCommit",
            RaftRequest::Liveness { .. } => "Liveness",
            RaftRequest::FoundGroup { .. } => "FoundGroup",
            RaftRequest::Charged { .. } => "Charged",
            RaftRequest::GcDone { .. } => "GcDone",
            RaftRequest::DrainAdvice { .. } => "DrainAdvice",
            RaftRequest::DeleteMoved { .. } => "DeleteMoved",
            RaftRequest::PutIfMoved { .. } => "PutIfMoved",
            RaftRequest::Proposed { .. } => "Proposed",
            RaftRequest::PurgeBucketPage { .. } => "PurgeBucketPage",
            RaftRequest::RetentionPage { .. } => "RetentionPage",
            RaftRequest::RestorePage { .. } => "RestorePage",
            RaftRequest::PutIfAbsent { .. } => "PutIfAbsent",
            RaftRequest::PieceMissing { .. } => "PieceMissing",
            RaftRequest::Batch { .. } => "Batch",
            RaftRequest::Registry { .. } => "Registry",
            RaftRequest::Asked { .. } => "Asked",
        }
    }

    /// Who may have the leader log this entry: the authority table (RF4, K12). Every variant
    /// has its row here; a new one does not compile until it has one. A write inside a
    /// [`RaftRequest::Charged`] or a [`RaftRequest::PutIfMoved`] is the write's.
    pub fn origin(&self) -> Origin {
        match self {
            // a client's write, which the server that took it forwards
            RaftRequest::Put { .. }
            | RaftRequest::Delete { .. }
            | RaftRequest::MultipartCreate { .. }
            | RaftRequest::PartPut { .. }
            | RaftRequest::MultipartComplete { .. }
            | RaftRequest::MultipartAbort { .. }
            | RaftRequest::SessionOpen { .. }
            | RaftRequest::DeleteMoved { .. } => Origin::Member,
            // a rebuilt piece is recorded by the server that holds it; any reader marks one
            // missing (the leader keeps k locators per chunk, whoever asks)
            RaftRequest::PieceRelocated {
                slot,
                locator: Some(_),
                ..
            }
            | RaftRequest::ColdMoved { slot, .. } => Origin::Reporter(Speaker::Slot(*slot)),
            RaftRequest::PieceRelocated { locator: None, .. }
            | RaftRequest::PieceMissing { .. } => Origin::Member,
            RaftRequest::Liveness { reporter, .. } | RaftRequest::DrainAdvice { reporter, .. } => {
                Origin::Reporter(Speaker::Server(*reporter))
            }
            RaftRequest::SessionAbort { session, .. } => Origin::Opener(*session),
            RaftRequest::Commit { proof, .. } | RaftRequest::PartCommit { proof, .. } => {
                Origin::Opener(proof.session)
            }
            RaftRequest::BucketPurge { .. }
            | RaftRequest::Retention { .. }
            | RaftRequest::Noop
            | RaftRequest::FoundGroup { .. }
            | RaftRequest::GcDone { .. }
            | RaftRequest::PurgeBucketPage { .. }
            | RaftRequest::RetentionPage { .. }
            // who sent each entry in it stands in that entry
            | RaftRequest::Batch { .. } => Origin::Leader,
            RaftRequest::Restore { .. } | RaftRequest::RestorePage { .. } => Origin::Operator,
            RaftRequest::Charged { inner, .. }
            | RaftRequest::PutIfMoved { inner }
            | RaftRequest::PutIfAbsent { inner }
            | RaftRequest::Asked { inner, .. }
            | RaftRequest::Proposed { inner, .. } => inner.origin(),
            // a commit beside an order is still one of the server that opened its session
            RaftRequest::Registry { from, objects, .. } => match (from, objects) {
                (OrderFrom::Leader, _) => Origin::Leader,
                (OrderFrom::Somebody, Some(objects)) => objects.origin(),
                (OrderFrom::Somebody, None) => Origin::Member,
            },
        }
    }

    /// The Raft protocol a node must speak to read this entry ([`PROTOCOL`]). Every variant is
    /// named here: a new one does not compile until it has its number (and its fixture).
    pub fn protocol(&self) -> u32 {
        match self {
            RaftRequest::Put { .. }
            | RaftRequest::Delete { .. }
            | RaftRequest::MultipartCreate { .. }
            | RaftRequest::PartPut { .. }
            | RaftRequest::MultipartComplete { .. }
            | RaftRequest::MultipartAbort { .. }
            | RaftRequest::PieceRelocated { .. }
            | RaftRequest::BucketPurge { .. }
            | RaftRequest::Restore { .. }
            | RaftRequest::Retention { .. }
            | RaftRequest::ColdMoved { .. }
            | RaftRequest::Noop
            | RaftRequest::SessionOpen { .. }
            | RaftRequest::SessionAbort { .. }
            | RaftRequest::Commit { .. }
            | RaftRequest::PartCommit { .. }
            | RaftRequest::Liveness { .. }
            | RaftRequest::FoundGroup { .. } => PROTOCOL_BASE,
            RaftRequest::Charged { inner, .. } => inner.protocol().max(PROTOCOL_BASE),
            RaftRequest::GcDone { .. } => 2,
            RaftRequest::DrainAdvice { .. } => 3,
            RaftRequest::DeleteMoved { .. } => 4,
            RaftRequest::PutIfMoved { inner } => inner.protocol().max(5),
            RaftRequest::Proposed { inner, .. } => inner.protocol().max(PROPOSED_PROTOCOL),
            RaftRequest::PurgeBucketPage { .. }
            | RaftRequest::RetentionPage { .. }
            | RaftRequest::RestorePage { .. } => PAGED_PROTOCOL,
            RaftRequest::PutIfAbsent { inner } => inner.protocol().max(PAGED_PROTOCOL),
            RaftRequest::PieceMissing { .. } => KEEP_K_PROTOCOL,
            RaftRequest::Batch { requests } => requests
                .iter()
                .map(RaftRequest::protocol)
                .fold(BATCH_PROTOCOL, u32::max),
            RaftRequest::Registry { objects, .. } => {
                objects.as_ref().map_or(REGISTRY_PROTOCOL, |objects| {
                    objects.protocol().max(REGISTRY_PROTOCOL)
                })
            }
            RaftRequest::Asked { inner, .. } => inner.protocol().max(REGISTRY_PROTOCOL),
        }
    }

    /// The change inside a [`RaftRequest::Charged`], a [`RaftRequest::PutIfMoved`], a
    /// [`RaftRequest::Asked`] or a [`RaftRequest::Proposed`], the change of objects beside an order
    /// of the registry, or the entry itself.
    pub fn uncharged(&self) -> &RaftRequest {
        match self {
            RaftRequest::Charged { inner, .. }
            | RaftRequest::PutIfMoved { inner }
            | RaftRequest::PutIfAbsent { inner }
            | RaftRequest::Asked { inner, .. }
            | RaftRequest::Proposed { inner, .. } => inner.uncharged(),
            RaftRequest::Registry {
                objects: Some(objects),
                ..
            } => objects.uncharged(),
            other => other,
        }
    }

    /// The entries of a [`RaftRequest::Batch`] in their order, or this one alone.
    pub fn each(&self) -> &[RaftRequest] {
        match self {
            RaftRequest::Batch { requests } => requests,
            one => std::slice::from_ref(one),
        }
    }

    /// Entries whose time the leader stamps before proposing. A batch has none of its own: its
    /// entries are stamped before they are put together. `sure` is written into an order of the
    /// registry, over whatever another server has sent.
    pub fn stamp(&mut self, now: i64, sure: Sure) {
        match self {
            RaftRequest::Put { meta, .. } | RaftRequest::Commit { meta, .. } => {
                meta.created_at = now
            }
            RaftRequest::Delete { at, .. }
            | RaftRequest::DeleteMoved { at, .. }
            | RaftRequest::MultipartCreate { at, .. }
            | RaftRequest::MultipartComplete { at, .. }
            | RaftRequest::MultipartAbort { at, .. }
            | RaftRequest::BucketPurge { at, .. }
            | RaftRequest::Restore { at, .. }
            | RaftRequest::SessionOpen { at, .. }
            | RaftRequest::SessionAbort { at, .. }
            | RaftRequest::Liveness { at, .. }
            | RaftRequest::DrainAdvice { at, .. }
            | RaftRequest::PurgeBucketPage { at, .. }
            | RaftRequest::RestorePage { at, .. } => *at = now,
            RaftRequest::PartPut { part, .. } | RaftRequest::PartCommit { part, .. } => {
                part.at = now
            }
            RaftRequest::Charged { inner, .. }
            | RaftRequest::PutIfMoved { inner }
            | RaftRequest::PutIfAbsent { inner }
            | RaftRequest::Asked { inner, .. } => inner.stamp(now, sure),
            RaftRequest::Registry {
                at,
                sure: agreed,
                objects,
                ..
            } => {
                *at = now;
                *agreed = sure;
                if let Some(objects) = objects {
                    objects.stamp(now, sure);
                }
            }
            RaftRequest::Proposed { at, inner, .. } => {
                *at = now;
                inner.stamp(now, sure)
            }
            _ => {}
        }
    }

    /// The leader's time in this entry: what [`RaftRequest::stamp`] set, or the time a leader's
    /// own tick carries. None for an entry without one. Apply keeps the latest as the group's
    /// leader time, which the next leader stamps no earlier than (K8-8).
    pub fn time(&self) -> Option<i64> {
        match self {
            RaftRequest::Put { meta, .. } | RaftRequest::Commit { meta, .. } => {
                Some(meta.created_at)
            }
            RaftRequest::Delete { at, .. }
            | RaftRequest::DeleteMoved { at, .. }
            | RaftRequest::MultipartCreate { at, .. }
            | RaftRequest::MultipartComplete { at, .. }
            | RaftRequest::MultipartAbort { at, .. }
            | RaftRequest::BucketPurge { at, .. }
            | RaftRequest::Restore { at, .. }
            | RaftRequest::Retention { at, .. }
            | RaftRequest::SessionOpen { at, .. }
            | RaftRequest::SessionAbort { at, .. }
            | RaftRequest::Liveness { at, .. }
            | RaftRequest::DrainAdvice { at, .. }
            | RaftRequest::PurgeBucketPage { at, .. }
            | RaftRequest::RetentionPage { at, .. }
            | RaftRequest::RestorePage { at, .. } => Some(*at),
            RaftRequest::PartPut { part, .. } | RaftRequest::PartCommit { part, .. } => {
                Some(part.at)
            }
            RaftRequest::Charged { inner, .. }
            | RaftRequest::PutIfMoved { inner }
            | RaftRequest::PutIfAbsent { inner }
            | RaftRequest::Asked { inner, .. } => inner.time(),
            RaftRequest::Proposed { at, .. } | RaftRequest::Registry { at, .. } => Some(*at),
            RaftRequest::Batch { requests } => requests.iter().filter_map(RaftRequest::time).max(),
            _ => None,
        }
    }

    /// The time in this entry when the servers agree on it, for a batch the latest one. `None`: they do not, or the entry says nothing
    /// about it. Apply keeps the latest one, and waits end by it.
    pub fn agreed_time(&self) -> Option<i64> {
        match self {
            RaftRequest::Registry {
                at,
                sure: Sure::Agreed,
                ..
            } => Some(*at),
            RaftRequest::Charged { inner, .. }
            | RaftRequest::PutIfMoved { inner }
            | RaftRequest::PutIfAbsent { inner }
            | RaftRequest::Asked { inner, .. }
            | RaftRequest::Proposed { inner, .. } => inner.agreed_time(),
            RaftRequest::Batch { requests } => {
                let agreed = requests.iter().filter_map(RaftRequest::agreed_time);
                agreed.max()
            }
            _ => None,
        }
    }

    /// Whether this entry writes user data (checked against read-only buckets and lockdowns).
    pub fn is_user_write(&self) -> bool {
        matches!(
            self,
            RaftRequest::Put { .. }
                | RaftRequest::Delete { .. }
                | RaftRequest::DeleteMoved { .. }
                | RaftRequest::MultipartCreate { .. }
                | RaftRequest::PartPut { .. }
                | RaftRequest::MultipartComplete { .. }
                | RaftRequest::MultipartAbort { .. }
                | RaftRequest::SessionOpen { .. }
                | RaftRequest::Commit { .. }
                | RaftRequest::PartCommit { .. }
        ) || matches!(
            self,
            RaftRequest::Charged { inner, .. }
                | RaftRequest::PutIfMoved { inner }
                | RaftRequest::PutIfAbsent { inner }
                | RaftRequest::Asked { inner, .. }
                | RaftRequest::Registry { objects: Some(inner), .. }
                | RaftRequest::Proposed { inner, .. }
                if inner.is_user_write()
        ) || matches!(
            self,
            RaftRequest::Batch { requests } if requests.iter().any(RaftRequest::is_user_write)
        )
    }

    /// The bucket and the quota check of a write that adds bytes, for the leader's stamp.
    pub fn quota_mut(&mut self) -> Option<(&str, &mut QuotaCheck)> {
        match self {
            RaftRequest::Put { bucket, quota, .. }
            | RaftRequest::PartPut { bucket, quota, .. }
            | RaftRequest::MultipartComplete { bucket, quota, .. }
            | RaftRequest::SessionOpen { bucket, quota, .. }
            | RaftRequest::Commit { bucket, quota, .. }
            | RaftRequest::PartCommit { bucket, quota, .. } => Some((bucket.as_str(), quota)),
            RaftRequest::Charged { inner, .. }
            | RaftRequest::PutIfMoved { inner }
            | RaftRequest::PutIfAbsent { inner }
            | RaftRequest::Asked { inner, .. }
            | RaftRequest::Proposed { inner, .. } => inner.quota_mut(),
            RaftRequest::Registry { objects, .. } => objects.as_mut()?.quota_mut(),
            _ => None,
        }
    }

    /// The proof of a placed write, for the leader's check.
    pub fn proof_mut(&mut self) -> Option<(&str, &[ChunkRef], &mut Proof)> {
        match self {
            RaftRequest::Commit {
                bucket,
                meta,
                proof,
                ..
            } => Some((bucket.as_str(), meta.chunks.as_slice(), proof)),
            RaftRequest::PartCommit {
                bucket,
                part,
                proof,
                ..
            } => Some((bucket.as_str(), part.chunks.as_slice(), proof)),
            RaftRequest::Charged { inner, .. }
            | RaftRequest::PutIfMoved { inner }
            | RaftRequest::PutIfAbsent { inner }
            | RaftRequest::Asked { inner, .. }
            | RaftRequest::Proposed { inner, .. } => inner.proof_mut(),
            RaftRequest::Registry { objects, .. } => objects.as_mut()?.proof_mut(),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum RaftResponse {
    Ok,
    Written {
        version: u64,
        etag: String,
        last_modified: i64,
        size: u64,
    },
    Deleted {
        existed: bool,
    },
    PreconditionFailed,
    QuotaExceeded,
    NotFound,
    NoSuchUpload,
    InvalidPart,
    EntityTooSmall,
    Restored {
        objects: u64,
    },
    Purged {
        objects: u64,
        bytes: u64,
    },
    Error(String),
    /// A placed commit or abort named a session that is not open (expired, aborted, unknown).
    NoSuchSession,
    /// One page of a purge or a retention tick (K7-2): what it purged, and whether rows may be
    /// left for another page.
    PurgedPage {
        objects: u64,
        bytes: u64,
        more: bool,
    },
    /// One page of a restore (K7-2): the keys it brought back or undid, and the last key it
    /// looked at while keys may be left (the next page goes on after it).
    RestoredPage {
        objects: u64,
        next: Option<String>,
    },
    /// The answers to the entries of a [`RaftRequest::Batch`]: as many as it has, in its order.
    Batch(Vec<RaftResponse>),
    /// What the registry says to a [`RaftRequest::Registry`], in the bytes of azlin-registry. It can
    /// be a refusal, and then `objects` is empty: nobody touched them.
    Registry {
        answer: Vec<u8>,
        objects: Option<Box<RaftResponse>>,
    },
    /// Whoever asked for the change of a [`RaftRequest::Asked`] has no right to it any more, or the
    /// lists go further than the server had read where he talks to. Nothing was changed.
    RightGone,
}

/// A row of `missing`: what a node still has to repair.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MissingPiece {
    pub slot: u32,
    pub chunk_id: [u8; 16],
}

/// One entry of a listing page (§6, §10.2).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ListEntry {
    /// The log index of the write, the same number as [`ObjectMeta::version`].
    pub version: u64,
    pub key: String,
    pub size: crate::units::ByteSize,
    pub etag: String,
    pub last_modified: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct ListPage {
    pub entries: Vec<ListEntry>,
    pub common_prefixes: Vec<String>,
    pub is_truncated: bool,
    pub next_token: Option<String>,
}

/// 4 MiB chunks (§1), split into k data pieces.
pub const CHUNK_SIZE: crate::units::ByteSize = crate::units::ByteSize::new(4 * 1024 * 1024);
/// S3's minimum part size except for the last part.
pub const MIN_PART_SIZE: crate::units::ByteSize = crate::units::ByteSize::new(5 * 1024 * 1024);
pub const MAX_PARTS: u32 = 10_000;
/// 5 TiB (`units::ByteSize::tib(5)`), the S3 maximum object size (§13.9 `object_too_large`): S3
/// calls it "5 TB", and its limit is 5 TiB (ARCH27 K8 PATTERN: TB vs TiB in names and docs).
pub const MAX_OBJECT_SIZE: crate::units::ByteSize =
    crate::units::ByteSize::new(5 * 1024 * 1024 * 1024 * 1024);
/// 5 GiB, S3's largest PutObject and largest part: anything bigger goes up as a multipart upload.
/// A single PUT past it would be refused only after all its pieces were written (one Raft entry
/// holds at most 8 GiB of chunks), so the head of the request is refused instead.
pub const MAX_PUT_SIZE: crate::units::ByteSize =
    crate::units::ByteSize::new(5 * 1024 * 1024 * 1024);
/// Unfinished multipart uploads expire after 7 days (§6).
pub const UPLOAD_EXPIRY_SECS: crate::units::Secs = crate::units::Secs::new(7 * 86_400);
/// Delete cool-off: flagged for 72 h, then cold (D48).
pub const DELETE_FLAG_SECS: crate::units::Secs = crate::units::Secs::new(72 * 3600);
/// Buckets of cancelled drives are purged after 30 days (§18.1).
pub const CANCELLED_BUCKET_SECS: crate::units::Secs = crate::units::Secs::new(30 * 86_400);
/// An upload session stays open this long, as an unfinished multipart upload does; after it the
/// retention tick ends it and its chunk ids become orphans.
pub const SESSION_SECS: crate::units::Secs = UPLOAD_EXPIRY_SECS;

#[cfg(test)]
mod tests {
    use super::*;

    /// The quota check goes into the Raft log with the entry and comes back the same, an
    /// exemption with its reason.
    #[test]
    fn a_write_s_quota_check_round_trips_through_the_log_encoding() {
        for quota in [
            QuotaCheck::Enforce(StoredBytes(0)),
            QuotaCheck::Enforce(StoredBytes(100_000_000_000)),
            QuotaCheck::Exempt(ExemptReason::OffsiteRestore),
        ] {
            let req = RaftRequest::PartPut {
                bucket: "b".into(),
                upload_id: "u".into(),
                part: PartMeta {
                    number: 1,
                    size: crate::units::ByteSize::new(5),
                    etag: "e".into(),
                    chunks: Vec::new(),
                    at: 1,
                },
                quota,
            };
            let back: RaftRequest =
                postcard::from_bytes(&postcard::to_allocvec(&req).unwrap()).unwrap();
            assert_eq!(back, req);
        }
    }

    /// M48 (OD20): an entry that needs a newer protocol is proposed only once every node of the
    /// group says it speaks it; a node that says nothing speaks the base protocol.
    #[test]
    fn an_entry_waits_until_every_node_of_the_group_reads_it() {
        let speaks = |m: u64| match m {
            1 => Some(3),
            2 => Some(2),
            _ => None,
        };
        assert!(protocol_gate(PROTOCOL_BASE, [1, 2, 3], speaks).is_ok());
        let why = protocol_gate(2, [1, 2, 3], speaks).unwrap_err();
        assert!(
            why.contains("node 3 has not said which protocol it speaks"),
            "{why}"
        );
        assert!(!why.contains("node 2"), "{why}");
        // a member that did answer the base protocol reads as such
        let base =
            protocol_gate(2, [1, 4], |m| if m == 4 { Some(1) } else { Some(3) }).unwrap_err();
        assert!(base.contains("node 4 speaks 1"), "{base}");
        assert!(protocol_gate(2, [1, 2], speaks).is_ok());
        assert!(protocol_gate(3, [1, 2], speaks).is_err());
        // a charged write needs what its inner write needs
        let inner = RaftRequest::Noop;
        let charged = RaftRequest::Charged {
            share: "s".into(),
            cap_bytes: 1,
            inner: Box::new(inner.clone()),
        };
        assert_eq!(charged.protocol(), inner.protocol());
    }

    /// RF4 (TESTREVIEW27, report 2): a server's request id lies in that server's own space, so
    /// another server cannot send it first, and no server's id is an id the leader derives for
    /// an entry only it proposes (an operator's restore keeps the id derived from its request).
    #[test]
    fn rf4_a_server_s_request_id_lies_in_its_own_space() {
        let write = RaftRequest::Delete {
            bucket: "b".into(),
            key: "k".into(),
            at: 0,
            if_match: None,
        };
        let restore = RaftRequest::Restore {
            bucket: "b".into(),
            prefix: String::new(),
            as_of: 0,
            at: 0,
        };
        let rid = request_id_of("restore_requests:r1");
        assert_eq!(scoped_request_id(rid, 1, &restore), rid, "the leader's own");
        let by2 = scoped_request_id(rid, 2, &write);
        assert_ne!(by2, rid, "a server cannot take the restore's id");
        assert_ne!(
            by2,
            scoped_request_id(rid, 3, &write),
            "nor another server's"
        );
        assert_eq!(
            by2,
            scoped_request_id(rid, 2, &write),
            "its own, every time"
        );
    }

    /// K8-8: a leader stamps its clock, never earlier than the group's leader time while that is
    /// within LEADER_TIME_LEAD_MAX ahead; a floor further ahead is a wrong clock somewhere, and
    /// the leader stamps its own rather than carry it forward for good.
    #[test]
    fn k8_8_a_leader_stamps_no_earlier_than_the_group_s_time() {
        assert_eq!(leader_stamp(900, 1000), 1000, "a clock 100 s behind");
        assert_eq!(leader_stamp(1100, 1000), 1100, "a clock ahead");
        assert_eq!(leader_stamp(1000, 1000), 1000);
        assert_eq!(leader_stamp(1000, 0), 1000, "no entry yet");
        assert_eq!(
            leader_stamp(1000, 1000 + LEADER_TIME_LEAD_MAX),
            1000 + LEADER_TIME_LEAD_MAX
        );
        assert_eq!(
            leader_stamp(1000, 1001 + LEADER_TIME_LEAD_MAX),
            1000,
            "a floor too far ahead"
        );
        assert_eq!(leader_stamp(i64::MIN, i64::MAX), i64::MIN, "no overflow");
        // every stamped entry says its time
        let mut put = RaftRequest::Delete {
            bucket: "b".into(),
            key: "k".into(),
            at: 0,
            if_match: None,
        };
        put.stamp(77, Sure::Agreed);
        assert_eq!(put.time(), Some(77));
    }

    #[test]
    fn a_quota_check_counts_what_is_held_added_and_freed() {
        let q = QuotaCheck::of_quota(Some(crate::units::ByteSize::new(100)));
        assert!(!q.refuses(90, 10, 0), "exactly the quota fits");
        assert!(q.refuses(90, 11, 0));
        assert!(!q.refuses(90, 11, 1), "the replaced bytes are freed");
        assert!(q.refuses(u64::MAX, u64::MAX, 0), "no overflow");
        assert_eq!(
            QuotaCheck::of_quota(None),
            QuotaCheck::Enforce(StoredBytes(0))
        );
        assert_eq!(
            // a quota column below zero reads as none (control::row_bucket)
            QuotaCheck::of_quota(crate::units::ByteSize::from_i64(-1)),
            QuotaCheck::Enforce(StoredBytes(0))
        );
    }
}
