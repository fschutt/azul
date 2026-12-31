use azlin_content::pack::pack_id;

use super::*;
use crate::{content::shared_test::noise, testing::TempDir};

const SPACE: SpaceId = SpaceId::from_bytes([1; 16]);

fn key() -> DriveKey {
    DriveKey::from_bytes([7; 32])
}

fn chunk(number: u64) -> ChunkId {
    ChunkId::from_bytes(noise(number, ChunkId::LEN).try_into().unwrap())
}

/// A pack with these chunks, one after the other.
fn pack(number: u64, chunks: std::ops::Range<u64>) -> PackSummary {
    let name = PackName::from_bytes(noise(1_000_000 + number, PackName::LEN).try_into().unwrap());
    let mut offset = 24;
    let mut entries = Vec::new();
    for nth in chunks {
        entries.push(PackEntry {
            id: chunk(nth),
            offset: PackOffset::new(offset),
            length: ChunkLen::new(100).unwrap(),
        });
        offset += 100;
    }
    PackSummary {
        id: pack_id(&name),
        name,
        len: PackLen::new(offset),
        class: PackClass::Content,
        entries,
    }
}

fn place(pack: &PackSummary, nth: usize) -> Row {
    let line = pack.entries[nth];
    let place = ChunkLoc {
        pack: pack.id,
        offset: line.offset,
        stored_len: line.length,
    };
    (line.id, place, How::OpenedOnce)
}

fn how(known: &mut Known, row: &Row) -> Option<How> {
    known.trusted().how(&row.0, &row.1)
}

#[test]
fn what_was_opened_is_known_after_a_restart() {
    let dir = TempDir::new("chunks-known");
    let row = place(&pack(1, 0..3), 1);
    let mut known = Known::open(SPACE, Some(dir.path()), &key());
    assert_eq!(how(&mut known, &row), None);
    known.has_seen([row]);
    assert_eq!(how(&mut known, &row), Some(How::OpenedOnce));
    known.write_down();
    drop(known);
    let mut again = Known::open(SPACE, Some(dir.path()), &key());
    assert_eq!(how(&mut again, &row), Some(How::OpenedOnce));
}

#[test]
fn a_question_about_one_chunk_finds_what_was_learned_about_it_a_moment_ago() {
    let mut known = Known::open(SPACE, None, &key());
    let (one, two) = (place(&pack(1, 0..3), 0), place(&pack(1, 0..3), 1));
    known.has_seen([one]);
    assert_eq!(known.trusted_about(&one.0).how(&one.0, &one.1), Some(How::OpenedOnce));
    known.has_seen([two]);
    assert_eq!(known.trusted_about(&one.0).how(&one.0, &one.1), Some(How::OpenedOnce));
    assert_eq!(known.trusted_about(&two.0).how(&two.0, &two.1), Some(How::OpenedOnce));
}

/// An upload was cut off after the first pack.
#[test]
fn a_pack_that_no_entry_names_is_found_after_a_restart() {
    let dir = TempDir::new("chunks-unnamed");
    let (first, second) = (pack(1, 0..3), pack(2, 3..5));
    let mut known = Known::open(SPACE, Some(dir.path()), &key());
    known.has_stored(&first);
    known.has_stored(&second);
    known.are_settled([second.id]);
    drop(known);
    let mut again = Known::open(SPACE, Some(dir.path()), &key());
    assert_eq!(again.unnamed_with(&chunk(2)), Some(&first));
    assert_eq!(again.unnamed_with(&chunk(3)), None, "an entry names it");
    let (id, at, _) = place(&second, 0);
    assert_eq!(again.trusted().how(&id, &at), Some(How::MineStored), "its places are still known");
}

#[test]
fn a_pack_from_an_upload_of_long_ago_is_not_used_again() {
    let dir = TempDir::new("chunks-old");
    let notes = Notes {
        path: dir.path().join(FILE),
        key: key(),
        space: SPACE,
    };
    let (young, old, tomorrow) = (pack(1, 0..1), pack(2, 1..2), pack(3, 2..3));
    notes.add(&Batch::Stored(now_unix() - USED_AGAIN + 3_600, young.clone()));
    notes.add(&Batch::Stored(now_unix() - USED_AGAIN - 1, old));
    // The clock was set back since.
    notes.add(&Batch::Stored(now_unix() + 86_400, tomorrow));
    let known = Known::open(SPACE, Some(dir.path()), &key());
    assert_eq!(known.unnamed_with(&chunk(0)), Some(&young));
    assert_eq!(known.unnamed_with(&chunk(1)), None);
    assert_eq!(known.unnamed_with(&chunk(2)), None);
}

#[test]
fn a_pack_that_the_storage_has_lost_is_forgotten_for_good() {
    let dir = TempDir::new("chunks-lost");
    let (lost, there) = (pack(1, 0..3), pack(2, 3..5));
    let mut known = Known::open(SPACE, Some(dir.path()), &key());
    known.has_stored(&lost);
    known.has_seen([place(&lost, 0), place(&there, 0)]);
    known.is_lost(&lost.id);
    for mut known in [known, Known::open(SPACE, Some(dir.path()), &key())] {
        assert_eq!(known.unnamed_with(&chunk(1)), None);
        assert_eq!(how(&mut known, &place(&lost, 0)), None);
        assert_eq!(how(&mut known, &place(&there, 0)), Some(How::OpenedOnce));
    }
}

