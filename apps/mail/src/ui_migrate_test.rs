//! File > Info > Move Mail: which accounts it offers, what it says when the copy is over, how the method is read.

use super::*;
use crate::{
    account::{AzlinLink, Protocol},
    sample::sample_account,
};

fn imap(id: &str) -> Account {
    Account {
        id: id.to_string(),
        email: id.to_string(),
        name: String::new(),
        ..sample_account()
    }
}

fn pop3(id: &str) -> Account {
    Account {
        protocol: Protocol::Pop3 {
            delete_after_download: false,
        },
        ..imap(id)
    }
}

fn drive(id: &str) -> Account {
    Account {
        azlin: Some(AzlinLink {
            at: crate::account::DriveAt::Bucket,
            token_url: String::new(),
            drive_id: String::from("d_1"),
        }),
        ..imap(id)
    }
}

fn names_of(accounts: &[&Account]) -> Vec<String> {
    accounts.iter().map(|a| a.id.clone()).collect()
}

#[test]
fn a_drive_is_moved_neither_from_nor_into_and_a_pop3_server_takes_no_mail() {
    let accounts = [imap("old@example.org"), pop3("pop@example.org"), drive("drive@example.org"), imap("new@example.org")];
    assert_eq!(names_of(&old_accounts(&accounts)), ["old@example.org", "pop@example.org", "new@example.org"]);
    assert_eq!(names_of(&new_accounts(&accounts)), ["old@example.org", "new@example.org"]);
    assert!(can_choose(&accounts));
    assert!(!can_choose(&[imap("one@example.org")]), "a pair needs two accounts");
    assert!(!can_choose(&[pop3("pop@example.org"), drive("drive@example.org")]), "nothing takes the mail");
    assert!(!can_choose(&[]));
}

#[test]
fn the_page_chooses_two_different_accounts_and_keeps_a_choice_that_is_still_good() {
    let accounts = [imap("a@example.org"), imap("b@example.org"), imap("c@example.org")];
    let mut page = Page::new();
    settle(&mut page, &accounts);
    assert_eq!((page.from.as_str(), page.to.as_str()), ("b@example.org", "a@example.org"));
    page.to = String::from("c@example.org");
    page.from = String::from("c@example.org");
    settle(&mut page, &accounts);
    assert_ne!(page.from, page.to, "the same account is not moved into itself");
    assert_eq!(page.to, "c@example.org", "the new account that was chosen stays");
    // The old account is gone from the list: another is chosen.
    let fewer = [imap("a@example.org"), imap("c@example.org")];
    page.from = String::from("b@example.org");
    settle(&mut page, &fewer);
    assert_eq!((page.from.as_str(), page.to.as_str()), ("a@example.org", "c@example.org"));
    // Nothing to choose: both are empty.
    settle(&mut page, &[]);
    assert_eq!((page.from.as_str(), page.to.as_str()), ("", ""));
}

#[test]
fn a_pop3_account_is_a_source_and_never_the_target() {
    let accounts = [pop3("pop@example.org"), imap("new@example.org")];
    let mut page = Page::new();
    settle(&mut page, &accounts);
    assert_eq!((page.from.as_str(), page.to.as_str()), ("pop@example.org", "new@example.org"));
}

#[test]
fn the_page_is_busy_from_the_first_key_read_to_the_last_report() {
    let thread = ThreadId::unique();
    let mut page = Page::new();
    assert!(!page.busy());
    for (run, busy) in [
        (Run::Waiting, true),
        (
            Run::Running {
                thread,
                folder: String::new(),
                done: 0,
            },
            true,
        ),
        (Run::Stopping { thread }, true),
        (
            Run::Ended {
                text: String::new(),
                notes: Vec::new(),
            },
            false,
        ),
        (Run::Idle, false),
    ] {
        page.run = run;
        assert_eq!(page.busy(), busy, "{:?}", page.run);
    }
}

