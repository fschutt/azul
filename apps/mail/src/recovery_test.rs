//! What is being written survives a crash, and a message that is done never comes back.

use super::*;
use crate::testutil::{MailFolder, TempDir};

fn draft(text: &str) -> Vec<u8> {
    format!("From: ada@example.org\r\nSubject: {text}\r\nX-AzMail-Draft: 1\r\n\r\n{text}\r\n").into_bytes()
}

fn drafts(store_root: &DriveFolder) -> Vec<String> {
    crate::read_index(&MailStore::new(store_root.clone()), compose::DRAFTS_FOLDER)
        .into_iter()
        .map(|entry| entry.subject)
        .collect()
}

#[test]
fn a_message_a_crash_left_is_in_drafts_at_the_next_start_and_only_once() {
    let dir = TempDir::new("recovery-restore");
    let root = dir.folder();
    let store_root = account::account_dir(&root, account::LOCAL_ID);
    let copy = Recovery::create(&root, account::LOCAL_ID, "run-1", 1);
    copy.write(&draft("first words")).unwrap();
    copy.write(&draft("more words")).unwrap();
    assert!(drafts(&store_root).is_empty(), "no draft while the window is open");
    assert_eq!(restore(&root, account::LOCAL_ID, &store_root, 1_790_757_720), 1);
    assert_eq!(drafts(&store_root), vec![String::from("more words")], "the last copy");
    assert_eq!(restore(&root, account::LOCAL_ID, &store_root, 1_790_757_720), 0);
    assert_eq!(drafts(&store_root).len(), 1);
}

#[test]
fn a_message_that_was_sent_or_discarded_never_comes_back() {
    let dir = TempDir::new("recovery-finished");
    let root = dir.folder();
    let store_root = account::account_dir(&root, account::LOCAL_ID);
    let copy = Recovery::create(&root, account::LOCAL_ID, "run-1", 1);
    let on_a_thread = copy.clone();
    copy.write(&draft("sent already")).unwrap();
    copy.finish();
    on_a_thread.write(&draft("sent already")).unwrap();
    assert_eq!(restore(&root, account::LOCAL_ID, &store_root, 1_790_757_720), 0);
    assert!(drafts(&store_root).is_empty());
}

#[test]
fn a_saved_message_that_is_written_on_has_a_copy_again() {
    let dir = TempDir::new("recovery-cleared");
    let root = dir.folder();
    let store_root = account::account_dir(&root, account::LOCAL_ID);
    let copy = Recovery::create(&root, account::LOCAL_ID, "run-1", 1);
    copy.clear();
    copy.write(&draft("after the save")).unwrap();
    assert_eq!(restore(&root, account::LOCAL_ID, &store_root, 1_790_757_720), 1);
}

#[test]
fn a_window_looks_every_few_seconds() {
    let start = Instant::now();
    assert!(!due(start, start));
    assert!(!due(start, start + Duration::from_secs(9)));
    assert!(due(start, start + RECOVERY_EVERY));
}

#[test]
fn the_copy_of_an_azmail_that_still_runs_is_left_alone() {
    let dir = TempDir::new("recovery-running");
    let root = dir.folder();
    let store_root = account::account_dir(&root, account::LOCAL_ID);
    let running = claim(&root, "run-1");
    assert!(running.is_some());
    let copy = Recovery::create(&root, account::LOCAL_ID, "run-1", 1);
    copy.write(b"Subject: Plan\r\n\r\nHi\r\n").unwrap();
    assert_eq!(restore(&root, account::LOCAL_ID, &store_root, 1_790_757_720), 0, "its window is open");
    // It crashed: the system let go of the lock.
    drop(running);
    assert_eq!(restore(&root, account::LOCAL_ID, &store_root, 1_790_757_720), 1);
    assert_eq!(restore(&root, account::LOCAL_ID, &store_root, 1_790_757_720), 0);
}
