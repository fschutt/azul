use super::*;
use crate::space::{Space, SpaceKind};
use azul_room_core::entry::Entry;
use azul_storage::testing::TempDir;

const ROOM: &str = "a2h859hyqkfaa11nhzxfh3gd7f";
const OTHER: &str = "b2h859hyqkfaa11nhzxfh3gd7f";

fn key() -> SealKey {
    SealKey::derive(b"device secret", "azchat/store/test").unwrap()
}

fn rec(n: u64, text: &str) -> Record {
    let mut entry = Entry::message(text, None, n);
    entry.name = String::from("Ada");
    Record { id: format!("m{n:04}"), sender: String::from("dev-a"), entry }
}

#[test]
fn what_is_appended_loads_back_in_order_after_a_restart() {
    let dir = TempDir::create();
    let mut store = Store::open(&dir.0, key(), "dev-a").unwrap();
    store.append(ROOM, &[rec(2, "two"), rec(1, "one")]).unwrap();
    store.append(ROOM, &[rec(3, "three")]).unwrap();
    assert_eq!(store.own_segments(ROOM).unwrap(), vec![1, 2]);
    let again = Store::open(&dir.0, key(), "dev-a").unwrap();
    let loaded = again.load(ROOM).unwrap();
    let texts: Vec<&str> = loaded.records.iter().map(|r| r.entry.text.as_str()).collect();
    assert_eq!(texts, vec!["one", "two", "three"]);
    assert_eq!(loaded.skipped, 0);
    // the next append goes on after the last segment, not over it
    let mut resumed = Store::open(&dir.0, key(), "dev-a").unwrap();
    resumed.append(ROOM, &[rec(4, "four")]).unwrap();
    assert_eq!(resumed.own_segments(ROOM).unwrap(), vec![1, 2, 3]);
}

#[test]
fn a_big_batch_is_split_into_segments_of_at_most_the_limit() {
    let dir = TempDir::create();
    let mut store = Store::open(&dir.0, key(), "dev-a").unwrap();
    let many: Vec<Record> = (1..=(MAX_SEGMENT_RECORDS as u64 * 2 + 5)).map(|n| rec(n, "x")).collect();
    assert_eq!(store.append(ROOM, &many).unwrap(), 3);
    assert_eq!(store.load(ROOM).unwrap().records.len(), many.len());
}

#[test]
fn nothing_readable_is_on_the_disk() {
    let dir = TempDir::create();
    let mut store = Store::open(&dir.0, key(), "dev-a").unwrap();
    store.append(ROOM, &[rec(1, "a secret plan")]).unwrap();
    let file = dir.0.join("chat").join(ROOM).join("dev-a").join("00000001.seg");
    let bytes = std::fs::read(file).unwrap();
    assert!(!bytes.windows(6).any(|w| w == b"secret"));
}

#[test]
fn a_segment_of_another_key_or_a_cut_one_is_counted_and_the_rest_loads() {
    let dir = TempDir::create();
    let mut store = Store::open(&dir.0, key(), "dev-a").unwrap();
    store.append(ROOM, &[rec(1, "one")]).unwrap();
    store.append(ROOM, &[rec(2, "two")]).unwrap();
    store.append(ROOM, &[rec(3, "three")]).unwrap();
    let folder = dir.0.join("chat").join(ROOM).join("dev-a");
    let cut = std::fs::read(folder.join("00000002.seg")).unwrap();
    std::fs::write(folder.join("00000002.seg"), &cut[..30]).unwrap();
    let loaded = store.load(ROOM).unwrap();
    assert_eq!(loaded.records.len(), 2);
    assert_eq!(loaded.skipped, 1);
    let stranger = Store::open(&dir.0, SealKey::derive(b"another", "azchat/store/test").unwrap(), "dev-b").unwrap();
    let none = stranger.load(ROOM).unwrap();
    assert_eq!((none.records.len(), none.skipped), (0, 3), "under another key none opens: all are counted");
}

#[test]
fn a_segment_copied_to_another_place_does_not_open_there() {
    let dir = TempDir::create();
    let mut store = Store::open(&dir.0, key(), "dev-a").unwrap();
    store.append(ROOM, &[rec(1, "one")]).unwrap();
    let from = dir.0.join("chat").join(ROOM).join("dev-a").join("00000001.seg");
    let to_dir = dir.0.join("chat").join(OTHER).join("dev-a");
    std::fs::create_dir_all(&to_dir).unwrap();
    std::fs::copy(&from, to_dir.join("00000001.seg")).unwrap();
    let loaded = store.load(OTHER).unwrap();
    assert_eq!((loaded.records.len(), loaded.skipped), (0, 1));
}

