//! What the window says of a Send / Receive that did not do all of its work.

use super::*;
use crate::{
    azlin_sync::drive_sentences,
    imap_actions::imap_sentences,
    sync::SyncError,
    ui_main::{sync_line, SyncKind},
};

fn refused() -> SyncError {
    SyncError::Protocol(String::from("NO [OVERQUOTA]"))
}

/// The status line at the foot and the sidebar said "up to date" while the drafts were on no server.
#[test]
fn a_pass_that_left_something_undone_does_not_say_up_to_date() {
    let _words = crate::l10n::in_english();
    let report = SyncReport { problems: vec![Problem::DraftsNotFiled(refused())], ..SyncReport::default() };
    for mut told in [imap_sentences(&report), drive_sentences(&report)] {
        let first = received(0, &told);
        assert_eq!(first, None);
        told.splice(0..0, first);
        let state = ended(&told);
        let (line, kind) = sync_line(&state, false, || String::from("All folders are up to date."));
        assert_eq!(kind, SyncKind::Partly);
        assert_eq!(line, "Your drafts are not on the server: unexpected server response: NO [OVERQUOTA]");
        assert!(crate::ui_main::sync_speaks(&state, false), "the line stands at the foot");
        assert!(!crate::ui_main::keys_hint_due(&state, true, true), "and the hint about the passwords does not hide it");
    }
}

#[test]
fn a_pass_that_did_all_of_it_is_done_and_its_news_are_no_problem() {
    let _words = crate::l10n::in_english();
    let done = |told: &[Told]| match ended(told) {
        SyncState::Done(text) => text,
        SyncState::Partly { text, .. } => panic!("not all done: {text}"),
        SyncState::Idle | SyncState::Running { .. } | SyncState::Waiting(_) | SyncState::Stopped(_) | SyncState::Failed(_) => panic!("no end"),
    };
    assert_eq!(done(&[received(0, &[]).unwrap()]), "All folders are up to date.");
    let filed = SyncReport {
        rules: Some(crate::rules_run::Outcome { looked_at: 4, moved: 1, ..crate::rules_run::Outcome::default() }),
        ..SyncReport::default()
    };
    let mut told = imap_sentences(&filed);
    told.splice(0..0, received(2, &told));
    assert_eq!(done(&told), "2 new messages. Rules: 1 filed, 0 marked, 0 deleted.");
}

/// The first problem is the line at the foot, all of it is in File > Info.
#[test]
fn the_foot_has_the_first_problem_and_the_page_has_everything() {
    let _words = crate::l10n::in_english();
    let told = [
        Told::News(String::from("2 new messages.")),
        Told::Problem(String::from("First.")),
        Told::Problem(String::from("Second.")),
    ];
    let SyncState::Partly { text, problem } = ended(&told) else { panic!("two problems") };
    assert_eq!((text.as_str(), problem.as_str()), ("2 new messages. First. Second.", "First."));
}

#[test]
fn mail_that_waits_in_the_outbox_or_failed_is_a_problem_and_sent_mail_is_news() {
    let _words = crate::l10n::in_english();
    assert_eq!(outbox((0, 0, 0)), None);
    assert_eq!(outbox((2, 0, 0)), Some(Told::News(String::from("Outbox: 2 sent, 0 waiting, 0 failed."))));
    assert_eq!(outbox((2, 1, 0)), Some(Told::Problem(String::from("Outbox: 2 sent, 1 waiting, 0 failed."))));
    assert_eq!(outbox((0, 0, 1)), Some(Told::Problem(String::from("Outbox: 0 sent, 0 waiting, 1 failed."))));
}

