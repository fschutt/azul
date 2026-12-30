//! The write side of one disk: one OS thread (its appends and syncs block) collects puts and
//! deletes into a batch (5 ms or 8 MiB, whichever comes first), appends them, calls `fdatasync`
//! once for the volumes the batch touched, writes the batch to the index, and only then answers.
//! Every receipt is signed for an answer that came after the sync, so a receipted shard is on the
//! disk whatever happens next.
//!
//! The thread is the only writer of the disk's volumes and index, so it is also where a repeat of
//! a stored shard and a conflict are decided: by the index and the batch so far, never by a check
//! that could race with another put. A failed write or sync marks the disk failed: nothing more is
//! appended (on Linux a failed sync may have dropped the dirty pages, so the batch cannot be
//! retried), the operator replaces the disk, and what it holds is read as long as it can be.

use std::collections::{HashMap, HashSet};
use std::io;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, SyncSender};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::Instant;

use azlin_proto::needle::{shard_needle_size, ShardHeader, FLAG_TOMBSTONE};
use azlin_proto::placement::sign::Dispute;
use azlin_proto::retry::{Attempt, Cap, CapWindow};
use azlin_proto::shard::ShardKey;
use azlin_proto::units::{Millis, Secs};
use bytes::Bytes;
use tokio::sync::{oneshot, OwnedSemaphorePermit};

use super::ask::{stays, AskDelete};
use super::index::{Applied, Change, Entry, Index};
use super::recover::recover;
use super::volume::{
    header_at, settle_row, sync_file, void_needle_unsynced, volume_path, Found, Patience, Settled,
    Volume, TAKE_OUT_MAX,
};
use super::PutError;
use crate::s3d::map::MayDelete;
use crate::s3d::store::faults::Faults;
use crate::s3d::store::writer::{COMMIT_BYTES, COMMIT_WINDOW};

/// One request to the writer thread.
pub(super) enum Job {
    /// Append a shard. `permit` holds its bytes of the disk's write budget until it is answered.
    Put {
        header: ShardHeader,
        table: Vec<u8>,
        payload: Bytes,
        permit: OwnedSemaphorePermit,
        reply: oneshot::Sender<Result<Entry, PutError>>,
    },
    /// Append a tombstone for the live shard under `key`; the answer says whether there was one. An
    /// error, and nothing is written, while two maps are in dispute ([`AskDelete`]).
    Delete {
        key: ShardKey,
        permit: OwnedSemaphorePermit,
        reply: oneshot::Sender<io::Result<bool>>,
    },
    /// The live shard under `key` (with this hash, or any) is bad, or (`moved`) a stray copy its
    /// home holds now: mark its needle void and drop its row, so it reads as absent (a bad one
    /// gets rebuilt). Nothing is appended.
    ///
    /// While two maps are in dispute ([`AskDelete`]), no bytes leave the disk by this:
    /// - A stray copy (`moved`) stays, with an error. Its home may not be the home by the other map.
    /// - A shard that failed a read (`at` has its place) loses its row only, as [`Job::Unlist`] does.
    ///   It reads as absent, repair writes the good one at a new place if four others are good, and
    ///   the bad bytes stay where they are.
    /// - A shard that does not fit its chunk (`at` is none) is marked void as always. Four checked
    ///   shards have given the chunk by then. The mark is one bit in its header and its bytes stay. It is
    ///   meant to last: of two shards with other bytes under one key, an index that is rebuilt from the
    ///   disk takes the first, so without the mark the wrong one would keep the good one out.
    ///
    /// The bytes that stay count as dead ones of their volume. The disk's next compaction after the
    /// dispute frees them.
    Forget {
        key: ShardKey,
        blake3: Option<[u8; 32]>,
        moved: bool,
        /// The place its caller found it bad at, (volume, offset): only the needle there is
        /// voided. A shard taken out and written again meanwhile is the good copy, at a new place
        /// (REVIEW28 B6-5). A caller that names a place says a read of the bytes there failed its
        /// check, and the writer reads the needle once more from the device before it voids it
        /// (X-DELTA-NODE2-1). None: whichever row is live under the key, taken out as asked.
        at: Option<(u32, u64)>,
        permit: OwnedSemaphorePermit,
        reply: oneshot::Sender<io::Result<bool>>,
    },
    /// The live shard under `key` with this hash, whose needle lies at `place` (volume, offset), could
    /// not be read in all the looks of [`super::volume::settle_unread`] (X-DELTA-NODE3-1): its row is
    /// dropped, so it reads as absent and the repair rebuilds the position. The needle is NOT voided:
    /// its header and its bytes stay as they are, a disk that answers again may still hold the shard,
    /// and nothing here is irreversible. The caller's looks were the evidence; the writer reads
    /// nothing (a disk that will not read must not hold the only thread that writes to it). The
    /// answer is true when the row was dropped.
    Unlist {
        key: ShardKey,
        blake3: [u8; 32],
        place: (u32, u64),
        permit: OwnedSemaphorePermit,
        reply: oneshot::Sender<io::Result<bool>>,
    },
    /// Volume `volume` is gone from the disk while the index still names it: its rows go, so its
    /// shards read as missing and get rebuilt. The answer is how many live shards were there.
    ForgetVolume {
        volume: u32,
        permit: OwnedSemaphorePermit,
        reply: oneshot::Sender<io::Result<u64>>,
    },
}

impl Job {
    /// What the job puts on the disk, for the batch's size: a put's whole needle (header, block
    /// table, padding to 4 KiB), a delete's tombstone needle, a forget's rewritten header page. A
    /// batch then never writes more than [`COMMIT_BYTES`] plus one needle past a volume's end,
    /// which is what the tail clear at the next open covers after a crash (16384 tiny shards
    /// counted by their payloads alone made 64 MiB on the disk).
    fn bytes(&self) -> usize {
        let needle = |len: u32| usize::try_from(shard_needle_size(len)).unwrap_or(usize::MAX);
        match self {
            Job::Put { header, .. } => needle(header.len),
            Job::Delete { .. } | Job::Forget { .. } => needle(0),
            // the index drops a row, and nothing is written to a volume
            Job::Unlist { .. } | Job::ForgetVolume { .. } => 0,
        }
    }
}

/// How a disk is doing, shared by the writer thread and the store.
#[derive(Debug, Default)]
pub struct DiskStatus {
    /// A write or sync failed: the disk takes no more shards.
    pub failed: AtomicBool,
    /// The last new volume could not be created for lack of space.
    pub full: AtomicBool,
    /// Shards appended since start.
    pub puts: AtomicU64,
    /// Payload bytes appended since start.
    pub bytes: AtomicU64,
    /// Batches synced since start.
    pub batches: AtomicU64,
    /// The most needle bytes one synced batch appended, since start: what a crash before a
    /// batch's sync can leave past a volume's end, which the tail clear at the next open covers.
    pub largest_batch_bytes: AtomicU64,
    /// The most bytes of puts the disk's queue held at once, since start, as the budget counted
    /// them when each put took its share: what bounds the disk's memory, without sampling.
    pub queued_peak_bytes: AtomicU64,
}

impl DiskStatus {
    /// Marks the disk failed and reports it, once: true when this call failed it. A failed write,
    /// the liveness probe and the chaos tests' hook all come here, so `disk_failed` reaches
    /// node_events whichever of them noticed first, and never twice for one disk.
    pub fn fail(&self, label: &str, why: &str) -> bool {
        if self.failed.swap(true, Ordering::Relaxed) {
            return false;
        }
        crate::event!(
            log::Level::Error,
            "disk_failed",
            "{label}: {why}; the disk takes no more shards"
        );
        true
    }
}

/// The most shards a disk's writer voids as bad within a window (ARCH28 RF30 4d, the shard
/// take-out's row of the reactions table). A shard that fails its check twice is voided, and a
/// void is irreversible: the rebuild from the volumes skips void needles. A controller or a bus
/// that corrupts transfers makes every read fail its check, and without a cap it voids every
/// shard read in that minute, on every disk behind it - groups can end below 4 of 6 with the
/// bytes intact on disk. 128 in 10 minutes is far above a rotting disk's finds (the scrub's
/// legitimate bulk findings go on at this rate and still count toward the disk's drain advice);
/// past it nothing more is voided until the window moves on, the read still answers Corrupt and
/// is served from the other shards, and one event says why (REVIEW28 B6-6; the numbers are the
/// owner's to change).
pub(super) const TAKE_OUT_CAP: Cap = Cap {
    per: Secs::new(600),
    max: TAKE_OUT_MAX,
};

/// The most second looks at a needle (a whole-needle read from the device, up to 1 MiB) the writer
/// makes within a window: four for each take-out the window allows. A look that ends whole or
/// unread spends no token of [`TAKE_OUT_CAP`], so without a bound of its own a disk that fails reads
/// at some rate - under read load, every shard that fails twice in `get` queues a forget - makes the
/// disk's only writer thread read whole needles for ever, with the puts of the disk behind them
/// (X-DELTA-NODE3-6). Past it a forget is refused (kind `QuotaExceeded`) with the shard kept, and the
/// callers that meet it find the shard again later.
pub(super) const LOOK_CAP: Cap = Cap {
    per: TAKE_OUT_CAP.per,
    max: 4 * TAKE_OUT_MAX,
};

/// What the writer thread owns.
pub(super) struct WriterState {
    /// The disk's label, for its faults and its log lines.
    pub label: String,
    /// The disk's shard directory.
    pub dir: PathBuf,
    /// The disk's index; the writer's connection is the only one that writes.
    pub index: Index,
    /// The volume appends go to; none until the first one is created.
    pub current: Option<Volume>,
    /// The number the next new volume gets.
    pub next: u32,
    /// The size of a new volume.
    pub capacity: u64,
    /// New volumes are preallocated.
    pub preallocate: bool,
    /// The chaos test hooks.
    pub faults: Arc<Faults>,
    /// Shared with the store.
    pub status: Arc<DiskStatus>,
    /// The last index commit failed: the next batch first brings the index in line with the
    /// volumes, so its repeat and conflict checks see every shard.
    pub behind: bool,
    /// When the shards voided as bad were voided ([`TAKE_OUT_CAP`]).
    pub taken_out: CapWindow,
    /// When the second looks at needles were made ([`LOOK_CAP`]).
    pub looked: CapWindow,
    /// When this writer started: the clock of [`WriterState::taken_out`], monotonic.
    pub up: Instant,
    /// The event for a capped window has been raised.
    pub cap_told: bool,
    /// Asked before each shard is removed.
    pub ask: AskDelete,
}

