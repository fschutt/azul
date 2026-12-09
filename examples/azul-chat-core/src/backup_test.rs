use super::*;
use crate::space::{Space, SpaceKind};
use azul_room_core::entry::Entry;
use azul_storage::testing::TempDir;
use azul_storage::LocalDrive;

const ROOM: &str = "a2h859hyqkfaa11nhzxfh3gd7f";
const OTHER: &str = "b2h859hyqkfaa11nhzxfh3gd7f";
const HISTORY: &[u8] = b"one history key per person";

fn device_key(n: u8) -> SealKey {
    SealKey::derive(&[n; 8], "azchat/store/test").unwrap()
}

fn rec(n: u64, text: &str, sender: &str) -> Record {
    let mut entry = Entry::message(text, None, n);
    entry.name = String::from("Ada");
    Record { id: format!("m{n:04}"), sender: sender.to_string(), entry }
}

use crate::record::Record;

#[test]
fn the_segments_of_a_device_go_to_the_drive_once() {
    let local = TempDir::create();
    let remote = TempDir::create();
    let drive = LocalDrive::new(&remote.0);
    let mut store = Store::open(&local.0, device_key(1), "dev-a").unwrap();
    store.append(ROOM, &[rec(1, "one", "dev-a")]).unwrap();
    store.append(ROOM, &[rec(2, "two", "dev-a")]).unwrap();
    let backup = Backup::new(&drive, HISTORY, "dev-a").unwrap();
    assert_eq!(backup.waiting(&store, ROOM).unwrap(), 2);
    assert_eq!(backup.push_room(&store, ROOM).unwrap(), Pushed { segments: 2, there: 0 });
    assert_eq!(backup.push_room(&store, ROOM).unwrap(), Pushed { segments: 0, there: 2 }, "a second push writes nothing");
    assert_eq!(backup.waiting(&store, ROOM).unwrap(), 0);
    store.append(ROOM, &[rec(3, "three", "dev-a")]).unwrap();
    assert_eq!(backup.push_room(&store, ROOM).unwrap(), Pushed { segments: 1, there: 2 });
}

#[test]
fn the_drive_holds_no_readable_text_and_a_new_device_with_the_history_key_restores_it_all() {
    let local = TempDir::create();
    let remote = TempDir::create();
    let drive = LocalDrive::new(&remote.0);
    let mut store = Store::open(&local.0, device_key(1), "dev-a").unwrap();
    store.append(ROOM, &[rec(1, "the secret plan", "dev-a"), rec(2, "two", "dev-b")]).unwrap();
    store.append(OTHER, &[rec(1, "elsewhere", "dev-a")]).unwrap();
    let mut index = Index::default();
    index.put(Space::new(ROOM, SpaceKind::Channel, "plans"));
    index.put(Space::new(OTHER, SpaceKind::Direct, ""));
    let backup = Backup::new(&drive, HISTORY, "dev-a").unwrap();
    backup.push_room(&store, ROOM).unwrap();
    backup.push_room(&store, OTHER).unwrap();
    backup.push_index(&index).unwrap();
    let file = remote.0.join("chat").join(ROOM).join("dev-a").join("00000001.seg");
    assert!(!std::fs::read(file).unwrap().windows(6).any(|w| w == b"secret"));
    // a new phone: another writer, another device key, the same history key
    let fresh = Backup::new(&drive, HISTORY, "dev-phone").unwrap();
    assert_eq!(fresh.rooms().unwrap(), vec![ROOM.to_string(), OTHER.to_string()]);
    let loaded = fresh.restore_room(ROOM).unwrap();
    let texts: Vec<&str> = loaded.records.iter().map(|r| r.entry.text.as_str()).collect();
    assert_eq!(texts, vec!["the secret plan", "two"]);
    assert_eq!(fresh.restore_index().unwrap(), index);
    // without the key nothing opens: every segment is counted
    let stranger = Backup::new(&drive, b"another person", "dev-x").unwrap();
    let none = stranger.restore_room(ROOM).unwrap();
    assert_eq!((none.records.len(), none.skipped), (0, 1));
    assert!(stranger.restore_index().unwrap().spaces.is_empty());
}

