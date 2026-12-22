//! What is announced and what is not, and what a notification says.

use super::*;

const ADA: &str = "ada@example.org";

fn mail(uid: u32, from: &str, subject: &str) -> IndexEntry {
    IndexEntry {
        uid,
        message_id: format!("m{uid}@example.org"),
        date: String::from("2026-12-21T10:00:00Z"),
        from: String::from(from),
        to: String::from(ADA),
        subject: String::from(subject),
        flags: Vec::new(),
        size: 100,
        path: format!("mail/inbox/2026/12/{uid}.eml"),
        remote: String::new(),
        on_drive_since: None,
        references: Vec::new(),
        vouch: None,
    }
}

fn uids(entries: &[IndexEntry]) -> Vec<u32> {
    entries.iter().map(|entry| entry.uid).collect()
}

#[test]
fn the_first_sync_says_nothing_and_every_later_message_is_said_once() {
    let mut announcer = Announcer::default();
    let mut inbox = vec![mail(1, "Ben <ben@example.org>", "Plan"), mail(2, "Cleo <cleo@example.org>", "Lunch")];
    assert!(announcer.fresh("ada", ADA, &inbox).is_empty(), "the first Send/Receive");
    assert!(announcer.fresh("ada", ADA, &inbox).is_empty(), "nothing came");
    inbox.push(mail(3, "Ben <ben@example.org>", "Again"));
    assert_eq!(uids(&announcer.fresh("ada", ADA, &inbox)), [3]);
    assert!(announcer.fresh("ada", ADA, &inbox).is_empty(), "said already");
    assert!(announcer.fresh("cleo", ADA, &inbox).is_empty(), "another account has its own list");
}

#[test]
fn a_message_that_left_and_came_back_is_no_news() {
    let mut announcer = Announcer::default();
    let inbox = [mail(1, "Ben <ben@example.org>", "Plan")];
    announcer.learn("ada", &inbox);
    assert!(announcer.fresh("ada", ADA, &[]).is_empty(), "moved to another folder");
    assert!(announcer.fresh("ada", ADA, &inbox).is_empty(), "and back");
}

#[test]
fn an_inbox_that_was_empty_is_known_too() {
    let mut announcer = Announcer::default();
    announcer.learn("ada", &[]);
    let inbox = [mail(1, "Ben <ben@example.org>", "Plan")];
    assert_eq!(uids(&announcer.fresh("ada", ADA, &inbox)), [1]);
}

#[test]
fn own_mail_read_mail_and_a_renumbered_folder_are_no_news() {
    let mut announcer = Announcer::default();
    announcer.learn("ada", &[mail(1, "Ben <ben@example.org>", "Plan")]);
    let mut read = mail(11, "Ben <ben@example.org>", "Read on the phone");
    read.flags.push(String::from("\\Seen"));
    let mut renumbered = mail(1, "Ben <ben@example.org>", "Plan");
    renumbered.uid = 40;
    let inbox = [renumbered, read, mail(12, "Ada <ADA@example.org>", "Note to myself"), mail(13, "cleo@example.org", "Hi")];
    assert_eq!(uids(&announcer.fresh("ada", ADA, &inbox)), [13]);
}

#[test]
fn up_to_three_messages_are_named_and_more_are_counted() {
    let _words = crate::l10n::in_english();
    let one = mail(1, "Ben Okafor <ben@example.org>", "Garden\r\n plan");
    let said = |fresh: &[IndexEntry], hide| words(fresh, ADA, hide);
    let pair = |title: &str, body: &str| (String::from(title), String::from(body));
    assert_eq!(said(std::slice::from_ref(&one), false), pair("Ben Okafor", "Garden plan"));
    let two = [one.clone(), mail(2, "cleo@example.org", "")];
    assert_eq!(
        said(&two, false),
        pair("2 new messages", "Ben Okafor: Garden plan\ncleo@example.org: (no subject)")
    );
    let four = [one.clone(), one.clone(), one.clone(), one.clone()];
    assert_eq!(said(&four, false), pair("4 new messages", ADA));
    assert_eq!(said(std::slice::from_ref(&one), true), pair("1 new message", ADA), "content hidden");
}

#[test]
fn a_subject_of_any_length_is_cut_to_one_short_line() {
    let _words = crate::l10n::in_english();
    let (_, body) = words(&[mail(1, "ben@example.org", &"ü ".repeat(5000))], ADA, false);
    assert_eq!(body.chars().count(), MAX_CHARS);
    assert!(body.ends_with('…'));
}

