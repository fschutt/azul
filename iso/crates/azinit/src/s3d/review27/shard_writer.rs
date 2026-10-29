//! REVIEW27 regression tests (REGRESS27): one per finding, each reproducing the failure on the code REVIEW27
//! read. A known open bug is `#[ignore = "RNN open: ..."]`; its fix lane removes the marker in the commit of the
//! fix. Index: iso/docs/REVIEW27-TESTS.md.
//!
//! The shard writer's finding: R30. A child of `store::shard::writer`, so it can hand the writer's batch loop
//! a queue of jobs directly.

use std::sync::atomic::Ordering;
use std::sync::Arc;

use azlin_proto::needle::{block_hashes, shard_needle_size, ShardHeader};
use bytes::Bytes;
use tokio::sync::{oneshot, Semaphore};

use super::{run, DiskStatus, Job, WriterState};
use crate::s3d::store::faults::Faults;
use crate::s3d::store::shard::index::{Index, IndexConfig};
use crate::s3d::store::shard::tests::{chunk, pg_of};
use crate::s3d::store::shard::volume::TAIL_CLEAR;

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
    const SHARDS: usize = 4400;
    let dir = tempfile::tempdir().unwrap();
    let shard_dir = dir.path().join("shards");
    std::fs::create_dir_all(&shard_dir).unwrap();
    let (index, _) = Index::open(&shard_dir.join("index.db"), IndexConfig::default()).unwrap();
    let status = Arc::new(DiskStatus::default());
    let st = WriterState {
        label: "azlin-data1".into(),
        dir: shard_dir.clone(),
        index,
        current: None,
        next: 1,
        capacity: 64 << 20,
        preallocate: false,
        faults: Arc::new(Faults::default()),
        status: status.clone(),
        behind: false,
    };
    let budget = Arc::new(Semaphore::new(SHARDS));
    let (tx, rx) = std::sync::mpsc::sync_channel(SHARDS);
    let mut answers = Vec::with_capacity(SHARDS);
    for n in 0..SHARDS {
        let c = chunk(10_000 + n as u32);
        let payload = Bytes::from(vec![(n % 251) as u8]);
        let header = ShardHeader {
            flags: 0,
            pos: 0,
            k: 4,
            m: 2,
            len: 1,
            bucket: 4,
            chunk: c,
            chunk_len: 4,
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
        if tx.send(job).is_err() {
            panic!("the queue closed");
        }
        answers.push(answer);
    }
    drop(tx);
    run(st, rx);
    let stored = answers
        .into_iter()
        .map(|mut a| a.try_recv())
        .filter(|r| matches!(r, Ok(Ok(_))))
        .count();
    assert_eq!(stored, SHARDS, "every tiny shard was stored");
    let on_disk = SHARDS as u64 * shard_needle_size(1);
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
