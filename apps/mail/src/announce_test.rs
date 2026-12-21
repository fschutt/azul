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
fn a_click_opens_the_one_message_or_the_inbox() {
    let one = [mail(1, "ben@example.org", "Plan")];
    assert_eq!(payload("ada", &one), "ada\nm1@example.org");
    assert_eq!(payload("ada", &[mail(1, "b@example.org", "x"), mail(2, "b@example.org", "y")]), "ada\n");
    assert_eq!(setting("ada"), "notify_account/ada");
}