#[test]
fn a_notification_carries_its_account_and_the_one_message() {
    let one = [mail(1, "ben@example.org", "Plan")];
    assert_eq!(payload("ada", &one), "ada\nm1@example.org");
    assert_eq!(payload("ada", &[mail(1, "b@example.org", "x"), mail(2, "b@example.org", "y")]), "ada\n");
    assert_eq!(setting("ada"), "notify_account/ada");
}

/// Ada and Ben, each with one message in the Inbox and one in the Trash, known from the start.
fn app(dir: &crate::testutil::TempDir) -> MailApp {
    use crate::testutil::MailFolder;
    let account = |name: &str| Account {
        id: format!("{name}@example.org"),
        email: format!("{name}@example.org"),
        ..crate::sample::sample_account()
    };
    let accounts = vec![account("ada"), account("ben")];
    for account in &accounts {
        file(dir, &account.id, INBOX, 1);
        file(dir, &account.id, "trash", 1);
    }
    let mut s = crate::test_app(dir.folder(), accounts);
    s.show_account(0);
    start(&mut s);
    s
}

fn file(dir: &crate::testutil::TempDir, account_id: &str, folder: &str, n: u32) {
    use crate::testutil::MailFolder;
    let root = dir.folder().child(account_id);
    let bytes = format!(
        "Message-ID: <{folder}-{n}-{account_id}>\r\nFrom: Cleo <cleo@example.org>\r\nSubject: Mail {n}\r\n\r\nHi\r\n"
    );
    crate::send::file_message(&root, folder, bytes.as_bytes(), &[], 1_797_847_200).unwrap();
}

#[test]
fn new_mail_is_due_unless_its_inbox_is_in_front_or_the_account_is_switched_off() {
    let _words = crate::l10n::in_english();
    let dir = crate::testutil::TempDir::new("announce-due");
    let mut s = app(&dir);
    let (ada, ben) = (s.accounts[0].clone(), s.accounts[1].clone());
    s.show_folder(INBOX);
    assert!(due(&mut s, true, &ada).is_empty() && due(&mut s, true, &ben).is_empty(), "nothing came");

    file(&dir, &ada.id, INBOX, 2);
    file(&dir, &ben.id, INBOX, 2);
    assert!(due(&mut s, true, &ada).is_empty(), "the user looks at it");
    assert_eq!(due(&mut s, true, &ben).len(), 1, "another account");
    file(&dir, &ada.id, INBOX, 3);
    assert_eq!(due(&mut s, false, &ada).len(), 1, "the window is behind another one");
    s.show_folder("trash");
    file(&dir, &ada.id, INBOX, 4);
    assert_eq!(due(&mut s, true, &ada).len(), 1, "another folder is open");
    s.announcer.off.insert(ben.id.clone());
    file(&dir, &ben.id, INBOX, 3);
    assert!(due(&mut s, false, &ben).is_empty(), "switched off");
}

#[test]
fn a_click_shows_the_message_in_its_account() {
    let _words = crate::l10n::in_english();
    let dir = crate::testutil::TempDir::new("announce-click");
    let mut s = app(&dir);
    let ben = s.accounts[1].id.clone();
    s.search = String::from("no such mail");
    let uid = show(&mut s, &ben, &format!("inbox-1-{ben}")).expect("the message is there");
    assert_eq!((s.current, s.folder.as_deref()), (Some(1), Some(INBOX)));
    assert!(s.entries.iter().any(|entry| entry.uid == uid) && s.search.is_empty());
    assert_eq!(show(&mut s, &ben, "gone@example.org"), None, "deleted meanwhile: the Inbox");
    assert_eq!(show(&mut s, "nobody", ""), None);
    assert_eq!(s.current, Some(1), "an account that is gone changes nothing");
}

/// RED before: the question stayed open over the other account, and its Delete took the messages with the same
/// numbers there.
#[test]
fn a_click_takes_an_open_question_away_with_its_mailbox() {
    let _words = crate::l10n::in_english();
    let dir = crate::testutil::TempDir::new("announce-ask");
    let mut s = app(&dir);
    let (ada, ben) = (s.accounts[0].id.clone(), s.accounts[1].id.clone());
    for account in [ben, ada] {
        s.show_folder("trash");
        crate::ui_ask::delete_for_good(&mut s, String::from("trash"), vec![1]);
        assert!(s.ask.is_some());
        show(&mut s, &account, "");
        assert!(s.ask.is_none(), "{account}");
    }
}
