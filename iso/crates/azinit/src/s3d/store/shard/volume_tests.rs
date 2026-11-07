use super::*;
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
            dirty: false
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
