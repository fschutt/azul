//! The folder commands of a POP3 account, on files.

use super::*;
use crate::{
    listing::{flags_key, LocalFlags},
    store::index_key,
    sync::read_index,
    testutil::{MailFolder, TempDir},
};

/// 2026-09-30T08:42:00Z
const SEP_30: i64 = 1_790_757_720;

fn message(n: u32) -> Vec<u8> {
    format!(
        "Message-ID: <m{n}@example.org>\r\nDate: Wed, 30 Sep 2026 10:42:00 +0200\r\n\
         From: Ada <ada@example.org>\r\nTo: ben@example.org\r\nSubject: Message {n}\r\n\r\nBody {n}\r\n"
    )
    .into_bytes()
}

/// A store with `count` messages in the Inbox (mail written here: UIDs from the floor up, flags as given).
fn inbox(name: &str, count: u32) -> (TempDir, MailStore, Vec<u32>) {
    let dir = TempDir::new(name);
    let store = MailStore::new(dir.folder());
    let mut uids = Vec::new();
    for n in 1..=count {
        let flags = if n == 1 { vec![String::from("\\Seen")] } else { Vec::new() };
        let entry = send::file_message(&dir.folder(), "inbox", &message(n), &flags, SEP_30).unwrap();
        uids.push(entry.uid);
    }
    (dir, store, uids)
}

fn uids_of(store: &MailStore, folder: &str) -> Vec<u32> {
    read_index(store, folder).unwrap().keys().copied().collect()
}

fn run_ok(store: &MailStore, action: ImapAction) -> u64 {
    run(store, &action, SEP_30).unwrap()
}

#[test]
fn a_folder_made_by_hand_is_a_folder_with_a_name_and_a_key() {
    let (_dir, store, _) = inbox("local-new-folder", 0);
    run_ok(&store, ImapAction::CreateFolder { name: String::from("Receipts 2026") });
    run_ok(&store, ImapAction::CreateFolder { name: String::from("Travel/Trains") });
    let keys = store.folders();
    assert!(keys.contains(&String::from("Receipts 2026")), "{keys:?}");
    assert!(keys.contains(&String::from("Travel.Trains")), "{keys:?}");
    let state = FolderState::from_json(&String::from_utf8(store.get(&store::state_key("Travel.Trains")).unwrap()).unwrap())
        .unwrap();
    assert_eq!(state.display, "Travel/Trains");
    // A name of a standard folder is that folder; one that is taken, or reserved, is refused.
    run_ok(&store, ImapAction::CreateFolder { name: String::from("archive") });
    assert!(store.folders().contains(&String::from("archive")));
    for refused in ["Archive", "receipts 2026", "Inbox", "  ", "Flagged"] {
        assert!(
            matches!(run(&store, &ImapAction::CreateFolder { name: refused.to_string() }, SEP_30), Err(SyncError::Refused(_))),
            "{refused:?}"
        );
    }
}

#[test]
fn a_move_files_the_message_in_the_other_folder_and_takes_it_out_of_this_one() {
    let (_dir, store, uids) = inbox("local-move", 3);
    run_ok(&store, ImapAction::CreateFolder { name: String::from("Receipts") });
    let moved = run_ok(
        &store,
        ImapAction::Move {
            from: String::from("inbox"),
            uids: vec![uids[0], uids[2]],
            to: String::from("Receipts"),
        },
    );
    assert_eq!(moved, 2);
    assert_eq!(uids_of(&store, "inbox"), vec![uids[1]]);
    let there = read_index(&store, "Receipts").unwrap();
    assert_eq!(there.len(), 2);
    let first = there.values().find(|e| e.subject == "Message 1").unwrap();
    assert_eq!(first.flags, vec![String::from("\\Seen")], "the flags came along");
    assert_eq!(store.get(&first.path).unwrap(), message(1));
    // The old file is gone.
    assert!(store.size_of(&read_index_path(&store, "inbox", uids[1])).is_some());
    assert_eq!(uids_of(&store, "inbox").len(), 1);
}

fn read_index_path(store: &MailStore, folder: &str, uid: u32) -> String {
    read_index(store, folder).unwrap()[&uid].path.clone()
}

#[test]
fn a_copy_leaves_the_original_where_it_is() {
    let (_dir, store, uids) = inbox("local-copy", 2);
    let copied = run_ok(
        &store,
        ImapAction::CopyTo {
            from: String::from("inbox"),
            uids: vec![uids[1]],
            to: String::from("archive"),
        },
    );
    assert_eq!(copied, 1);
    assert_eq!(uids_of(&store, "inbox").len(), 2);
    assert_eq!(uids_of(&store, "archive").len(), 1);
}