#[test]
fn the_folders_of_two_devices_merge_and_a_message_both_hold_is_listed_once() {
    let remote = TempDir::create();
    let drive = LocalDrive::new(&remote.0);
    for (n, writer, texts) in [(1u8, "dev-a", [(1, "one"), (2, "two")]), (2, "dev-b", [(2, "two"), (3, "three")])] {
        let local = TempDir::create();
        let mut store = Store::open(&local.0, device_key(n), writer).unwrap();
        let records: Vec<Record> = texts.iter().map(|(i, t)| rec(*i, t, writer)).collect();
        store.append(ROOM, &records).unwrap();
        Backup::new(&drive, HISTORY, writer).unwrap().push_room(&store, ROOM).unwrap();
    }
    let loaded = Backup::new(&drive, HISTORY, "dev-c").unwrap().restore_room(ROOM).unwrap();
    assert_eq!(loaded.records.len(), 3);
    assert_eq!(loaded.skipped, 0);
}

#[test]
fn a_segment_copied_into_another_devices_folder_does_not_open() {
    let local = TempDir::create();
    let remote = TempDir::create();
    let drive = LocalDrive::new(&remote.0);
    let mut store = Store::open(&local.0, device_key(1), "dev-a").unwrap();
    store.append(ROOM, &[rec(1, "one", "dev-a")]).unwrap();
    Backup::new(&drive, HISTORY, "dev-a").unwrap().push_room(&store, ROOM).unwrap();
    let from = remote.0.join("chat").join(ROOM).join("dev-a").join("00000001.seg");
    let to = remote.0.join("chat").join(ROOM).join("dev-evil");
    std::fs::create_dir_all(&to).unwrap();
    std::fs::copy(from, to.join("00000001.seg")).unwrap();
    let loaded = Backup::new(&drive, HISTORY, "dev-c").unwrap().restore_room(ROOM).unwrap();
    assert_eq!((loaded.records.len(), loaded.skipped), (1, 1), "the copy is counted, the original reads");
}

#[test]
fn an_empty_drive_restores_nothing_and_a_bad_name_is_refused() {
    let remote = TempDir::create();
    let drive = LocalDrive::new(&remote.0);
    let backup = Backup::new(&drive, HISTORY, "dev-a").unwrap();
    assert!(backup.rooms().unwrap().is_empty());
    assert_eq!(backup.restore_room(ROOM).unwrap(), Loaded::default());
    assert!(backup.restore_index().unwrap().spaces.is_empty());
    assert!(backup.restore_room("../x").is_err());
    assert!(Backup::new(&drive, HISTORY, "../dev").is_err());
}

#[test]
fn a_new_history_key_is_random_and_32_bytes() {
    let a = new_history_secret().unwrap();
    let b = new_history_secret().unwrap();
    assert_ne!(a, b);
}

#[test]
fn a_history_key_is_copied_as_eight_groups_and_read_back_whatever_the_spacing_and_case() {
    let key = new_history_secret().unwrap();
    let text = history_key_text(&key);
    assert_eq!(text.len(), 64 + 7);
    assert_eq!(text.split('-').count(), 8);
    assert!(text.split('-').all(|g| g.len() == 8));
    assert_eq!(parse_history_key(&text), Some(key));
    assert_eq!(parse_history_key(&text.to_uppercase()), Some(key));
    assert_eq!(parse_history_key(&format!("  {}\n", text.replace('-', " "))), Some(key));
    assert_eq!(parse_history_key(&text.replace('-', "")), Some(key));
}

#[test]
fn a_text_that_is_no_history_key_is_not_read_as_one() {
    let text = history_key_text(&[7u8; 32]);
    assert_eq!(parse_history_key(""), None);
    assert_eq!(parse_history_key(&text[..text.len() - 2]), None, "a digit pair short");
    assert_eq!(parse_history_key(&format!("{text}00")), None, "a pair too long");
    assert_eq!(parse_history_key(&text.replace('0', "g")), None, "not hex");
    assert_eq!(parse_history_key(&"é".repeat(32)), None);
}

#[test]
fn a_history_key_of_a_device_opens_what_another_device_with_its_text_sealed() {
    let remote = TempDir::create();
    let drive = LocalDrive::new(&remote.0);
    let a = HistoryKey::generate().unwrap();
    let b = HistoryKey::parse(&a.text()).expect("the text reads back");
    assert_eq!(a.bytes(), b.bytes());
    assert_eq!(a.duplicate().bytes(), a.bytes());
    let me = Backup::new(&drive, a.bytes(), "dev-a").unwrap();
    me.push_index(&Index::default()).unwrap();
    let other = Backup::new(&drive, b.bytes(), "dev-b").unwrap();
    assert!(other.restore_index().is_ok());
    assert_ne!(HistoryKey::generate().unwrap().text(), a.text(), "every key is new");
}
