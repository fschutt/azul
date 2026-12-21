//! Held mail comes back once, whole pulls and single messages, and nothing is lost on the way.

use super::*;
use crate::{
    sync::{read_index, FolderReport},
    testutil::{MailFolder, TempDir},
};

/// 2026-12-21T10:00:00Z
const NOW: i64 = 1_797_847_200;

struct Fixture {
    _dir: TempDir,
    place: Place,
}

fn fixture(name: &str) -> Fixture {
    let dir = TempDir::new(name);
    let place = Place {
        mail: MailStore::new(dir.folder()),
        account: MailStore::new(dir.folder().child("account")),
    };
    Fixture { _dir: dir, place }
}

fn bytes(n: u32) -> Vec<u8> {
    format!("Message-ID: <m{n}@example.org>\r\nFrom: ben@example.org\r\nSubject: Mail {n}\r\nDate: Mon, 14 Dec 2026 10:00:00 +0000\r\n\r\nText {n}\r\n").into_bytes()
}

/// `count` messages in the Inbox, which a pull then takes out.
fn removed(place: &Place, count: u32) {
    let store = &place.mail;
    for n in 1..=count {
        send::file_message(store.folder(), "inbox", &bytes(n), &[String::from("\\Seen")], NOW).unwrap();
    }
    let mut index = read_index(store, "inbox").unwrap();
    let leaving: Vec<IndexEntry> = index.values().cloned().collect();
    let at = store::Clocks::new(None, None).hold_time(NOW).unwrap();
    azlin_sync::hold(store, "inbox", &leaving, at, &mut index, &mut FolderReport::default()).unwrap();
    assert!(index.is_empty());
    store.put(&store::index_key("inbox"), b"").unwrap();
}

fn subjects(place: &Place) -> Vec<String> {
    read_index(&place.mail, "inbox").unwrap().into_values().map(|entry| entry.subject).collect()
}

fn held_keys(place: &Place) -> Vec<String> {
    place.mail.keys(store::REMOVED_PREFIX)
}

#[test]
fn a_whole_pull_goes_back_and_a_second_press_does_nothing() {
    let f = fixture("held-all");
    removed(&f.place, 3);
    let pulls = list(&f.place).unwrap();
    assert_eq!(pulls.len(), 1);
    assert_eq!((pulls[0].folder.as_str(), pulls[0].at, pulls[0].count), ("inbox", NOW, 3));
    assert_eq!(pulls[0].mails[0].from, "ben@example.org");

    let stamp = pulls[0].stamp.clone();
    let done = restore(&f.place, "inbox", &stamp, None, NOW).unwrap();
    assert_eq!(done, Restored { back: 3, ..Restored::default() });
    assert_eq!(subjects(&f.place), ["Mail 1", "Mail 2", "Mail 3"]);
    for entry in read_index(&f.place.mail, "inbox").unwrap().values() {
        assert!(f.place.mail.get(&entry.path).unwrap().starts_with(b"Message-ID"), "{entry:?}");
        assert!(entry.remote.is_empty(), "the next Send/Receive puts it into the drive");
        assert_eq!(entry.flags, ["\\Seen"], "read as it was");
    }
    assert!(held_keys(&f.place).is_empty(), "{:?}", held_keys(&f.place));
    assert!(list(&f.place).unwrap().is_empty());
    assert_eq!(restore(&f.place, "inbox", &stamp, None, NOW).unwrap(), Restored::default());
    assert_eq!(subjects(&f.place).len(), 3);
}

#[test]
fn one_message_goes_back_and_the_others_stay_held() {
    let f = fixture("held-one");
    removed(&f.place, 3);
    let pull = list(&f.place).unwrap().remove(0);
    let file = pull.mails[1].file.clone();
    for _ in 0..2 {
        restore(&f.place, "inbox", &pull.stamp, Some(&file), NOW).unwrap();
        assert_eq!(subjects(&f.place), ["Mail 2"]);
    }
    let left = list(&f.place).unwrap().remove(0);
    assert_eq!(left.mails.iter().map(|m| m.subject.as_str()).collect::<Vec<_>>(), ["Mail 1", "Mail 3"]);
}

