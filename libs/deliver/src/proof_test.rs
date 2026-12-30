use std::fs;

use azlin_client::{NoMap, NotProved, TooFewReceipts};
use azlin_cluster_map::open::Seen;
use azlin_content::PackName;
use azlin_regbase::{DropId, RequestId};
use azlin_seams::SpaceId;

use super::{MapLost, NewestMap, Unproved, MAP_FILE};
use crate::{
    test_storage::{Storage, ALL},
    testdir::TestDir,
};

const PIECE: (DropId, PackName) = (DropId::from_bytes([7; 16]), PackName::from_bytes([8; 32]));

#[test]
fn the_newest_map_is_kept_and_an_older_one_proves_nothing_after_a_restart() {
    let dir = TestDir::new("proof");
    let mut storage = Storage::new(1);
    let place = storage.dropped.place.clone();
    let old = storage.paper(PIECE.0, PIECE.1, &ALL);
    storage.servers.next_map();
    let new = storage.paper(PIECE.0, PIECE.1, &ALL);
    let mut newest = NewestMap::open(dir.path(), &place).unwrap();
    assert!(newest.stored(&place, PIECE, &old).is_ok(), "map 1, and none was seen before");
    assert!(newest.stored(&place, PIECE, &new).is_ok());
    let mut newest = NewestMap::open(dir.path(), &place).unwrap();
    assert_eq!(
        newest.stored(&place, PIECE, &old),
        Err(Unproved::Paper(NotProved::Map(NoMap::Older { seen: 2, offered: 1 })))
    );
    // the same map again is no older one, and another map with its number is refused
    assert!(newest.stored(&place, PIECE, &new).is_ok());
    storage.servers.another_map_with_this_number();
    let fork = storage.paper(PIECE.0, PIECE.1, &ALL);
    assert_eq!(newest.stored(&place, PIECE, &fork), Err(Unproved::Paper(NotProved::Map(NoMap::Fork { epoch: 2 }))));
}

/// A map from a paper that proves nothing is not the newest one that counts: whoever brings it could shut this program out.
#[test]
fn a_paper_that_proves_nothing_leaves_the_file_as_it_was() {
    let dir = TestDir::new("proof-nothing");
    let mut storage = Storage::new(1);
    storage.servers.next_map();
    let mut newest = NewestMap::open(dir.path(), &storage.dropped.place).unwrap();
    let paper = storage.paper(PIECE.0, PIECE.1, &[1]);
    assert_eq!(
        newest.stored(&storage.dropped.place, PIECE, &paper),
        Err(Unproved::Paper(NotProved::TooFew(TooFewReceipts)))
    );
    assert!(!dir.join(MAP_FILE).exists());
}

#[test]
fn a_file_that_cannot_be_read_is_not_no_map_and_one_of_another_storage_is() {
    let dir = TestDir::new("proof-file");
    let storage = Storage::new(1);
    let place = &storage.dropped.place;
    for broken in ["", "{", "{\"storage\":\"x\"}"] {
        fs::write(dir.join(MAP_FILE), broken).unwrap();
        assert_eq!(NewestMap::open(dir.path(), place).err(), Some(MapLost::Unreadable), "{broken:?}");
    }
    fs::remove_file(dir.join(MAP_FILE)).unwrap();
    let mut newest = NewestMap::open(dir.path(), place).unwrap();
    newest.stored(place, PIECE, &storage.paper(PIECE.0, PIECE.1, &ALL)).unwrap();
    assert!(matches!(NewestMap::open(dir.path(), place).unwrap().seen, Seen::At { epoch: 1, .. }));
    let mut other = place.clone();
    other.anchors.cluster = Some("eu2".to_string());
    assert_eq!(NewestMap::open(dir.path(), &other).unwrap().seen, Seen::Never);
}

#[test]
fn another_space_is_another_place_for_the_mails_and_another_request_is_not() {
    let place = Storage::new(1).dropped.place;
    let mut other = place.clone();
    other.request = RequestId::from_bytes([9; 16]);
    assert_eq!(place.store(), other.store());
    other.space = SpaceId::from_bytes([9; 16]);
    assert_ne!(place.store(), other.store());
    let mut other = place.clone();
    other.anchors.cluster = Some("eu2".to_string());
    assert_ne!(place.store(), other.store());
}

/// Server 3 is taken out of the storage. Its key is still good for a signature, and that signature counts for nothing.
#[test]
fn a_server_that_was_taken_out_signs_for_nothing() {
    let dir = TestDir::new("proof-out");
    let mut storage = Storage::new(1);
    let mut newest = NewestMap::open(dir.path(), &storage.dropped.place).unwrap();
    storage.servers.take_out(3);
    let paper = storage.paper(PIECE.0, PIECE.1, &[1, 3]);
    let said = newest.stored(&storage.dropped.place, PIECE, &paper);
    assert_eq!(said, Err(Unproved::Paper(NotProved::TooFew(TooFewReceipts))));
    let paper = storage.paper(PIECE.0, PIECE.1, &[1, 2]);
    assert!(newest.stored(&storage.dropped.place, PIECE, &paper).is_ok());
}