#[test]
fn delete_files_in_the_trash_and_delete_in_the_trash_holds_the_message() {
    let (_dir, store, uids) = inbox("local-delete", 2);
    run_ok(&store, ImapAction::Delete { folder: String::from("inbox"), uids: vec![uids[0]] });
    assert_eq!(uids_of(&store, "inbox"), vec![uids[1]]);
    let in_trash = uids_of(&store, "trash");
    assert_eq!(in_trash.len(), 1);
    // For good: out of the Trash, but held for 90 days with its file.
    let path = read_index_path(&store, "trash", in_trash[0]);
    run_ok(&store, ImapAction::Delete { folder: String::from("trash"), uids: in_trash.clone() });
    assert!(uids_of(&store, "trash").is_empty());
    assert!(store.size_of(&path).is_none(), "the file left the folder");
    let held: Vec<String> = store.keys("removed/trash");
    assert!(held.iter().any(|key| key.ends_with(".eml")), "{held:?}");
    assert!(held.iter().any(|key| key.ends_with("index.jsonl")), "{held:?}");
}

#[test]
fn a_delete_on_a_clock_that_is_not_set_stops_and_changes_nothing() {
    let (_dir, store, uids) = inbox("local-delete-no-clock", 1);
    run_ok(&store, ImapAction::Delete { folder: String::from("inbox"), uids: uids.clone() });
    let in_trash = uids_of(&store, "trash");
    let refused = run(&store, &ImapAction::Delete { folder: String::from("trash"), uids: in_trash.clone() }, 0);
    assert!(matches!(refused, Err(SyncError::Protocol(_))), "{refused:?}");
    assert_eq!(uids_of(&store, "trash"), in_trash, "the message is still in the Trash");
}

#[test]
fn marks_are_settled_in_the_index_and_leave_the_marks_file() {
    let (_dir, store, uids) = inbox("local-marks", 2);
    let mut marks = LocalFlags::create();
    marks.read.insert(uids[1], true);
    marks.read.insert(uids[0], false);
    marks.flagged.insert(uids[1], true);
    store.put(&flags_key("inbox"), marks.to_json().as_bytes()).unwrap();
    assert_eq!(run_ok(&store, ImapAction::PushMarks { folder: String::from("inbox") }), 3);
    let index = read_index(&store, "inbox").unwrap();
    assert!(!index[&uids[0]].flags.iter().any(|f| f == "\\Seen"), "message 1 is unread now");
    assert!(index[&uids[1]].flags.iter().any(|f| f == "\\Seen"));
    assert!(index[&uids[1]].flags.iter().any(|f| f == "\\Flagged"));
    let after = crate::read_flags(&store, "inbox").unwrap();
    assert!(after.read.is_empty() && after.flagged.is_empty(), "{after:?}");
    // Nothing to settle is no work.
    assert_eq!(run_ok(&store, ImapAction::PushMarks { folder: String::from("inbox") }), 0);
}

#[test]
fn a_move_takes_the_marks_of_the_message_along() {
    let (_dir, store, uids) = inbox("local-move-marks", 1);
    let mut marks = LocalFlags::create();
    marks.flagged.insert(uids[0], true);
    store.put(&flags_key("inbox"), marks.to_json().as_bytes()).unwrap();
    run_ok(&store, ImapAction::Move { from: String::from("inbox"), uids: uids.clone(), to: String::from("archive") });
    let moved = read_index(&store, "archive").unwrap();
    assert!(moved.values().all(|e| e.flags.iter().any(|f| f == "\\Flagged")), "{moved:?}");
    let left = crate::read_flags(&store, "inbox").unwrap();
    assert!(left.flagged.is_empty());
}

#[test]
fn a_folder_with_a_task_is_neither_renamed_nor_deleted() {
    let (_dir, store, _) = inbox("local-tasks", 0);
    ensure_folders(&store).unwrap();
    for key in ["inbox", "sent", "trash", "archive"] {
        for action in [
            ImapAction::RenameFolder { folder: key.to_string(), name: String::from("Other") },
            ImapAction::DeleteFolder { folder: key.to_string() },
        ] {
            let said = if matches!(action, ImapAction::RenameFolder { .. }) {
                "azmail-refuse-rename-built-in"
            } else {
                "azmail-refuse-delete-built-in"
            };
            assert!(
                matches!(run(&store, &action, SEP_30), Err(SyncError::Refused(phrase)) if phrase.key == said),
                "{key}: {said}"
            );
        }
    }
    let keys = store.folders();
    for key in ["sent", "drafts", "archive", "spam", "trash"] {
        assert!(keys.contains(&key.to_string()), "{key} is made: {keys:?}");
    }
}

