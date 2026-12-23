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

/// The segments of `writer` in `ROOM` of a drive, the oldest first.
fn files_of(remote: &TempDir, writer: &str) -> Vec<std::path::PathBuf> {
    let mut files: Vec<_> = std::fs::read_dir(remote.0.join("chat").join(ROOM).join(writer)).unwrap().flatten().map(|e| e.path()).collect();
    files.sort();
    files
}

/// The records of `ROOM` that `backup` reads.
fn records(backup: &Backup<'_>) -> Vec<Record> {
    backup.restore().unwrap().rooms.into_iter().find(|(room, _)| room == ROOM).map(|(_, records)| records).unwrap_or_default()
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
    assert_eq!(backup.push_room(&store, ROOM, Already::Ours).unwrap(), Pushed { segments: 2, ..Pushed::default() });
    assert_eq!(backup.push_room(&store, ROOM, Already::Ours).unwrap(), Pushed { there: 2, ..Pushed::default() }, "a second push writes nothing");
    store.append(ROOM, &[rec(3, "three", "dev-a")]).unwrap();
    assert_eq!(backup.push_room(&store, ROOM, Already::Ours).unwrap(), Pushed { segments: 1, there: 2, unread: 0 });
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
    backup.push_room(&store, ROOM, Already::Ours).unwrap();
    backup.push_room(&store, OTHER, Already::Ours).unwrap();
    backup.push_index(&index).unwrap();
    assert!(!std::fs::read(&files_of(&remote, "dev-a")[0]).unwrap().windows(6).any(|w| w == b"secret"));
    // a new phone: another writer, another device key, the same history key
    let fresh = Backup::new(&drive, HISTORY, "dev-phone").unwrap();
    let found = fresh.restore().unwrap();
    assert_eq!(found.rooms.iter().map(|(room, _)| room.as_str()).collect::<Vec<_>>(), [ROOM, OTHER]);
    let texts: Vec<&str> = found.rooms[0].1.iter().map(|r| r.entry.text.as_str()).collect();
    assert_eq!(texts, vec!["the secret plan", "two"]);
    assert_eq!((&found.index, found.skipped, found.others), (&index, 0, 0));
    // without the key nothing opens, and the device is counted
    let found = Backup::new(&drive, b"another person", "dev-x").unwrap().restore().unwrap();
    assert!(found.index.spaces.is_empty() && found.rooms.iter().all(|(_, records)| records.is_empty()));
    assert_eq!((found.skipped, found.others), (0, 1));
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
        Backup::new(&drive, HISTORY, writer).unwrap().push_room(&store, ROOM, Already::Ours).unwrap();
    }
    let found = Backup::new(&drive, HISTORY, "dev-c").unwrap().restore().unwrap();
    assert_eq!((found.rooms[0].1.len(), found.skipped, found.others), (3, 0, 0));
}

#[test]
fn a_segment_copied_into_another_devices_folder_does_not_open() {
    let local = TempDir::create();
    let remote = TempDir::create();
    let drive = LocalDrive::new(&remote.0);
    let mut store = Store::open(&local.0, device_key(1), "dev-a").unwrap();
    store.append(ROOM, &[rec(1, "one", "dev-a")]).unwrap();
    Backup::new(&drive, HISTORY, "dev-a").unwrap().push_room(&store, ROOM, Already::Ours).unwrap();
    let from = &files_of(&remote, "dev-a")[0];
    let to = remote.0.join("chat").join(ROOM).join("dev-evil");
    std::fs::create_dir_all(&to).unwrap();
    std::fs::copy(from, to.join(from.file_name().unwrap())).unwrap();
    let found = Backup::new(&drive, HISTORY, "dev-c").unwrap().restore().unwrap();
    assert_eq!((found.rooms[0].1.len(), found.skipped, found.others), (1, 1, 0), "the copy is counted, the original reads");
}

#[test]
fn an_empty_drive_restores_nothing_and_a_bad_name_is_refused() {
    let remote = TempDir::create();
    let drive = LocalDrive::new(&remote.0);
    let backup = Backup::new(&drive, HISTORY, "dev-a").unwrap();
    assert_eq!(backup.restore().unwrap(), Found::default());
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
    assert_eq!(other.restore().unwrap().others, 0);
    assert_ne!(HistoryKey::generate().unwrap().text(), a.text(), "every key is new");
}

