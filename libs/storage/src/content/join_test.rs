use azlin_content::index::{ChunkIndex, PackIs};

use super::*;
use crate::{
    content::shared_test::{chunk_files, noise, Lab, MIB},
    Drive,
};

fn index_of(files: &Files) -> ChunkIndex {
    let space = own::space_of(&files[KEYS]).unwrap();
    open_index(space, files).unwrap()
}

/// Two copies of one drive, and what each of them has added.
fn apart() -> (Files, Files, Files) {
    let home = Lab::new();
    home.computer("home").put("first.bin", &noise(1, 200_000)).unwrap();
    let base = chunk_files(&home.computer("home"));
    let train = home.copied();
    home.computer("home").put("at home.bin", &noise(2, 2 * MIB)).unwrap();
    let on_the_train = train.computer("laptop");
    on_the_train.put("a.bin", &noise(3, 300_000)).unwrap();
    on_the_train.put("b.bin", &noise(4, 300_000)).unwrap();
    (base, chunk_files(&home.computer("home")), chunk_files(&on_the_train))
}

#[test]
fn what_both_have_added_is_there_afterwards() {
    let (base, home, train) = apart();
    for (ours, theirs) in [(&home, &train), (&train, &home)] {
        let both = joined(&base, ours, theirs).unwrap();
        let index = index_of(&both);
        for one in [index_of(ours), index_of(theirs)] {
            for (pack, _) in one.packs() {
                assert!(matches!(index.pack(&pack.id()), PackIs::Live(_)), "{:?}", pack.id());
            }
        }
        assert_eq!(index.packs().count(), 4);
        assert_eq!(both[KEYS], base[KEYS]);
    }
}

#[test]
fn a_state_that_only_one_has_changed_is_taken_as_it_is() {
    let (base, home, _) = apart();
    assert_eq!(joined(&base, &home, &base).unwrap(), home);
    assert_eq!(joined(&base, &base, &home).unwrap(), home);
    assert_eq!(joined(&base, &home, &home).unwrap(), home);
    // One of them has no file in chunks yet.
    let none = Files::new();
    assert_eq!(joined(&none, &home, &none).unwrap(), home);
    assert_eq!(joined(&none, &none, &home).unwrap(), home);
}

#[test]
fn states_of_two_drives_are_not_joined() {
    let (_, home, _) = apart();
    let mut other = home.clone();
    let key = crate::crypto::DriveKey::from_bytes([1; 32]);
    let shelf = own::OwnShelf::new(Lab::new().bucket(), key);
    let note = crate::content::PackShelf::note(&shelf, None).unwrap().unwrap();
    other.insert(KEYS.to_string(), note);
    assert!(joined(&Files::new(), &home, &other).is_err());
    // A space has no such note: its storage says which state is the newer one.
    let mut space = home.clone();
    space.remove(KEYS);
    let why = joined(&Files::new(), &home, &space).unwrap_err();
    assert!(matches!(why, DriveError::Protocol(_)), "{why}");
}

#[test]
fn a_damaged_state_is_not_joined() {
    let (base, home, train) = apart();
    let name = train.keys().find(|name| *name != KEYS).unwrap().clone();
    for damage in [Vec::new(), b"something else".to_vec()] {
        let mut damaged = train.clone();
        damaged.insert(name.clone(), damage);
        assert!(joined(&base, &home, &damaged).is_err());
    }
    let mut lacks = train.clone();
    lacks.remove(&name);
    if lacks.len() > 1 {
        assert!(joined(&base, &home, &lacks).is_err());
    }
}