/// Starts the writer thread. `queue` bounds the jobs waiting for it, next to the byte budget
/// every job holds a share of.
pub(super) fn spawn(
    st: WriterState,
    queue: usize,
) -> io::Result<(SyncSender<Job>, JoinHandle<()>)> {
    let (tx, rx) = std::sync::mpsc::sync_channel(queue.max(1));
    let name = format!("shards-{}", st.label);
    let handle = std::thread::Builder::new()
        .name(name)
        .spawn(move || run(st, rx))?;
    Ok((tx, handle))
}

fn run(mut st: WriterState, rx: Receiver<Job>) {
    while let Ok(first) = rx.recv() {
        let started = Instant::now();
        let mut bytes = first.bytes();
        let mut batch = vec![first];
        while bytes < COMMIT_BYTES.to_usize() {
            let left = COMMIT_WINDOW.saturating_sub(started.elapsed());
            match rx.recv_timeout(left) {
                Ok(job) => {
                    bytes = bytes.saturating_add(job.bytes());
                    batch.push(job);
                }
                Err(_) => break,
            }
        }
        commit(&mut st, batch);
    }
}

/// An answer waiting for the end of the batch, with the budget it holds.
enum Answer {
    Put(
        oneshot::Sender<Result<Entry, PutError>>,
        Result<Entry, PutError>,
        OwnedSemaphorePermit,
    ),
    Delete(
        oneshot::Sender<io::Result<bool>>,
        io::Result<bool>,
        OwnedSemaphorePermit,
    ),
}

impl Answer {
    /// Turns the answer into a failure: the batch was not synced.
    fn fail(self, why: &str) -> Answer {
        match self {
            Answer::Put(tx, Ok(_), p) => Answer::Put(tx, Err(PutError::Busy(why.into())), p),
            Answer::Delete(tx, Ok(true), p) => Answer::Delete(tx, Err(io::Error::other(why)), p),
            other => other,
        }
    }

    fn send(self) {
        // a caller that gave up (its request was cancelled) no longer waits for the answer; the
        // shard is stored all the same, and a repeat of the put gets its receipt
        match self {
            Answer::Put(tx, r, _permit) => {
                let _ = tx.send(r);
            }
            Answer::Delete(tx, r, _permit) => {
                let _ = tx.send(r);
            }
        }
    }
}

/// Appends a batch, syncs it, indexes it, answers it.
fn commit(st: &mut WriterState, batch: Vec<Job>) {
    if let Some(wait) = st.faults.io_delay(&st.label) {
        std::thread::sleep(wait);
    }
    if st.status.failed.load(Ordering::Relaxed) {
        for job in batch {
            refuse(job, "the disk failed");
        }
        return;
    }
    if st.behind {
        // this thread never waits (the disk's puts wait behind it): a needle the disk will not
        // hand over is judged on its second look, and left out of the index (X-DELTA-NODE3-1)
        let caught_up = recover(
            &mut st.index,
            &st.dir,
            false,
            false,
            st.capacity,
            &st.label,
            &st.faults,
            Patience::Never,
        );
        match caught_up {
            Ok(_) => st.behind = false,
            Err(e) => {
                crate::event!(log::Level::Error, "shard_index", "{}: the index cannot catch up with the volumes: {e}; refusing writes until it does", st.label);
                for job in batch {
                    refuse(job, "the disk's index is behind");
                }
                return;
            }
        }
    }
    let mut changes: Vec<Change> = Vec::new();
    let mut answers: Vec<Answer> = Vec::with_capacity(batch.len());
    // what this batch made live or killed, ahead of the index
    let mut live: HashMap<ShardKey, Entry> = HashMap::new();
    let mut killed: HashSet<ShardKey> = HashSet::new();
    let mut retired: Vec<Volume> = Vec::new();
    let mut failure: Option<String> = None;
    // a needle was appended, so the batch must be synced before any answer goes out
    let mut wrote = false;
    // the bytes the batch appended, which no sync covers before its own
    let mut appended: u64 = 0;
    // the needles this batch voided (forgotten shards): each volume is synced once, before the
    // index drops their rows with the batch's changes
    let mut voided: Vec<Voided> = Vec::new();
    // the shards this batch unlisted: said once the index has dropped their rows
    let mut unlisted: Vec<Unlisted> = Vec::new();
    for job in batch {
        if let Some(why) = &failure {
            refuse(job, why);
            continue;
        }
        match job {
            Job::Put {
                header,
                table,
                payload,
                permit,
                reply,
            } => {
                let key = ShardKey {
                    pg: header.pg,
                    chunk: header.chunk,
                    pos: header.pos,
                };
                let holding = match held(st, &live, &killed, &key) {
                    Ok(h) => h,
                    Err(e) => {
                        let why = format!("the disk's index: {e}");
                        answers.push(Answer::Put(reply, Err(PutError::Busy(why)), permit));
                        continue;
                    }
                };
                match holding {
                    Some(e) if e.blake3 == header.blake3 => {
                        answers.push(Answer::Put(reply, Ok(e), permit));
                        continue;
                    }
                    Some(e) => {
                        let conflict = Err(PutError::Conflict(e.blake3));
                        answers.push(Answer::Put(reply, conflict, permit));
                        continue;
                    }
                    None => {}
                }
                match append(st, &header, &table, &payload, &mut changes, &mut retired) {
                    Ok((volume, offset)) => {
                        wrote = true;
                        appended = appended.saturating_add(written_from(st, offset));
                        let entry = Entry {
                            key,
                            bucket: header.bucket,
                            volume,
                            offset,
                            len: header.len,
                            k: header.k,
                            m: header.m,
                            blake3: header.blake3,
                            blocks: table.clone(),
                            epoch: header.epoch,
                            written_at: header.written_at,
                            dead: false,
                        };
                        let found = Found {
                            offset,
                            header,
                            table,
                            intact: true,
                        };
                        changes.push(Change::Needle { volume, found });
                        killed.remove(&key);
                        live.insert(key, entry.clone());
                        answers.push(Answer::Put(reply, Ok(entry), permit));
                    }
                    Err(Appended::Full) => {
                        answers.push(Answer::Put(reply, Err(PutError::Full), permit));
                    }
                    Err(Appended::Busy(why)) => {
                        answers.push(Answer::Put(reply, Err(PutError::Busy(why)), permit));
                    }
                    Err(Appended::Failed(why)) => {
                        answers.push(Answer::Put(reply, Err(PutError::Busy(why.clone())), permit));
                        failure = Some(why);
                    }
                }
            }
            Job::Forget {
                key,
                blake3,
                moved,
                at,
                permit,
                reply,
            } => {
                let r = forget(st, &live, &killed, &key, blake3, moved, at, &mut voided);
                match &r {
                    // drop: nothing changes in the index, and whoever asked hears both ends below, in `gone`
                    Ok(TakenOut::No) | Err(_) => {}
                    Ok(TakenOut::Voided(change)) => {
                        changes.push(change.clone());
                        killed.insert(key);
                    }
                    Ok(TakenOut::Unlisted(u)) => {
                        changes.push(u.change());
                        unlisted.push(u.clone());
                        killed.insert(key);
                    }
                }
                let gone = r.map(|out| match out {
                    TakenOut::No => false,
                    TakenOut::Voided(_) | TakenOut::Unlisted(_) => true,
                });
                answers.push(Answer::Delete(reply, gone, permit));
            }
            Job::Unlist {
                key,
                blake3,
                place,
                permit,
                reply,
            } => {
                // like a forget for the index (the row goes with the batch's changes), but nothing is
                // written to a volume: no sync of one waits for it
                let r = unlist(st, &live, &killed, &key, blake3, place);
                if let Ok(Some(u)) = &r {
                    changes.push(u.change());
                    unlisted.push(u.clone());
                    killed.insert(key);
                }
                answers.push(Answer::Delete(reply, r.map(|u| u.is_some()), permit));
            }
            Job::ForgetVolume {
                volume,
                permit,
                reply,
            } => {
                // nothing is appended, so nothing waits for the batch's sync
                let _ = reply.send(forget_volume(st, volume));
                drop(permit);
            }
            Job::Delete { key, permit, reply } => {
                let target = match held(st, &live, &killed, &key) {
                    Ok(Some(e)) => e,
                    Ok(None) => {
                        answers.push(Answer::Delete(reply, Ok(false), permit));
                        continue;
                    }
                    Err(e) => {
                        answers.push(Answer::Delete(reply, Err(e), permit));
                        continue;
                    }
                };
                match st.ask.now() {
                    MayDelete::Yes => {}
                    MayDelete::No(dispute) => {
                        answers.push(Answer::Delete(reply, Err(stays(&dispute)), permit));
                        continue;
                    }
                }
                let tomb = ShardHeader {
                    flags: FLAG_TOMBSTONE,
                    pos: key.pos,
                    k: target.k,
                    m: target.m,
                    len: 0,
                    bucket: target.bucket,
                    chunk: key.chunk,
                    chunk_len: 0,
                    epoch: target.epoch,
                    pg: key.pg,
                    written_at: crate::util::now(),
                    blake3: target.blake3,
                    chunk_blake3: [0; 32],
                };
                match append(st, &tomb, &[], &[], &mut changes, &mut retired) {
                    Ok((volume, offset)) => {
                        wrote = true;
                        appended = appended.saturating_add(written_from(st, offset));
                        let found = Found {
                            offset,
                            header: tomb,
                            table: Vec::new(),
                            intact: true,
                        };
                        changes.push(Change::Needle { volume, found });
                        live.remove(&key);
                        killed.insert(key);
                        answers.push(Answer::Delete(reply, Ok(true), permit));
                    }
                    Err(Appended::Full) => {
                        let full = io::Error::new(io::ErrorKind::StorageFull, "the disk is full");
                        answers.push(Answer::Delete(reply, Err(full), permit));
                    }
                    Err(Appended::Busy(why)) => {
                        answers.push(Answer::Delete(reply, Err(io::Error::other(why)), permit));
                    }
                    Err(Appended::Failed(why)) => {
                        answers.push(Answer::Delete(
                            reply,
                            Err(io::Error::other(why.clone())),
                            permit,
                        ));
                        failure = Some(why);
                    }
                }
            }
        }
    }
    if failure.is_none() && wrote {
        let (faults, label) = (&st.faults, st.label.as_str());
        let synced = retired
            .iter()
            .chain(st.current.iter())
            .try_for_each(|v| v.sync_via(faults, label));
        if let Err(e) = synced {
            failure = Some(format!("fdatasync: {e}"));
        } else if let Err(e) = faults.crash_point("after_fsync") {
            // synced, and no answer has gone out: the window no receipt may cover
            failure = Some(e.to_string());
        }
    }
    if failure.is_none() && !voided.is_empty() {
        let mut paths: Vec<&PathBuf> = voided.iter().map(|v| &v.path).collect();
        paths.sort();
        paths.dedup();
        let (faults, label) = (&st.faults, st.label.as_str());
        if let Err(e) = paths
            .into_iter()
            .try_for_each(|p| sync_file(faults, label, p.as_path()))
        {
            failure = Some(format!("fdatasync of a voided needle: {e}"));
        }
    }
    if let Some(why) = &failure {
        st.status.fail(&st.label, why);
        let why = format!("the disk failed: {why}");
        for a in answers {
            a.fail(&why).send();
        }
        return;
    }
    if wrote {
        st.status.batches.fetch_add(1, Ordering::Relaxed);
        st.status
            .largest_batch_bytes
            .fetch_max(appended, Ordering::Relaxed);
    }
    if !changes.is_empty() {
        match st.index.apply(&changes) {
            Ok(applied) => {
                check_applied(st, &changes, &applied);
                for u in &unlisted {
                    u.report(&st.label);
                }
            }
            Err(e) => {
                // the shards are synced, so the answers stand; the index catches up next batch
                crate::event!(
                    log::Level::Error,
                    "shard_index",
                    "{}: the index missed a batch: {e}; it catches up from the volumes",
                    st.label
                );
                st.behind = true;
            }
        }
    }
    for v in &voided {
        v.report(&st.label);
    }
    // every receipt and delete below rests on the batch's syncs: the fault layer reads its tracker
    // here, at the moment of the answer
    st.faults.answering();
    for a in answers {
        a.send();
    }
}

