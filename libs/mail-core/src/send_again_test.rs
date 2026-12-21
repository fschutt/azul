//! A mail that did not reach everyone: Send Again reaches the ones who did not get it and nobody
//! else, also after a restart. "A restart" is what the code gives by itself: every call reads the
//! Outbox from the disk and nothing is kept in memory between two calls.

use super::{
    tests::{mail, Fake, ACCOUNT, OCT_1},
    *,
};
use crate::testutil::{spawn_smtp_sink, MailFolder, SinkScript, SinkSession, TempDir};

const BEN: &str = "ben@example.net";
const CY: &str = "cy@example.com";
const DAN: &str = "dan@example.org";

/// To Ben, Cc Cy, Bcc Dan.
fn letter() -> OutgoingMail {
    OutgoingMail {
        cc: vec![format!("Cy <{CY}>")],
        bcc: vec![DAN.to_string()],
        ..mail()
    }
}

fn to_sink(port: u16) -> SendSettings {
    SendSettings {
        route: SendRoute::Smtp {
            host: String::from("127.0.0.1"),
            port,
        },
        tls: TlsPolicy::Off,
        ..SendSettings::default()
    }
}

fn refusing(address: &str) -> SinkScript {
    SinkScript {
        rcpt: vec![(address.to_string(), String::from("550 5.1.1 no such user"))],
        ..SinkScript::default()
    }
}

/// Who the client asked the server for.
fn asked(session: &SinkSession) -> Vec<String> {
    session
        .commands
        .iter()
        .filter_map(|line| line.strip_prefix("RCPT TO:<"))
        .filter_map(|rest| rest.split('>').next())
        .map(str::to_string)
        .collect()
}

fn addresses(recipients: &[RecipientState]) -> Vec<&str> {
    recipients.iter().map(|r| r.address.as_str()).collect()
}

fn sent_copies(dir: &TempDir) -> usize {
    let store = MailStore::new(sent_store_root(&dir.folder(), ACCOUNT));
    store
        .get(&store::index_key("sent"))
        .map_or(0, |text| store::index_from_jsonl(&String::from_utf8_lossy(&text)).len())
}

fn undelivered(status: &SendStatus) -> Delivery {
    match status {
        SendStatus::Undelivered(delivery) => delivery.clone(),
        other => panic!("{other:?}"),
    }
}

/// What a message window sends again: the refused ones it was told of.
fn again_of(delivery: &Delivery) -> Again {
    Again {
        entry: delivery.entry.clone(),
        refused: delivery.refused.iter().map(|r| r.address.clone()).collect(),
    }
}

fn accepted() -> RecipientStatus {
    RecipientStatus::Accepted {
        server: String::from("mx.test"),
    }
}

fn refused() -> RecipientStatus {
    RecipientStatus::Rejected {
        reply: Reply {
            code: 550,
            enhanced: Some(String::from("5.1.1")),
            text: String::from("5.1.1 no such user"),
        },
        server: String::from("mx.test"),
    }
}

fn busy() -> RecipientStatus {
    RecipientStatus::Deferred {
        reply: None,
        reason: String::from("mx.test: greylisted"),
    }
}

