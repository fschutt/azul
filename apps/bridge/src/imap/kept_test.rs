//! Mails that stay: one whose `\\Deleted` mark was taken back, one that comes back to Sent; and what a
//! connection may send before it signs in.

use super::*;
use crate::store::Marks;

fn count(drive: &MemoryDrive, folder: &str) -> usize {
    let prefix = format!("mail/{folder}/");
    drive
        .keys()
        .iter()
        .filter(|k| k.starts_with(&prefix))
        .count()
}

/// EXPUNGE and CLOSE went by the marks this connection had seen: a mail another program had taken
/// the mark from since was removed for good.
#[test]
fn a_mail_whose_mark_was_taken_back_is_not_expunged() {
    for command in ["EXPUNGE", "UID EXPUNGE 1:*", "CLOSE"] {
        let drive = seeded();
        let imap = bridge(drive.clone());
        let mut a = Client::signed_in(imap.clone());
        a.ok("a0", "SELECT INBOX");
        a.ok("a1", "STORE 1:2 +FLAGS (\\Deleted)");
        let mut b = Client::signed_in(imap.clone());
        b.ok("b0", "SELECT INBOX");
        b.ok("b1", "STORE 1 -FLAGS (\\Deleted)");
        a.ok("a2", command);
        assert_eq!(count(&drive, "Inbox"), 1, "{command}: {:?}", drive.keys());
        let left = Client::signed_in(imap).ok("c0", "SELECT INBOX");
        assert!(has(&left, "* 1 EXISTS"), "{command}: {left:?}");
    }
}

/// One mail in two mailboxes has one marker in the drive. Flagged in both and expunged in the one, the
/// other stayed for ever; flagged in both and taken back in the one, EXPUNGE there removed it still.
#[test]
fn two_flagged_copies_of_one_mail_are_judged_each_for_itself() {
    let both_flagged = || {
        let drive = seeded();
        let imap = bridge(drive.clone());
        let mut inbox = Client::signed_in(imap.clone());
        inbox.ok("a0", "SELECT INBOX");
        inbox.ok("a1", "COPY 1 Archive");
        inbox.ok("a2", "STORE 1 +FLAGS (\\Deleted)");
        let mut archive = Client::signed_in(imap.clone());
        archive.ok("b0", "SELECT Archive");
        archive.ok("b1", "STORE 1 +FLAGS (\\Deleted)");
        (drive, imap, inbox, archive)
    };
    let (drive, _imap, mut inbox, mut archive) = both_flagged();
    inbox.ok("a3", "EXPUNGE");
    assert_eq!((count(&drive, "Inbox"), count(&drive, "Archive")), (1, 1));
    archive.ok("b2", "EXPUNGE");
    assert_eq!(count(&drive, "Archive"), 0, "{:?}", drive.keys());
    let marker = |k: &String| k.starts_with("mail/.state/") && k.ends_with("/deleted");
    assert!(
        !drive.keys().iter().any(marker),
        "no marker is left: {:?}",
        drive.keys()
    );

    let (drive, imap, mut inbox, _archive) = both_flagged();
    let mut other = Client::signed_in(imap);
    other.ok("c0", "SELECT INBOX");
    other.ok("c1", "STORE 1 -FLAGS (\\Deleted)");
    inbox.ok("a3", "EXPUNGE");
    assert_eq!(count(&drive, "Inbox"), 2, "{:?}", drive.keys());
}

/// The program's own copy of a sent mail is answered "already filed" - also when the user had moved
/// that copy out of Sent and dragged it back within a quarter of an hour: nothing was stored, the
/// program dropped its own, and the mail was nowhere.
#[test]
fn a_sent_mail_that_was_moved_out_is_stored_when_it_comes_back() {
    let drive = seeded();
    let imap = bridge(drive.clone());
    let copy = mail("sent-one", "Out.");
    let sent = imap
        .store
        .append("Sent", &copy, OCT_1, Marks::default())
        .unwrap();
    imap.sent
        .remember("sent-one@example.net", "Sent", &sent.name);
    let mut client = Client::signed_in(imap);
    client.ok("a0", "SELECT Sent");
    client.ok("a1", "STORE 1 +FLAGS (\\Deleted)");
    client.ok("a2", "EXPUNGE");
    assert_eq!(count(&drive, "Sent"), 0);
    client.send(format!("a3 APPEND Sent {{{}+}}\r\n", copy.len()).as_bytes());
    client.send(&copy);
    client.send(b"\r\n");
    let answer = client.until("a3");
    assert!(
        answer.last().unwrap().contains("APPEND completed"),
        "{answer:?}"
    );
    assert_eq!(count(&drive, "Sent"), 1, "{:?}", drive.keys());
}

/// A program that did not sign in had the bridge hold a whole message in memory, on every connection.
#[test]
fn a_message_is_taken_only_after_the_sign_in() {
    let imap = bridge(seeded());
    let mut stranger = Client::connect(imap.clone());
    stranger.send(b"x1 APPEND Drafts {1000000}\r\n");
    assert!(stranger.response().starts_with("x1 NO [TOOBIG]"));
    let mut client = Client::signed_in(imap);
    client.send(b"x2 APPEND Drafts {1000000}\r\n");
    assert!(client.response().starts_with("+ "));
}
