use super::*;
use crate::s3d::store::faults::{DiskFault, Faults};
use crate::s3d::store::shard::volume::Volume;
use azlin_proto::needle::{block_hashes, shard_payload_at, ShardHeader};

fn data(n: usize, seed: u8) -> Vec<u8> {
    (0..n)
        .map(|i| {
            (i as u8)
                .wrapping_mul(29)
                .wrapping_add(seed)
                .wrapping_add((i >> 9) as u8)
        })
        .collect()
}

fn header(chunk: u8, payload: &[u8]) -> ShardHeader {
    ShardHeader {
        flags: 0,
        pos: 1,
        k: 4,
        m: 2,
        len: payload.len() as u32,
        bucket: 1,
        chunk: [chunk; 16],
        chunk_len: (4 * payload.len()) as u32,
        epoch: 3,
        pg: 7,
        written_at: 1_760_000_000,
        blake3: *blake3::hash(payload).as_bytes(),
        chunk_blake3: [9; 32],
    }
}

/// A volume with one needle per payload; returns the needles' offsets.
fn volume(dir: &Path, payloads: &[Vec<u8>]) -> Vec<u64> {
    let mut v = Volume::create(dir, 1, 8 << 20, true).unwrap();
    let offsets = payloads
        .iter()
        .enumerate()
        .map(|(i, p)| v.append(&header(i as u8, p), &block_hashes(p), p).unwrap())
        .collect();
    v.sync().unwrap();
    offsets
}

fn whole(chunk: u8, p: &[u8]) -> Check {
    let h = header(chunk, p);
    Check::Whole {
        chunk: h.chunk,
        pos: h.pos,
        len: h.len,
        blake3: h.blake3,
    }
}

fn reader(dir: &Path, threads: usize, queue: usize) -> Arc<Reader> {
    let cfg = ReadConfig {
        threads,
        queue,
        direct: false,
        ..ReadConfig::default()
    };
    let faults = Arc::new(Faults::default());
    Arc::new(Reader::spawn(dir.to_path_buf(), "azlin-data0".into(), cfg, faults).unwrap())
}

async fn wait_queued(r: &Reader, n: usize) {
    for _ in 0..10_000 {
        if r.queued() >= n {
            return;
        }
        tokio::task::yield_now().await;
    }
    panic!("only {} reads queued, want {n}", r.queued());
}

/// The read takes the needle's header, block table and payload and nothing after them, and the
/// file is read with read-ahead off, so the disk moves no byte that nobody asked for.
#[tokio::test]
async fn a_whole_shard_read_reads_exactly_its_needle_and_checks_it() {
    let dir = tempfile::tempdir().unwrap();
    let p = data(70_000, 1);
    let at = volume(dir.path(), &[data(5000, 9), p.clone(), data(5000, 8)])[1];
    let r = reader(dir.path(), 2, 16);
    let len = shard_payload_at(70_000) + 70_000;
    let got = r.read(1, at, len, whole(1, &p)).await.unwrap();
    assert_eq!(&got[..], &p[..]);
    let s = r.stats();
    assert_eq!((s.reads, s.preads), (1, 1));
    assert_eq!(
        s.bytes,
        ByteSize::new(len),
        "the needle up to its payload's end, no more"
    );
    if cfg!(target_os = "linux") {
        assert!(s.advised >= 1, "the volume is read with FADV_RANDOM");
    }
    assert_eq!(s.corrupt, 0);
}

