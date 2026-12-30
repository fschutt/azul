//! REVIEW27 regression tests (REGRESS27): one per finding, each reproducing the failure on the code REVIEW27
//! read. A known open bug is `#[ignore = "RNN open: ..."]`; its fix lane removes the marker in the commit of the
//! fix. Index: iso/docs/REVIEW27-TESTS.md.
//!
//! The shard store's findings: R02, R06, R27, R31, R32, R33 (R30 is in `shard_writer.rs`, next to the writer's
//! batch loop it needs; R02's compaction half is in `pg_compact.rs`). All of these are fixed by STORE27; the
//! tests stay as their regression tests.

use std::sync::atomic::{AtomicBool, AtomicU64};
use std::time::Instant;

use super::tests::{cfg, chunk, key, open, payload, put, put_req, skey, specs};
use super::*;
use crate::s3d::store::faults::{CrashArm, DiskFault, Faults, PowerCut};

/// R02: the nightly compaction moves a disk's live needles into new volumes and deletes the old ones. Within the
/// hour (the copy is hourly) the index is lost: the SSD that holds it dies, or it is found broken. The disk opens
/// from `index.copy.db`, which still names the deleted volumes; `recover` only reports them, and the moved
/// needles it then finds in the new volumes are duplicates of rows that stay live. Each moved shard reads as
/// Unreadable while the index (digest, peek, `has`) says the disk holds it, so nothing rebuilds it, and a later
/// compaction counts the new volume as dead and deletes the real bytes. Every shard must read back.
///
/// Fixed (shard index side) by 4658fff4: `recover` forgets the rows of every volume the disk does not hold
/// before it scans. The compaction's half (a fresh copy after each window) is `pg_compact.rs`'s r02 test.
#[tokio::test]
async fn r02_an_index_restored_from_a_copy_older_than_a_compaction_still_reads_every_shard() {
    use crate::s3d::pg::compact::{compact, Job as CompactJob, JobFile, Status, Work};
    let dir = tempfile::tempdir().unwrap();
    let shards = volume::shard_dir(&dir.path().join("azlin-data1"));
    // 30 000 bytes make 32 KiB needles: 8 to a volume of the tests' 256 KiB, so 24 shards fill v1 and v2
    // (sealed) and v3 (the one appends go to)
    let ids: Vec<u32> = (0..24u32).map(|i| 900 + i).collect();
    let stop_at = {
        let store = open(dir.path(), &[1], cfg());
        for &i in &ids {
            put(&store, 1, chunk(i), 0, 30_000).await;
        }
        // the hourly copy, taken before the night's compaction
        assert!(store.copy_index(1).await.unwrap() > 0);
        store
            .volumes(1)
            .await
            .unwrap()
            .iter()
            .filter(|v| v.sealed)
            .map(|v| v.id)
            .max()
            .expect("sealed volumes for the compaction")
    };
    // the compaction's blocking part, as the PG engine runs it with the disk out of service
    let job = Arc::new(CompactJob {
        started_at: 0,
        bytes_total: AtomicU64::new(0),
        bytes_done: AtomicU64::new(0),
        abort: AtomicBool::new(false),
        status: Mutex::new((Status::Running, None)),
        taken_out: AtomicU64::new(0),
        failed_checks: AtomicU64::new(0),
        over_cap: AtomicBool::new(false),
    });
    let work = Work {
        disk: 1,
        shard_dir: shards.clone(),
        index_path: shards.join("index.db"),
        cfg: cfg(),
        job,
        faults: Arc::new(Faults::default()),
        label: "d".into(),
        ask: AskDelete::always(),
    };
    let mut file = JobFile {
        v: 1,
        started_at: 0,
        status: Status::Running,
        stop_at,
        bytes_total: 0,
        bytes_done: 0,
        verified: 0,
        bad: 0,
        window: None,
        ended_at: None,
        why: None,
        abandoned: 0,
    };
    let done = tokio::task::spawn_blocking(move || compact(&work, &mut file))
        .await
        .unwrap();
    assert_eq!(done, Ok(Status::Done), "the compaction ran");
    assert!(
        !volume::volume_path(&shards, 1).exists(),
        "the compaction deleted the old volumes"
    );
    // within the hour the index is lost
    index::remove(&shards.join("index.db")).unwrap();
    let store = open(dir.path(), &[1], cfg());
    assert_eq!(
        store.stats()[0].opened,
        Opened::FromCopy,
        "the index came back from its copy (the path R02 is about)"
    );
    let mut bad = Vec::new();
    for &i in &ids {
        let c = chunk(i);
        match store.get(Some(1), &skey(c, 0), None).await {
            Ok((_, got)) if got[..] == payload(&c, 0, 30_000)[..] => {}
            Ok(_) => bad.push(format!("shard {i}: other bytes")),
            Err(e) => {
                let held = match store.has(Some(1), &skey(c, 0)).await {
                    Ok(Some(_)) => "the index says the disk holds it",
                    Ok(None) => "the index says it is missing",
                    Err(_) => "the index cannot say",
                };
                bad.push(format!("shard {i}: {e}; {held}"));
            }
        }
    }
    assert!(
        bad.is_empty(),
        "R02: after a compaction and an index restored from its older copy, {} of {} shards do not \
         read back (every moved shard must read from its new volume): {bad:?}",
        bad.len(),
        ids.len()
    );
}