#[test]
fn over_smtp_send_again_asks_the_server_only_for_who_did_not_get_it() {
    let dir = TempDir::new("send-again");
    let root = dir.folder();
    let (port, seen) = spawn_smtp_sink(refusing(CY));
    let status = send_mail(&root, ACCOUNT, &to_sink(port), &letter());
    let first = undelivered(&status);
    assert_eq!(asked(&seen.recv().unwrap()), [BEN, CY, DAN]);
    assert_eq!(first.reached, [BEN, DAN]);
    assert_eq!(addresses(&first.refused), [CY]);
    assert!(first.refused[0].reason.contains("no such user"), "{first:?}");
    assert!(first.waiting.is_empty() && first.unfiled.is_none());
    let text = first.text();
    assert!(text.contains(CY) && !text.contains(BEN) && !text.contains(DAN), "{text}");
    assert_eq!(sent_copies(&dir), 1, "who got it has it from Sent");

    // After a restart: the Outbox says who did not get it, and tries nobody by itself.
    let left = outbox_entries(&root, ACCOUNT);
    assert_eq!(left.len(), 1);
    assert_eq!((left[0].id.as_str(), left[0].state), (first.entry.as_str(), OutboxState::Failed));
    assert_eq!(left[0].refused().map(|r| r.address.as_str()).collect::<Vec<_>>(), [CY]);
    assert!(retry_outbox(&root, ACCOUNT, &to_sink(9), true).is_empty(), "nothing is due");

    // Send Again, the address corrected.
    let (port, seen) = spawn_smtp_sink(SinkScript::default());
    let again = OutgoingMail {
        to: vec![String::from("cyrus@example.com")],
        cc: vec![],
        bcc: vec![],
        ..mail()
    };
    let mut kept = 0;
    let status = send_again(&root, ACCOUNT, &to_sink(port), &again, Some(&again_of(&first)), &mut || kept += 1);
    assert!(matches!(status, SendStatus::Sent { .. }), "{status:?}");
    assert_eq!(asked(&seen.recv().unwrap()), ["cyrus@example.com"]);
    assert_eq!(kept, 1);
    assert!(outbox_entries(&root, ACCOUNT).is_empty(), "nobody is left");
    assert_eq!(sent_copies(&dir), 2);
}

#[test]
fn who_is_still_being_tried_stays_with_the_first_mail() {
    let dir = TempDir::new("send-again-waiting");
    let root = dir.folder();
    let settings = SendSettings::default();
    let mut mixed = Fake::new(|address| match address {
        BEN => accepted(),
        CY => refused(),
        _ => busy(),
    });
    let status = send_mail_with(&root, ACCOUNT, &settings, &letter(), OCT_1, &mut mixed);
    let first = undelivered(&status);
    assert_eq!((addresses(&first.refused), addresses(&first.waiting)), (vec![CY], vec![DAN]));

    let again = OutgoingMail {
        to: vec![CY.to_string()],
        ..mail()
    };
    let mut second = Fake::new(|_| accepted());
    let status =
        send_again_with(&root, ACCOUNT, &settings, &again, Some(&again_of(&first)), &mut || {}, OCT_1 + 60, &mut second);
    assert!(matches!(status, SendStatus::Sent { .. }), "{status:?}");
    assert_eq!(second.calls, [(None, vec![CY.to_string()])]);
    let left = outbox_entries(&root, ACCOUNT);
    assert_eq!(left.len(), 1);
    assert_eq!((left[0].state, left[0].refused().count()), (OutboxState::Queued, 0));

    let mut third = Fake::new(|_| accepted());
    let results = retry_outbox_with(&root, ACCOUNT, &settings, true, OCT_1 + 900, &mut third);
    assert_eq!(third.calls, [(None, vec![DAN.to_string()])]);
    assert!(matches!(results[0].1, SendStatus::Sent { .. }), "{results:?}");
    assert!(outbox_entries(&root, ACCOUNT).is_empty());
}

#[test]
fn one_refused_after_the_window_was_told_is_not_forgotten_by_send_again() {
    let dir = TempDir::new("send-again-later");
    let root = dir.folder();
    let settings = SendSettings::default();
    let mut mixed = Fake::new(|address| match address {
        BEN => accepted(),
        CY => refused(),
        _ => busy(),
    });
    let status = send_mail_with(&root, ACCOUNT, &settings, &letter(), OCT_1, &mut mixed);
    let told = again_of(&undelivered(&status));
    // The window is still open, and Dan's server refuses him too.
    let mut later = Fake::new(|_| refused());
    retry_outbox_with(&root, ACCOUNT, &settings, true, OCT_1 + 900, &mut later);

    let again = OutgoingMail {
        to: vec![CY.to_string()],
        ..mail()
    };
    let mut second = Fake::new(|_| accepted());
    send_again_with(&root, ACCOUNT, &settings, &again, Some(&told), &mut || {}, OCT_1 + 960, &mut second);
    let left = outbox_entries(&root, ACCOUNT);
    assert_eq!(left.len(), 1);
    assert_eq!(left[0].state, OutboxState::Failed);
    assert_eq!(left[0].refused().map(|r| r.address.as_str()).collect::<Vec<_>>(), [DAN]);
}