/// The key was lost and a new one made: the segments of before stood in the drive, "there already", and the new key opens none of them.
#[test]
fn under_a_new_key_everything_is_copied_again() {
    let local = TempDir::create();
    let remote = TempDir::create();
    let drive = LocalDrive::new(&remote.0);
    let mut store = Store::open(&local.0, device_key(1), "dev-a").unwrap();
    store.append(ROOM, &[rec(1, "one", "dev-a")]).unwrap();
    let push = |key: &[u8]| {
        let backup = Backup::new(&drive, key, "dev-a").unwrap();
        let already = backup.already().unwrap();
        let pushed = backup.push_room(&store, ROOM, already).unwrap();
        backup.push_index(&Index::default()).unwrap();
        (already, pushed.segments)
    };
    assert_eq!(push(HISTORY), (Already::Unproven, 1));
    assert_eq!(push(HISTORY), (Already::Ours, 0));
    assert_eq!(push(b"the new key"), (Already::Unproven, 1));
    assert_eq!(records(&Backup::new(&drive, b"the new key", "dev-b").unwrap()).len(), 1);
}

/// A team drive holds the backups of several people, each under a key of their own: theirs are no loss of this one.
#[test]
fn a_piece_that_was_cut_is_counted_and_another_persons_device_is_not_a_loss() {
    let remote = TempDir::create();
    let drive = LocalDrive::new(&remote.0);
    for (n, writer, key) in [(1u8, "dev-a", HISTORY), (2, "dev-ben", &b"the key of ben"[..])] {
        let local = TempDir::create();
        let mut store = Store::open(&local.0, device_key(n), writer).unwrap();
        store.append(ROOM, &[rec(1, "one", writer)]).unwrap();
        store.append(ROOM, &[rec(2, "two", writer)]).unwrap();
        Backup::new(&drive, key, writer).unwrap().push_room(&store, ROOM, Already::Unproven).unwrap();
    }
    std::fs::write(&files_of(&remote, "dev-a")[1], b"cut").unwrap();
    let found = Backup::new(&drive, HISTORY, "dev-c").unwrap().restore().unwrap();
    assert_eq!((found.rooms[0].1.len(), found.skipped, found.others), (1, 1, 1));
}

/// The data folder was lost and the keyring was not: the timer wrote an empty list of conversations over the only one there was.
#[test]
fn a_device_that_lost_its_list_does_not_take_the_one_in_the_drive_away() {
    let remote = TempDir::create();
    let drive = LocalDrive::new(&remote.0);
    let backup = Backup::new(&drive, HISTORY, "dev-a").unwrap();
    let mut before = Index::default();
    before.put(Space::new(ROOM, SpaceKind::Channel, "plans"));
    before.put(Space::new(OTHER, SpaceKind::Direct, "Ben"));
    before.block("dev-spam");
    backup.push_index(&before).unwrap();

    backup.push_index(&Index::default()).unwrap();
    assert_eq!(backup.restore().unwrap().index, before);

    // what the person let go here stays gone, and one they joined again is no longer let go
    let mut after = before.clone();
    after.remove(ROOM);
    after.unblock("dev-spam");
    backup.push_index(&after).unwrap();
    let found = backup.restore().unwrap();
    assert!(found.index.find(ROOM).is_none() && found.index.find(OTHER).is_some() && !found.index.is_blocked("dev-spam"));
    assert!(found.gone.contains(ROOM));
    after.put(Space::new(ROOM, SpaceKind::Channel, "plans"));
    assert!(!after.gone.contains(ROOM));
}

/// The list was written over by the first copy under a new key, and the paper with the old key turned up a week later.
#[test]
fn a_list_under_the_key_of_before_is_kept() {
    let remote = TempDir::create();
    let drive = LocalDrive::new(&remote.0);
    let old = Backup::new(&drive, HISTORY, "dev-a").unwrap();
    let mut before = Index::default();
    before.put(Space::new(ROOM, SpaceKind::Channel, "plans"));
    old.push_index(&before).unwrap();

    let new = Backup::new(&drive, b"another key", "dev-a").unwrap();
    let mut after = Index::default();
    after.put(Space::new(OTHER, SpaceKind::Channel, "news"));
    new.push_index(&after).unwrap();
    new.push_index(&after).unwrap();
    assert!(remote.0.join("chat/spaces/dev-a.before-1.sealed").is_file() && !remote.0.join("chat/spaces/dev-a.before-2.sealed").exists());
    let found = new.restore().unwrap();
    assert_eq!((found.index, found.skipped, found.others), (after, 0, 0), "it is no piece that was left out");
    assert!(old.restore().unwrap().index.find(ROOM).is_some());

    // the old key is used again, and the person leaves the conversation: the copy of before does not bring it back
    let mut left = before.clone();
    left.remove(ROOM);
    old.push_index(&left).unwrap();
    assert!(old.restore().unwrap().index.find(ROOM).is_none());
}