#[test]
fn only_the_thread_the_page_waits_for_is_heard() {
    let (thread, other) = (ThreadId::unique(), ThreadId::unique());
    let mut page = Page::new();
    page.run = Run::Running {
        thread,
        folder: String::new(),
        done: 0,
    };
    assert!(is_current(&page, thread));
    assert!(!is_current(&page, other), "a thread that was stopped before is not this run's");
    progress(&mut page, String::from("Inbox"), 25);
    assert_eq!(
        page.run,
        Run::Running {
            thread,
            folder: String::from("Inbox"),
            done: 25
        }
    );
    page.run = Run::Stopping { thread };
    assert!(is_current(&page, thread), "a Stop still hears the last word of its thread");
    progress(&mut page, String::from("Sent"), 3);
    assert_eq!(page.run, Run::Stopping { thread }, "a report that comes after Stop changes nothing");
    page.run = Run::Idle;
    assert!(!is_current(&page, thread));
}

fn report(copied: u64, skipped: u64, failed: &[&str], made: &[&str]) -> migrate::Report {
    migrate::Report {
        copied,
        skipped,
        folders_made: made.iter().map(|f| f.to_string()).collect(),
        failed: failed.iter().map(|f| f.to_string()).collect(),
    }
}

fn text_of(run: Run) -> (String, Vec<String>) {
    match run {
        Run::Ended { text, notes } => (text, notes),
        other => panic!("the copy is not over: {other:?}"),
    }
}

#[test]
fn a_copy_that_ends_says_how_many_it_moved_and_what_it_could_not() {
    let _words = crate::l10n::in_english();
    let (text, notes) = text_of(ended(&Ok((report(12, 3, &["Inbox: message 4: over quota"], &["Receipts"]), false)), "Old", "New"));
    assert_eq!(text, "Moved 12 messages. 3 were there already, 1 could not be moved.");
    assert_eq!(
        notes,
        ["Folders made in the new account: Receipts", "Inbox: message 4: over quota"]
    );
    let (one, _) = text_of(ended(&Ok((report(1, 0, &[], &[]), false)), "Old", "New"));
    assert_eq!(one, "Moved 1 message. 0 were there already, 0 could not be moved.");
}

#[test]
fn a_copy_that_was_stopped_says_it_goes_on_where_it_ended() {
    let _words = crate::l10n::in_english();
    let (text, _) = text_of(ended(&Ok((report(25, 0, &[], &[]), true)), "Old", "New"));
    assert_eq!(text, "Stopped. Moved 25 messages. To continue, press Start moving.");
}

#[test]
fn no_more_than_five_failures_are_listed() {
    let _words = crate::l10n::in_english();
    let many: Vec<String> = (1..=9).map(|n| format!("Inbox: message {n}: refused")).collect();
    let refs: Vec<&str> = many.iter().map(String::as_str).collect();
    let (_, notes) = text_of(ended(&Ok((report(0, 0, &refs, &[]), false)), "Old", "New"));
    assert_eq!(notes.len(), MOST_FAILURES_SHOWN);
    assert_eq!(notes[0], "Inbox: message 1: refused");
}

#[test]
fn a_copy_that_fails_names_the_account_that_did_not_open() {
    let _words = crate::l10n::in_english();
    let old = text_of(ended(&Err(Failure::Old(String::from("the server refused the sign-in"))), "Ada <old@example.org>", "New")).0;
    assert_eq!(old, "The old account Ada <old@example.org> could not be opened: the server refused the sign-in");
    let new = text_of(ended(&Err(Failure::New(String::from("could not connect"))), "Old", "ben@example.org")).0;
    assert_eq!(new, "The new account ben@example.org could not be opened: could not connect");
    let copy = text_of(ended(&Err(Failure::Copy(String::from("the server answered unexpectedly"))), "Old", "New")).0;
    assert_eq!(copy, "The copy stopped: the server answered unexpectedly");
    assert!(text_of(ended(&Err(Failure::Crashed), "Old", "New")).0.contains("unexpectedly"));
}

#[test]
fn pull_is_the_method_unless_the_settings_name_another() {
    assert_eq!(method_setting(None), Method::Pull);
    assert_eq!(method_setting(Some("")), Method::Pull);
    assert_eq!(method_setting(Some("carrier-pigeon")), Method::Pull);
    assert_eq!(method_setting(Some("imap-copy")), Method::ImapCopy);
    assert_eq!(method_setting(Some(" gmail-forwarding ")), Method::GmailForwarding);
}

#[test]
fn the_copy_runs_for_pull_and_the_imap_copy_and_for_no_forwarding_method() {
    let runs: Vec<Method> = Method::ALL.into_iter().filter(|m| startable(*m)).collect();
    assert_eq!(runs, [Method::Pull, Method::ImapCopy]);
}
