use std::fs;

use super::{is_the_first, NoKey, KEYS_FILE};
use crate::{test_storage::Storage, testdir::TestDir};

#[test]
fn the_first_key_of_each_request_stays_after_a_restart() {
    let dir = TestDir::new("first-key");
    let (one, two) = (Storage::new(1).dropped, Storage::new(2).dropped);
    for dropped in [&one, &two, &one, &two] {
        assert_eq!(is_the_first(dir.path(), dropped), Ok(()));
    }
    let mut changed = one.clone();
    changed.key = two.key.clone();
    assert_eq!(is_the_first(dir.path(), &changed), Err(NoKey::Another), "the key of the other request");
    assert_eq!(is_the_first(dir.path(), &one), Ok(()), "the refused key was not written down");
}

#[test]
fn without_its_file_or_a_place_for_it_no_key_counts() {
    let dir = TestDir::new("first-key-file");
    let dropped = Storage::new(1).dropped;
    for broken in ["", "{", "[]", r#"{"keys":{},"more":1}"#] {
        fs::write(dir.join(KEYS_FILE), broken).unwrap();
        assert_eq!(is_the_first(dir.path(), &dropped), Err(NoKey::Unreadable), "{broken:?}");
    }
    assert_eq!(is_the_first(&dir.join("not-there"), &dropped), Err(NoKey::NotWritten));
}