/// A few KiB of a packed small file: the read takes the one 64 KiB block they lie in and checks
/// that block's hash, not the whole shard.
#[tokio::test]
async fn a_range_read_reads_and_checks_only_the_blocks_it_lies_in() {
    let dir = tempfile::tempdir().unwrap();
    let p = data(300_000, 2);
    let at = volume(dir.path(), std::slice::from_ref(&p))[0];
    let r = reader(dir.path(), 1, 16);
    let table = block_hashes(&p);
    let (off, len, check) = range_plan(at, 300_000, &table, 150_000, 10_000).unwrap();
    assert_eq!(off, at + shard_payload_at(300_000) + 131_072, "block 2");
    assert_eq!(len, 65_536);
    let got = r.read(1, off, len, check).await.unwrap();
    assert_eq!(&got[..], &p[150_000..160_000]);
    assert_eq!(r.stats().bytes, ByteSize::new(65_536));
    let (_, len, check) = range_plan(at, 300_000, &table, 290_000, 10_000).unwrap();
    assert_eq!(len, 300_000 - 262_144, "the short last block");
    let (off2, _, _) = range_plan(at, 300_000, &table, 290_000, 10_000).unwrap();
    let tail = r.read(1, off2, len, check).await.unwrap();
    assert_eq!(&tail[..], &p[290_000..]);
    let (_, two, _) = range_plan(at, 300_000, &table, 65_000, 1000).unwrap();
    assert_eq!(
        two, 131_072,
        "a range across a block boundary reads both blocks"
    );
    assert!(
        range_plan(at, 300_000, &table, 299_999, 2).is_none(),
        "past the end"
    );
    assert!(range_plan(at, 300_000, &table, 0, 0).is_none(), "nothing");
    assert!(
        range_plan(at, 300_000, &table[..8], 290_000, 10).is_none(),
        "short table"
    );
}

#[tokio::test]
async fn a_flipped_byte_is_found_by_the_check_of_what_was_read() {
    let dir = tempfile::tempdir().unwrap();
    let p = data(300_000, 3);
    let at = volume(dir.path(), std::slice::from_ref(&p))[0];
    {
        use std::io::{Seek, SeekFrom, Write};
        let path = super::super::volume::volume_path(dir.path(), 1);
        let mut f = std::fs::OpenOptions::new().write(true).open(path).unwrap();
        f.seek(SeekFrom::Start(at + shard_payload_at(300_000) + 140_000))
            .unwrap();
        f.write_all(&[!p[140_000]]).unwrap();
    }
    let r = reader(dir.path(), 1, 16);
    let table = block_hashes(&p);
    let (off, len, check) = range_plan(at, 300_000, &table, 150_000, 10).unwrap();
    let bad = r.read(1, off, len, check).await;
    assert!(matches!(bad, Err(ReadError::Corrupt(_))), "{bad:?}");
    let (off, len, check) = range_plan(at, 300_000, &table, 10, 10).unwrap();
    let fine = r.read(1, off, len, check).await.unwrap();
    assert_eq!(&fine[..], &p[10..20], "block 0 is fine");
    let full = shard_payload_at(300_000) + 300_000;
    let bad = r.read(1, at, full, whole(0, &p)).await;
    assert!(matches!(bad, Err(ReadError::Corrupt(_))), "{bad:?}");
    let wrong = r.read(1, at, full, whole(5, &p)).await;
    assert!(
        matches!(wrong, Err(ReadError::Corrupt(_))),
        "another chunk's shard: {wrong:?}"
    );
    assert_eq!(r.stats().corrupt, 3);
}

/// An HDD spends its time seeking. Reads that wait are served by their place on the disk, going up
/// from where the last one ended and starting over at the bottom.
#[tokio::test]
async fn queued_reads_are_served_in_disk_order_from_where_the_last_one_ended() {
    let dir = tempfile::tempdir().unwrap();
    let payloads: Vec<Vec<u8>> = (0..10).map(|i| data(100_000, i)).collect();
    let offsets = volume(dir.path(), &payloads);
    let r = reader(dir.path(), 1, 64);
    let len = shard_payload_at(100_000) + 100_000;
    let submit = |order: &[usize]| {
        order
            .iter()
            .map(|&i| {
                let (r, p, at) = (r.clone(), payloads[i].clone(), offsets[i]);
                tokio::spawn(async move { r.read(1, at, len, whole(i as u8, &p)).await })
            })
            .collect::<Vec<_>>()
    };
    r.pause(true);
    let tasks = submit(&[6, 0, 8, 2, 4]);
    wait_queued(&r, 5).await;
    r.pause(false);
    for t in tasks {
        t.await.unwrap().unwrap();
    }
    let at = |i: &[usize]| i.iter().map(|&i| (1u32, offsets[i])).collect::<Vec<_>>();
    assert_eq!(r.served(), at(&[0, 2, 4, 6, 8]));
    r.pause(true);
    let tasks = submit(&[4, 0, 9]);
    wait_queued(&r, 3).await;
    r.pause(false);
    for t in tasks {
        t.await.unwrap().unwrap();
    }
    let served = r.served();
    assert_eq!(
        &served[5..],
        &at(&[9, 0, 4])[..],
        "up past the last read first, then from the bottom"
    );
    assert_eq!(r.stats().merged, 0, "far apart: no merging");
}

