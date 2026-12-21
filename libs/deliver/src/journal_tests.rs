//! The journal: what its lines say, what a restart rebuilds from them, and the rotation.

use crate::{
    journal::{Counts, Event, Journal, Step},
    testdir::TestDir,
};

const M: &str = "ab12cd34";

fn ev(step: Step, email: &str) -> Event {
    Event::new(1000, M, step).email(email)
}

#[test]
fn a_message_goes_forward_and_the_counts_follow() {
    let dir = TestDir::new("j-forward");
    let mut j = Journal::open(dir.path()).unwrap();
    j.append(&ev(Step::Seen, "e1")).unwrap();
    assert_eq!(
        j.counts(M),
        Counts {
            seen: 1,
            ..Counts::default()
        }
    );
    j.append(&ev(Step::Sealing, "e1").hash("deadbeef").object("n1"))
        .unwrap();
    assert_eq!(j.by_object("n1"), Some((M, "e1")));
    j.append(&ev(Step::Sealed, "e1")).unwrap();
    assert_eq!(j.counts(M).sealed, 1);
    j.append(&Event::new(2000, M, Step::Verified).email("e1"))
        .unwrap();
    let item = j.item(M, "e1").unwrap();
    assert_eq!(
        (item.step, item.verified_at, item.hash.as_str()),
        (Step::Verified, Some(2000), "deadbeef")
    );
    j.append(&Event::new(3000, M, Step::Deleted).email("e1"))
        .unwrap();
    let item = j.item(M, "e1").unwrap();
    assert_eq!(item.step, Step::Deleted);
    assert!(item.object.is_none() && item.hash.is_empty());
    assert_eq!(
        j.by_object("n1"),
        None,
        "the name is free of the message when it is at its end"
    );
    assert_eq!(
        j.counts(M),
        Counts {
            deleted: 1,
            ..Counts::default()
        }
    );
}

#[test]
fn an_end_is_never_undone_and_a_step_never_goes_back() {
    let dir = TestDir::new("j-end");
    let mut j = Journal::open(dir.path()).unwrap();
    j.append(&ev(Step::Seen, "e1")).unwrap();
    j.append(&ev(Step::Sealing, "e1").hash("11111111").object("n1"))
        .unwrap();
    j.append(&Event::new(5, M, Step::Verified).email("e1"))
        .unwrap();
    j.append(&ev(Step::Sealed, "e1")).unwrap();
    assert_eq!(
        j.item(M, "e1").unwrap().step,
        Step::Verified,
        "a late sealed line does not take back the read-back"
    );
    j.append(&ev(Step::Kept, "e1")).unwrap();
    for later in [Step::Seen, Step::Sealing, Step::Verified, Step::Deleted] {
        j.append(&ev(later, "e1")).unwrap();
    }
    assert_eq!(j.item(M, "e1").unwrap().step, Step::Kept);
}

#[test]
fn a_restart_rebuilds_the_same_index() {
    let dir = TestDir::new("j-restart");
    {
        let mut j = Journal::open(dir.path()).unwrap();
        j.append(&Event::new(10, M, Step::Baseline).value("s0"))
            .unwrap();
        j.append(&Event::new(11, M, Step::Cursor).value("s5"))
            .unwrap();
        j.append(&Event::new(12, M, Step::Bpos).value("mb-inbox").number(500))
            .unwrap();
        j.append(&ev(Step::Seen, "e1").old()).unwrap();
        j.append(&ev(Step::Sealing, "e1").hash("aaaaaaaa").object("n1"))
            .unwrap();
        j.append(&ev(Step::Seen, "e2")).unwrap();
        j.append(&ev(Step::Skipped, "e3").code("message-too-large"))
            .unwrap();
    }
    let j = Journal::open(dir.path()).unwrap();
    let state = j.mailbox(M);
    assert_eq!(
        (
            state.baseline_state.as_deref(),
            state.baseline_at,
            state.cursor.as_deref(),
            state.bpos.get("mb-inbox").copied(),
            state.bdone
        ),
        (Some("s0"), Some(10), Some("s5"), Some(500), false)
    );
    assert!(j.item(M, "e1").unwrap().backlog);
    assert!(!j.item(M, "e2").unwrap().backlog);
    assert_eq!(
        j.item(M, "e3").unwrap().code.as_deref(),
        Some("message-too-large")
    );
    assert_eq!(j.by_object("n1"), Some((M, "e1")));
    assert_eq!(
        j.counts(M),
        Counts {
            seen: 1,
            sealed: 1,
            skipped: 1,
            ..Counts::default()
        }
    );
    assert_eq!(j.damaged, 0);
}