#[test]
fn a_stop_right_after_the_new_mail_is_in_the_outbox_sends_nobody_a_second_copy() {
    let dir = TempDir::new("send-again-stop");
    let root = dir.folder();
    let settings = SendSettings::default();
    let mut mixed = Fake::new(|address| if address == CY { refused() } else { accepted() });
    let status = send_mail_with(&root, ACCOUNT, &settings, &letter(), OCT_1, &mut mixed);
    let first = undelivered(&status);

    let again = OutgoingMail {
        to: vec![CY.to_string()],
        ..mail()
    };
    let stopped = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let mut never = Fake::new(|_| accepted());
        send_again_with(
            &root,
            ACCOUNT,
            &settings,
            &again,
            Some(&again_of(&first)),
            &mut || panic!("the process died here (a test's kill)"),
            OCT_1 + 60,
            &mut never,
        )
    }));
    assert!(stopped.is_err());
    assert_eq!(outbox_entries(&root, ACCOUNT).len(), 2, "both are on disk");

    let mut next_start = Fake::new(|_| accepted());
    let results = retry_outbox_with(&root, ACCOUNT, &settings, true, OCT_1 + 900, &mut next_start);
    assert_eq!(next_start.calls, [(None, vec![CY.to_string()])]);
    assert_eq!(results.len(), 1, "{results:?}");
    assert!(outbox_entries(&root, ACCOUNT).is_empty(), "the first mail asks for nobody any more");
}

#[test]
fn a_stop_while_a_partly_delivered_mail_is_filed_keeps_who_did_not_get_it() {
    for step in [Step::Answered, Step::Recorded, Step::Filed] {
        let dir = TempDir::new("send-again-filing");
        let root = dir.folder();
        let settings = to_sink(25);
        KILL_AFTER.with(|kill| kill.set(Some(step)));
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let mut mixed = Fake::new(|address| if address == CY { refused() } else { accepted() });
            send_mail_with(&root, ACCOUNT, &settings, &letter(), OCT_1, &mut mixed)
        }));
        KILL_AFTER.with(|kill| kill.set(None));

        let mut next_start = Fake::new(|_| accepted());
        let results = retry_outbox_with(&root, ACCOUNT, &settings, true, OCT_1 + 900, &mut next_start);
        assert!(next_start.calls.is_empty(), "{step:?}: nobody gets it twice");
        assert_eq!(addresses(&undelivered(&results[0].1).refused), [CY], "{step:?}");
        assert_eq!(sent_copies(&dir), 1, "{step:?}");
        assert_eq!(outbox_entries(&root, ACCOUNT)[0].state, OutboxState::Failed, "{step:?}");
    }
}

#[test]
fn a_draft_that_took_over_the_refused_ones_leaves_nothing_to_send_twice() {
    let dir = TempDir::new("send-again-draft");
    let root = dir.folder();
    let mut nobody = Fake::new(|_| refused());
    let status = send_mail_with(&root, ACCOUNT, &SendSettings::default(), &letter(), OCT_1, &mut nobody);
    let first = undelivered(&status);
    assert_eq!(first.refused.len(), 3);
    forget_refused(&root, ACCOUNT, &again_of(&first)).unwrap();
    assert!(outbox_entries(&root, ACCOUNT).is_empty());
    forget_refused(&root, ACCOUNT, &again_of(&first)).unwrap();
}

#[test]
fn another_programs_mail_leaves_the_outbox_as_its_sender_gets_a_report() {
    let dir = TempDir::new("send-again-report");
    let root = dir.folder();
    let prepared = PreparedMail {
        from: String::from("ada@example.org"),
        recipients: vec![BEN.to_string(), CY.to_string()],
        bytes: b"Message-ID: <p1@example.org>\r\nSubject: Plan\r\n\r\nHi.\r\n".to_vec(),
    };
    let mut mixed = Fake::new(|address| if address == CY { refused() } else { accepted() });
    let outcome = send_prepared_with(&root, ACCOUNT, &SendSettings::default(), &prepared, OCT_1, &mut mixed);
    assert_eq!((outcome.delivered, outcome.failed), (1, 1));
    assert!(outbox_entries(&root, ACCOUNT).is_empty());
}