#[tokio::test]
async fn reads_that_lie_close_together_are_merged_into_one_pread() {
    let dir = tempfile::tempdir().unwrap();
    let p = data(300_000, 4);
    let at = volume(dir.path(), std::slice::from_ref(&p))[0];
    let r = reader(dir.path(), 1, 64);
    let table = block_hashes(&p);
    r.pause(true);
    let mut tasks = Vec::new();
    for (off, len) in [(70_000u32, 100u32), (10, 100)] {
        let (r, table) = (r.clone(), table.clone());
        tasks.push(tokio::spawn(async move {
            let (o, l, c) = range_plan(at, 300_000, &table, off, len).unwrap();
            r.read(1, o, l, c).await
        }));
    }
    wait_queued(&r, 2).await;
    r.pause(false);
    let second = tasks.pop().unwrap().await.unwrap().unwrap();
    let first = tasks.pop().unwrap().await.unwrap().unwrap();
    assert_eq!(&first[..], &p[70_000..70_100]);
    assert_eq!(&second[..], &p[10..110]);
    let s = r.stats();
    assert_eq!(
        (s.reads, s.preads, s.merged),
        (2, 1, 1),
        "blocks 0 and 1 in one read"
    );
    assert_eq!(s.bytes, ByteSize::new(131_072));
}

#[tokio::test]
async fn a_full_queue_answers_busy_instead_of_growing() {
    let dir = tempfile::tempdir().unwrap();
    let p = data(1000, 5);
    let at = volume(dir.path(), std::slice::from_ref(&p))[0];
    let r = reader(dir.path(), 1, 3);
    let len = shard_payload_at(1000) + 1000;
    r.pause(true);
    let tasks: Vec<_> = (0..3)
        .map(|_| {
            let (r, p) = (r.clone(), p.clone());
            tokio::spawn(async move { r.read(1, at, len, whole(0, &p)).await })
        })
        .collect();
    wait_queued(&r, 3).await;
    let over = r.read(1, at, len, whole(0, &p)).await;
    assert!(matches!(over, Err(ReadError::Busy)), "{over:?}");
    r.pause(false);
    for t in tasks {
        t.await.unwrap().unwrap();
    }
}

#[tokio::test]
async fn a_disk_fault_fails_the_read_and_a_bit_flip_is_caught() {
    let dir = tempfile::tempdir().unwrap();
    let p = data(1000, 6);
    let at = volume(dir.path(), std::slice::from_ref(&p))[0];
    let faults = Arc::new(Faults::default());
    let cfg = ReadConfig {
        threads: 1,
        queue: 8,
        direct: false,
        ..ReadConfig::default()
    };
    let r = Reader::spawn(
        dir.path().to_path_buf(),
        "azlin-data0".into(),
        cfg,
        faults.clone(),
    )
    .unwrap();
    let len = shard_payload_at(1000) + 1000;
    let fail = DiskFault {
        fail_reads: true,
        ..Default::default()
    };
    faults.set("azlin-data0", fail);
    assert!(matches!(
        r.read(1, at, len, whole(0, &p)).await,
        Err(ReadError::Io(_))
    ));
    let flip = DiskFault {
        bitflip_reads: 1,
        ..Default::default()
    };
    faults.set("azlin-data0", flip);
    let flipped = r.read(1, at, len, whole(0, &p)).await;
    assert!(matches!(flipped, Err(ReadError::Corrupt(_))), "{flipped:?}");
    let again = r.read(1, at, len, whole(0, &p)).await.unwrap();
    assert_eq!(&again[..], &p[..], "the next read is fine");
}