/// R06: s3d dies between a batch's pwrite and its fdatasync. On restart `recover` indexes the needle it finds
/// past the index's end straight from the page cache and never syncs it; the ingest's retry of the same shard
/// is answered from the index without an append, so its batch syncs nothing, and the retry gets a signed
/// receipt. A power cut within the writeback window then loses a shard that was receipted: the rule "a
/// receipt only after fdatasync" is broken. A receipted shard must survive the power cut.
///
/// The machine is one page cache across the crash, so both runs of the store share one fault layer, which
/// records every write no sync has covered since; the fix's sync must go through it (`Faults::sync`), as every
/// other sync of the store does, for the simulated power cut to see it.
///
/// Fixed by 4408de9b: `recover` syncs every volume it scans, through the fault layer, before indexing it.
#[tokio::test]
async fn r06_a_shard_found_unsynced_after_a_crash_is_never_receipted_before_it_is_synced() {
    let dir = tempfile::tempdir().unwrap();
    let faults = Arc::new(Faults::default());
    faults.set_track_unsynced(true);
    let opened =
        || ShardStore::open(specs(dir.path(), &[1]), key(), faults.clone(), cfg()).unwrap();
    let first = chunk(60);
    let crashed = chunk(61);
    let bytes = payload(&crashed, 0, 20_000);
    {
        let store = opened();
        put(&store, 1, first, 0, 20_000).await;
        // where the index ends: the next batch appends there
        let row = *store.volumes(1).await.unwrap().last().expect("a volume");
        // s3d dies after the next batch's append, before its fdatasync
        let arm = CrashArm {
            point: "after_append".into(),
            after: 0,
        };
        faults.arm_crash(arm).unwrap();
        let r = store
            .put(&put_req(1, crashed, 0, &bytes), Bytes::from(bytes.clone()))
            .await;
        assert!(r.is_err(), "no receipt for the batch that crashed: {r:?}");
        let shards = volume::shard_dir(&dir.path().join("azlin-data1"));
        let past = volume::header_at(&volume::volume_path(&shards, row.id), row.bytes).unwrap();
        assert!(
            past.as_ref().is_some_and(|h| h.chunk == crashed),
            "the crashed batch appended its needle past the index's end ({}): {past:?}",
            row.bytes
        );
        assert_eq!(faults.status().unsynced_files, 1, "and no sync covered it");
    }
    // s3d starts again; the ingest retries the shard (or the repair asks `has`)
    let receipt = {
        let store = opened();
        let again = store
            .put(&put_req(1, crashed, 0, &bytes), Bytes::from(bytes.clone()))
            .await;
        // the power goes before the kernel wrote the page cache back
        faults.power_cut(&PowerCut::default());
        again
    };
    assert!(
        receipt.is_ok(),
        "the retry after the restart is receipted: {receipt:?}"
    );
    let r = receipt.unwrap();
    assert_eq!(r.verify(&key().verifying_key()), Ok(()));
    let store = open(dir.path(), &[1], cfg());
    let after = store.get(Some(1), &skey(crashed, 0), None).await;
    let kept = matches!(&after, Ok((_, got)) if got[..] == bytes[..]);
    assert!(
        kept,
        "R06: the retry after the crash got a signed receipt, but the shard did not survive the \
         power cut that followed (its bytes were never fdatasynced): {:?}",
        after.map(|(i, _)| i.disk)
    );
}

