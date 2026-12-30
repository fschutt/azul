//! The journal: what its lines say, what a restart rebuilds from them, and the rotation.

use azlin_client::Stored;
use azlin_cluster_map::open::Seen;
use azlin_content::pack::pack_name;
use azlin_regbase::DropId;

use crate::{
    journal::{At, Counts, Event, Journal, NotNoted, Now, PieceLine, Step},
    test_storage::{Storage, ALL},
    testdir::TestDir,
};

const M: &str = "ab12cd34";

fn ev(step: Step, email: &str) -> Event {
    Event::new(1000, M, step).email(email)
}

/// Piece number `n` of these tests.
fn piece(n: u8) -> PieceLine {
    PieceLine { drop: DropId::from_bytes([n; 16]), hash: pack_name(&[n]) }
}

fn name(n: u8) -> String {
    piece(n).drop.to_string()
}

/// The receipts for this piece were checked.
fn stored(PieceLine { drop, hash }: PieceLine) -> Stored {
    let storage = Storage::new(1);
    let place = &storage.dropped.place;
    let object = azlin_client::Named { name: place.object(drop), hash };
    Stored::from_paper(&storage.paper(drop, hash, &ALL), &place.anchors, &Seen::Never, place.space, &object).unwrap().0
}

fn held(n: u8) -> Stored {
    stored(piece(n))
}

