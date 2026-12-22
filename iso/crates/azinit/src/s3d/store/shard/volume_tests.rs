use super::*;
use crate::s3d::store::shard::flaky;
use azlin_proto::needle::{
    block_hashes, shard_needle_size, shard_payload_at, ShardHeader, FLAG_TOMBSTONE,
};
use std::io::{Read, Seek, SeekFrom, Write};

fn data(n: usize, seed: u8) -> Vec<u8> {
    (0..n)
        .map(|i| (i as u8).wrapping_mul(31).wrapping_add(seed))
        .collect()
}

fn header(chunk: u8, pos: u8, payload: &[u8]) -> ShardHeader {
    ShardHeader {
        flags: 0,
        pos,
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

fn put(v: &mut Volume, chunk: u8, payload: &[u8]) -> u64 {
    let h = header(chunk, 0, payload);
    v.append(&h, &block_hashes(payload), payload).unwrap()
}

fn all(path: &Path, from: u64, verify_from: u64) -> (Vec<Found>, ScanEnd) {
    let mut found = Vec::new();
    let end = scan(path, from, verify_from, |f| {
        found.push(f);
        Ok(())
    })
    .unwrap();
    (found, end)
}

fn poke(path: &Path, at: u64, bytes: &[u8]) {
    let mut f = std::fs::OpenOptions::new().write(true).open(path).unwrap();
    f.seek(SeekFrom::Start(at)).unwrap();
    f.write_all(bytes).unwrap();
}

#[test]
fn a_new_volume_has_its_full_length_from_the_start() {
    let dir = tempfile::tempdir().unwrap();
    let v = Volume::create(dir.path(), 1, 1 << 20, true).unwrap();
    assert_eq!(v.end, 0);
    let len = std::fs::metadata(volume_path(dir.path(), 1)).unwrap().len();
    assert_eq!(len, 1 << 20, "preallocated");
    let grows = Volume::create(dir.path(), 2, 1 << 20, false).unwrap();
    assert_eq!(grows.capacity, 1 << 20);
    let len = std::fs::metadata(volume_path(dir.path(), 2)).unwrap().len();
    assert_eq!(len, 0, "without preallocation the file grows");
    assert_eq!(volume_numbers(dir.path()).unwrap(), vec![1, 2]);
    std::fs::write(dir.path().join("index.db"), b"x").unwrap();
    std::fs::write(dir.path().join("v1.dat"), b"x").unwrap();
    assert_eq!(
        volume_numbers(dir.path()).unwrap(),
        vec![1, 2],
        "other names"
    );
    let again = Volume::create(dir.path(), 1, 1 << 20, true);
    assert!(again.is_err(), "a volume is never created over another");
    let missing = tempfile::tempdir().unwrap();
    let none = volume_numbers(&missing.path().join("nothing")).unwrap();
    assert!(none.is_empty(), "no shard directory yet");
}

#[test]
fn needles_append_one_after_another_and_a_scan_finds_them_all() {
    let dir = tempfile::tempdir().unwrap();
    let mut v = Volume::create(dir.path(), 1, 1 << 20, true).unwrap();
    let (a, b, c) = (data(10, 1), data(70_000, 2), data(4096 - 136, 3));
    let oa = put(&mut v, 1, &a);
    let ob = put(&mut v, 2, &b);
    let oc = put(&mut v, 3, &c);
    v.sync().unwrap();
    assert_eq!((oa, ob), (0, 4096));
    assert_eq!(oc, 4096 + shard_needle_size(70_000));
    assert_eq!(v.end, oc + 4096);
    let (found, end) = all(&volume_path(dir.path(), 1), 0, 0);
    let offsets: Vec<u64> = found.iter().map(|f| f.offset).collect();
    assert_eq!(offsets, vec![oa, ob, oc]);
    assert!(found.iter().all(|f| f.intact));
    assert_eq!(found[1].header, header(2, 0, &b));
    assert_eq!(found[1].table, block_hashes(&b), "two blocks");
    assert_eq!(
        end,
        ScanEnd {
            end: v.end,
            needles: 3,
            broken: 0,
            dirty: false,
            unread: None
        }
    );
    let (rest, end2) = all(&volume_path(dir.path(), 1), ob, ob);
    assert_eq!(rest.len(), 2, "from the second needle on");
    assert_eq!(end2.end, v.end);
    let reopened = Volume::open(dir.path(), 1, end.end, 1 << 20).unwrap();
    assert_eq!((reopened.end, reopened.capacity), (v.end, 1 << 20));
}

#[test]
fn a_scan_checks_payloads_only_from_where_it_is_asked_and_goes_on_past_a_bad_one() {
    let dir = tempfile::tempdir().unwrap();
    let mut v = Volume::create(dir.path(), 1, 1 << 20, true).unwrap();
    let b = data(70_000, 2);
    put(&mut v, 1, &data(100, 1));
    let ob = put(&mut v, 2, &b);
    let oc = put(&mut v, 3, &data(100, 3));
    v.sync().unwrap();
    let path = volume_path(dir.path(), 1);
    poke(&path, ob + shard_payload_at(70_000) + 66_000, b"rot");
    let (found, end) = all(&path, 0, 0);
    let intact: Vec<bool> = found.iter().map(|f| f.intact).collect();
    assert_eq!(
        intact,
        vec![true, false, true],
        "the second block of b rotted"
    );
    assert_eq!((end.needles, end.broken), (3, 1));
    assert_eq!(end.end, v.end, "the chain goes on past it");
    let (found, end) = all(&path, 0, oc);
    assert!(found.iter().all(|f| f.intact), "checked only from c on");
    assert_eq!(end.broken, 0);
}

#[test]
fn a_torn_tail_ends_the_volume_and_clearing_it_lets_the_next_append_start_there() {
    let dir = tempfile::tempdir().unwrap();
    let mut v = Volume::create(dir.path(), 1, 1 << 20, true).unwrap();
    put(&mut v, 1, &data(5000, 1));
    put(&mut v, 2, &data(5000, 2));
    v.sync().unwrap();
    let end = v.end;
    drop(v);
    let path = volume_path(dir.path(), 1);
    // half a needle of a batch that was never synced: its header is torn
    let mut torn = header(3, 0, &data(9000, 3)).encode().to_vec();
    torn.truncate(70);
    torn.extend_from_slice(&[0xab; 5000]);
    poke(&path, end, &torn);
    let (found, scanned) = all(&path, 0, 0);
    assert_eq!(found.len(), 2);
    assert_eq!(scanned.end, end);
    assert!(!scanned.dirty, "garbage, but no intact header past the end");
    let mut v = Volume::open(dir.path(), 1, scanned.end, 1 << 20).unwrap();
    v.clear_tail().unwrap();
    let mut f = std::fs::File::open(&path).unwrap();
    f.seek(SeekFrom::Start(end)).unwrap();
    let mut after = vec![1u8; 6000];
    f.read_exact(&mut after).unwrap();
    assert!(after.iter().all(|b| *b == 0), "cleared");
    let oc = put(&mut v, 3, &data(100, 3));
    v.sync().unwrap();
    assert_eq!(oc, end, "the next append starts at the end");
    assert_eq!(all(&path, 0, 0).0.len(), 3);
}

/// A needle in the middle with a broken header hides the needles after it. Its volume must not be
/// appended to from there, or synced shards behind it would be overwritten.
#[test]
fn an_intact_header_past_a_broken_one_marks_the_volume_dirty() {
    let dir = tempfile::tempdir().unwrap();
    let mut v = Volume::create(dir.path(), 1, 1 << 20, true).unwrap();
    put(&mut v, 1, &data(100, 1));
    let ob = put(&mut v, 2, &data(20_000, 2));
    put(&mut v, 3, &data(100, 3));
    v.sync().unwrap();
    let path = volume_path(dir.path(), 1);
    poke(&path, ob + 10, b"x");
    let (found, end) = all(&path, 0, 0);
    assert_eq!(found.len(), 1);
    assert_eq!(end.end, ob);
    assert!(end.dirty, "the third needle is still there");
}

#[test]
fn a_volume_says_when_a_needle_no_longer_fits() {
    let dir = tempfile::tempdir().unwrap();
    let mut v = Volume::create(dir.path(), 1, 3 * 4096, true).unwrap();
    assert!(v.fits(100));
    assert!(!v.fits(3 * 4096), "more than the whole volume");
    put(&mut v, 1, &data(100, 1));
    put(&mut v, 2, &data(100, 2));
    assert!(v.fits(4096 - 132), "one 4 KiB needle left");
    assert!(!v.fits(4096 - 131));
    put(&mut v, 3, &data(100, 3));
    assert!(!v.fits(0), "full");
    let h = header(4, 0, b"x");
    assert!(v.append(&h, &block_hashes(b"x"), b"x").is_err());
}

#[test]
fn an_append_that_does_not_match_its_header_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let mut v = Volume::create(dir.path(), 1, 1 << 20, true).unwrap();
    let p = data(100, 1);
    let h = header(1, 0, &p);
    assert!(v.append(&h, &block_hashes(&p), &p[..99]).is_err(), "short");
    assert!(v.append(&h, &[], &p).is_err(), "no block table");
    assert_eq!(v.end, 0, "nothing was written");
}

#[test]
fn a_tombstone_is_a_needle_without_payload() {
    let dir = tempfile::tempdir().unwrap();
    let mut v = Volume::create(dir.path(), 1, 1 << 20, true).unwrap();
    let p = data(100, 1);
    put(&mut v, 1, &p);
    let tomb = ShardHeader {
        flags: FLAG_TOMBSTONE,
        len: 0,
        ..header(1, 0, &p)
    };
    let at = v.append(&tomb, &[], &[]).unwrap();
    v.sync().unwrap();
    assert_eq!(v.end, at + 4096);
    let (found, end) = all(&volume_path(dir.path(), 1), 0, 0);
    assert_eq!(found.len(), 2);
    assert!(found[1].header.is_tombstone());
    assert!(found[1].intact, "a tombstone has no payload to check");
    assert_eq!(end.broken, 0);
}

/// No request names a file, so only local root can plant a link in a data directory; a planted
/// one is refused all the same, never followed.
#[cfg(unix)]
#[test]
fn a_volume_file_that_is_a_symlink_is_refused_not_followed() {
    let dir = tempfile::tempdir().unwrap();
    let other = tempfile::tempdir().unwrap();
    let mut real = Volume::create(other.path(), 1, 1 << 20, true).unwrap();
    put(&mut real, 1, &data(100, 1));
    real.sync().unwrap();
    let target = volume_path(other.path(), 1);
    std::os::unix::fs::symlink(&target, volume_path(dir.path(), 1)).unwrap();
    assert!(Volume::open(dir.path(), 1, 0, 1 << 20).is_err());
    assert!(scan(&volume_path(dir.path(), 1), 0, 0, |_| Ok(())).is_err());
    assert!(Volume::create(dir.path(), 1, 1 << 20, true).is_err());
}

#[test]
fn a_broken_needle_marked_void_keeps_the_walk_going_and_holds_no_shard() {
    let dir = tempfile::tempdir().unwrap();
    let mut v = Volume::create(dir.path(), 1, 1 << 20, true).unwrap();
    let b = data(20_000, 2);
    put(&mut v, 1, &data(100, 1));
    let ob = put(&mut v, 2, &b);
    let oc = put(&mut v, 3, &data(100, 3));
    v.sync().unwrap();
    let path = volume_path(dir.path(), 1);
    poke(&path, ob + shard_payload_at(20_000) + 5, b"torn");
    let (found, _) = all(&path, 0, 0);
    assert!(!found[1].intact);
    void_needle(&Faults::default(), "d0", &path, ob, &found[1].header).unwrap();
    let (found, end) = all(&path, 0, 0);
    assert_eq!(found.len(), 3, "the walk goes on past it");
    assert!(found[1].header.is_void());
    assert_eq!(found[1].header.len, 20_000, "it keeps its length");
    assert_eq!(found[2].offset, oc);
    assert_eq!(end.end, v.end);
}

/// X-DELTA-NODE5-2: a header page the disk will not hand over - an I/O error at both looks of the
/// walk - was an `Err` of the whole walk: the scrub stopped on that volume for good, the compaction
/// failed on every window that held it and an index rebuild could not open the disk. It ends the walk
/// now like a header that does not decode, and the end says so: `unread` names the place, the volume
/// is `closed` (nothing is appended there). (a) in the middle: the needles before it are walked, the
/// one after it is hidden and its header lies past the break (`dirty`); (b) the last needle: nothing
/// lies past it, and the volume is closed all the same - what lies there is not known, so it is no
/// place to append; (c) a flake - the first read fails and the second look is whole - is no break; (d)
/// a block of the probe past the walk's end that will not read: no error either, and the volume is
/// closed. RED by the fix reverted: `scan` answers the error of the read in (a), (b) and (d), and
/// there is no `unread` to read (the test does not compile).
#[test]
fn x_delta_node5_2_a_header_page_the_disk_will_not_hand_over_ends_the_walk_and_is_no_error() {
    let dir = tempfile::tempdir().unwrap();
    let mut v = Volume::create(dir.path(), 1, 1 << 20, true).unwrap();
    put(&mut v, 1, &data(100, 1));
    let ob = put(&mut v, 2, &data(20_000, 2));
    let oc = put(&mut v, 3, &data(100, 3));
    v.sync().unwrap();
    let path = volume_path(dir.path(), 1);
    // (a) the middle needle's first page: the header read of the walk starts at its first byte
    let planted = flaky::plant(&path, ob, ob + 1, flaky::Hit::Eio, None);
    let mut seen = Vec::new();
    let end = scan(&path, 0, 0, |f| {
        seen.push(f.offset);
        Ok(())
    })
    .expect("a header page the disk will not hand over was an error of the whole walk");
    assert_eq!(seen, vec![0], "the needle before the break is walked");
    assert_eq!(
        (end.end, end.unread, end.dirty, end.needles),
        (ob, Some(ob), true, 1),
        "the walk ends at the page; the third needle's header lies past it"
    );
    assert!(end.closed());
    assert_eq!(planted.fired(), 2, "the walk's read and its second look");
    drop(planted);
    // (b) the last needle: nothing lies past it
    let planted = flaky::plant(&path, oc, oc + 1, flaky::Hit::Eio, None);
    let end = scan(&path, 0, 0, |_| Ok(())).unwrap();
    assert_eq!(
        (end.end, end.unread, end.dirty, end.needles),
        (oc, Some(oc), false, 2)
    );
    assert!(
        end.closed(),
        "an end that cannot be read is no place to append"
    );
    drop(planted);
    // (c) a flake: the first read fails, the second look is whole
    let planted = flaky::plant(&path, ob, ob + 1, flaky::Hit::Eio, Some(1));
    let (found, end) = all(&path, 0, 0);
    assert_eq!(found.len(), 3, "the second look read the header");
    assert_eq!(
        (end.end, end.unread, end.dirty, end.needles),
        (v.end, None, false, 3)
    );
    assert!(!end.closed());
    assert_eq!(planted.fired(), 1);
    drop(planted);
    // (d) the first block of the probe past the end does not read
    let probe = v.end + ALIGN;
    let planted = flaky::plant(&path, probe, probe + 1, flaky::Hit::Eio, None);
    let end = scan(&path, 0, 0, |_| Ok(()))
        .expect("a block of the probe that would not read was an error of the whole walk");
    assert_eq!(
        (end.end, end.unread, end.dirty, end.needles),
        (v.end, Some(probe), false, 3)
    );
    assert!(end.closed());
    assert_eq!(planted.fired(), 1);
}

/// A volume with one shard of `len` bytes in it (the first needle, at offset 0) and the doubt a
/// failed second look makes of it: what the policy [`settle_unread`] judges.
fn doubted(len: usize) -> (tempfile::TempDir, PathBuf, Doubt, u64) {
    let dir = tempfile::tempdir().unwrap();
    let mut v = Volume::create(dir.path(), 1, 1 << 20, false).unwrap();
    let payload = data(len, 5);
    let offset = put(&mut v, 1, &payload);
    v.sync().unwrap();
    let h = header(1, 0, &payload);
    let doubt = Doubt {
        key: ShardKey {
            pg: h.pg,
            chunk: h.chunk,
            pos: h.pos,
        },
        volume: 1,
        offset,
        len: len as u32,
        blake3: h.blake3,
        why: "the look that made it a doubt".into(),
    };
    let from = offset + shard_payload_at(len as u32);
    let path = volume_path(dir.path(), 1);
    (dir, path, doubt, from)
}

/// X-DELTA-NODE3-1: the ONE policy that turns "the disk will not read this needle" into a verdict. A
/// doubt has had one look from the device (the one that made it a doubt); the policy makes
/// [`UNREAD_LOOKS`] - 1 more, [`UNREAD_GAP`] (30 s) apart: a shard no look could read is
/// `Unreadable` (with the words of the LAST look), one any look read whole is `Whole` (and no later
/// look is made), one that came back with other bytes is `Bad`. One pause serves the whole batch,
/// whatever its size; and a caller that must not wait ([`Patience::Never`]: the disk's writer thread)
/// makes no look and no pause at all and judges on the look it has.
#[test]
fn x_delta_node3_1_the_policy_looks_three_times_half_a_minute_apart_and_the_writers_never_waits() {
    assert_eq!(UNREAD_LOOKS, 3);
    assert_eq!(UNREAD_GAP, Duration::from_secs(30));
    // stuck: every look fails
    let (dir, path, d, from) = doubted(5_000);
    let planted = flaky::plant(&path, from, from + 5_000, flaky::Hit::Eio, None);
    let v = settle_unread(dir.path(), std::slice::from_ref(&d), Patience::Waits);
    assert!(
        matches!(&v[..], [Repeated::Unreadable(why)] if why != &d.why),
        "{v:?}"
    );
    assert_eq!(planted.fired(), 2, "two more looks after the first");
    assert_eq!(flaky::pauses(dir.path()), vec![UNREAD_GAP, UNREAD_GAP]);
    drop(planted);
    // whole at the first look of the policy: one pause, no more looks
    let (dir, _, d, _) = doubted(5_000);
    assert_eq!(
        settle_unread(dir.path(), &[d], Patience::Waits),
        vec![Repeated::Whole]
    );
    assert_eq!(flaky::pauses(dir.path()), vec![UNREAD_GAP]);
    // fails once more, then whole: a flaky cable answered
    let (dir, path, d, from) = doubted(5_000);
    let planted = flaky::plant(&path, from, from + 5_000, flaky::Hit::Eio, Some(1));
    assert_eq!(
        settle_unread(dir.path(), &[d], Patience::Waits),
        vec![Repeated::Whole]
    );
    assert_eq!(planted.fired(), 1);
    assert_eq!(flaky::pauses(dir.path()), vec![UNREAD_GAP, UNREAD_GAP]);
    drop(planted);
    // other bytes at a later look: bad on the device
    let (dir, path, d, from) = doubted(5_000);
    let planted = flaky::plant(&path, from, from + 5_000, flaky::Hit::Flip, None);
    assert_eq!(
        settle_unread(dir.path(), &[d], Patience::Waits),
        vec![Repeated::Bad]
    );
    assert_eq!(flaky::pauses(dir.path()), vec![UNREAD_GAP]);
    drop(planted);
    // the writer's thread: no look, no pause, the verdict of the look it has
    let (dir, path, d, from) = doubted(5_000);
    let planted = flaky::plant(&path, from, from + 5_000, flaky::Hit::Eio, None);
    assert_eq!(
        settle_unread(dir.path(), std::slice::from_ref(&d), Patience::Never),
        vec![Repeated::Unreadable(d.why)]
    );
    assert_eq!(planted.fired(), 0, "a look was made on the writer's thread");
    assert!(flaky::pauses(dir.path()).is_empty());
    drop(planted);
    // nothing to judge: nothing to wait for
    let (dir, _, _, _) = doubted(5_000);
    assert!(settle_unread(dir.path(), &[], Patience::Waits).is_empty());
    assert!(flaky::pauses(dir.path()).is_empty());
}

/// X-DELTA-NODE3-1: the pause is one per batch. Two needles of one volume, one stuck and one that a
/// flaky cable answers at the next look, are judged together - two pauses in all, not four - and the
/// verdicts come in the order of the doubts.
#[test]
fn x_delta_node3_1_a_batch_of_doubts_shares_its_pauses() {
    let dir = tempfile::tempdir().unwrap();
    let mut v = Volume::create(dir.path(), 1, 1 << 20, false).unwrap();
    let (pa, pb) = (data(5_000, 5), data(6_000, 6));
    let (a, b) = (put(&mut v, 1, &pa), put(&mut v, 2, &pb));
    v.sync().unwrap();
    let doubt = |chunk: u8, payload: &[u8], offset: u64| {
        let h = header(chunk, 0, payload);
        Doubt {
            key: ShardKey {
                pg: h.pg,
                chunk: h.chunk,
                pos: h.pos,
            },
            volume: 1,
            offset,
            len: payload.len() as u32,
            blake3: h.blake3,
            why: "first".into(),
        }
    };
    let path = volume_path(dir.path(), 1);
    let (fa, fb) = (shard_payload_at(5_000), shard_payload_at(6_000));
    // `a` never reads, `b` fails once more and then reads
    let stuck = flaky::plant(&path, a + fa, a + fa + 5_000, flaky::Hit::Eio, None);
    let once = flaky::plant(&path, b + fb, b + fb + 6_000, flaky::Hit::Eio, Some(1));
    let verdicts = settle_unread(
        dir.path(),
        &[doubt(1, &pa, a), doubt(2, &pb, b)],
        Patience::Waits,
    );
    assert!(
        matches!(&verdicts[..], [Repeated::Unreadable(_), Repeated::Whole]),
        "{verdicts:?}"
    );
    assert_eq!(stuck.fired(), 2);
    assert_eq!(once.fired(), 1);
    assert_eq!(
        flaky::pauses(dir.path()),
        vec![UNREAD_GAP, UNREAD_GAP],
        "a pause for each needle"
    );
}

/// X-DELTA-NODE5-9: the policy counted every `io::Error` as the disk's failing look - EMFILE, ENFILE, ENOMEM
/// and EINTR too - though the reader and the writer of the same store already tell the server's shortage
/// from the disk's error (`IoClass`). A node short of file descriptors for longer than the policy's two
/// pauses (a connection storm on the S3 front) unlisted the shards its scrub had doubts about - up to 128 in
/// ten minutes - and counted them toward the disk's DRAIN advice, and a compaction window deleted the old
/// file with the needles it had not been able to look at. A look the server could not make is neither a look
/// nor a doubt: `settle_row` says `Short`, and the policy's verdict for a doubt that no genuine failing look
/// settled - one of its looks was a shortage - is `Shortage`: kept, asked again later. A look that read
/// whole or wrong after a shortage is still whole or bad; a true EIO on every look is still `Unreadable`.
/// RED by the shortage read as the disk's failing look: `Unreadable` for the second and third case, and the
/// test does not compile without `Settled::Short`.
#[test]
fn x_delta_node5_9_a_look_the_server_could_not_make_is_no_look_and_no_doubt() {
    // one look: a shortage is `Short`, an EIO is `Unread`
    let (_dir, path, d, from) = doubted(5_000);
    let to = from + 5_000;
    let emfile = flaky::plant(&path, from, to, flaky::Hit::Emfile, None);
    let look = settle_row(&path, d.offset, &d.key, d.len, &d.blake3);
    assert!(
        matches!(&look, Settled::Short(why) if why.contains("os error 24")),
        "{look:?}"
    );
    drop(emfile);
    let eio = flaky::plant(&path, from, to, flaky::Hit::Eio, None);
    let look = settle_row(&path, d.offset, &d.key, d.len, &d.blake3);
    assert!(
        matches!(&look, Settled::Unread(why) if why.contains("os error 5")),
        "{look:?}"
    );
    drop(eio);
    // the policy: every look a shortage - kept, not unlisted
    let (dir, path, d, from) = doubted(5_000);
    let to = from + 5_000;
    let planted = flaky::plant(&path, from, to, flaky::Hit::Emfile, None);
    let v = settle_unread(dir.path(), std::slice::from_ref(&d), Patience::Waits);
    assert!(
        matches!(&v[..], [Repeated::Shortage(why)] if why.contains("os error 24")),
        "a node short of file descriptors was read as a disk that will not hand its needle over: {v:?}"
    );
    assert_eq!(planted.fired(), 2, "the policy made its two looks");
    assert_eq!(flaky::pauses(dir.path()), vec![UNREAD_GAP, UNREAD_GAP]);
    drop(planted);
    // one genuine failing look and one shortage: two failing looks are not three, nothing is decided
    let (dir, path, d, from) = doubted(5_000);
    let to = from + 5_000;
    let one_eio = flaky::plant(&path, from, to, flaky::Hit::Eio, Some(1));
    let rest = flaky::plant(&path, from, to, flaky::Hit::Emfile, None);
    let v = settle_unread(dir.path(), std::slice::from_ref(&d), Patience::Waits);
    assert!(matches!(&v[..], [Repeated::Shortage(_)]), "{v:?}");
    assert_eq!((one_eio.fired(), rest.fired()), (1, 1));
    drop((one_eio, rest));
    // a shortage, and then the look reads whole: whole; or wrong: bad
    let (dir, path, d, from) = doubted(5_000);
    let to = from + 5_000;
    let once = flaky::plant(&path, from, to, flaky::Hit::Emfile, Some(1));
    assert_eq!(
        settle_unread(dir.path(), &[d], Patience::Waits),
        vec![Repeated::Whole]
    );
    drop(once);
    let (dir, path, d, from) = doubted(5_000);
    let to = from + 5_000;
    let once = flaky::plant(&path, from, to, flaky::Hit::Emfile, Some(1));
    let wrong = flaky::plant(&path, from, to, flaky::Hit::Flip, None);
    assert_eq!(
        settle_unread(dir.path(), &[d], Patience::Waits),
        vec![Repeated::Bad]
    );
    drop((once, wrong));
    // the control: an EIO on every look is the disk's, and unlists as before
    let (dir, path, d, from) = doubted(5_000);
    let eio = flaky::plant(&path, from, from + 5_000, flaky::Hit::Eio, None);
    let v = settle_unread(dir.path(), &[d], Patience::Waits);
    assert!(matches!(&v[..], [Repeated::Unreadable(_)]), "{v:?}");
    drop(eio);
}
