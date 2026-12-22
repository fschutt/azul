//! REVIEW27 regression tests (REGRESS27): one per finding, each reproducing the failure on the code REVIEW27
//! read. A known open bug is `#[ignore = "RNN open: ..."]`; its fix lane removes the marker in the commit of the
//! fix. Index: iso/docs/REVIEW27-TESTS.md.
//!
//! The shard writer's finding: R30. A child of `store::shard::writer`, so it can hand the writer's batch loop
//! a queue of jobs directly.

use std::path::Path;
use std::sync::atomic::Ordering;
use std::sync::Arc;

use azlin_proto::needle::shard_needle_size;
use azlin_proto::shard::ShardKey;
use tokio::sync::{oneshot, Semaphore};

use super::tests::{put_job, state};
use super::{run, DiskStatus, Job};
use crate::s3d::store::faults::Faults;
use crate::s3d::store::shard::tests::{chunk, pg_of};
use crate::s3d::store::shard::volume::TAIL_CLEAR;

/// A burst of tiny shards (or of deletes of them): more 4 KiB needles than the tail clear covers.
const SHARDS: u32 = 4400;

/// Queues [`SHARDS`] tiny shards before the writer's loop starts, as when the writer was busy with the batch
/// before, runs the loop to the end and returns how many were stored.
fn tiny_shards(shard_dir: &Path, status: &Arc<DiskStatus>) -> usize {
    let budget = Arc::new(Semaphore::new(SHARDS as usize));
    let (tx, rx) = std::sync::mpsc::sync_channel(SHARDS as usize);
    let mut answers = Vec::with_capacity(SHARDS as usize);
    for n in 0..SHARDS {
        let (job, answer) = put_job(10_000 + n, 1, &budget);
        assert!(tx.send(job).is_ok(), "the queue closed");
        answers.push(answer);
    }
    drop(tx);
    run(
        state(shard_dir, Arc::new(Faults::default()), status.clone()),
        rx,
    );
    answers
        .into_iter()
        .map(|mut a| a.try_recv())
        .filter(|r| matches!(r, Ok(Ok(_))))
        .count()
}

/// R30: a batch closes at `COMMIT_BYTES` of payload (`Job::bytes` counts the payload only), but on the disk
/// every needle takes at least 4 KiB. A burst of tiny shards waiting for the writer (a small-file storm) makes
/// one batch far larger on the disk than the 16 MiB a reopen clears after a crash (`TAIL_CLEAR`; `PROBE` looks
/// little further): what a crash left beyond that is neither cleared nor detected, and a rebuild can later
/// index a torn needle there as intact. No batch may leave more bytes unsynced than the tail clear covers.
///
/// The jobs are all queued before the writer's loop starts, as when the writer was busy with the batch
/// before: the loop takes them into one batch within its 5 ms window.
///
/// Fixed by 8e67d528: `Job::bytes` counts a put's whole needle (a delete's tombstone, a forget's header page), so
/// a batch closes at `COMMIT_BYTES` of needles.
#[test]
fn r30_a_batch_of_tiny_shards_never_writes_more_than_the_tail_clear_between_two_syncs() {
    let dir = tempfile::tempdir().unwrap();
    let status = Arc::new(DiskStatus::default());
    let stored = tiny_shards(&dir.path().join("shards"), &status);
    assert_eq!(stored, SHARDS as usize, "every tiny shard was stored");
    let on_disk = u64::from(SHARDS) * shard_needle_size(1);
    assert!(
        on_disk > TAIL_CLEAR,
        "the burst is larger than the tail clear"
    );
    let batches = status.batches.load(Ordering::Relaxed);
    assert!(
        batches.saturating_mul(TAIL_CLEAR) >= on_disk,
        "R30: {SHARDS} tiny shards ({on_disk} bytes of needles) went to the disk in {batches} synced \
         batch(es), about {} bytes each between two syncs: more than the {TAIL_CLEAR} bytes a reopen \
         clears after a crash",
        on_disk / batches.max(1)
    );
}

/// R30, batch by batch: the test above compares the average batch with the tail clear, which a batch limit
/// somewhat above it (17 MiB of needles, say) still passes. Here the largest batch is measured, by the bytes
/// it appended between two syncs (`DiskStatus::largest_batch_bytes`), for a burst of tiny shards and then for
/// a burst of deletes of them, each a 4 KiB tombstone whatever the shard was.
#[test]
fn r30_no_single_batch_exceeds_the_tail_clear() {
    let dir = tempfile::tempdir().unwrap();
    let shard_dir = dir.path().join("shards");
    let status = Arc::new(DiskStatus::default());
    let stored = tiny_shards(&shard_dir, &status);
    assert_eq!(stored, SHARDS as usize, "every tiny shard was stored");
    assert!(u64::from(SHARDS) * shard_needle_size(1) > TAIL_CLEAR);
    let largest = status.largest_batch_bytes.swap(0, Ordering::Relaxed);
    assert!(largest > 0, "the batches were measured");
    assert!(
        largest <= TAIL_CLEAR,
        "R30: one batch of tiny shards appended {largest} bytes between two syncs, more than the \
         {TAIL_CLEAR} bytes a reopen clears after a crash"
    );
    // the deletes of all of them, queued before the loop starts as the shards were
    let budget = Arc::new(Semaphore::new(SHARDS as usize));
    let (tx, rx) = std::sync::mpsc::sync_channel(SHARDS as usize);
    let mut answers = Vec::with_capacity(SHARDS as usize);
    for n in 0..SHARDS {
        let c = chunk(10_000 + n);
        let key = ShardKey {
            pg: pg_of(&c),
            chunk: c,
            pos: 0,
        };
        let (reply, answer) = oneshot::channel();
        let job = Job::Delete {
            key,
            permit: budget.clone().try_acquire_owned().unwrap(),
            reply,
        };
        assert!(tx.send(job).is_ok(), "the queue closed");
        answers.push(answer);
    }
    drop(tx);
    run(
        state(&shard_dir, Arc::new(Faults::default()), status.clone()),
        rx,
    );
    let killed = answers
        .into_iter()
        .map(|mut a| a.try_recv())
        .filter(|r| matches!(r, Ok(Ok(true))))
        .count();
    assert_eq!(
        killed, SHARDS as usize,
        "every delete appended its tombstone"
    );
    assert!(u64::from(SHARDS) * shard_needle_size(0) > TAIL_CLEAR);
    let largest = status.largest_batch_bytes.load(Ordering::Relaxed);
    assert!(largest > 0, "the batches of tombstones were measured");
    assert!(
        largest <= TAIL_CLEAR,
        "R30: one batch of tombstones appended {largest} bytes between two syncs, more than the \
         {TAIL_CLEAR} bytes a reopen clears after a crash"
    );
}