#[test]
fn two_writers_folders_merge_without_a_double() {
    let dir = TempDir::create();
    let mut a = Store::open(&dir.0, key(), "dev-a").unwrap();
    let mut b = Store::open(&dir.0, key(), "dev-b").unwrap();
    a.append(ROOM, &[rec(1, "one"), rec(2, "two")]).unwrap();
    b.append(ROOM, &[rec(2, "two"), rec(3, "three")]).unwrap();
    assert_eq!(a.load(ROOM).unwrap().records.len(), 3);
}

#[test]
fn a_name_that_would_leave_the_folder_is_refused() {
    let dir = TempDir::create();
    let mut store = Store::open(&dir.0, key(), "dev-a").unwrap();
    assert!(matches!(store.append("../escape", &[rec(1, "x")]), Err(StoreError::BadName(_))));
    assert!(matches!(store.load("not-a-room"), Err(StoreError::BadName(_))));
    assert!(Store::open(&dir.0, key(), "../dev").is_err());
    assert!(Store::open(&dir.0, key(), "").is_err());
}

#[test]
fn the_index_is_sealed_and_a_missing_one_is_empty() {
    let dir = TempDir::create();
    let store = Store::open(&dir.0, key(), "dev-a").unwrap();
    assert_eq!(store.read_index().unwrap(), Index::default());
    let mut index = Index::default();
    index.put(Space::new(ROOM, SpaceKind::Channel, "the-secret-channel"));
    store.write_index(&index).unwrap();
    assert_eq!(store.read_index().unwrap(), index);
    let bytes = std::fs::read(dir.0.join("chat").join("spaces.sealed")).unwrap();
    assert!(!bytes.windows(6).any(|w| w == b"secret"));
    let other = Store::open(&dir.0, SealKey::derive(b"another", "azchat/store/test").unwrap(), "dev-a").unwrap();
    assert!(other.read_index().is_err(), "an index that does not read is an error, not an empty list");
}

#[test]
fn the_rooms_are_listed_and_a_forgotten_one_is_gone() {
    let dir = TempDir::create();
    let mut store = Store::open(&dir.0, key(), "dev-a").unwrap();
    store.append(ROOM, &[rec(1, "x")]).unwrap();
    store.append(OTHER, &[rec(1, "x")]).unwrap();
    assert_eq!(store.rooms(), vec![ROOM.to_string(), OTHER.to_string()]);
    store.forget(ROOM).unwrap();
    assert_eq!(store.rooms(), vec![OTHER.to_string()]);
    assert_eq!(store.load(ROOM).unwrap(), Loaded::default());
    store.forget(ROOM).unwrap();
}

#[test]
fn segment_names_count_in_eight_digits() {
    assert_eq!(segment_name(7), "00000007.seg");
    assert_eq!(segment_seq("00000007.seg"), Some(7));
    assert_eq!(segment_seq("7.seg"), None);
    assert_eq!(segment_seq("00000007.tmp"), None);
}

#[test]
fn what_has_not_been_sent_is_known_after_a_restart_and_a_cut_file_is_none() {
    let dir = TempDir::create();
    let store = Store::open(&dir.0, key(), "dev-a").unwrap();
    assert!(store.read_unsent().is_empty(), "no file yet");
    let unsent = BTreeMap::from([(ROOM.to_string(), vec!["m0001".to_string(), "m0002".to_string()])]);
    store.write_unsent(&unsent).unwrap();
    let again = Store::open(&dir.0, key(), "dev-a").unwrap();
    assert_eq!(again.read_unsent(), unsent);
    assert!(again.rooms().is_empty(), "the file is no conversation");
    std::fs::write(dir.0.join("chat").join("unsent.sealed"), b"cut").unwrap();
    assert!(again.read_unsent().is_empty());
}

#[test]
fn a_list_that_does_not_read_is_put_aside_whole() {
    let dir = TempDir::create();
    let file = dir.0.join("chat").join("spaces.sealed");
    Store::open(&dir.0, key(), "dev-a").unwrap().write_index(&Index::default()).unwrap();
    let kept = std::fs::read(&file).unwrap();
    let other = Store::open(&dir.0, SealKey::derive(b"another device", "azchat/store/test").unwrap(), "dev-b").unwrap();
    assert!(other.read_index().is_err());
    let aside = other.set_index_aside().unwrap();
    other.write_index(&Index::default()).unwrap();
    assert_eq!(std::fs::read(&aside).unwrap(), kept);
    assert_ne!(std::fs::read(&file).unwrap(), kept);
    assert_ne!(other.set_index_aside().unwrap(), aside, "the next one has a name of its own");
}
