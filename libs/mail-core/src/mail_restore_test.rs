//! A mailbox out of the drive: which messages, with what time, folder and flags, and in what batches.

use azlin_drop::frame::{Frame, MAX_LINE_BYTES};
use azul_storage::{testing::TempDir, LocalDrive};

use super::*;
use crate::azlin::{box_marker_key, marker_key, message_key, object_name};

const ANNA: &str = "anna@example.org";
const BEN: &str = "ben+list@example.org";

fn put(drive: &dyn Drive, folder: &str, received: u64, bytes: &[u8], address: &str, flags: &[&str]) -> String {
    let name = object_name(bytes, received);
    let id = name.strip_suffix(".eml").unwrap().to_string();
    drive.put(&message_key(folder, &name), bytes).unwrap();
    drive.put(&box_marker_key(&id, address), &[]).unwrap();
    for flag in flags {
        drive.put(&marker_key(&id, flag), &[]).unwrap();
    }
    id
}

fn read_frames(mut bytes: &[u8]) -> Vec<(DropMeta, Vec<u8>)> {
    let mut out = Vec::new();
    while !bytes.is_empty() {
        let end = bytes.iter().position(|b| *b == b'\n').unwrap();
        assert!(end <= MAX_LINE_BYTES);
        let head: Frame = serde_json::from_slice(&bytes[..end]).unwrap();
        let len = usize::try_from(head.len).unwrap();
        out.push((head.meta, bytes[end + 1..end + 1 + len].to_vec()));
        bytes = &bytes[end + 1 + len..];
    }
    out
}

#[test]
fn a_mailbox_is_found_by_its_marker_with_the_folder_and_the_flags_of_now() {
    let tmp = TempDir::new("mail-restore-list");
    let drive = LocalDrive::without_manifest(tmp.path());
    put(&drive, "Inbox", 100, b"one", ANNA, &["seen"]);
    put(&drive, "Spam", 200, b"two", ANNA, &[]);
    put(&drive, "Projects/2026", 300, b"three", ANNA, &["flagged", "answered"]);
    put(&drive, "Trash", 400, b"thrown away", ANNA, &[]);
    put(&drive, "Inbox", 500, b"marked deleted", ANNA, &["deleted"]);
    put(&drive, "Inbox", 600, b"of ben", BEN, &[]);
    drive.put("mail/Inbox/by-hand.eml", b"no marker").unwrap();

    let found = list(&drive, "Anna@Example.org").unwrap();
    let metas: Vec<DropMeta> = found.iter().map(|k| k.meta.clone()).collect();
    let of = |received, folder, keywords: &[&str], place| {
        let keywords: Vec<String> = keywords.iter().map(|k| (*k).to_string()).collect();
        DropMeta::new(received, folder, &keywords).of("Anna@Example.org", place)
    };
    assert_eq!(
        metas,
        vec![
            of(100, Folder::Inbox, &["$seen"], None),
            of(200, Folder::Spam, &[], None),
            of(300, Folder::Inbox, &["$flagged", "$answered"], Some("Projects/2026")),
        ]
    );
    let counts = mailboxes(&drive).unwrap();
    assert_eq!(counts.get(ANNA), Some(&4), "the trash is not counted: {counts:?}");
    assert_eq!(counts.get(BEN), Some(&1));
}

/// One message that two people got is in the drive once, and comes back to both.
#[test]
fn a_message_of_two_mailboxes_belongs_to_both() {
    let tmp = TempDir::new("mail-restore-two");
    let drive = LocalDrive::without_manifest(tmp.path());
    let id = put(&drive, "Inbox", 100, b"to both", ANNA, &[]);
    drive.put(&box_marker_key(&id, BEN), &[]).unwrap();
    assert_eq!(list(&drive, ANNA).unwrap().len(), 1);
    assert_eq!(list(&drive, BEN).unwrap().len(), 1);
}

#[test]
fn the_batches_hold_every_message_once_and_none_is_longer_than_asked_but_a_single_one() {
    let tmp = TempDir::new("mail-restore-batches");
    let drive = LocalDrive::without_manifest(tmp.path());
    let big = vec![b'x'; 5000];
    put(&drive, "Inbox", 1, b"first", ANNA, &[]);
    put(&drive, "Inbox", 2, &big, ANNA, &[]);
    put(&drive, "Inbox", 3, b"third\r\n{\"len\":1}\n", ANNA, &[]);
    let gone = put(&drive, "Inbox", 4, b"gone", ANNA, &[]);
    let found = list(&drive, ANNA).unwrap();
    drive.delete(&message_key("Inbox", &format!("{gone}.eml"))).unwrap();
    let mut left = VecDeque::from(found);
    let (mut all, mut sizes, mut gone_count) = (Vec::new(), Vec::new(), 0);
    while let Some(batch) = next_batch(&drive, &mut left, 1000).unwrap() {
        sizes.push(batch.messages);
        gone_count += batch.gone;
        all.extend(read_frames(&batch.bytes));
    }
    assert_eq!(sizes, vec![1, 1, 1]);
    assert_eq!(gone_count, 1);
    let bytes: Vec<Vec<u8>> = all.into_iter().map(|(_, m)| m).collect();
    assert_eq!(bytes, vec![b"first".to_vec(), big, b"third\r\n{\"len\":1}\n".to_vec()]);
}

#[test]
fn a_marker_names_its_mailbox_and_an_older_azmail_sees_no_flag_in_it() {
    let key = box_marker_key("X", BEN);
    assert_eq!(parse_box_marker(&key), Some(("X", BEN.to_string())));
    assert_eq!(crate::azlin::parse_marker(&key), None);
    for other in ["mail/.state/X/seen", "mail/.state/X/box/", "mail/.state/X/box/a/b", "mail/.state/X/boxes/a", "mail/Inbox/X.eml"] {
        assert_eq!(parse_box_marker(other), None, "{other}");
    }
}