/// The power went while a line was written.
#[test]
fn a_file_that_was_cut_in_a_line_keeps_the_lines_before_it() {
    let dir = TempDir::new("chunks-cut");
    let file = dir.path().join(FILE);
    let (one, two, three) = (place(&pack(1, 0..3), 0), place(&pack(1, 0..3), 1), place(&pack(1, 0..3), 2));
    let mut known = Known::open(SPACE, Some(dir.path()), &key());
    known.has_seen([one]);
    known.write_down();
    let whole = std::fs::read(&file).unwrap().len();
    known.has_seen([two]);
    known.write_down();
    drop(known);
    let bytes = std::fs::read(&file).unwrap();
    for cut in [whole + 1, whole + 4, whole + 9, bytes.len() - 1] {
        durable::replace_cache_private(&file, &bytes[..cut]).unwrap();
        let mut known = Known::open(SPACE, Some(dir.path()), &key());
        assert_eq!(how(&mut known, &one), Some(How::OpenedOnce), "{cut}");
        assert_eq!(how(&mut known, &two), None, "{cut}");
        // The file is whole again, so the next line is found.
        known.has_seen([three]);
        known.write_down();
        drop(known);
        let mut again = Known::open(SPACE, Some(dir.path()), &key());
        assert_eq!(how(&mut again, &one), Some(How::OpenedOnce), "{cut}");
        assert_eq!(how(&mut again, &three), Some(How::OpenedOnce), "{cut}");
    }
}

#[test]
fn another_key_or_another_space_reads_nothing() {
    let dir = TempDir::new("chunks-other");
    let row = place(&pack(1, 0..1), 0);
    let write = || {
        let mut known = Known::open(SPACE, Some(dir.path()), &key());
        known.has_seen([row]);
        known.write_down();
    };
    write();
    let mut other = Known::open(SPACE, Some(dir.path()), &DriveKey::from_bytes([8; 32]));
    assert_eq!(how(&mut other, &row), None);
    write();
    let mut other = Known::open(SpaceId::from_bytes([2; 16]), Some(dir.path()), &key());
    assert_eq!(how(&mut other, &row), None);
}

#[test]
fn a_file_that_is_mostly_of_no_use_is_written_anew() {
    let dir = TempDir::new("chunks-long");
    let file = dir.path().join(FILE);
    let mut known = Known::open(SPACE, Some(dir.path()), &key());
    let kept = place(&pack(500, 0..1), 0);
    known.has_seen([kept]);
    known.write_down();
    let mut id = 1;
    while std::fs::metadata(&file).unwrap().len() <= SMALL {
        // The same places again and again, as after many starts.
        known.to_write = vec![kept; TOGETHER];
        known.write_down();
        id += 1;
        assert!(id < 1_000, "the file does not grow");
    }
    drop(known);
    let mut again = Known::open(SPACE, Some(dir.path()), &key());
    assert_eq!(how(&mut again, &kept), Some(How::OpenedOnce));
    assert!(std::fs::metadata(&file).unwrap().len() < 1_000);
}

#[test]
fn the_cleaning_reads_the_file_and_leaves_it_alone() {
    let dir = TempDir::new("chunks-read");
    let file = dir.path().join(FILE);
    let row = place(&pack(1, 0..1), 0);
    let mut known = Known::open(SPACE, Some(dir.path()), &key());
    known.has_seen([row]);
    known.write_down();
    // Another program is in the middle of a line.
    let bytes = [std::fs::read(&file).unwrap(), vec![9, 0]].concat();
    durable::replace_cache_private(&file, &bytes).unwrap();
    let seen = seen_by_this_device(SPACE, Some(dir.path()), &key());
    assert_eq!(seen.how(&row.0, &row.1), Some(How::OpenedOnce));
    assert_eq!(std::fs::read(&file).unwrap(), bytes);
    assert_eq!(seen_by_this_device(SPACE, None, &key()).rows().count(), 0);
}

#[test]
fn a_device_without_a_folder_keeps_it_in_memory() {
    let mut known = Known::open(SPACE, None, &key());
    let first = pack(1, 0..3);
    known.has_stored(&first);
    assert_eq!(known.unnamed_with(&chunk(1)), Some(&first));
    known.is_lost(&first.id);
    assert_eq!(known.unnamed_with(&chunk(1)), None);
}

#[test]
fn each_kind_of_line_comes_back_and_a_part_of_one_never_ends_the_program() {
    let batches = [
        Batch::Places(vec![place(&pack(1, 0..3), 0), (chunk(5), place(&pack(2, 3..5), 1).1, How::MineStored)]),
        Batch::Places(Vec::new()),
        Batch::Stored(1_800_000_000, pack(3, 0..4)),
        Batch::Settled(vec![pack(1, 0..1).id, pack(2, 0..1).id]),
    ];
    for batch in batches {
        let bytes = batch.to_bytes();
        assert_eq!(Batch::read(&bytes), Some(batch.clone()));
        for cut in 0..bytes.len() {
            // Between two lines it is a shorter batch.
            if let Some(shorter) = Batch::read(&bytes[..cut]) {
                assert_ne!(shorter, batch);
            }
        }
        let other = [&[9], &bytes[1..]].concat();
        assert_eq!(Batch::read(&other), None);
    }
}