/// The line that a message is sealed into these pieces.
fn sealing(email: &str, hash8: &str, pieces: &[u8]) -> Event {
    ev(Step::Sealing, email).hash(hash8).pieces(pieces.iter().map(|n| piece(*n)).collect())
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
    j.append(&sealing("e1", "deadbeef", &[1])).unwrap();
    assert_eq!(j.by_object(&name(1)), Some((M, "e1")));
    j.append(&ev(Step::Sealed, "e1")).unwrap();
    assert_eq!(j.counts(M).sealed, 1);
    assert_eq!(j.stored(2000, M, "e1", &held(1)), Ok(Now::TheMessage));
    let item = j.item(M, "e1").unwrap();
    assert_eq!(
        (item.step, item.verified_at, item.hash.as_str()),
        (Step::Verified, Some(2000), "deadbeef")
    );
    j.append(&Event::new(3000, M, Step::Deleted).email("e1"))
        .unwrap();
    let item = j.item(M, "e1").unwrap();
    assert_eq!(item.step, Step::Deleted);
    assert!(item.pieces.is_empty() && item.hash.is_empty());
    assert_eq!(
        j.by_object(&name(1)),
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
    j.append(&sealing("e1", "11111111", &[1])).unwrap();
    j.stored(5, M, "e1", &held(1)).unwrap();
    j.append(&ev(Step::Sealed, "e1")).unwrap();
    assert_eq!(
        j.item(M, "e1").unwrap().step,
        Step::Verified,
        "a late sealed line does not take back the read-back"
    );
    j.append(&ev(Step::Kept, "e1")).unwrap();
    for later in [Step::Seen, Step::Sealing, Step::Sealed, Step::Deleted] {
        j.append(&ev(later, "e1")).unwrap();
    }
    assert_eq!(j.stored(6, M, "e1", &held(1)), Err(NotNoted::OtherPiece));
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
        j.append(&sealing("e1", "aaaaaaaa", &[1])).unwrap();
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
    assert_eq!(j.by_object(&name(1)), Some((M, "e1")));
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
    let line = serde_json::to_string(&sealing("e1", "deadbeef", &[1])).unwrap();
    let pieces = format!(r#"[{{"o":"{}","v":"{}"}}]"#, name(1), piece(1).hash);
    assert_eq!(line, format!(r#"{{"t":1000,"m":"ab12cd34","e":"e1","h":"deadbeef","s":"sealing","p":{pieces}}}"#));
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
    for (email, at, n) in [("a", 900, 1), ("c", 800, 2)] {
        j.append(&sealing(email, "11111111", &[n])).unwrap();
        j.stored(at, M, email, &held(n)).unwrap();
    }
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
    j.append(&sealing("gone", "00000000", &[10])).unwrap();
    j.stored(50, M, "gone", &held(10)).unwrap();
    j.append(&ev(Step::Deleted, "gone")).unwrap();
    j.append(&sealing("kept", "11111111", &[1])).unwrap();
    j.stored(60, M, "kept", &held(1)).unwrap();
    j.append(&ev(Step::Kept, "kept")).unwrap();
    j.append(&sealing("wait", "22222222", &[2])).unwrap();
    j.stored(70, M, "wait", &held(2)).unwrap();
    j.append(&sealing("flight", "33333333", &[3])).unwrap();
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
    assert_eq!(j.by_object(&name(3)), Some((M, "flight")));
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
    j.append(&sealing("e1", "11111111", &[1])).unwrap();
    j.stored(50, M, "e1", &held(1)).unwrap();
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
        assert!(j.item(M, "e1").is_none() && j.by_object(&name(1)).is_none());
        assert_eq!(j.counts(M), Counts::default());
        let state = j.mailbox(M);
        assert_eq!((state.account.as_deref(), state.baseline_state, state.cursor), (Some("a2"), None, None));
        assert!(j.item("other", "e1").is_some(), "the other mailboxes keep theirs");
    }
    // the id is free for a message of the new account
    again.append(&ev(Step::Seen, "e1")).unwrap();
    assert_eq!(again.item(M, "e1").unwrap().step, Step::Seen);
}

/// Where the three pieces of `e1` are.
fn places(j: &Journal) -> Vec<At> {
    j.item(M, "e1").unwrap().pieces.iter().map(|piece| piece.at).collect()
}

/// The storage has a message when it has every piece of it, whatever the order, also after a rotation and a restart.
#[test]
fn a_message_in_pieces_is_verified_with_the_last_one() {
    let dir = TestDir::new("j-pieces");
    let mut j = Journal::open(dir.path()).unwrap();
    j.append(&ev(Step::Seen, "e1")).unwrap();
    j.append(&sealing("e1", "11111111", &[1, 2, 3])).unwrap();
    j.append(&ev(Step::Sealed, "e1")).unwrap();
    assert_eq!(j.stored(5, M, "e1", &held(3)), Ok(Now::OnePiece));
    assert_eq!(j.stored(6, M, "e1", &held(3)), Ok(Now::OnePiece), "the same one twice is one piece");
    assert_eq!(places(&j), [At::Spool, At::Spool, At::Storage]);
    assert!(j.rotate_if_over(0, 5000).unwrap());
    let mut j = Journal::open(dir.path()).unwrap();
    assert_eq!(places(&j), [At::Spool, At::Spool, At::Storage]);
    assert_eq!((j.item(M, "e1").unwrap().step, j.counts(M).sealed), (Step::Sealed, 1));
    assert_eq!(j.stored(7, M, "e1", &held(1)), Ok(Now::OnePiece));
    assert_eq!(j.item(M, "e1").unwrap().verified_at, None);
    assert_eq!(j.stored(8, M, "e1", &held(2)), Ok(Now::TheMessage));
    let item = j.item(M, "e1").unwrap();
    assert_eq!((item.step, item.verified_at), (Step::Verified, Some(8)));
}

/// The receipts must be for the bytes that this program made, under the name that it gave them.
#[test]
fn receipts_for_other_bytes_or_an_older_name_are_not_written_down() {
    let dir = TestDir::new("j-other");
    let mut j = Journal::open(dir.path()).unwrap();
    j.append(&sealing("e1", "11111111", &[1])).unwrap();
    let other_bytes = stored(PieceLine { hash: piece(2).hash, ..piece(1) });
    for wrong in [&other_bytes, &held(2)] {
        assert_eq!(j.stored(5, M, "e1", wrong), Err(NotNoted::OtherPiece));
    }
    assert_eq!(j.stored(5, M, "e2", &held(1)), Err(NotNoted::OtherPiece), "a message that the journal does not know");
    // sealed again: what the storage has of the first try is not this message
    j.append(&sealing("e1", "11111111", &[4])).unwrap();
    assert_eq!(j.stored(6, M, "e1", &held(1)), Err(NotNoted::OtherPiece));
    assert!(j.by_object(&name(1)).is_none());
    assert_eq!(places(&j), [At::Spool]);
}

#[test]
fn the_lines_that_need_receipts_cannot_be_written_without_them() {
    let dir = TestDir::new("j-refused");
    let mut j = Journal::open(dir.path()).unwrap();
    j.append(&sealing("e1", "11111111", &[1])).unwrap();
    for step in [Step::Stored, Step::Verified] {
        assert!(j.append(&ev(step, "e1")).is_err(), "{step:?}");
    }
    assert_eq!(j.item(M, "e1").unwrap().step, Step::Sealing);
    assert_eq!(Journal::open(dir.path()).unwrap().item(M, "e1").unwrap().step, Step::Sealing);
}