/// R27: the shard store opened the disks one after another, each with its quick check and recover, so one disk
/// slow to open (its index rebuilt from the needles takes about a day on a full 16 TB disk) kept every other
/// disk closed until it was done. Fixed by 42493f5d: the node opens its disks with `ShardStore::open_shared`
/// (placed's `try_open`, now on the blocking pool), each disk on a thread of its own; the store starts with the
/// disks open within a minute and a slower one joins when its open ends.
///
/// Here disk 1 is slow because another connection holds its index file locked (its open waits in SQLite's busy
/// handler): disk 2's open must not wait for it, and both serve once disk 1's open ends. (The lock cannot keep
/// a disk past the store's one-minute wait, since the index's busy timeout is 30 s, so the late join is not
/// exercised; nor is placed_loop's move to the blocking pool, which needs a node.)
/// TESTREVIEW27 (review27/shard.rs:189): with a wait shorter than the slow disk's open, the store
/// starts and serves the disk that opened - a shard put and read back on disk 2 - while disk 1
/// is still opening (known, not serving, not opened a second time); once its open ends, disk 1
/// joins late and serves too.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn r27_store_serves_open_disks_while_one_is_still_opening() {
    let dir = tempfile::tempdir().unwrap();
    let slow = volume::shard_dir(&dir.path().join("azlin-data1"));
    std::fs::create_dir_all(&slow).unwrap();
    let held = crate::util::sqlite::open(&slow.join("index.db")).unwrap();
    held.execute_batch("create table hold(x); begin exclusive; insert into hold values(1);")
        .unwrap();
    let root = dir.path().to_path_buf();
    let store = tokio::task::spawn_blocking(move || {
        ShardStore::open_shared_within(
            specs(&root, &[1, 2]),
            key(),
            Arc::new(Faults::default()),
            cfg(),
            AskDelete::always(),
            Duration::from_secs(1),
        )
    })
    .await
    .unwrap()
    .expect("the store starts with the disk that opened");
    assert!(store.has_disk(2), "disk 2 serves");
    assert!(!store.has_disk(1), "disk 1 is still opening");
    assert!(
        store.known(1),
        "known while it opens: nothing opens it a second time"
    );
    let c = chunk(41);
    put(&store, 2, c, 0, 2000).await;
    let (_, bytes) = store
        .get(Some(2), &skey(c, 0), None)
        .await
        .expect("read back");
    assert_eq!(&bytes[..], &payload(&c, 0, 2000)[..]);
    // the lock goes: disk 1's open ends and it joins
    held.execute_batch("rollback").unwrap();
    drop(held);
    let started = Instant::now();
    while !store.has_disk(1) && started.elapsed() < Duration::from_secs(60) {
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert!(store.has_disk(1), "disk 1 never joined");
    put(&store, 1, c, 1, 2000).await;
    assert!(store.get(Some(1), &skey(c, 1), None).await.is_ok());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn r27_one_disk_slow_to_open_does_not_keep_the_others_closed() {
    const HOLD: Duration = Duration::from_secs(4);
    let dir = tempfile::tempdir().unwrap();
    let slow = volume::shard_dir(&dir.path().join("azlin-data1"));
    let quick = volume::shard_dir(&dir.path().join("azlin-data2"));
    std::fs::create_dir_all(&slow).unwrap();
    // an exclusive lock on disk 1's index (rollback journal): its open waits for the lock (busy timeout 30 s)
    let held = crate::util::sqlite::open(&slow.join("index.db")).unwrap();
    held.execute_batch("create table hold(x); begin exclusive; insert into hold values(1);")
        .unwrap();
    let root = dir.path().to_path_buf();
    let opening = tokio::task::spawn_blocking(move || {
        ShardStore::open_shared(
            specs(&root, &[1, 2]),
            key(),
            Arc::new(Faults::default()),
            cfg(),
            AskDelete::always(),
        )
    });
    // disk 2's open writes its id file and makes its index first thing
    let quick_opened = || quick.join(DISK_ID_FILE).exists() && quick.join("index.db").exists();
    let started = Instant::now();
    while !quick_opened() && started.elapsed() < HOLD {
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let side_by_side = quick_opened();
    // the store waits for its slow disk (up to a minute): with the lock held it cannot be done yet
    tokio::time::sleep(Duration::from_millis(500)).await;
    let done_while_held = opening.is_finished();
    held.execute_batch("rollback").unwrap();
    drop(held);
    let store = opening
        .await
        .unwrap()
        .expect("the store opens once disk 1 is free");
    assert!(
        side_by_side,
        "R27: disk 2's open did not start while disk 1's open waited ({:?}): the disks open one after \
         another",
        started.elapsed()
    );
    assert!(
        !done_while_held,
        "the test's lock did not hold disk 1's open (the harness, not R27)"
    );
    assert!(
        store.has_disk(1) && store.has_disk(2),
        "R27: both disks serve once the slow one's open ended (disk 1: {}, disk 2: {})",
        store.has_disk(1),
        store.has_disk(2)
    );
    put(&store, 1, chunk(1), 0, 9_000).await;
    put(&store, 2, chunk(2), 0, 9_000).await;
}

/// R31: an error at the index's open that says nothing about the file (EMFILE, EIO, BUSY; here
/// CANTOPEN, a directory where the file is, which a test can cause as root too) counts as a broken
/// index: the good index is moved aside and restored from its copy (R02's path) or rebuilt from
/// the needles (about a day on a full disk). Only a failed quick check, another layout or
/// CORRUPT/NOTADB may count as broken; other errors keep the disk out and retry.
///
/// Fixed by 19dee1fa: `Index::open` moves an index aside only when it is damaged; any other error
/// leaves it as it is and the disk out, and the next open takes it as it was. (TESTREVIEW27: the
/// test made its error with mode 000, which root opens anyway, so as root it passed untested.)
#[cfg(unix)]
#[tokio::test]
async fn r31_an_index_that_cannot_be_opened_for_a_passing_reason_is_not_moved_aside() {
    let dir = tempfile::tempdir().unwrap();
    {
        let store = open(dir.path(), &[1, 2], cfg());
        put(&store, 1, chunk(70), 0, 9_000).await;
        put(&store, 2, chunk(71), 0, 9_000).await;
    }
    let shards = volume::shard_dir(&dir.path().join("azlin-data2"));
    let ix = shards.join("index.db");
    let kept = shards.join("index.db.kept-by-test");
    std::fs::rename(&ix, &kept).unwrap();
    std::fs::create_dir(&ix).unwrap();
    assert!(
        rusqlite::Connection::open(&ix).is_err(),
        "setup: the index does not open (the fault fired)"
    );
    let opened = ShardStore::open(
        specs(dir.path(), &[1, 2]),
        key(),
        Arc::new(Faults::default()),
        cfg(),
    );
    drop(opened);
    // the fault goes; a directory moved aside (the bug) is found below by its name
    let _ = std::fs::remove_dir(&ix);
    std::fs::rename(&kept, &ix).unwrap();
    let aside: Vec<String> = std::fs::read_dir(&shards)
        .unwrap()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| n.starts_with("index.db.broken-"))
        .collect();
    assert!(
        aside.is_empty(),
        "R31: an index that could not be opened for a reason that says nothing about the file was \
         judged broken and moved aside: {aside:?}"
    );
    // once it can be read again, the next open takes the index as it was
    let store = open(dir.path(), &[1, 2], cfg());
    let opened = store
        .stats()
        .into_iter()
        .find(|d| d.disk == 2)
        .map(|d| d.opened);
    assert_eq!(
        opened,
        Some(Opened::Kept),
        "R31: the next open keeps the index"
    );
    let (_, got) = store.get(Some(2), &skey(chunk(71), 0), None).await.unwrap();
    assert_eq!(&got[..], &payload(&chunk(71), 0, 9_000)[..]);
}

/// R32: `get`, `has` and `prefetch` still go to failed disks, and an index lookup has no deadline. A disk that
/// hangs is failed by the liveness probe, but its index lookups still wait on it: every `get(None)` and
/// `has(None)` that reaches it first hangs, although another disk holds the shard. (The disk's index lock is
/// held here, as a lookup stuck on the hung disk holds it.)
///
/// Fixed by 29b5f80b: a read that names no disk leaves failed disks out, a lookup answers within 5 s
/// (`LOOKUP_WAIT`), and `has` asks the next disk after a lookup error. Both halves are checked: the hung disk
/// before the probe failed it (the deadline) and after (left out).
#[tokio::test]
async fn r32_a_failed_disk_that_hangs_does_not_hold_up_reads_the_other_disks_answer() {
    let dir = tempfile::tempdir().unwrap();
    let store = open(dir.path(), &[1, 2], cfg());
    let c = chunk(80);
    put(&store, 2, c, 0, 10_000).await;
    let hung = store.disk(1).expect("disk 1 is open");
    let stuck = hung.lookup.clone().lock_owned().await;
    // not failed yet: the lookup's deadline lets the reads go on to disk 2
    let patient = Duration::from_secs(15);
    let has = tokio::time::timeout(patient, store.has(None, &skey(c, 0))).await;
    assert!(
        matches!(has, Ok(Ok(Some(_)))),
        "R32: has(None) for a shard disk 2 holds must answer while disk 1's index hangs: {:?}",
        has.as_ref()
            .map(|r| r.as_ref().map(|o| o.is_some()).map_err(|e| e.to_string()))
    );
    let got = tokio::time::timeout(patient, store.get(None, &skey(c, 0), None)).await;
    let read = matches!(&got, Ok(Ok((_, b))) if b[..] == payload(&c, 0, 10_000)[..]);
    assert!(
        read,
        "R32: get(None) for a shard disk 2 holds must read it while disk 1's index hangs: {:?}",
        got.as_ref()
            .map(|r| r.as_ref().map(|(i, _)| i.disk).map_err(|e| e.to_string()))
    );
    // failed by the probe: it is not asked at all
    assert!(store.fail_disk(1, "it stopped answering (test)"));
    let limit = Duration::from_secs(2);
    let has = tokio::time::timeout(limit, store.has(None, &skey(c, 0))).await;
    let got = tokio::time::timeout(limit, store.get(None, &skey(c, 0), None)).await;
    drop(stuck);
    assert!(
        matches!(has, Ok(Ok(Some(_)))),
        "R32: has(None) for a shard disk 2 holds must answer while failed disk 1 hangs: {:?}",
        has.as_ref()
            .map(|r| r.as_ref().map(|o| o.is_some()).map_err(|e| e.to_string()))
    );
    let read = matches!(&got, Ok(Ok((_, b))) if b[..] == payload(&c, 0, 10_000)[..]);
    assert!(
        read,
        "R32: get(None) for a shard disk 2 holds must read it while failed disk 1 hangs: {:?}",
        got.as_ref()
            .map(|r| r.as_ref().map(|(i, _)| i.disk).map_err(|e| e.to_string()))
    );
}

/// R33: a crash between `create_new` and `fallocate` leaves the newest volume at length 0. The disk reopens it
/// as the volume appends go to, without its preallocation, so the file grows with each append: a later ENOSPC
/// on an append is taken as a failed write and fails the disk instead of marking it full. Appends must only
/// ever go into a volume that has its whole size (preallocated on open, or the short volume sealed and a new
/// one made).
///
/// Fixed by 5a5cb50c: the open gives the newest volume the rest of its preallocation
/// (`Volume::preallocate_rest`), or leaves it for a new volume when there is no room.
#[tokio::test]
async fn r33_a_volume_left_empty_by_a_crash_at_its_creation_is_not_appended_to_unallocated() {
    let dir = tempfile::tempdir().unwrap();
    let capacity = cfg().volume_bytes;
    {
        let store = open(dir.path(), &[1], cfg());
        put(&store, 1, chunk(90), 0, 30_000).await;
    }
    // the crash: the next volume was created (create_new) and never preallocated
    let shards = volume::shard_dir(&dir.path().join("azlin-data1"));
    let newest = *volume::volume_numbers(&shards)
        .unwrap()
        .last()
        .expect("a volume");
    let empty = volume::volume_path(&shards, newest + 1);
    std::fs::File::create(&empty).unwrap();
    let store = open(dir.path(), &[1], cfg());
    put(&store, 1, chunk(91), 0, 30_000).await;
    let (path, _, _) = store.locate(1, &skey(chunk(91), 0)).await.unwrap();
    let len = std::fs::metadata(&path).unwrap().len();
    assert!(
        len >= capacity,
        "R33: the shard was appended to {} ({len} bytes), a volume without its preallocation of \
         {capacity} bytes (left at length 0 by a crash at its creation)",
        path.display()
    );
}

/// R33 in the middle of a batch (test review: the disk above is full from its first byte): the disk
/// takes a needle and meets ENOSPC on the next ones, puts sent together so the writer takes them as
/// one batch. Each put is answered on its own: the needle written before the ENOSPC as written,
/// every later one as full, never as a failed write; the disk is full, not failed, and the shard
/// answered as written reads back.
#[tokio::test]
async fn r33_enospc_in_the_middle_of_a_batch_answers_each_put_and_marks_the_disk_full() {
    let dir = tempfile::tempdir().unwrap();
    let faults = Arc::new(Faults::default());
    let store = ShardStore::open(specs(dir.path(), &[1]), key(), faults.clone(), cfg()).unwrap();
    // room for one 32 KiB needle (30 000 bytes of payload) and not for a second
    faults.set(
        "azlin-data1",
        DiskFault {
            enospc_after_bytes: Some(ByteSize::new(45_000)),
            ..Default::default()
        },
    );
    let chunks: Vec<[u8; 16]> = (100..106).map(chunk).collect();
    let puts = chunks.iter().map(|c| {
        let bytes = payload(c, 0, 30_000);
        let req = put_req(1, *c, 0, &bytes);
        let store = &store;
        async move { store.put(&req, Bytes::from(bytes)).await }
    });
    let results = futures::future::join_all(puts).await;
    let mut written = Vec::new();
    for (c, r) in chunks.iter().zip(&results) {
        match r {
            Ok(_) => written.push(*c),
            Err(PutError::Full) => {}
            Err(e) => {
                panic!("R33: a put on a disk out of room answered {e:?}, not written or full")
            }
        }
    }
    assert_eq!(
        written.len(),
        1,
        "the needle that fit is answered as written, the rest as full: {results:?}"
    );
    let stats = store.stats();
    assert!(
        stats[0].full && !stats[0].failed,
        "R33: ENOSPC mid-batch: full {}, failed {}",
        stats[0].full,
        stats[0].failed
    );
    let (_, got) = store
        .get(Some(1), &skey(written[0], 0), None)
        .await
        .unwrap();
    assert_eq!(&got[..], &payload(&written[0], 0, 30_000)[..]);
}

/// R33 on a full disk, which the length check above leaves out: REVIEW27's failure was a nearly full disk
/// whose newest volume, left empty by a crash at its creation, grew with each append until one met ENOSPC,
/// and a failed write fails the whole disk. Such a disk must be marked full (new shards go to the others), never
/// failed, and still serve what it holds. Here the disk has no room from the reopen on (`enospc_after_bytes`
/// acts on the appends, as on a file system that cannot preallocate and gave the volume a sparse length).
///
/// Open: the open gives the volume its preallocation (5a5cb50c), but an append that meets ENOSPC still fails
/// the disk (`writer::append` takes every error of `append_via` for a failed write). 5a5cb50c's branch for an
/// open without room for the preallocation is not reached: the preallocation does not go through the faults.
#[tokio::test]
async fn r33_an_empty_newest_volume_on_a_full_disk_marks_it_full_not_failed() {
    let dir = tempfile::tempdir().unwrap();
    let held = chunk(92);
    {
        let store = open(dir.path(), &[1], cfg());
        put(&store, 1, held, 0, 30_000).await;
    }
    // the crash: the next volume was created (create_new) and never preallocated
    let shards = volume::shard_dir(&dir.path().join("azlin-data1"));
    let newest = *volume::volume_numbers(&shards)
        .unwrap()
        .last()
        .expect("a volume");
    std::fs::File::create(volume::volume_path(&shards, newest + 1)).unwrap();
    // the disk is full from the reopen on
    let faults = Arc::new(Faults::default());
    let full = DiskFault {
        enospc_after_bytes: Some(ByteSize::new(0)),
        ..Default::default()
    };
    faults.set("azlin-data1", full);
    let store = ShardStore::open(specs(dir.path(), &[1]), key(), faults.clone(), cfg()).unwrap();
    let c = chunk(93);
    let bytes = payload(&c, 0, 30_000);
    let r = store
        .put(&put_req(1, c, 0, &bytes), Bytes::from(bytes))
        .await;
    // nothing but the fault can refuse it for space, so a refusal for space is the fault firing
    assert!(
        matches!(r, Err(PutError::Full)),
        "R33: a put to a disk with no room left must be refused as full: {r:?}"
    );
    let stats = store.stats();
    let s = &stats[0];
    assert!(
        s.full && !s.failed,
        "R33: a disk with no room left is full, not failed (full: {}, failed: {})",
        s.full,
        s.failed
    );
    let (_, got) = store.get(Some(1), &skey(held, 0), None).await.unwrap();
    assert_eq!(
        &got[..],
        &payload(&held, 0, 30_000)[..],
        "a full disk still serves what it holds"
    );
}