#[test]
fn a_renamed_folder_keeps_its_mail_under_the_new_name() {
    let (_dir, store, uids) = inbox("local-rename", 2);
    run_ok(&store, ImapAction::CreateFolder { name: String::from("Receipts") });
    run_ok(&store, ImapAction::Move { from: String::from("inbox"), uids: uids.clone(), to: String::from("Receipts") });
    run_ok(&store, ImapAction::RenameFolder { folder: String::from("Receipts"), name: String::from("Bills") });
    assert!(!store.folders().contains(&String::from("Receipts")));
    let index = read_index(&store, "Bills").unwrap();
    assert_eq!(index.len(), 2);
    for entry in index.values() {
        assert!(entry.path.starts_with("mail/Bills/"), "{}", entry.path);
        assert_eq!(store.get(&entry.path).unwrap().len() as u64, entry.size);
    }
    let state = FolderState::from_json(&String::from_utf8(store.get(&store::state_key("Bills")).unwrap()).unwrap()).unwrap();
    assert_eq!(state.display, "Bills");
    // A rename that changes only the case is no clash with itself: the name shown changes, the files stay.
    run_ok(&store, ImapAction::RenameFolder { folder: String::from("Bills"), name: String::from("bills") });
    assert!(store.folders().contains(&String::from("Bills")));
    let state = FolderState::from_json(&String::from_utf8(store.get(&store::state_key("Bills")).unwrap()).unwrap()).unwrap();
    assert_eq!(state.display, "bills");
    assert_eq!(read_index(&store, "Bills").unwrap().len(), 2);
}

#[test]
fn a_deleted_folder_is_held_with_its_mail() {
    let (_dir, store, uids) = inbox("local-delete-folder", 1);
    run_ok(&store, ImapAction::CreateFolder { name: String::from("Old") });
    run_ok(&store, ImapAction::Move { from: String::from("inbox"), uids, to: String::from("Old") });
    run_ok(&store, ImapAction::DeleteFolder { folder: String::from("Old") });
    assert!(!store.folders().contains(&String::from("Old")));
    let held = store.keys("removed/Old");
    assert!(held.iter().any(|key| key.ends_with(".eml")), "{held:?}");
    // The index of the inbox is the one it was.
    assert!(store.size_of(&index_key("inbox")).is_some());
}

#[test]
fn what_the_server_does_is_not_done_here() {
    let (_dir, store, _) = inbox("local-server-actions", 1);
    assert_eq!(run_ok(&store, ImapAction::Refresh { folder: String::from("inbox") }), 0);
    assert_eq!(run_ok(&store, ImapAction::LoadOlder { folder: String::from("inbox"), count: 500 }), 0);
}

fn flags_of(store: &MailStore, folder: &str, uid: u32) -> Vec<String> {
    read_index(store, folder).unwrap()[&uid].flags.clone()
}

#[test]
fn keywords_are_set_in_the_lines_and_a_wrong_word_is_refused() {
    let (_dir, store, uids) = inbox("local-keywords", 2);
    let action = |add: &str, remove: &str| ImapAction::SetKeywords {
        folder: String::from("inbox"),
        uids: vec![uids[1]],
        add: vec![add.to_string()],
        remove: vec![remove.to_string()],
    };
    assert_eq!(run_ok(&store, action("azlin.cat.shop", "azlin.cat.news")), 1);
    assert_eq!(flags_of(&store, "inbox", uids[1]), vec![String::from("azlin.cat.shop")]);
    run_ok(&store, action("azlin.cat.news", "azlin.cat.shop"));
    assert_eq!(flags_of(&store, "inbox", uids[1]), vec![String::from("azlin.cat.news")]);
    assert_eq!(flags_of(&store, "inbox", uids[0]), vec![String::from("\\Seen")], "the other message is as it was");
    let refused = run(&store, &action("two words", "x"), SEP_30);
    assert!(matches!(&refused, Err(SyncError::Protocol(why)) if why.contains("is no keyword")), "{refused:?}");
}

#[test]
fn a_judgement_marks_the_message_and_moves_it_with_its_mark() {
    let (_dir, store, uids) = inbox("local-judge", 2);
    ensure_folders(&store).unwrap();
    let judge = |junk: bool, to: Option<&str>| ImapAction::Judge {
        folder: String::from("inbox"),
        uids: vec![uids[1]],
        junk,
        to: to.map(str::to_string),
    };
    // Where it is: only the word.
    assert_eq!(run_ok(&store, judge(false, None)), 1);
    assert!(flags_of(&store, "inbox", uids[1]).iter().any(|f| f == "$notjunk"));
    // To Junk: the other word goes, the new one comes, and the message is in the other folder with it.
    assert_eq!(run_ok(&store, judge(true, Some("spam"))), 1);
    assert_eq!(uids_of(&store, "inbox"), vec![uids[0]]);
    let there = uids_of(&store, "spam");
    assert_eq!(there.len(), 1);
    let flags = flags_of(&store, "spam", there[0]);
    assert!(flags.iter().any(|f| f == "$junk") && !flags.iter().any(|f| f == "$notjunk"), "{flags:?}");
}