/// A device that lost its list brought back the conversations that the person had left.
#[test]
fn what_was_left_stays_left_when_the_list_is_lost() {
    let mut before = Index::default();
    before.put(Space::new(ROOM, SpaceKind::Channel, "plans"));
    before.put(Space::new(OTHER, SpaceKind::Channel, "news"));
    before.remove(ROOM);
    let mut after = Index::default();
    after.take_back(&before);
    assert!(after.find(OTHER).is_some() && after.gone.contains(ROOM));
    // who joined again since has it
    let mut joined = Index::default();
    joined.put(Space::new(ROOM, SpaceKind::Channel, "plans"));
    joined.take_back(&before);
    assert!(joined.find(ROOM).is_some() && !joined.gone.contains(ROOM));
}

/// The segments were counted from 1 in each folder: after leaving and joining again the new ones were "there already".
#[test]
fn a_conversation_that_was_left_and_joined_again_is_copied() {
    let local = TempDir::create();
    let remote = TempDir::create();
    let drive = LocalDrive::new(&remote.0);
    let backup = Backup::new(&drive, HISTORY, "dev-a").unwrap();
    let mut store = Store::open(&local.0, device_key(1), "dev-a").unwrap();
    store.append(ROOM, &[rec(1, "before", "dev-a")]).unwrap();
    assert_eq!(backup.push_room(&store, ROOM, Already::Ours).unwrap().segments, 1);
    store.forget(ROOM).unwrap();
    store.append(ROOM, &[rec(2, "after", "dev-a")]).unwrap();
    assert_eq!(backup.push_room(&store, ROOM, Already::Ours).unwrap(), Pushed { segments: 1, ..Pushed::default() });
    assert_eq!(records(&backup).len(), 2);
}

#[test]
fn a_piece_of_a_newer_version_is_no_other_key_and_no_damage() {
    let local = TempDir::create();
    let remote = TempDir::create();
    let drive = LocalDrive::new(&remote.0);
    let mut store = Store::open(&local.0, device_key(1), "dev-a").unwrap();
    store.append(ROOM, &[rec(1, "one", "dev-a")]).unwrap();
    let backup = Backup::new(&drive, HISTORY, "dev-a").unwrap();
    backup.push_room(&store, ROOM, Already::Unproven).unwrap();
    let file = &files_of(&remote, "dev-a")[0];
    let mut bytes = std::fs::read(file).unwrap();
    let mut header = azul_crypto::header::Header::from_bytes(&bytes).unwrap();
    header.fmt_ver = crate::seal::FORMAT + 1;
    let head = header.to_bytes();
    bytes[..head.len()].copy_from_slice(&head);
    std::fs::write(file, bytes).unwrap();
    let found = backup.restore().unwrap();
    assert_eq!((found.opened, found.newer, found.skipped, found.others), (0, 1, 0, 0));
}

/// One damaged segment on this device ended every copy under a new key, before the list of conversations was written.
#[test]
fn a_segment_that_does_not_read_here_does_not_stop_the_copy() {
    let local = TempDir::create();
    let remote = TempDir::create();
    let drive = LocalDrive::new(&remote.0);
    let mut store = Store::open(&local.0, device_key(1), "dev-a").unwrap();
    store.append(ROOM, &[rec(1, "one", "dev-a")]).unwrap();
    store.append(ROOM, &[rec(2, "two", "dev-a")]).unwrap();
    std::fs::write(&files_of(&local, "dev-a")[0], b"cut").unwrap();
    let backup = Backup::new(&drive, HISTORY, "dev-a").unwrap();
    assert_eq!(backup.push_room(&store, ROOM, Already::Unproven).unwrap(), Pushed { segments: 1, there: 0, unread: 1 });
}
