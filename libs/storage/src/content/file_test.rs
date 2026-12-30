use azlin_content::{
    pointer::{UnknownFields, INLINE_MAX_CHUNKS},
    ChunkLen, FileSize, Full, PackId, PackOffset,
};
use azlin_keys::DeviceId;

use super::*;

fn chunk(number: u8, raw: u32) -> ChunkRef {
    ChunkRef {
        full: Full::from_bytes([number; 32]),
        raw_len: ChunkLen::new(raw).unwrap(),
        pack: PackId::from_bytes([number; 16]),
        offset: PackOffset::new(64),
        // Stored as it is: its bytes and what the seal adds.
        stored_len: ChunkLen::new(raw + u32::try_from(azlin_content::limits::BLOB_OVERHEAD).unwrap()).unwrap(),
    }
}

fn pointer(chunks: Vec<ChunkRef>, mtime: FileTime) -> PointerV2 {
    PointerV2 {
        size: FileSize::new(chunks.iter().map(|chunk| u64::from(chunk.raw_len.get())).sum()),
        mtime,
        mode: 0o644,
        blake3: [7; 32],
        transform: None,
        chunks: ChunkList::Inline(chunks),
        author_device: DeviceId::from_bytes([1; 16]),
        previews: Vec::new(),
        streams: Vec::new(),
        xattrs: Vec::new(),
        labels: Vec::new(),
        derived: Vec::new(),
        created_at: UnixTime::from_secs(1_800_000_000),
        unknown: UnknownFields::none(),
        crit: Vec::new(),
    }
}

fn film() -> ChunkedFile {
    ChunkedFile::new(pointer(vec![chunk(1, 1000), chunk(2, 500)], time_of(1_700_000_000))).unwrap()
}

#[test]
fn a_pointer_comes_back_from_its_blob() {
    let file = film();
    let again = ChunkedFile::read(file.bytes()).unwrap();
    assert_eq!(again, file);
    assert_eq!(again.id(), file.id());
    assert_eq!((again.size(), again.modified(), again.blake3()), (1500, Some(1_700_000_000), [7; 32]));
    assert_eq!(again.stored_size(), 1500 + 2 * azlin_content::limits::BLOB_OVERHEAD as u64);
    assert_eq!(again.pieces(), 2);
    assert!(is_one(file.bytes()));
}

#[test]
fn the_text_pointers_of_a_drive_are_not_taken_for_one() {
    for text in ["azlin-pointer 1\n", "azlin-pointer 2\nsize 5\n", ""] {
        assert!(!is_one(text.as_bytes()), "{text:?}");
        assert!(ChunkedFile::read(text.as_bytes()).is_err());
        assert_eq!(newer_format(text.as_bytes()), None);
    }
}

#[test]
fn a_blob_of_a_newer_version_of_the_app_is_told_from_a_damaged_one() {
    // {1: 3}: the format 3 and nothing else of it.
    let newer = [0xa1, 0x01, 0x03];
    assert!(is_one(&newer));
    assert_eq!(newer_format(&newer), Some(3));
    let why = ChunkedFile::read(&newer).unwrap_err();
    assert!(why.contains('3'), "{why}");
    let film = film();
    let half = &film.bytes()[..film.bytes().len() / 2];
    assert_eq!(newer_format(half), None);
    assert!(ChunkedFile::read(half).is_err());
}

#[test]
fn a_copy_has_the_same_bytes_and_is_another_version() {
    let file = film();
    let copy = file.dated(1_800_000_001).unwrap();
    assert_ne!(copy.id(), file.id());
    assert_eq!(copy.modified(), Some(1_800_000_001));
    assert_eq!((copy.size(), copy.blake3(), &copy.pointer().chunks), (file.size(), file.blake3(), &file.pointer().chunks));
}

#[test]
fn a_file_from_before_1970_has_no_time_in_seconds_since_then() {
    let file = ChunkedFile::new(pointer(vec![chunk(1, 10)], FileTime::new(-5, 0).unwrap())).unwrap();
    assert_eq!(file.modified(), None);
    assert_eq!(ChunkedFile::read(file.bytes()).unwrap().pointer().mtime.secs(), -5);
}

#[test]
fn a_clock_far_in_the_future_gives_a_time_that_a_pointer_takes() {
    let file = ChunkedFile::new(pointer(vec![chunk(1, 10)], time_of(u64::MAX))).unwrap();
    assert_eq!(file.modified(), Some(azlin_content::pointer::MAX_TIME_SECS));
}

#[test]
fn a_pointer_over_its_limit_is_refused_when_it_is_made() {
    let many = (0..=INLINE_MAX_CHUNKS).map(|_| chunk(1, 10)).collect();
    let why = ChunkedFile::new(pointer(many, time_of(1))).unwrap_err();
    assert!(matches!(why, DriveError::Unsupported(_)), "{why}");
}

#[test]
fn nothing_that_is_printed_shows_the_hash_of_a_chunk() {
    let text = format!("{:?}", film());
    assert!(!text.contains("01010101") && !text.contains("1, 1, 1, 1"), "{text}");
}