/// A needle a batch voided, and what to say about it once the batch is synced.
struct Voided {
    path: PathBuf,
    key: ShardKey,
    volume: u32,
    offset: u64,
    /// A stray copy its home holds now (the end of a move), not a bad shard.
    moved: bool,
}

impl Voided {
    fn report(&self, label: &str) {
        let key = &self.key;
        if self.moved {
            // a copy moved home is the drain's or the map change's normal work, no event
            log::debug!(
                "{label}: shard {} of chunk {} in group {} moved home: the copy here is void",
                key.pos,
                azlin_proto::hex(&key.chunk),
                key.pg
            );
            return;
        }
        crate::event!(
            log::Level::Warn,
            "shard_forgotten",
            "{label}: shard {} of chunk {} in group {} (v{:08x}@{}) is bad: marked void, to be rebuilt",
            key.pos,
            azlin_proto::hex(&key.chunk),
            key.pg,
            self.volume,
            self.offset
        );
    }
}

/// A shard a batch unlisted ([`Job::Unlist`]): the row that went, and what to say about it once the
/// index has dropped it.
#[derive(Debug, Clone)]
struct Unlisted {
    key: ShardKey,
    blake3: [u8; 32],
    volume: u32,
    offset: u64,
    len: u32,
    why: WhyUnlisted,
}

/// Why a shard lost its row and kept its bytes.
#[derive(Debug, Clone)]
enum WhyUnlisted {
    /// No look could read it.
    Unread,
    /// Its bytes are wrong, and nothing is deleted while two maps are in dispute.
    Dispute(Dispute),
}

/// What [`forget`] did with a shard.
enum TakenOut {
    /// There was no such shard, or it is good after all.
    No,
    /// Its needle is marked void and its row goes.
    Voided(Change),
    /// Only its row goes.
    Unlisted(Unlisted),
}

impl Unlisted {
    /// The index's change that drops the row: a forget's, for the index is the same either way; only
    /// the needle differs (a forget voids it, an unlisting leaves it).
    fn change(&self) -> Change {
        Change::Forget {
            key: self.key,
            blake3: self.blake3,
            volume: self.volume,
            offset: self.offset,
            len: self.len,
        }
    }

    fn report(&self, label: &str) {
        let key = &self.key;
        let why = match &self.why {
            WhyUnlisted::Unread => format!(
                "could not be read in {} looks, {} s apart",
                super::volume::UNREAD_LOOKS,
                super::volume::UNREAD_GAP.as_secs()
            ),
            WhyUnlisted::Dispute(d) => {
                format!("is bad, and nothing is deleted now ({d})")
            }
        };
        crate::event!(
            log::Level::Warn,
            "shard_disk",
            "{label}: shard {} of chunk {} in group {} (v{:08x}@{}) {why}: its row is dropped so it is rebuilt from the others; the needle and its bytes stay as they are",
            key.pos,
            azlin_proto::hex(&key.chunk),
            key.pg,
            self.volume,
            self.offset
        );
    }
}

/// The live shard under `key`: as this batch left it, else as the index has it.
fn held(
    st: &WriterState,
    live: &HashMap<ShardKey, Entry>,
    killed: &HashSet<ShardKey>,
    key: &ShardKey,
) -> io::Result<Option<Entry>> {
    if killed.contains(key) {
        return Ok(None);
    }
    if let Some(e) = live.get(key) {
        return Ok(Some(e.clone()));
    }
    st.index.live(key)
}

/// Why an append did not happen.
enum Appended {
    /// No volume had room and no new one could be made: the disk is full.
    Full,
    /// A new volume could not be made for a shortage of the server's: try again later.
    Busy(String),
    /// A write failed: the disk failed.
    Failed(String),
}

/// Appends one needle, starting a new volume when the current one has no room for it. Returns
/// the volume and offset.
fn append(
    st: &mut WriterState,
    header: &ShardHeader,
    table: &[u8],
    payload: &[u8],
    changes: &mut Vec<Change>,
    retired: &mut Vec<Volume>,
) -> Result<(u32, u64), Appended> {
    if let Some(e) = st.faults.write_error(&st.label) {
        if e.kind() == io::ErrorKind::StorageFull {
            mark_full(st, &e.to_string());
            return Err(Appended::Full);
        }
        // the server out of file descriptors or memory: the disk is fine, the put is busy
        if crate::util::ioclass::IoClass::of(&e).is_shortage() {
            return Err(Appended::Busy(format!("write: {e}")));
        }
        return Err(Appended::Failed(format!("write: {e}")));
    }
    let fits = st.current.as_ref().is_some_and(|v| v.fits(header.len));
    if !fits {
        let number = st.next;
        let made = Volume::create_via(
            &st.dir,
            number,
            st.capacity,
            st.preallocate,
            &st.faults,
            &st.label,
        );
        let fresh = match made {
            Ok(v) => v,
            Err(e) if e.kind() == io::ErrorKind::StorageFull => {
                mark_full(st, &format!("no room for volume v{number:08x}: {e}"));
                return Err(Appended::Full);
            }
            // the server is short of file descriptors or memory: the disk is fine, the next
            // put tries again
            Err(e) if crate::util::ioclass::IoClass::of(&e).is_shortage() => {
                return Err(Appended::Busy(format!("new volume v{number:08x}: {e}")))
            }
            Err(e) => return Err(Appended::Failed(format!("new volume v{number:08x}: {e}"))),
        };
        if !fresh.fits(header.len) {
            return Err(Appended::Failed(format!(
                "a needle of {} bytes does not fit a new volume of {} bytes",
                header.len, st.capacity
            )));
        }
        st.status.full.store(false, Ordering::Relaxed);
        st.next = number.saturating_add(1);
        changes.push(Change::Volume(number));
        if let Some(old) = st.current.replace(fresh) {
            changes.push(Change::Seal(old.number));
            retired.push(old);
        }
    }
    if let Err(e) = st.faults.crash_point("before_append") {
        return Err(Appended::Failed(e.to_string()));
    }
    let Some(vol) = st.current.as_mut() else {
        return Err(Appended::Failed("no volume to append to".into()));
    };
    let number = vol.number;
    let appended = vol
        .append_via(header, table, payload, &st.faults, &st.label)
        .and_then(|offset| st.faults.crash_point("after_append").map(|()| offset));
    match appended {
        // a volume without its space (no fallocate: the set_len fallback, macOS) runs out of room
        // on an append: the disk is full, not failed. Nothing past the volume's end counts, so the
        // needle that did not fit is no shard; the next put goes to another disk (R33)
        Err(e) if e.kind() == io::ErrorKind::StorageFull => {
            mark_full(st, &format!("append to v{number:08x}: {e}"));
            Err(Appended::Full)
        }
        Ok(offset) => {
            st.status
                .puts
                .fetch_add(u64::from(!header.is_tombstone()), Ordering::Relaxed);
            st.status
                .bytes
                .fetch_add(u64::from(header.len), Ordering::Relaxed);
            Ok((number, offset))
        }
        Err(e) => Err(Appended::Failed(format!("append to v{number:08x}: {e}"))),
    }
}

/// The bytes the append at `offset` wrote: from there to the end of the volume it went to, the
/// current one.
fn written_from(st: &WriterState, offset: u64) -> u64 {
    st.current
        .as_ref()
        .map_or(0, |v| v.end.saturating_sub(offset))
}

/// Marks the disk full; the first time it fills up (until a new volume fits again) that is a
/// `disk_full` event, so the operator sees why new shards go to other disks.
fn mark_full(st: &WriterState, why: &str) {
    if !st.status.full.swap(true, Ordering::Relaxed) {
        crate::event!(
            log::Level::Warn,
            "disk_full",
            "{}: {why}; new shards go to the other disks",
            st.label
        );
    }
}

/// The index must agree with what the writer decided: every needle it appended is a new live
/// shard or a kill. Anything else means the two disagree about which shards are live, which the
/// next rebuild would settle; it is reported, never ignored.
fn check_applied(st: &WriterState, changes: &[Change], applied: &[Applied]) {
    let needles = changes.iter().filter_map(|c| match c {
        Change::Needle { found, .. } => Some(found),
        _ => None,
    });
    for (found, a) in needles.zip(applied) {
        let expected = if found.header.is_tombstone() {
            Applied::Killed
        } else {
            Applied::Stored
        };
        if *a != expected {
            crate::event!(
                log::Level::Error,
                "shard_index",
                "{}: the index took a needle at {} as {a:?}, not {expected:?}",
                st.label,
                found.offset
            );
        }
    }
}

