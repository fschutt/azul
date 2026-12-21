//! What the Restore Mail page says, and the Thread's part over an account's files.

use super::*;
use crate::testutil::{MailFolder, TempDir};

#[test]
fn the_page_says_what_came_back_and_what_did_not() {
    let _words = crate::l10n::in_english();
    let done = |back, there, missing| said("Inbox", Restored { back, there, missing });
    assert_eq!(done(1, 0, 0), "1 message is back in Inbox.");
    assert_eq!(done(3, 1, 0), "3 messages are back in Inbox. 1 was there already.");
    assert_eq!(done(0, 0, 2), "2 were never downloaded whole.");
    assert_eq!(done(0, 0, 0), "");
}

#[test]
fn the_thread_restores_and_lists_what_is_left() {
    let dir = TempDir::new("ui-held");
    let root = dir.folder();
    let account = crate::sample::sample_account();
    let mail = MailStore::new(account::mail_root(&root, &account));
    let held = "removed/inbox/20261221T100000Z";
    let line = r#"{"uid":1,"message_id":"m1@example.org","date":"2026-12-14T10:00:00Z","from":"ben@example.org","to":"ada@example.org","subject":"Plan","flags":[],"size":10,"path":"mail/inbox/2026/12/1.eml"}"#;
    mail.put(&format!("{held}/index.jsonl"), format!("{line}\n").as_bytes()).unwrap();
    mail.put(&format!("{held}/2026/12/1.eml"), b"Subject: Plan\r\n\r\nHi\r\n").unwrap();

    let mailbox = Mailbox::of(&root, &[account.clone()], &account.id).unwrap();
    let listed = work(&mailbox, None, 1_797_847_200);
    assert!(listed.restored.is_none());
    let pull = listed.pulls.unwrap().remove(0);
    let wanted = Wanted { folder: pull.folder, stamp: pull.stamp, only: None };
    let after = work(&mailbox, Some(&wanted), 1_797_847_200);
    assert_eq!(after.restored, Some((String::from("inbox"), Ok(Restored { back: 1, there: 0, missing: 0 }))));
    assert_eq!(after.pulls, Ok(Vec::new()));
    assert_eq!(crate::read_index(&mail, "inbox").len(), 1);
}

#[test]
fn what_was_deleted_from_the_outbox_of_local_folders_is_listed_too() {
    let dir = TempDir::new("ui-held-local");
    let root = dir.folder();
    assert!(Mailbox::of(&root, &[], "nobody").is_none());
    let mailbox = Mailbox::of(&root, &[], account::LOCAL_ID).unwrap();
    let entry = r#"{"format":"azmail.outbox","version":1,"id":"a1","message_id":"m@x","from":"ada@example.org",
        "subject":"Plan","created":1,"attempts":1,"last_attempt":1,"next_attempt":1,"state":"failed",
        "recipients":[{"address":"ben@example.net","state":"failed"}]}"#;
    let own = MailStore::new(mailbox.own.clone());
    own.put("outbox/a1.json", entry.as_bytes()).unwrap();
    own.put("outbox/a1.eml", b"Subject: Plan\r\n\r\nHi\r\n").unwrap();
    // The Outbox's lock is the process's, and a delete never waits for it: another test may hold it now.
    let started = std::time::Instant::now();
    while let Err(e) = crate::send::remove_failed_entry(&root, account::LOCAL_ID, "a1", 1_797_847_200) {
        assert_eq!(e.kind(), std::io::ErrorKind::WouldBlock, "{e}");
        assert!(started.elapsed() < std::time::Duration::from_secs(60), "the lock is never free");
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert!(crate::send::outbox_entries(&root, account::LOCAL_ID).is_empty());

    let pull = work(&mailbox, None, 1_797_847_200).pulls.unwrap().remove(0);
    let wanted = Wanted { folder: pull.folder, stamp: pull.stamp, only: None };
    work(&mailbox, Some(&wanted), 1_797_847_200).restored.unwrap().1.unwrap();
    assert_eq!(crate::send::outbox_entries(&root, account::LOCAL_ID).len(), 1);
}
