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

/// A bucket that removes nothing while it is told so.
struct Stuck {
    below: Arc<MemoryDrive>,
    stuck: std::sync::atomic::AtomicBool,
}

impl Drive for Stuck {
    fn list(&self, request: &azul_storage::ListRequest) -> Result<azul_storage::ListPage, azul_storage::DriveError> {
        self.below.list(request)
    }

    fn get(&self, key: &str) -> Result<Vec<u8>, azul_storage::DriveError> {
        self.below.get(key)
    }

    fn get_range(&self, key: &str, range: azul_storage::ByteRange) -> Result<Vec<u8>, azul_storage::DriveError> {
        self.below.get_range(key, range)
    }

    fn put(&self, key: &str, bytes: &[u8]) -> Result<(), azul_storage::DriveError> {
        self.below.put(key, bytes)
    }

    fn put_if(&self, key: &str, bytes: &[u8], condition: &azul_storage::Precondition) -> Result<Option<String>, azul_storage::DriveError> {
        self.below.put_if(key, bytes, condition)
    }

    fn conditional_writes(&self) -> bool {
        true
    }

    fn delete(&self, key: &str) -> Result<(), azul_storage::DriveError> {
        if self.stuck.load(std::sync::atomic::Ordering::SeqCst) {
            return Err(azul_storage::DriveError::Transport("no route".to_string()));
        }
        self.below.delete(key)
    }

    fn head(&self, key: &str) -> Result<azul_storage::ObjectInfo, azul_storage::DriveError> {
        self.below.head(key)
    }
}

/// CLOSE said "completed" when the storage had not removed the mail: the program forgot it, and it was still there, marked as deleted.
#[test]
fn a_close_that_could_not_remove_the_mails_says_so_and_can_be_said_again() {
    let drive = seeded();
    let stuck = Arc::new(Stuck { below: drive.clone(), stuck: std::sync::atomic::AtomicBool::new(false) });
    let imap = Arc::new(Imap::new(
        Arc::new(DriveMailStore::new(stuck.clone())),
        Arc::new(UidMaps::in_memory().with_clock(|| 1_700_000_000)),
        Credentials::new(USER, PASSWORD),
        Arc::new(FailureGate::new(100, Duration::from_secs(60), Duration::ZERO)),
        Limits::default(),
        Arc::new(SentRegistry::new()),
    ));
    let mut client = Client::signed_in(imap);
    client.ok("a0", "SELECT INBOX");
    client.ok("a1", "STORE 1:2 +FLAGS (\\Deleted)");
    stuck.stuck.store(true, std::sync::atomic::Ordering::SeqCst);
    let said = client.run("a2", "CLOSE");
    assert!(said.last().unwrap().starts_with("a2 NO "), "{said:?}");
    assert_eq!(count(&drive, "Inbox"), 2);
    stuck.stuck.store(false, std::sync::atomic::Ordering::SeqCst);
    client.ok("a3", "CLOSE");
    assert_eq!(count(&drive, "Inbox"), 0, "{:?}", drive.keys());
}