#[test]
fn a_damaged_line_is_counted_and_the_rest_is_read() {
    let dir = TestDir::new("j-damaged");
    let good = serde_json::to_string(&ev(Step::Seen, "e1")).unwrap();
    let text = format!("{good}\n{{not json\n\n{}\n{good}\n", "x".repeat(9000));
    std::fs::write(dir.join("journal.jsonl"), text).unwrap();
    let j = Journal::open(dir.path()).unwrap();
    assert_eq!(j.damaged, 2);
    assert_eq!(j.counts(M).seen, 1);
}

#[test]
fn the_tail_is_the_last_lines_oldest_first() {
    let dir = TestDir::new("j-tail");
    let mut j = Journal::open(dir.path()).unwrap();
    for i in 0..10 {
        j.append(&ev(Step::Seen, &format!("e{i}"))).unwrap();
    }
    let tail = j.tail(3).unwrap();
    assert_eq!(tail.len(), 3);
    assert!(
        tail[0].contains("\"e\":\"e7\"") && tail[2].contains("\"e\":\"e9\""),
        "{tail:?}"
    );
    assert_eq!(j.tail(0).unwrap().len(), 0);
    assert_eq!(j.tail(100).unwrap().len(), 10);
}

#[test]
fn a_line_holds_no_subject_and_no_address() {
    let line =
        serde_json::to_string(&ev(Step::Sealing, "e1").hash("deadbeef").object("n1")).unwrap();
    assert_eq!(
        line,
        r#"{"t":1000,"m":"ab12cd34","e":"e1","h":"deadbeef","s":"sealing","o":"n1"}"#
    );
    let mailbox = serde_json::to_string(&Event::new(1, M, Step::Cursor).value("s9")).unwrap();
    assert_eq!(mailbox, r#"{"t":1,"m":"ab12cd34","s":"cursor","v":"s9"}"#);
}

#[test]
fn oldest_finds_the_first_verified_and_the_first_not_yet_verified() {
    let dir = TestDir::new("j-oldest");
    let mut j = Journal::open(dir.path()).unwrap();
    j.append(&Event::new(100, M, Step::Seen).email("a"))
        .unwrap();
    j.append(&Event::new(300, M, Step::Seen).email("b"))
        .unwrap();
    j.append(&Event::new(900, M, Step::Verified).email("a"))
        .unwrap();
    j.append(&Event::new(800, M, Step::Verified).email("c"))
        .unwrap();
    assert_eq!(j.oldest(M), (Some(800), Some(300)));
    assert_eq!(j.oldest("00000000"), (None, None));
}

#[test]
fn items_at_lists_the_messages_of_one_mailbox_only() {
    let dir = TestDir::new("j-items");
    let mut j = Journal::open(dir.path()).unwrap();
    for e in ["a", "b", "c"] {
        j.append(&ev(Step::Seen, e)).unwrap();
    }
    j.append(&Event::new(1, "ffffffff", Step::Seen).email("z"))
        .unwrap();
    j.append(&ev(Step::Kept, "b")).unwrap();
    let seen: Vec<String> = j
        .items_at(M, &[Step::Seen], 10)
        .into_iter()
        .map(|(e, _)| e)
        .collect();
    assert_eq!(seen, vec!["a".to_string(), "c".to_string()]);
    assert_eq!(j.items_at(M, &[Step::Seen], 1).len(), 1);
    assert_eq!(j.items_at("ffffffff", &[Step::Seen], 10).len(), 1);
}

#[test]
fn rotation_keeps_what_is_still_needed_and_drops_the_deleted() {
    let dir = TestDir::new("j-rotate");
    let mut j = Journal::open(dir.path()).unwrap();
    j.append(&Event::new(1, M, Step::Baseline).value("s0"))
        .unwrap();
    j.append(&Event::new(2, M, Step::Cursor).value("s9"))
        .unwrap();
    j.append(&Event::new(3, M, Step::Bpos).value("mb-junk").number(7))
        .unwrap();
    for e in ["gone", "kept", "wait", "flight", "new"] {
        j.append(&ev(Step::Seen, e)).unwrap();
    }
    j.append(&ev(Step::Sealing, "gone").hash("00000000").object("n0"))
        .unwrap();
    j.append(&Event::new(50, M, Step::Verified).email("gone"))
        .unwrap();
    j.append(&ev(Step::Deleted, "gone")).unwrap();
    j.append(&ev(Step::Sealing, "kept").hash("11111111").object("n1"))
        .unwrap();
    j.append(&Event::new(60, M, Step::Verified).email("kept"))
        .unwrap();
    j.append(&ev(Step::Kept, "kept")).unwrap();
    j.append(&ev(Step::Sealing, "wait").hash("22222222").object("n2"))
        .unwrap();
    j.append(&Event::new(70, M, Step::Verified).email("wait"))
        .unwrap();
    j.append(&ev(Step::Sealing, "flight").hash("33333333").object("n3"))
        .unwrap();
    j.append(&ev(Step::Sealed, "flight")).unwrap();
    let before = j.size();
    assert!(!j.rotate_if_over(before, 5000).unwrap(), "not over its cap");
    assert!(j.rotate_if_over(before - 1, 5000).unwrap());
    assert!(
        dir.join("journal-5000.jsonl").exists(),
        "the old file stays as the log"
    );
    assert!(j.size() < before);
    assert!(j.item(M, "gone").is_none());
    assert_eq!(j.item(M, "kept").unwrap().step, Step::Kept);
    let wait = j.item(M, "wait").unwrap();
    assert_eq!(
        (wait.step, wait.verified_at, wait.hash.as_str()),
        (Step::Verified, Some(70), "22222222")
    );
    assert_eq!(j.item(M, "flight").unwrap().step, Step::Sealed);
    assert_eq!(j.by_object("n3"), Some((M, "flight")));
    assert_eq!(j.item(M, "new").unwrap().step, Step::Seen);
    let state = j.mailbox(M);
    assert_eq!(
        (
            state.baseline_state.as_deref(),
            state.cursor.as_deref(),
            state.bpos.get("mb-junk").copied()
        ),
        (Some("s0"), Some("s9"), Some(7))
    );
    // The rotated journal is a journal: it can be opened again and says the same.
    let again = Journal::open(dir.path()).unwrap();
    assert_eq!(again.counts(M), j.counts(M));
    j.append(&ev(Step::Seen, "after")).unwrap();
}

#[cfg(unix)]
#[test]
fn the_journal_is_private_to_its_owner() {
    use std::os::unix::fs::PermissionsExt;
    let dir = TestDir::new("j-mode");
    let mut j = Journal::open(dir.path()).unwrap();
    j.append(&ev(Step::Seen, "e1")).unwrap();
    let mode = std::fs::metadata(dir.join("journal.jsonl"))
        .unwrap()
        .permissions()
        .mode()
        & 0o777;
    assert_eq!(mode, 0o600);
}

/// Another account of Stalwart: the messages of the old one are forgotten, also after a rotation and a
/// restart. The same account again, or the first line about it in an older journal, changes nothing.
#[test]
fn another_account_forgets_the_messages_and_the_same_one_does_not() {
    let dir = TestDir::new("j-account");
    let mut j = Journal::open(dir.path()).unwrap();
    let account = |id: &str| Event::new(5, M, Step::Account).value(id);
    // a journal from before the line existed
    j.append(&Event::new(1, M, Step::Baseline).value("s0")).unwrap();
    j.append(&ev(Step::Sealing, "e1").hash("11111111").object("n1")).unwrap();
    j.append(&Event::new(50, M, Step::Verified).email("e1")).unwrap();
    j.append(&Event::new(1, "other", Step::Seen).email("e1")).unwrap();
    j.append(&account("a1")).unwrap();
    j.append(&account("a1")).unwrap();
    assert_eq!(j.item(M, "e1").unwrap().step, Step::Verified);
    assert!(j.rotate_if_over(0, 5000).unwrap());
    assert_eq!(j.mailbox(M).account.as_deref(), Some("a1"), "the rotation keeps the account");
    assert_eq!(j.item(M, "e1").unwrap().step, Step::Verified);

    j.append(&account("a2")).unwrap();
    let mut again = Journal::open(dir.path()).unwrap();
    for j in [&j, &again] {
        assert!(j.item(M, "e1").is_none() && j.by_object("n1").is_none());
        assert_eq!(j.counts(M), Counts::default());
        let state = j.mailbox(M);
        assert_eq!((state.account.as_deref(), state.baseline_state, state.cursor), (Some("a2"), None, None));
        assert!(j.item("other", "e1").is_some(), "the other mailboxes keep theirs");
    }
    // the id is free for a message of the new account
    again.append(&ev(Step::Seen, "e1")).unwrap();
    assert_eq!(again.item(M, "e1").unwrap().step, Step::Seen);
}