/// O_DIRECT needs 4 KiB-aligned offsets, lengths and buffers; where the file system refuses it,
/// the reads fall back to the page cache. Either way the bytes are the same.
#[tokio::test]
async fn direct_reads_return_the_same_bytes() {
    let dir = tempfile::tempdir().unwrap();
    let p = data(300_000, 7);
    let at = volume(dir.path(), &[data(100, 1), p.clone()])[1];
    let cfg = ReadConfig {
        threads: 2,
        queue: 8,
        direct: true,
        ..ReadConfig::default()
    };
    let faults = Arc::new(Faults::default());
    let r = Reader::spawn(dir.path().to_path_buf(), "azlin-data0".into(), cfg, faults).unwrap();
    let full = shard_payload_at(300_000) + 300_000;
    let got = r.read(1, at, full, whole(1, &p)).await.unwrap();
    assert_eq!(&got[..], &p[..]);
    let table = block_hashes(&p);
    let (o, l, c) = range_plan(at, 300_000, &table, 200_001, 333).unwrap();
    let got = r.read(1, o, l, c).await.unwrap();
    assert_eq!(&got[..], &p[200_001..200_334]);
    r.prefetch(1, at, full);
    r.forget(1);
    let again = r.read(1, at, full, whole(1, &p)).await.unwrap();
    assert_eq!(
        again.len(),
        300_000,
        "the volume is opened again after forget"
    );
}

#[tokio::test]
async fn a_read_of_a_volume_that_is_not_there_is_an_error() {
    let dir = tempfile::tempdir().unwrap();
    let r = reader(dir.path(), 1, 4);
    let missing = r.read(
        7,
        0,
        4096,
        Check::Blocks {
            hashes: vec![0; 4],
            keep: (0, 10),
        },
    );
    assert!(matches!(missing.await, Err(ReadError::Io(_))));
}

/// A read that takes longer than the reader's timeout counts as timed out, though it brought its
/// bytes back in the end; a quick one does not. The disk monitor takes a disk out after a few
/// within an hour, and nothing counted them.
#[tokio::test]
async fn a_read_past_the_timeout_counts_as_timed_out() {
    let dir = tempfile::tempdir().unwrap();
    let p = data(1000, 7);
    let at = volume(dir.path(), std::slice::from_ref(&p))[0];
    let faults = Arc::new(Faults::default());
    let cfg = ReadConfig {
        threads: 1,
        queue: 8,
        direct: false,
        timeout: std::time::Duration::from_millis(50),
    };
    let r = Reader::spawn(
        dir.path().to_path_buf(),
        "azlin-data0".into(),
        cfg,
        faults.clone(),
    )
    .unwrap();
    let len = shard_payload_at(1000) + 1000;
    r.read(1, at, len, whole(0, &p)).await.unwrap();
    assert_eq!(r.stats().timeouts, 0, "a quick read");
    let slow = DiskFault {
        slow_io_ms: Some(Millis::new(120)),
        ..Default::default()
    };
    faults.set("azlin-data0", slow);
    let got = r.read(1, at, len, whole(0, &p)).await.unwrap();
    assert_eq!(&got[..], &p[..], "it answers in the end");
    assert_eq!(r.stats().timeouts, 1);
}

/// A read whose caller stopped waiting before its turn (a chunk read takes the first four of the
/// five shards it asks for and drops the fifth) is not read from the disk: on a slow disk those
/// reads took the time the drain moving its shards away needed.
#[tokio::test]
async fn a_read_nobody_waits_for_any_more_is_not_read_from_the_disk() {
    let dir = tempfile::tempdir().unwrap();
    let payloads: Vec<Vec<u8>> = (0..2).map(|i| data(100_000, i)).collect();
    let offsets = volume(dir.path(), &payloads);
    let r = reader(dir.path(), 1, 64);
    let len = shard_payload_at(100_000) + 100_000;
    r.pause(true);
    let given_up = {
        let (r, p, at) = (r.clone(), payloads[0].clone(), offsets[0]);
        tokio::spawn(async move { r.read(1, at, len, whole(0, &p)).await })
    };
    let wanted = {
        let (r, p, at) = (r.clone(), payloads[1].clone(), offsets[1]);
        tokio::spawn(async move { r.read(1, at, len, whole(1, &p)).await })
    };
    wait_queued(&r, 2).await;
    given_up.abort();
    assert!(given_up.await.unwrap_err().is_cancelled());
    r.pause(false);
    assert_eq!(&wanted.await.unwrap().unwrap()[..], &payloads[1][..]);
    assert_eq!(
        r.served(),
        vec![(1, offsets[1])],
        "only the read still awaited"
    );
    assert_eq!(r.stats().queued, 0);
}