#[test]
fn an_entry_of_an_older_version_is_read() {
    let text = r#"{"format":"azmail.outbox","version":1,"id":"a","message_id":"m@x","from":"ada@example.org",
        "subject":"Plan","created":1,"attempts":1,"last_attempt":1,"next_attempt":1,"state":"failed",
        "recipients":[{"address":"ben@example.net","state":"failed"}]}"#;
    let entry: OutboxEntry = serde_json::from_str(text).unwrap();
    assert!(!entry.reported && entry.replaces.is_none());
    assert_eq!(entry.refused().count(), 1);
    let written = serde_json::to_string(&entry).unwrap();
    assert!(!written.contains("reported") && !written.contains("replaces"), "{written}");
}

/// RED without the check of [`hand_over`]'s answer: the new mail went out and the old entry still offered
/// the same recipient, so the next Send Again reached him twice.
#[cfg(unix)]
#[test]
fn nothing_is_sent_again_while_the_first_entry_cannot_be_changed() {
    let dir = TempDir::new("send-again-locked");
    let root = dir.folder();
    let settings = SendSettings::default();
    let mut nobody = Fake::new(|_| refused());
    let status = send_mail_with(&root, ACCOUNT, &settings, &letter(), OCT_1, &mut nobody);
    let first = undelivered(&status);
    let entry = outbox_dir(&root, ACCOUNT).path().join(format!("{}.json", first.entry));
    crate::testutil::make_unreadable(&entry);

    let again = OutgoingMail {
        to: vec![CY.to_string()],
        ..mail()
    };
    let mut never = Fake::new(|_| accepted());
    let told = again_of(&first);
    let status = send_again_with(&root, ACCOUNT, &settings, &again, Some(&told), &mut || {}, OCT_1 + 60, &mut never);
    assert!(matches!(status, SendStatus::Queued { .. }), "{status:?}");
    let results = retry_outbox_with(&root, ACCOUNT, &settings, true, OCT_1 + 120, &mut never);
    assert!(never.calls.is_empty(), "{results:?}");

    crate::testutil::make_readable(&entry);
    let mut later = Fake::new(|_| accepted());
    retry_outbox_with(&root, ACCOUNT, &settings, true, OCT_1 + 900, &mut later);
    assert_eq!(later.calls, [(None, vec![CY.to_string()])]);
    let left: Vec<String> = outbox_entries(&root, ACCOUNT)
        .iter()
        .flat_map(|entry| entry.refused().map(|r| r.address.clone()).collect::<Vec<_>>())
        .collect();
    assert!(!left.iter().any(|address| address == CY), "{left:?}");
}

/// A second AzMail is a second open file here: a lock of the system's belongs to the open file.
#[test]
fn a_second_azmail_waits_for_its_turn_at_the_outbox() {
    let dir = TempDir::new("send-again-turn");
    let root = dir.folder();
    let mut nobody = Fake::new(|_| refused());
    let status = send_mail_with(&root, ACCOUNT, &SendSettings::default(), &letter(), OCT_1, &mut nobody);
    let entry = undelivered(&status).entry;
    let other = turn_file(&root, ACCOUNT).unwrap();
    other.lock().unwrap();
    let busy = remove_failed_entry(&root, ACCOUNT, &entry, OCT_1 + 60).unwrap_err();
    assert_eq!(busy.kind(), std::io::ErrorKind::WouldBlock);
    let (tx, rx) = std::sync::mpsc::channel();
    let thread = std::thread::spawn({
        let root = root.clone();
        move || {
            let mut take = Fake::new(|_| accepted());
            send_mail_with(&root, ACCOUNT, &SendSettings::default(), &letter(), OCT_1 + 90, &mut take);
            tx.send(take.calls.len()).unwrap();
        }
    });
    let early = rx.recv_timeout(std::time::Duration::from_millis(300));
    assert!(early.is_err(), "sent while the other AzMail had the turn");
    // One that is stopped for good holds up nobody for ever.
    let copy = turn_file(&root, "another").unwrap();
    copy.lock().unwrap();
    drop(other);
    assert!(rx.recv_timeout(std::time::Duration::from_secs(60)).unwrap() > 0);
    thread.join().unwrap();
    let turn = take_turn_within(&root, "another", std::time::Duration::from_millis(200));
    assert!(turn._file.is_none(), "it goes on without the file");
}