/// A mail whose next try is later, and one that failed before, are in no result of the pass: the window said "up to date" beside them.
#[test]
fn mail_that_this_pass_did_not_try_is_counted_too() {
    use crate::send::{OutboxEntry, OutboxState, RecipientProgress, RecipientState, SendStatus, OUTBOX_FORMAT};
    let entry = |id: &str, state: OutboxState| OutboxEntry {
        format: String::from(OUTBOX_FORMAT),
        version: 1,
        id: String::from(id),
        message_id: format!("{id}@example.org"),
        from: String::from("ada@example.org"),
        subject: String::from(id),
        created: 1_790_843_400,
        attempts: 1,
        last_attempt: 1_790_843_400,
        next_attempt: 1_790_843_700,
        state,
        recipients: Vec::new(),
        reported: false,
        replaces: None,
    };
    // everyone has this one, only its copy is not in Sent
    let has_it = RecipientState { address: String::from("ben@example.org"), state: RecipientProgress::Sent, reason: String::new(), code: None, server: String::new() };
    let unfiled = OutboxEntry { recipients: vec![has_it], ..entry("unfiled", OutboxState::Failed) };
    let left = [entry("later", OutboxState::Queued), entry("tried", OutboxState::Queued), entry("old", OutboxState::Failed), unfiled];
    assert_eq!(crate::outbox_counts(&[], &left), (0, 2, 1), "a pass that tried nothing");
    let results = [
        (String::from("gone"), SendStatus::Sent { message_id: String::from("gone@example.org") }),
        (String::from("tried"), SendStatus::Queued { reason: String::from("no answer") }),
        (String::from("not-kept"), SendStatus::Failed { reason: String::from("disk") }),
    ];
    assert_eq!(crate::outbox_counts(&results, &left), (1, 2, 2), "and nothing is counted twice");
}

/// Send / Receive, then Cancel: the sidebar said "Up to date" with a full green pie.
#[test]
fn a_stopped_pass_is_not_up_to_date() {
    let _words = crate::l10n::in_english();
    let (line, kind) = sync_line(&SyncState::Stopped(String::from("Stopped.")), false, || String::from("All folders are up to date."));
    assert_eq!((line.as_str(), kind), ("Stopped.", SyncKind::Partly));
}

/// Every step has words of its own, in both languages.
#[test]
fn every_step_says_what_was_not_done() {
    let steps_of = || {
        steps(&SyncReport {
            problems: vec![
                Problem::DraftsNotFiled(refused()),
                Problem::OldDraftsStay(refused()),
                Problem::SentNotFiled(refused()),
                Problem::SentTwice(refused()),
                Problem::NoFolders(refused()),
                Problem::NotGiven(1),
                Problem::TooLarge(2),
                Problem::RuleFolderGone(String::from("Receipts")),
            ],
            ..SyncReport::default()
        })
    };
    let _words = crate::l10n::in_english();
    let english = steps_of();
    let german = {
        let _words = azul_appkit::l10n::keep_in(&crate::l10n::sources(), "de-DE");
        steps_of()
    };
    for (n, sentence) in english.iter().enumerate() {
        assert!(!sentence.contains("azmail-") && !german[n].contains("azmail-"), "{sentence:?} {:?}", german[n]);
        assert_ne!(sentence, &german[n]);
        assert_eq!(english.iter().filter(|other| *other == sentence).count(), 1, "{sentence:?}");
    }
    assert!(english[7].contains("“Receipts”"), "{:?}", english[7]);
}

/// One line for all the accounts: the pass of the second went well, and the first one's drafts were "up to date".
#[test]
fn a_pass_that_went_well_does_not_hide_the_one_that_did_not() {
    let _words = crate::l10n::in_english();
    let accounts = [("a", "ada@example.com"), ("b", "ben@example.com"), ("c", "cy@example.com")];
    let mut left = BTreeMap::new();
    assert_eq!(worst(&left, &accounts), None);
    left.insert(String::from("a"), Undone::Partly(String::from("No drafts.")));
    assert_eq!(worst(&left, &accounts), Some(Undone::Partly(String::from("ada@example.com: No drafts."))));
    left.insert(String::from("b"), Undone::Failed(String::from("No password.")));
    assert_eq!(worst(&left, &accounts), Some(Undone::Failed(String::from("ben@example.com: No password."))));
    // one account needs no name, and an account that was removed has no say
    assert_eq!(worst(&left, &accounts[..1]), Some(Undone::Partly(String::from("No drafts."))));

    assert_eq!(undone(&SyncState::Done(String::new())), None);
    assert_eq!(undone(&ended(&[Told::Problem(String::from("x"))])), Some(Undone::Partly(String::from("x"))));
    assert_eq!(undone(&SyncState::Failed(String::from("y"))), Some(Undone::Failed(String::from("y"))));
}

/// "AzMail runs your rules on this computer", and nothing was forwarded.
#[test]
fn a_rule_that_only_the_server_can_run_is_told() {
    let _words = crate::l10n::in_english();
    let report = SyncReport {
        rules: Some(crate::rules_run::Outcome { looked_at: 3, server_only: 2, ..crate::rules_run::Outcome::default() }),
        ..SyncReport::default()
    };
    assert_eq!(
        imap_sentences(&report),
        [Told::Problem(String::from("2 messages were not forwarded or tagged: only the mail server can do that."))]
    );
}