#[test]
fn a_stop_before_the_record_was_written_leaves_no_second_copy() {
    let f = fixture("held-stop");
    removed(&f.place, 2);
    let pull = list(&f.place).unwrap().remove(0);
    // What a stop right after the folder's index was written leaves: the message in both places.
    send::file_message(f.place.mail.folder(), "inbox", &bytes(1), &[], NOW).unwrap();
    let done = restore(&f.place, "inbox", &pull.stamp, None, NOW).unwrap();
    assert_eq!(done, Restored { back: 1, there: 1, missing: 0 });
    assert_eq!(subjects(&f.place).len(), 2);
    assert!(held_keys(&f.place).is_empty());
}

/// RED before: an equal Message-ID was taken for the same mail and the held file, the only copy, was deleted.
#[test]
fn another_mail_with_the_same_message_id_is_no_reason_to_drop_a_held_one() {
    let f = fixture("held-same-id");
    removed(&f.place, 1);
    let list_copy = [b"X-List: garden\r\n".to_vec(), bytes(1)].concat();
    send::file_message(f.place.mail.folder(), "inbox", &list_copy, &[], NOW).unwrap();
    let pull = list(&f.place).unwrap().remove(0);
    let done = restore(&f.place, "inbox", &pull.stamp, None, NOW).unwrap();
    assert_eq!(done, Restored { back: 1, there: 0, missing: 0 });
    let index = read_index(&f.place.mail, "inbox").unwrap();
    let files: Vec<Vec<u8>> = index.values().map(|entry| f.place.mail.get(&entry.path).unwrap()).collect();
    assert_eq!(files.len(), 2);
    assert!(files.contains(&bytes(1)) && files.contains(&list_copy));
}

#[test]
fn a_message_that_was_never_downloaded_whole_stays_listed() {
    let f = fixture("held-missing");
    removed(&f.place, 2);
    let pull = list(&f.place).unwrap().remove(0);
    let file = format!("{}/{}", store::removed_prefix("inbox", &pull.stamp), pull.mails[0].file);
    f.place.mail.delete(&file).unwrap();
    let done = restore(&f.place, "inbox", &pull.stamp, None, NOW).unwrap();
    assert_eq!(done, Restored { back: 1, there: 0, missing: 1 });
    assert_eq!(list(&f.place).unwrap()[0].count, 1);
}

#[test]
fn a_mail_deleted_from_the_outbox_comes_back_as_not_sent() {
    let f = fixture("held-outbox");
    let stamp = "20261221T100000Z";
    let held = store::removed_prefix(OUTBOX_DIR, stamp);
    let entry = r#"{"format":"azmail.outbox","version":1,"id":"a1","message_id":"m@x","from":"ada@example.org",
        "subject":"Plan","created":1,"attempts":1,"last_attempt":1,"next_attempt":1,"state":"failed",
        "recipients":[{"address":"ben@example.net","state":"failed"}]}"#;
    f.place.mail.put(&format!("{held}/a1.json"), entry.as_bytes()).unwrap();
    f.place.mail.put(&format!("{held}/a1.eml"), &bytes(1)).unwrap();
    let pull = list(&f.place).unwrap().remove(0);
    assert_eq!((pull.folder.as_str(), pull.mails[0].subject.as_str()), ("outbox", "Plan"));
    let done = restore(&f.place, OUTBOX_DIR, stamp, None, NOW).unwrap();
    assert_eq!(done.back, 1);
    assert_eq!(f.place.account.get("outbox/a1.json").unwrap(), entry.as_bytes(), "still failed: nothing is sent by itself");
    assert_eq!(f.place.account.get("outbox/a1.eml").unwrap(), bytes(1));
    assert!(held_keys(&f.place).is_empty());
}

#[test]
fn a_name_that_is_no_pull_is_refused_and_other_files_are_not_listed() {
    let f = fixture("held-names");
    f.place.mail.put("removed/inbox/notes/readme.txt", b"mine").unwrap();
    f.place.mail.put("removed/stray.txt", b"mine").unwrap();
    assert!(list(&f.place).unwrap().is_empty());
    for (folder, stamp) in [("../inbox", "20261221T100000Z"), ("inbox", "notes"), ("", "20261221T100000Z")] {
        assert!(restore(&f.place, folder, stamp, None, NOW).is_err(), "{folder}/{stamp}");
    }
}
