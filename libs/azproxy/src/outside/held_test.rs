use std::{fs, os::unix::fs::PermissionsExt};

use azul_storage::testing::TempDir;

use super::*;

const NOW: u64 = 1_800_000_000;

fn store() -> (TempDir, Store) {
    let dir = TempDir::new("mail-held");
    let store = Store::new(dir.path().join("r")).ensure_site("shop.example.org").unwrap();
    (dir, store)
}

fn held(version: u64, mails: u64, at: u64, to: &str) -> Held {
    Held { version, mails, at, to: to.to_string() }
}

#[test]
fn the_mails_of_each_preview_are_counted_with_the_last_address() {
    let (_dir, store) = store();
    assert_eq!(read(&store, NOW).unwrap(), []);
    add(&store, 7, "anna@example.net", NOW).unwrap();
    add(&store, 8, "bob@example.net", NOW + 1).unwrap();
    add(&store, 7, "carla@example.net", NOW + 2).unwrap();
    assert_eq!(read(&store, NOW + 2).unwrap(), [held(7, 2, NOW + 2, "carla@example.net"), held(8, 1, NOW + 1, "bob@example.net")]);
    let mode = fs::metadata(store.mail_held_file()).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode, 0o600, "it has an address");
    // An address is not kept for ever.
    assert_eq!(read(&store, NOW + 1 + KEPT).unwrap(), [held(7, 2, NOW + 2, "carla@example.net")]);
    assert_eq!(read(&store, NOW + 2 + KEPT).unwrap(), []);
}

/// The old and the new program of an update count at the same moment: no mail is lost from the count.
#[test]
fn mails_that_come_at_the_same_moment_are_all_counted() {
    let (_dir, store) = store();
    std::thread::scope(|scope| {
        for _ in 0..3 {
            scope.spawn(|| (0..5).for_each(|_| add(&store, 7, "anna@example.net", NOW).unwrap()));
        }
    });
    assert_eq!(read(&store, NOW).unwrap(), [held(7, 15, NOW, "anna@example.net")]);
}

#[test]
fn many_previews_do_not_fill_the_disk() {
    let (_dir, store) = store();
    for version in 1..=MOST_VERSIONS as u64 + 3 {
        add(&store, version, "anna@example.net", NOW + version).unwrap();
    }
    let list = read(&store, NOW + 100).unwrap();
    assert_eq!((list.len(), list[0].version, list[MOST_VERSIONS - 1].version), (MOST_VERSIONS, MOST_VERSIONS as u64 + 3, 4));
}

#[test]
fn a_damaged_list_is_no_empty_one_and_the_next_mail_begins_it_anew() {
    let (_dir, store) = store();
    add(&store, 7, "anna@example.net", NOW).unwrap();
    for text in ["", "{}", r#"[{"version":7}]"#] {
        fs::write(store.mail_held_file(), text).unwrap();
        assert!(read(&store, NOW).is_err(), "{text:?}");
    }
    add(&store, 7, "anna@example.net", NOW).unwrap();
    assert_eq!(read(&store, NOW).unwrap(), [held(7, 1, NOW, "anna@example.net")]);
}

#[test]
fn a_list_that_cannot_be_read_is_not_begun_anew() {
    let (_dir, store) = store();
    // A folder in its place stands for a disk that fails for a moment.
    fs::create_dir_all(store.mail_held_file()).unwrap();
    assert!(read(&store, NOW).is_err() && add(&store, 7, "anna@example.net", NOW).is_err());
    assert!(store.mail_held_file().is_dir());
}