/// Answers a job that was never tried.
fn refuse(job: Job, why: &str) {
    match job {
        Job::Put { reply, permit, .. } => {
            Answer::Put(reply, Err(PutError::Busy(why.into())), permit).send()
        }
        Job::Delete { reply, permit, .. }
        | Job::Forget { reply, permit, .. }
        | Job::Unlist { reply, permit, .. } => {
            Answer::Delete(reply, Err(io::Error::other(why.to_string())), permit).send()
        }
        Job::ForgetVolume { reply, permit, .. } => {
            let _ = reply.send(Err(io::Error::other(why.to_string())));
            drop(permit);
        }
    }
}

/// Drops the rows of `volume` when its file is gone from the disk ([`Job::ForgetVolume`]). Only
/// with the disk itself there (its id file is), so a disk that vanished from under its mount
/// point keeps its index for when it is back; never the volume that takes the appends.
fn forget_volume(st: &mut WriterState, volume: u32) -> io::Result<u64> {
    if st.current.as_ref().is_some_and(|v| v.number == volume) {
        return Err(io::Error::other(format!(
            "v{volume:08x} takes the disk's appends"
        )));
    }
    match std::fs::symlink_metadata(volume_path(&st.dir, volume)) {
        Ok(_) => return Ok(0),
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => return Err(e),
    }
    std::fs::symlink_metadata(st.dir.join(super::DISK_ID_FILE))?;
    let gone = st.index.forget_volumes(volume, volume)?;
    crate::event!(
        log::Level::Error,
        "shard_missing",
        "{}: the index named volume v{volume:08x}, which is not on the disk: its rows are \
         forgotten ({gone} live shards were there; they read as missing and are rebuilt)",
        st.label
    );
    Ok(gone)
}

/// Voids the needle of the live shard under `key` (not synced yet: the batch syncs each voided
/// volume once, [`Voided`]) and returns the change that drops its row with the batch's changes
/// ([`Change::Forget`]); none when no such shard is live. A shard this batch put or deleted is
/// left alone (the caller saw an older state).
#[allow(clippy::too_many_arguments)]
fn forget(
    st: &mut WriterState,
    live: &HashMap<ShardKey, Entry>,
    killed: &HashSet<ShardKey>,
    key: &ShardKey,
    blake3: Option<[u8; 32]>,
    moved: bool,
    needle: Option<(u32, u64)>,
    voided: &mut Vec<Voided>,
) -> io::Result<TakenOut> {
    if live.contains_key(key) || killed.contains(key) {
        return Ok(TakenOut::No);
    }
    let Some(e) = st.index.live(key)? else {
        return Ok(TakenOut::No);
    };
    if blake3.is_some_and(|b| b != e.blake3) {
        return Ok(TakenOut::No);
    }
    // the shard the caller found bad lay at `needle`; one live elsewhere is a later write of the
    // same bytes (a rebuild after the bad one was taken out), and is the good copy
    if needle.is_some_and(|place| place != (e.volume, e.offset)) {
        return Ok(TakenOut::No);
    }
    // asked once there is something to take out, so a sweep over shards that are not here ends clean
    let dispute = match st.ask.now() {
        MayDelete::Yes => None,
        MayDelete::No(d) if moved => return Err(stays(&d)),
        MayDelete::No(d) => Some(d),
    };
    let path = volume_path(&st.dir, e.volume);
    // A caller that names the place says a read of the bytes there failed a check. One read is not
    // the disk's word: a flaky cable, controller or RAM fails reads and flips bits for a while,
    // and a void is irreversible (a rebuild skips void needles). This is the one place that voids
    // a bad shard, so the needle is read once more HERE, from the device, whatever the caller
    // did: only a read that fails the check again voids it, and a read that cannot be made keeps
    // the shard and says so (X-DELTA-NODE2-1). A caller that names no place says the shard fits
    // its chunk badly (the group's check): its own bytes are fine and it is replaced as asked.
    if needle.is_some() && !moved {
        // the caps first: this look reads a whole needle in the disk's only writer thread, so it is
        // not made when the window's take-outs are used up (it could not end in a void) or its looks
        // are (X-DELTA-NODE3-6); the take-out is spent below, after the look confirmed it
        look_allowed(st)?;
        match settle_row(&path, e.offset, key, e.len, &e.blake3) {
            Settled::Whole => {
                log::warn!(
                    target: "azlin::shard_corrupt",
                    "{}: v{:08x}@{}: a read of the shard failed its check, and the same needle read again from the device is whole: nothing is taken out",
                    st.label, e.volume, e.offset
                );
                return Ok(TakenOut::No);
            }
            Settled::Bad => {}
            Settled::Unread(why) => {
                return Err(io::Error::other(format!(
                    "{}: v{:08x}@{}: a read of the shard failed its check and the needle could not be read again ({why}): the shard is kept",
                    st.label, e.volume, e.offset
                )));
            }
            // the server ran short of file descriptors or memory: no look was made, nothing is decided,
            // the shard is kept (X-DELTA-NODE5-9)
            Settled::Short(why) => {
                return Err(io::Error::new(
                    io::ErrorKind::OutOfMemory,
                    format!(
                        "{}: v{:08x}@{}: a read of the shard failed its check and the needle could not be read again because this server is short of file descriptors or memory ({why}): the shard is kept",
                        st.label, e.volume, e.offset
                    ),
                ));
            }
        }
    }
    // a bad shard voided is gone for good: only so many a window (a copy moved home is the
    // drain's normal work and counts for nothing)
    if !moved {
        take_out_allowed(st)?;
    }
    if let (Some(d), Some(_)) = (dispute, needle) {
        return Ok(TakenOut::Unlisted(Unlisted {
            key: *key,
            blake3: e.blake3,
            volume: e.volume,
            offset: e.offset,
            len: e.len,
            why: WhyUnlisted::Dispute(d),
        }));
    }
    if let Some(h) = header_at(&path, e.offset)? {
        if h.pg == key.pg && h.chunk == key.chunk && h.pos == key.pos && !h.is_void() {
            void_needle_unsynced(&st.faults, &st.label, &path, e.offset, &h)?;
        }
    }
    voided.push(Voided {
        path,
        key: *key,
        volume: e.volume,
        offset: e.offset,
        moved,
    });
    Ok(TakenOut::Voided(Change::Forget {
        key: *key,
        blake3: e.blake3,
        volume: e.volume,
        offset: e.offset,
        len: e.len,
    }))
}

/// Drops the row of the live shard under `key` that lies at `place` with hash `blake3`, for a caller
/// whose looks all failed with I/O errors (X-DELTA-NODE3-1); none when no such row is live. The
/// needle is left exactly as it is: nothing is voided, nothing is read (the caller read it three
/// times already, and this is the disk's only writer thread), and nothing is synced. A shard this
/// batch put or deleted is left alone (the caller saw an older state), and so is one that lives
/// elsewhere now (a rebuild wrote it again meanwhile: that is the good copy, REVIEW28 B6-5). The
/// row is a shard taken out like a void is: it counts against [`TAKE_OUT_CAP`], so a cable that
/// stays out for minutes cannot unlist a whole disk.
fn unlist(
    st: &mut WriterState,
    live: &HashMap<ShardKey, Entry>,
    killed: &HashSet<ShardKey>,
    key: &ShardKey,
    blake3: [u8; 32],
    place: (u32, u64),
) -> io::Result<Option<Unlisted>> {
    if live.contains_key(key) || killed.contains(key) {
        return Ok(None);
    }
    let Some(e) = st.index.live(key)? else {
        return Ok(None);
    };
    if e.blake3 != blake3 || (e.volume, e.offset) != place {
        return Ok(None);
    }
    take_out_allowed(st)?;
    Ok(Some(Unlisted {
        key: *key,
        blake3: e.blake3,
        volume: e.volume,
        offset: e.offset,
        len: e.len,
        why: WhyUnlisted::Unread,
    }))
}

/// Whether the second look at a needle may be made now (X-DELTA-NODE3-6), checked BEFORE the read:
/// the take-out window must have room - a peek, nothing is spent: a look that finds the needle bad
/// ends in a void, and a window whose tokens are used up cannot void, so it does not look (the same
/// refusal as [`take_out_allowed`], told once) - and the looks have their own cap ([`LOOK_CAP`]),
/// which the looks that end whole or unread, spending no take-out, are counted in.
fn look_allowed(st: &mut WriterState) -> io::Result<()> {
    let now = Millis::from_duration(st.up.elapsed());
    if st.taken_out.used(TAKE_OUT_CAP, now) >= TAKE_OUT_CAP.max {
        // full: `attempt` counts nothing then, and refuses as a spend would
        return take_out_allowed_at(st, now);
    }
    match st.looked.attempt(LOOK_CAP, now) {
        Attempt::Go => Ok(()),
        Attempt::Capped { retry_after } => Err(io::Error::new(
            io::ErrorKind::QuotaExceeded,
            format!(
                "{}: {} second looks at shards that failed a read in {} s: no more for {} s, the shard is kept",
                st.label,
                LOOK_CAP.max,
                LOOK_CAP.per.get(),
                retry_after.get()
            ),
        )),
    }
}

/// Counts one bad-shard take-out against [`TAKE_OUT_CAP`]: an error (kind `QuotaExceeded`, so a
/// caller can tell it) once the window is full, and one event for the window.
fn take_out_allowed(st: &mut WriterState) -> io::Result<()> {
    let now = Millis::from_duration(st.up.elapsed());
    take_out_allowed_at(st, now)
}

