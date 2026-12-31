use azlin_content::{limits::BLOB_OVERHEAD, ChunkLen, Full, PackId, PackOffset};

use super::*;

const SPACE: SpaceId = SpaceId::from_bytes([1; 16]);

fn chunks(count: usize) -> Vec<ChunkRef> {
    let mut chunks = Vec::with_capacity(count);
    for nth in 0..count {
        let number = u8::try_from(nth % 251).unwrap();
        chunks.push(ChunkRef {
            full: Full::from_bytes([number; 32]),
            raw_len: ChunkLen::new(1_000).unwrap(),
            pack: PackId::from_bytes([number; 16]),
            offset: PackOffset::new(24),
            stored_len: ChunkLen::from_len(1_000 + BLOB_OVERHEAD).unwrap(),
        });
    }
    chunks
}

fn long() -> (ChunkListRef, Vec<u8>, String) {
    match written(chunks(1_025), SPACE).unwrap() {
        (ChunkList::Object(list), Some(note)) => (list, note.bytes.unwrap(), note.path),
        _ => panic!("1,025 chunks need a list of their own"),
    }
}

#[test]
fn a_file_with_1_024_chunks_has_them_in_its_pointer() {
    for count in [0, 1, 1_024] {
        let (list, note) = written(chunks(count), SPACE).unwrap();
        assert!(note.is_none(), "{count}");
        assert!(matches!(list, ChunkList::Inline(there) if there == chunks(count)), "{count}");
    }
}

#[test]
fn the_list_of_a_longer_file_comes_back() {
    let (list, bytes, path) = long();
    assert_eq!(list.count, 1_025);
    assert_eq!(list.total_raw.get(), 1_025_000);
    assert_eq!(path, places::of_list(&list.name));
    assert_eq!(read(&bytes, &list, SPACE, "film.mp4").unwrap(), chunks(1_025));
}

#[test]
fn a_changed_list_is_damage_of_the_file() {
    let (list, bytes, _) = long();
    for at in [0, LEN, bytes.len() / 2, bytes.len() - 1] {
        let mut other = bytes.clone();
        other[at] ^= 1;
        let why = read(&other, &list, SPACE, "film.mp4").unwrap_err();
        assert!(matches!(&why, DriveError::Corrupt { key, .. } if key == "film.mp4"), "{at}: {why}");
    }
    for cut in [0, LEN - 1, LEN, bytes.len() - 1] {
        assert!(read(&bytes[..cut], &list, SPACE, "film.mp4").is_err(), "{cut}");
    }
}

#[test]
fn a_list_of_another_space_is_not_taken() {
    let (list, bytes, _) = long();
    assert!(read(&bytes, &list, SpaceId::from_bytes([2; 16]), "film.mp4").is_err());
}