/// [`take_out_allowed`] at `now` (the clock of [`WriterState::up`]).
fn take_out_allowed_at(st: &mut WriterState, now: Millis) -> io::Result<()> {
    match st.taken_out.attempt(TAKE_OUT_CAP, now) {
        Attempt::Go => {
            st.cap_told = false;
            Ok(())
        }
        Attempt::Capped { retry_after } => {
            if !st.cap_told {
                st.cap_told = true;
                crate::event!(
                    log::Level::Error,
                    "shard_corrupt",
                    "{}: {} shards failed their check or could not be read within {} s: this disk or its controller \
                     corrupts reads. Nothing more is voided or unlisted for {} s (reads of them answer \
                     corrupt or unreadable and are served from the other shards); look at the disk",
                    st.label,
                    TAKE_OUT_CAP.max,
                    TAKE_OUT_CAP.per.get(),
                    retry_after.get()
                );
            }
            Err(io::Error::new(
                io::ErrorKind::QuotaExceeded,
                format!(
                    "{}: {} shards were voided as bad in {} s: no more until the window moves on",
                    st.label,
                    TAKE_OUT_CAP.max,
                    TAKE_OUT_CAP.per.get()
                ),
            ))
        }
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use azlin_proto::needle::{block_hashes, shard_payload_at};
    use tokio::sync::Semaphore;

    use super::*;
    use crate::s3d::store::faults::{CreateFault, DiskError, DiskFault, PowerCut, TornWrite};
    use crate::s3d::store::shard::flaky;
    use crate::s3d::store::shard::index::IndexConfig;
    use crate::s3d::store::shard::tests::{chunk, pg_of};
    use crate::s3d::store::shard::volume::{scan, volume_numbers};

    /// The disk the tests' writers write to, by its faults' name.
    pub(super) const LABEL: &str = "azlin-data1";

    /// A writer of the shard directory `dir` (its index in there too), with no volume open: the
    /// first append makes one after the newest there.
    pub(super) fn state(dir: &Path, faults: Arc<Faults>, status: Arc<DiskStatus>) -> WriterState {
        std::fs::create_dir_all(dir).unwrap();
        let (index, _) = Index::open(&dir.join("index.db"), IndexConfig::default()).unwrap();
        let next = volume_numbers(dir).unwrap().last().map_or(1, |n| n + 1);
        WriterState {
            label: LABEL.into(),
            dir: dir.to_path_buf(),
            index,
            current: None,
            next,
            capacity: 64 << 20,
            preallocate: false,
            faults,
            status,
            behind: false,
            taken_out: CapWindow::new(),
            looked: CapWindow::new(),
            up: Instant::now(),
            cap_told: false,
            ask: AskDelete::always(),
        }
    }

    /// A put of shard 0 of chunk `n` with `len` bytes, holding one unit of `budget`, and where its
    /// answer comes.
    pub(super) fn put_job(
        n: u32,
        len: usize,
        budget: &Arc<Semaphore>,
    ) -> (Job, oneshot::Receiver<Result<Entry, PutError>>) {
        let c = chunk(n);
        let payload = Bytes::from(vec![(n % 251) as u8; len]);
        let header = ShardHeader {
            flags: 0,
            pos: 0,
            k: 4,
            m: 2,
            len: len as u32,
            bucket: 4,
            chunk: c,
            chunk_len: 4 * len as u32,
            epoch: 21,
            pg: pg_of(&c),
            written_at: 0,
            blake3: *blake3::hash(&payload).as_bytes(),
            chunk_blake3: [3; 32],
        };
        let (reply, answer) = oneshot::channel();
        let job = Job::Put {
            header,
            table: block_hashes(&payload),
            payload,
            permit: budget.clone().try_acquire_owned().unwrap(),
            reply,
        };
        (job, answer)
    }

    /// A write that fails in the middle of a group commit fails every answer of the batch: the
    /// shards appended before it were never synced, so a receipt for one of them would be for a
    /// shard the next power cut can take; the ones after it are never tried.
    #[test]
    fn a_batch_with_one_failed_write_receipts_none_of_its_shards() {
        let dir = tempfile::tempdir().unwrap();
        let shard_dir = dir.path().join("shards");
        let faults = Arc::new(Faults::default());
        // the batch's second append lands in part and fails
        let tear = DiskFault {
            torn_write: Some(TornWrite {
                after_writes: 1,
                keep_bytes: Some(azlin_proto::units::ByteSize::new(300)),
                crash: false,
            }),
            ..Default::default()
        };
        faults.set(LABEL, tear);
        let status = Arc::new(DiskStatus::default());
        let budget = Arc::new(Semaphore::new(3));
        // all three wait before the loop starts, so they make one batch
        let (tx, rx) = std::sync::mpsc::sync_channel(3);
        let mut answers = Vec::new();
        for n in 0..3u32 {
            let (job, answer) = put_job(20_000 + n, 1000, &budget);
            assert!(tx.send(job).is_ok(), "the queue closed");
            answers.push(answer);
        }
        drop(tx);
        run(state(&shard_dir, faults.clone(), status.clone()), rx);
        let seen = faults.status();
        assert_eq!(
            seen.disks.get(LABEL).map(|d| d.writes),
            Some(2),
            "the second append was the torn one, the third was never tried: {seen:?}"
        );
        let len = std::fs::metadata(volume_path(&shard_dir, 1)).unwrap().len();
        assert_eq!(
            len,
            shard_needle_size(1000) + 300,
            "the first needle whole, 300 bytes of the second"
        );
        for (n, mut a) in answers.into_iter().enumerate() {
            let r = a.try_recv();
            assert!(
                matches!(r, Ok(Err(_))),
                "shard {n} of the batch with the failed write: {r:?}"
            );
        }
        assert!(
            status.failed.load(Ordering::Relaxed),
            "a failed write fails the disk"
        );
        assert_eq!(
            status.batches.load(Ordering::Relaxed),
            0,
            "no batch was synced"
        );
    }

    /// REVIEW28 B6-6: a controller that corrupts transfers makes every read fail its check, twice, and
    /// every shard read in that minute was voided - irreversibly, the rebuild skips void needles - on
    /// every disk behind it. The writer voids at most TAKE_OUT_CAP.max shards as bad in a window and
    /// answers the rest with a QuotaExceeded error; the shards stay live in the index, a moved copy
    /// (the drain's normal work) counts for nothing. RED by reasoning: on the old code all
    /// max + 5 shards are voided.
    #[test]
    fn b6_6_a_disk_that_corrupts_reads_has_only_so_many_shards_voided_a_window() {
        let dir = tempfile::tempdir().unwrap();
        let shard_dir = dir.path().join("shards");
        let cap = TAKE_OUT_CAP.max as usize;
        let n = cap + 5;
        let budget = Arc::new(Semaphore::new(2 * n + 8));
        let faults = Arc::new(Faults::default());
        let status = Arc::new(DiskStatus::default());
        let payload_of = |id: u32| vec![(id % 251) as u8; 100];
        let key_of = |id: u32| {
            let c = chunk(id);
            ShardKey {
                pg: pg_of(&c),
                chunk: c,
                pos: 0,
            }
        };
        let ids: Vec<u32> = (0..n as u32).map(|i| 40_000 + i).collect();
        let moved_ids: Vec<u32> = (0..3u32).map(|i| 50_000 + i).collect();
        // phase one: the shards are written (a shard put in a batch is left alone by a forget in it)
        let (tx, rx) = std::sync::mpsc::sync_channel(2 * n);
        let mut puts = Vec::new();
        for id in ids.iter().chain(&moved_ids) {
            let (job, answer) = put_job(*id, 100, &budget);
            assert!(tx.send(job).is_ok(), "the queue closed");
            puts.push(answer);
        }
        drop(tx);
        run(state(&shard_dir, faults.clone(), status.clone()), rx);
        for mut a in puts {
            assert!(
                matches!(a.try_recv(), Ok(Ok(_))),
                "setup: a shard was stored"
            );
        }
        // phase two: n bad take-outs as a corrupting controller asks for them, then three moved copies
        let (tx, rx) = std::sync::mpsc::sync_channel(2 * n);
        let mut forgets = Vec::new();
        for (id, moved) in ids
            .iter()
            .map(|i| (*i, false))
            .chain(moved_ids.iter().map(|i| (*i, true)))
        {
            let (reply, answer) = oneshot::channel();
            let job = Job::Forget {
                key: key_of(id),
                blake3: Some(*blake3::hash(&payload_of(id)).as_bytes()),
                moved,
                at: None,
                permit: budget.clone().try_acquire_owned().unwrap(),
                reply,
            };
            assert!(tx.send(job).is_ok(), "the queue closed");
            forgets.push((id, moved, answer));
        }
        drop(tx);
        run(state(&shard_dir, faults, status), rx);
        let mut voided = 0;
        for (id, moved, mut answer) in forgets {
            match answer.try_recv() {
                Ok(Ok(true)) => voided += usize::from(!moved),
                Ok(Err(e)) => {
                    assert!(!moved, "a moved copy was refused: {e}");
                    assert_eq!(e.kind(), io::ErrorKind::QuotaExceeded, "shard {id}: {e}");
                }
                other => assert!(
                    moved && matches!(other, Ok(Ok(true))),
                    "shard {id}: {other:?}"
                ),
            }
        }
        assert_eq!(voided, cap, "the cap on bad-shard take-outs");
        // the index agrees: the first `cap` are gone, the last five live, the moved copies gone
        let (index, _) = Index::open(&shard_dir.join("index.db"), IndexConfig::default()).unwrap();
        for (i, id) in ids.iter().enumerate() {
            let live = index.live(&key_of(*id)).unwrap().is_some();
            assert_eq!(live, i >= cap, "shard {i} of the take-outs");
        }
        for id in &moved_ids {
            assert!(
                index.live(&key_of(*id)).unwrap().is_none(),
                "a moved copy stayed"
            );
        }
    }

    /// X-DELTA-NODE3-1: an unlisting is a shard the writer takes out of the index, and it counts
    /// against the same cap as a void ([`TAKE_OUT_CAP`]): a cable that stays out for minutes fails every
    /// look of a scrub step, and without the cap the step would unlist the whole volume's shards. The
    /// first `max` jobs drop their rows, the rest answer `QuotaExceeded` and their rows stay listed;
    /// and no needle is voided either way (an unlisting leaves the header and the bytes alone), nor is
    /// anything synced for it. A job aimed at a shard this batch put is left alone. RED by the cap
    /// left out of `unlist`: all max + 5 rows go.
    #[test]
    fn x_delta_node3_1_an_unlisting_is_a_take_out_the_cap_counts_and_it_voids_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let shard_dir = dir.path().join("shards");
        let cap = TAKE_OUT_CAP.max as usize;
        let n = cap + 5;
        let budget = Arc::new(Semaphore::new(2 * n + 8));
        let faults = Arc::new(Faults::default());
        let status = Arc::new(DiskStatus::default());
        let payload_of = |id: u32| vec![(id % 251) as u8; 100];
        let key_of = |id: u32| {
            let c = chunk(id);
            ShardKey {
                pg: pg_of(&c),
                chunk: c,
                pos: 0,
            }
        };
        let ids: Vec<u32> = (0..n as u32).map(|i| 60_000 + i).collect();
        let (tx, rx) = std::sync::mpsc::sync_channel(2 * n);
        let mut puts = Vec::new();
        for id in &ids {
            let (job, answer) = put_job(*id, 100, &budget);
            assert!(tx.send(job).is_ok(), "the queue closed");
            puts.push(answer);
        }
        drop(tx);
        run(state(&shard_dir, faults.clone(), status.clone()), rx);
        for mut a in puts {
            assert!(
                matches!(a.try_recv(), Ok(Ok(_))),
                "setup: a shard was stored"
            );
        }
        let (index, _) = Index::open(&shard_dir.join("index.db"), IndexConfig::default()).unwrap();
        let rows: Vec<Entry> = ids
            .iter()
            .map(|id| index.live(&key_of(*id)).unwrap().unwrap())
            .collect();
        drop(index);
        let (tx, rx) = std::sync::mpsc::sync_channel(2 * n);
        let mut asks = Vec::new();
        for (id, row) in ids.iter().zip(&rows) {
            let (reply, answer) = oneshot::channel();
            let job = Job::Unlist {
                key: key_of(*id),
                blake3: *blake3::hash(&payload_of(*id)).as_bytes(),
                place: (row.volume, row.offset),
                permit: budget.clone().try_acquire_owned().unwrap(),
                reply,
            };
            assert!(tx.send(job).is_ok(), "the queue closed");
            asks.push((*id, answer));
        }
        drop(tx);
        run(state(&shard_dir, faults.clone(), status), rx);
        let mut dropped = 0;
        for (id, mut answer) in asks {
            match answer.try_recv() {
                Ok(Ok(true)) => dropped += 1,
                Ok(Err(e)) => assert_eq!(e.kind(), io::ErrorKind::QuotaExceeded, "shard {id}: {e}"),
                other => panic!("shard {id}: {other:?}"),
            }
        }
        assert_eq!(dropped, cap, "the cap on shards the writer takes out");
        let (index, _) = Index::open(&shard_dir.join("index.db"), IndexConfig::default()).unwrap();
        for (i, (id, row)) in ids.iter().zip(&rows).enumerate() {
            assert_eq!(
                index.live(&key_of(*id)).unwrap().is_some(),
                i >= cap,
                "shard {i} of the unlistings"
            );
            let head = header_at(&volume_path(&shard_dir, row.volume), row.offset)
                .unwrap()
                .unwrap();
            assert!(!head.is_void(), "shard {i}: an unlisting voided its needle");
        }
        assert_eq!(
            faults.status().unsynced_files,
            0,
            "an unlisting writes nothing that waits for a sync"
        );
    }

    /// X-DELTA-NODE3-1: the writer's own thread catches the index up with the volumes when a batch's
    /// index commit failed (the sixteen receipts of the test above stand), and it NEVER waits: the disk's
    /// puts queue behind it. A receipted needle the disk will not read is judged on its second look and
    /// left out of the index - no 30 s pause, nothing voided, the other fifteen indexed - so its group
    /// rebuilds it. RED by the old arm (a needle the second look could not read indexed live): the
    /// first needle is indexed.
    #[test]
    fn x_delta_node3_1_the_writers_catch_up_never_waits_and_leaves_an_unreadable_needle_out_of_the_index(
    ) {
        let dir = tempfile::tempdir().unwrap();
        let shard_dir = dir.path().join("shards");
        let faults = Arc::new(Faults::default());
        let status = Arc::new(DiskStatus::default());
        let budget = Arc::new(Semaphore::new(18));
        let mut st = state(&shard_dir, faults, status.clone());
        let index_path = shard_dir.join("index.db");
        let reader = Index::open_reader(&index_path, IndexConfig::default()).unwrap();
        let side = crate::util::sqlite::open(&index_path).unwrap();
        side.execute_batch(
            "create trigger refuse_rows before insert on shards \
             begin select raise(abort, 'the index takes no rows (test)'); end;",
        )
        .unwrap();
        let (jobs, answers): (Vec<Job>, Vec<_>) = (0..16u32)
            .map(|n| put_job(23_000 + n, 1000, &budget))
            .unzip();
        commit(&mut st, jobs);
        for (n, mut a) in answers.into_iter().enumerate() {
            assert!(matches!(a.try_recv(), Ok(Ok(_))), "put {n} of the batch");
        }
        assert!(
            st.behind,
            "the failed index commit leaves the writer behind"
        );
        // the first needle of the first volume: the disk will not read its payload from now on
        let path = volume_path(&shard_dir, 1);
        let from = shard_payload_at(1000);
        let planted = flaky::plant(&path, from, from + 1000, flaky::Hit::Eio, None);
        side.execute_batch("drop trigger refuse_rows").unwrap();
        let (job, mut next) = put_job(23_100, 1000, &budget);
        commit(&mut st, vec![job]);
        assert!(
            matches!(next.try_recv(), Ok(Ok(_))),
            "the put after the catch-up"
        );
        assert!(!st.behind, "the catch-up worked");
        assert!(planted.fired() >= 2, "the scan's read and its second look");
        assert!(
            flaky::pauses(&shard_dir).is_empty(),
            "the writer's thread waited between looks: {:?}",
            flaky::pauses(&shard_dir)
        );
        assert!(
            reader.live(&key_of(23_000)).unwrap().is_none(),
            "a needle the disk will not read was indexed live"
        );
        for n in 1..16u32 {
            assert!(
                reader.live(&key_of(23_000 + n)).unwrap().is_some(),
                "shard {n}: the catch-up left it out"
            );
        }
        assert!(
            !header_at(&path, 0).unwrap().unwrap().is_void(),
            "the needle was voided on reads that never came"
        );
    }

    /// A forget aimed at the needle of `key` at `place`, holding one unit of `budget`, and where its
    /// answer comes.
    fn forget_job(
        key: ShardKey,
        blake3: [u8; 32],
        place: (u32, u64),
        budget: &Arc<Semaphore>,
    ) -> (Job, oneshot::Receiver<io::Result<bool>>) {
        let (reply, answer) = oneshot::channel();
        let job = Job::Forget {
            key,
            blake3: Some(blake3),
            moved: false,
            at: Some(place),
            permit: budget.clone().try_acquire_owned().unwrap(),
            reply,
        };
        (job, answer)
    }

    /// Writes `n` shards of 100 bytes (ids from `first`) through the writer, and the rows the index has
    /// for them afterwards.
    fn written(shard_dir: &Path, first: u32, n: usize) -> (Vec<u32>, Vec<Entry>) {
        let budget = Arc::new(Semaphore::new(2 * n + 8));
        let ids: Vec<u32> = (0..n as u32).map(|i| first + i).collect();
        let (tx, rx) = std::sync::mpsc::sync_channel(2 * n);
        let mut puts = Vec::new();
        for id in &ids {
            let (job, answer) = put_job(*id, 100, &budget);
            assert!(tx.send(job).is_ok(), "the queue closed");
            puts.push(answer);
        }
        drop(tx);
        run(
            state(
                shard_dir,
                Arc::new(Faults::default()),
                Arc::new(DiskStatus::default()),
            ),
            rx,
        );
        for mut a in puts {
            assert!(
                matches!(a.try_recv(), Ok(Ok(_))),
                "setup: a shard was stored"
            );
        }
        let (index, _) = Index::open(&shard_dir.join("index.db"), IndexConfig::default()).unwrap();
        let rows = ids
            .iter()
            .map(|id| index.live(&key_of(*id)).unwrap().unwrap())
            .collect();
        (ids, rows)
    }

    /// X-DELTA-NODE3-6: `forget` read the needle again from the device (a whole-needle read, up to
    /// 1 MiB) in the disk's only writer thread, and asked the take-out cap only AFTER the read: once the
    /// window's tokens were used up every further forget (and under read load, every shard that fails
    /// twice in `get` queues one) still cost the thread a whole-needle read before it was refused, with
    /// the puts of the disk waiting behind it. The cap is peeked first now: here max + 2 shards, every
    /// read of the volume comes back wrong (a flipped byte), all aimed in one writer's life: the first
    /// max are voided, the last two are refused and NOT read - the fault fired for the look and for the
    /// void's own header read of each voided needle (2 x max), and not for the two that were refused.
    /// RED by the fix reverted (the cap asked after the look): 2 x max + 2.
    #[test]
    fn x_delta_node3_6_once_the_take_out_cap_is_used_up_no_further_look_is_made() {
        let dir = tempfile::tempdir().unwrap();
        let shard_dir = dir.path().join("shards");
        let cap = TAKE_OUT_CAP.max as usize;
        let n = cap + 2;
        let (ids, rows) = written(&shard_dir, 80_000, n);
        let payload_of = |id: u32| vec![(id % 251) as u8; 100];
        let planted = flaky::plant(
            &volume_path(&shard_dir, 1),
            0,
            u64::MAX,
            flaky::Hit::Flip,
            None,
        );
        let budget = Arc::new(Semaphore::new(2 * n + 8));
        let (tx, rx) = std::sync::mpsc::sync_channel(2 * n);
        let mut asks = Vec::new();
        for (id, row) in ids.iter().zip(&rows) {
            let (job, answer) = forget_job(
                key_of(*id),
                *blake3::hash(&payload_of(*id)).as_bytes(),
                (row.volume, row.offset),
                &budget,
            );
            assert!(tx.send(job).is_ok(), "the queue closed");
            asks.push((*id, answer));
        }
        drop(tx);
        run(
            state(
                &shard_dir,
                Arc::new(Faults::default()),
                Arc::new(DiskStatus::default()),
            ),
            rx,
        );
        let mut voided = 0;
        for (id, mut answer) in asks {
            match answer.try_recv() {
                Ok(Ok(true)) => voided += 1,
                Ok(Err(e)) => assert_eq!(e.kind(), io::ErrorKind::QuotaExceeded, "shard {id}: {e}"),
                other => panic!("shard {id}: {other:?}"),
            }
        }
        assert_eq!(voided, cap, "the cap on bad-shard take-outs");
        assert_eq!(
            planted.fired() as usize,
            2 * cap,
            "a look was made for a forget the cap refused"
        );
    }

    /// X-DELTA-NODE3-6, the looks' own bound: the looks that end whole or unread spend no token of the
    /// take-out cap, so a disk that fails reads at some rate made the thread read whole needles for
    /// ever. [`LOOK_CAP`] looks a window: here the same whole shard is forgotten that many times (each a
    /// look that ends whole: nothing is voided, `false`), and the next forget - aimed at a needle whose
    /// reads come back wrong, which would be voided - is refused without a look: `QuotaExceeded`, the
    /// fault never fired, the needle not void. RED by the bound left out: that needle is voided.
    #[test]
    fn x_delta_node3_6_the_looks_have_a_cap_of_their_own() {
        let dir = tempfile::tempdir().unwrap();
        let shard_dir = dir.path().join("shards");
        let looks = LOOK_CAP.max as usize;
        let (ids, rows) = written(&shard_dir, 90_000, 2);
        let payload_of = |id: u32| vec![(id % 251) as u8; 100];
        let (whole, doomed) = (0, 1);
        let planted = flaky::plant(
            &volume_path(&shard_dir, rows[doomed].volume),
            rows[doomed].offset,
            rows[doomed].offset + shard_needle_size(100),
            flaky::Hit::Flip,
            None,
        );
        let budget = Arc::new(Semaphore::new(looks + 16));
        let (tx, rx) = std::sync::mpsc::sync_channel(looks + 8);
        let mut asks = Vec::new();
        for _ in 0..looks {
            let (job, answer) = forget_job(
                key_of(ids[whole]),
                *blake3::hash(&payload_of(ids[whole])).as_bytes(),
                (rows[whole].volume, rows[whole].offset),
                &budget,
            );
            assert!(tx.send(job).is_ok(), "the queue closed");
            asks.push(answer);
        }
        let (job, mut last) = forget_job(
            key_of(ids[doomed]),
            *blake3::hash(&payload_of(ids[doomed])).as_bytes(),
            (rows[doomed].volume, rows[doomed].offset),
            &budget,
        );
        assert!(tx.send(job).is_ok(), "the queue closed");
        drop(tx);
        run(
            state(
                &shard_dir,
                Arc::new(Faults::default()),
                Arc::new(DiskStatus::default()),
            ),
            rx,
        );
        for (i, mut a) in asks.into_iter().enumerate() {
            assert!(
                matches!(a.try_recv(), Ok(Ok(false))),
                "look {i}: a whole needle"
            );
        }
        match last.try_recv() {
            Ok(Err(e)) => assert_eq!(e.kind(), io::ErrorKind::QuotaExceeded, "{e}"),
            other => panic!("a forget past the looks' cap: {other:?}"),
        }
        assert_eq!(planted.fired(), 0, "a look was made past the looks' cap");
        // the fault flips every read of the needle's bytes, the header read below included
        drop(planted);
        assert!(
            !header_at(
                &volume_path(&shard_dir, rows[doomed].volume),
                rows[doomed].offset
            )
            .unwrap()
            .unwrap()
            .is_void(),
            "the needle was voided on a look past the cap"
        );
    }

    /// REVIEW28 B6-2 (K13): the batch's fdatasync through the writer's own loop, in the two shapes
    /// the store-level tests cannot make: a batch that ends one volume and starts the next, and a
    /// delete alone in its batch. The fault layer records every write no real sync has covered (no
    /// disk lies, no crash is armed); after each batch nothing may be recorded, and a power cut
    /// takes nothing.
    #[test]
    fn a_batch_across_two_volumes_and_a_delete_alone_are_synced_before_they_are_answered() {
        let dir = tempfile::tempdir().unwrap();
        let shard_dir = dir.path().join("shards");
        let faults = Arc::new(Faults::default());
        faults.set_track_unsynced(true);
        let status = Arc::new(DiskStatus::default());
        let budget = Arc::new(Semaphore::new(8));

        // Five puts queued before the loop starts make one batch. 30 000 bytes make a 32 KiB
        // needle and three fit a volume of 100 KiB: the batch ends volume 1 and starts volume 2,
        // and volume 1's tail is covered only by the sync of the volume the batch retired.
        let mut st = state(&shard_dir, faults.clone(), status.clone());
        st.capacity = 100 * 1024;
        let (tx, rx) = std::sync::mpsc::sync_channel(5);
        let mut answers = Vec::new();
        for n in 0..5u32 {
            let (job, answer) = put_job(30_000 + n, 30_000, &budget);
            assert!(tx.send(job).is_ok(), "the queue closed");
            answers.push(answer);
        }
        drop(tx);
        run(st, rx);
        assert_eq!(
            volume_numbers(&shard_dir).unwrap(),
            vec![1, 2],
            "the batch spilled into a second volume"
        );
        for (n, mut a) in answers.into_iter().enumerate() {
            assert!(
                matches!(a.try_recv(), Ok(Ok(_))),
                "shard {n} of the batch was stored"
            );
        }
        assert_eq!(
            faults.status().unsynced_files,
            0,
            "a batch that spilled into a second volume was answered with a volume's tail unsynced"
        );
        assert_eq!(
            faults.unsynced_at_answer(),
            0,
            "an answer of the batch went out while a volume's tail was not yet synced"
        );

        // A delete alone: its tombstone is a write like the puts', and a batch of deletes is a
        // batch that wrote.
        let target = chunk(30_000);
        let (tx, rx) = std::sync::mpsc::sync_channel(1);
        let (reply, mut answer) = oneshot::channel();
        let delete = Job::Delete {
            key: ShardKey {
                pg: pg_of(&target),
                chunk: target,
                pos: 0,
            },
            permit: budget.clone().try_acquire_owned().unwrap(),
            reply,
        };
        assert!(tx.send(delete).is_ok(), "the queue closed");
        drop(tx);
        run(state(&shard_dir, faults.clone(), status.clone()), rx);
        assert!(
            matches!(answer.try_recv(), Ok(Ok(true))),
            "the shard was killed"
        );
        assert_eq!(
            faults.status().unsynced_files,
            0,
            "a delete was answered before its tombstone was synced"
        );
        assert_eq!(
            faults.unsynced_at_answer(),
            0,
            "the delete was answered while its tombstone was not yet synced"
        );
        let cuts = faults.power_cut(&PowerCut::default());
        assert!(
            cuts.is_empty(),
            "the power cut found writes no fdatasync covered: {cuts:?}"
        );
    }

    /// The key of the shard [`put_job`] writes for `n`.
    fn key_of(n: u32) -> ShardKey {
        let c = chunk(n);
        ShardKey {
            pg: pg_of(&c),
            chunk: c,
            pos: 0,
        }
    }

    /// X-DELTA-EDGE T29 (E14): sixteen puts wait on one `fdatasync` and it fails (ENOSPC at the
    /// flush, or EIO) after their needles were appended. No answer may be a receipt, since nothing
    /// of the batch is known to be on the disk: all sixteen are Busy and say why. The disk is
    /// failed (on Linux a failed sync may have dropped the dirty pages, so the batch is never
    /// retried), no batch counts as synced and the index took none of the sixteen rows. RED when
    /// the sync's error is not taken for a failure: the sixteen answers are then receipts for
    /// shards no sync covered, and the first assertion on them fails.
    #[test]
    fn a_failed_fdatasync_fails_all_16_puts_and_the_disk() {
        for kind in [DiskError::Enospc, DiskError::Eio] {
            let dir = tempfile::tempdir().unwrap();
            let shard_dir = dir.path().join("shards");
            let faults = Arc::new(Faults::default());
            faults.set(
                LABEL,
                DiskFault {
                    fsync_error: Some(kind),
                    ..Default::default()
                },
            );
            let status = Arc::new(DiskStatus::default());
            let budget = Arc::new(Semaphore::new(16));
            // all sixteen wait before the loop starts, so they make one batch and one fdatasync
            let (tx, rx) = std::sync::mpsc::sync_channel(16);
            let mut answers = Vec::new();
            for n in 0..16u32 {
                let (job, answer) = put_job(21_000 + n, 1000, &budget);
                assert!(tx.send(job).is_ok(), "the queue closed");
                answers.push(answer);
            }
            drop(tx);
            run(state(&shard_dir, faults.clone(), status.clone()), rx);
            for (n, mut a) in answers.into_iter().enumerate() {
                match a.try_recv() {
                    Ok(Err(PutError::Busy(why))) => assert!(
                        why.contains("fdatasync"),
                        "{kind:?}: put {n} was refused without saying that the sync failed: {why}"
                    ),
                    other => panic!("{kind:?}: put {n} of the batch whose sync failed: {other:?}"),
                }
            }
            assert!(
                status.failed.load(Ordering::Relaxed),
                "{kind:?}: a failed fdatasync fails the disk"
            );
            assert!(
                !status.full.load(Ordering::Relaxed),
                "{kind:?}: the failed sync is the disk's failure, not a full disk"
            );
            assert_eq!(
                status.batches.load(Ordering::Relaxed),
                0,
                "{kind:?}: no batch was synced"
            );
            // the fault fired at the sync and nowhere else: every needle was appended first
            assert_eq!(
                status.puts.load(Ordering::Relaxed),
                16,
                "{kind:?}: all sixteen needles were appended before the sync failed"
            );
            let seen = faults.status();
            let fired = seen.disks.get(LABEL).map(|d| (d.errors, d.failed_writes));
            assert_eq!(
                fired,
                Some((1, 0)),
                "{kind:?}: one failed sync, no failed write: {seen:?}"
            );
            // the index took no row of the batch: a read of any of them finds nothing
            let (index, _) =
                Index::open(&shard_dir.join("index.db"), IndexConfig::default()).unwrap();
            for n in 0..16u32 {
                assert!(
                    index.get(&key_of(21_000 + n)).unwrap().is_none(),
                    "{kind:?}: the index holds a row of shard {n} of the batch whose sync failed"
                );
            }
        }
    }

    /// X-DELTA-EDGE T29 through the store (`ShardStore::put`, the writer thread and the reopen):
    /// the put that waited on the failed sync gets no receipt, the disk is failed and the next put
    /// is refused at the door. The needle's write landed all the same and no sync covered it: the
    /// reopen indexes it (nothing ever receipted it, so it is an orphan for the garbage
    /// collection), and the index the reopen comes to equals one rebuilt from the volumes. RED
    /// when the sync's error is not a failure: the put is answered with a receipt.
    #[tokio::test]
    async fn a_put_the_failed_fdatasync_did_not_cover_gets_no_receipt_and_the_reopened_index_equals_a_rebuilt_one(
    ) {
        use crate::s3d::store::shard::tests::{cfg, key, open, payload, put_req, specs};
        use crate::s3d::store::shard::volume::SHARD_DIR;
        use crate::s3d::store::shard::ShardStore;

        let dir = tempfile::tempdir().unwrap();
        let faults = Arc::new(Faults::default());
        let store =
            ShardStore::open(specs(dir.path(), &[1]), key(), faults.clone(), cfg()).unwrap();
        faults.set(
            LABEL,
            DiskFault {
                fsync_error: Some(DiskError::Eio),
                ..Default::default()
            },
        );
        let c = chunk(23_000);
        let bytes = payload(&c, 0, 30_000);
        let req = put_req(1, c, 0, &bytes);
        match store.put(&req, Bytes::from(bytes.clone())).await {
            Err(PutError::Busy(why)) => assert!(
                why.contains("fdatasync"),
                "the put was refused without saying that the sync failed: {why}"
            ),
            other => panic!("the put whose batch the failed sync did not cover: {other:?}"),
        }
        let stats = store.stats();
        assert!(
            stats[0].failed && !stats[0].full,
            "a failed fdatasync fails the disk (failed {}, full {})",
            stats[0].failed,
            stats[0].full
        );
        let again = store.put(&req, Bytes::from(bytes)).await;
        assert!(
            matches!(&again, Err(PutError::Busy(why)) if why == "the disk failed"),
            "a put to the failed disk is refused at the door: {again:?}"
        );
        drop(store);

        // the reopen finds the needle the failed sync did not cover (its write landed) and
        // indexes it; the index it comes to is the one a rebuild from the volumes makes
        let reopened = open(dir.path(), &[1], cfg());
        let kept = reopened.index_dump(1).await.unwrap();
        drop(reopened);
        let shards = dir.path().join("azlin-data1").join(SHARD_DIR);
        for name in ["index.db", "index.db-wal", "index.db-shm"] {
            let _ = std::fs::remove_file(shards.join(name));
        }
        let rebuilt = open(dir.path(), &[1], cfg()).index_dump(1).await.unwrap();
        let (kept, rebuilt) = (
            String::from_utf8_lossy(&kept).to_string(),
            String::from_utf8_lossy(&rebuilt).to_string(),
        );
        assert_eq!(
            kept.matches("shard ").count(),
            1,
            "the reopen indexed the one needle the volume holds:\n{kept}"
        );
        assert_eq!(
            kept, rebuilt,
            "the reopened index equals one rebuilt from the volumes"
        );
    }

    /// X-DELTA-EDGE T30 (E14): five puts in one batch, three needles fill the volume and the file
    /// system has no room for the next one, so the creation of the rollover's volume fails with
    /// ENOSPC. The three before it are receipted (synced, and the volume holds them whole), the
    /// two after it answer Full (the caller takes the next candidate), the disk is full and not
    /// failed, and no empty `v<N>.dat` is left behind. The flag ends at the next creation that
    /// works. RED when a StorageFull of the creation is taken for a failed write (the disk fails
    /// and the three get no receipt) and when the half-made file is not removed (the next creation
    /// meets EEXIST, which fails the disk).
    #[test]
    fn a_rollover_on_a_full_filesystem_answers_full_not_failed() {
        let dir = tempfile::tempdir().unwrap();
        let shard_dir = dir.path().join("shards");
        let faults = Arc::new(Faults::default());
        // the first volume is made, the second is refused for lack of room
        faults.set(
            LABEL,
            DiskFault {
                create_error: Some(CreateFault {
                    after_creates: 1,
                    error: DiskError::Enospc,
                }),
                ..Default::default()
            },
        );
        faults.set_track_unsynced(true);
        let status = Arc::new(DiskStatus::default());
        let budget = Arc::new(Semaphore::new(8));
        let mut st = state(&shard_dir, faults.clone(), status.clone());
        // 30 000 bytes make a 32 KiB needle: three fit a volume of 100 KiB
        st.capacity = 100 * 1024;
        let (tx, rx) = std::sync::mpsc::sync_channel(5);
        let mut answers = Vec::new();
        for n in 0..5u32 {
            let (job, answer) = put_job(31_000 + n, 30_000, &budget);
            assert!(tx.send(job).is_ok(), "the queue closed");
            answers.push(answer);
        }
        drop(tx);
        run(st, rx);
        for (n, mut a) in answers.into_iter().enumerate() {
            match (n, a.try_recv()) {
                (0..=2, Ok(Ok(_))) => {}
                (3..=4, Ok(Err(PutError::Full))) => {}
                (_, other) => {
                    panic!("put {n} of the batch that met the full file system: {other:?}")
                }
            }
        }
        assert!(
            status.full.load(Ordering::Relaxed) && !status.failed.load(Ordering::Relaxed),
            "a rollover on a full file system is a full disk, not a failed one (full {}, failed {})",
            status.full.load(Ordering::Relaxed),
            status.failed.load(Ordering::Relaxed)
        );
        let failed_creates = faults.status().disks.get(LABEL).map(|d| d.failed_writes);
        assert!(
            failed_creates.is_some_and(|n| n >= 1),
            "the creation fault fired: {failed_creates:?}"
        );
        assert_eq!(
            status.batches.load(Ordering::Relaxed),
            1,
            "the three puts before the rollover were synced as one batch"
        );
        assert_eq!(
            faults.unsynced_at_answer(),
            0,
            "the three receipts went out after the volume's sync"
        );
        assert_eq!(
            volume_numbers(&shard_dir).unwrap(),
            vec![1],
            "the half-made volume of the refused rollover is gone"
        );
        // the volume holds the three receipted needles whole, and no other
        let mut whole = Vec::new();
        scan(&volume_path(&shard_dir, 1), 0, 0, |found| {
            assert!(found.intact, "a needle of the volume fails its check");
            whole.push(found.header.chunk);
            Ok(())
        })
        .unwrap();
        let receipted: Vec<[u8; 16]> = (0..3u32).map(|n| chunk(31_000 + n)).collect();
        assert_eq!(whole, receipted, "the needles of the volume");
        // the room is back: the next creation works, and only then is the disk no longer full
        faults.clear();
        let (tx, rx) = std::sync::mpsc::sync_channel(1);
        let (job, mut answer) = put_job(31_100, 30_000, &budget);
        assert!(tx.send(job).is_ok(), "the queue closed");
        drop(tx);
        run(state(&shard_dir, faults.clone(), status.clone()), rx);
        assert!(
            matches!(answer.try_recv(), Ok(Ok(_))),
            "a put after the room came back"
        );
        assert!(
            !status.full.load(Ordering::Relaxed) && !status.failed.load(Ordering::Relaxed),
            "the flag ends at the creation that works"
        );
        assert_eq!(volume_numbers(&shard_dir).unwrap(), vec![1, 2]);
    }

    /// X-DELTA-EDGE T31 (E14): the batch's sync worked, the answers are receipts, and then the
    /// index cannot take the batch (a trigger of a second connection refuses every row, as a full
    /// or failing SSD would). The sixteen receipts stand and the disk is not failed; the index is
    /// behind, so a read of any of the sixteen finds nothing until it catches up. The next batch
    /// first brings the index in line with the volumes: while that fails, its puts are Busy
    /// ("behind") and the disk is still not failed; once it works, every one of the sixteen is in
    /// the index with the very entry its receipt came from. RED when a failed index commit fails
    /// the disk or the answers (the sixteen are not receipts), or when the catch-up leaves a shard
    /// out.
    #[test]
    fn an_index_commit_that_fails_after_the_sync_keeps_16_receipts_and_catches_up() {
        let dir = tempfile::tempdir().unwrap();
        let shard_dir = dir.path().join("shards");
        let faults = Arc::new(Faults::default());
        faults.set_track_unsynced(true);
        let status = Arc::new(DiskStatus::default());
        let budget = Arc::new(Semaphore::new(18));
        let mut st = state(&shard_dir, faults.clone(), status.clone());
        let index_path = shard_dir.join("index.db");
        let reader = Index::open_reader(&index_path, IndexConfig::default()).unwrap();
        // a second connection of this process (the VFS shares its lock) plants the failure
        let side = crate::util::sqlite::open(&index_path).unwrap();
        side.execute_batch(
            "create trigger refuse_rows before insert on shards \
             begin select raise(abort, 'the index takes no rows (test)'); end;",
        )
        .unwrap();

        let (jobs, answers): (Vec<Job>, Vec<_>) = (0..16u32)
            .map(|n| put_job(22_000 + n, 1000, &budget))
            .unzip();
        commit(&mut st, jobs);
        let mut receipted = Vec::new();
        for (n, mut a) in answers.into_iter().enumerate() {
            match a.try_recv() {
                Ok(Ok(entry)) => receipted.push(entry),
                other => panic!("put {n} of the batch whose index commit failed: {other:?}"),
            }
        }
        assert!(
            st.behind,
            "the failed index commit leaves the writer behind"
        );
        assert!(
            !status.failed.load(Ordering::Relaxed),
            "a failed index commit is not a failed disk: the shards are synced"
        );
        assert_eq!(status.batches.load(Ordering::Relaxed), 1);
        assert_eq!(
            faults.unsynced_at_answer(),
            0,
            "the sixteen receipts went out after the sync"
        );
        for n in 0..16u32 {
            assert!(
                reader.live(&key_of(22_000 + n)).unwrap().is_none(),
                "shard {n}: a read finds it before the index catches up (it answers Missing)"
            );
        }

        // the catch-up fails too: the next put is refused as behind, nothing is appended
        let (job, mut busy) = put_job(22_100, 1000, &budget);
        commit(&mut st, vec![job]);
        match busy.try_recv() {
            Ok(Err(PutError::Busy(why))) => assert_eq!(why, "the disk's index is behind"),
            other => panic!("a put while the index cannot catch up: {other:?}"),
        }
        assert!(st.behind && !status.failed.load(Ordering::Relaxed));
        assert_eq!(
            status.puts.load(Ordering::Relaxed),
            16,
            "nothing was appended while the writer is behind"
        );

        // the index can take rows again: the next batch catches up, then writes
        side.execute_batch("drop trigger refuse_rows").unwrap();
        let (job, mut next) = put_job(22_101, 1000, &budget);
        commit(&mut st, vec![job]);
        assert!(
            matches!(next.try_recv(), Ok(Ok(_))),
            "a put after the index can take rows"
        );
        assert!(!st.behind, "the catch-up worked");
        for (n, entry) in receipted.iter().enumerate() {
            let key = key_of(22_000 + n as u32);
            assert_eq!(
                reader.live(&key).unwrap().as_ref(),
                Some(entry),
                "shard {n}: the index holds the entry its receipt came from"
            );
        }
        assert!(
            reader.live(&key_of(22_101)).unwrap().is_some(),
            "the put of the batch that caught up is indexed too"
        );
        assert!(
            reader.live(&key_of(22_100)).unwrap().is_none(),
            "the put that was refused as behind was never appended"
        );
    }
}

#[cfg(test)]
#[path = "../../review27/shard_writer.rs"]
mod review27;
