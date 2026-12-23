//! A bank account that a sender never used before is marked; no number and no address is kept in the clear.

use azul_storage::keyring::{KeyringError, MemoryKeyring};

use super::*;
use crate::{
    phish::{look, Warning},
    send,
    testutil::{MailFolder, TempDir},
};

/// 2026-09-30T08:42:00Z
const NOW: i64 = 1_790_757_720;
const DAY: i64 = 24 * 60 * 60;
/// Accounts of nobody, from the register's examples.
const DE: &str = "DE89 3704 0044 0532 0130 00";
const GB: &str = "GB82 WEST 1234 5698 7654 32";

struct Home {
    dir: TempDir,
    ring: MemoryKeyring,
}

impl Home {
    fn new(name: &str) -> Home {
        Home { dir: TempDir::new(name), ring: MemoryKeyring::new() }
    }

    fn arrives(&self, folder: &str, id: &str, days_ago: i64, account: &str) -> String {
        self.arrives_dated(folder, id, days_ago, days_ago, account)
    }

    /// A mail that says it is `says` days old and that the server took `days_ago` days ago.
    fn arrives_dated(&self, folder: &str, id: &str, days_ago: i64, says: i64, account: &str) -> String {
        let date = |days: i64| chrono::DateTime::from_timestamp(NOW - days * DAY, 0).unwrap().to_rfc2822();
        let (came, date) = (date(days_ago), date(says));
        let text = format!("Received: from a by b; {came}\r\nMessage-ID: <{id}@firm.example>\r\nDate: {date}\r\nFrom: Dora <dora@firm.example>\r\nTo: me@musterbau.example\r\nSubject: {id}\r\n\r\nPlease pay to {account}\r\n");
        send::file_message(&self.dir.folder(), folder, text.as_bytes(), &[], NOW).unwrap();
        identity(text.as_bytes())
    }

    fn pass(&self, contacts: Option<&[String]>) -> Passed {
        after_sync(&self.dir.folder(), "me", &MailStore::new(self.dir.folder()), contacts, &self.ring, NOW).unwrap()
    }

    fn marks(&self) -> BTreeSet<String> {
        Marks::read(&self.dir.folder(), "me").or_empty().unwrap().new_accounts
    }

    fn memory(&self) -> Memory {
        kept::read(&MailStore::new(account::account_dir(&self.dir.folder(), "me"))).or_empty().unwrap()
    }

    fn file(&self, name: &str) -> String {
        String::from_utf8(MailStore::new(account::account_dir(&self.dir.folder(), "me")).get(name).unwrap()).unwrap()
    }
}

#[test]
fn another_account_of_a_known_sender_is_marked_and_the_first_one_is_not() {
    let mail = Home::new("fraud-new");
    mail.arrives("inbox", "one", 3, DE);
    assert_eq!(mail.pass(None), Passed { read: 1, marked: 0 }, "the first account of a sender");
    let other = mail.arrives("inbox", "two", 1, GB);
    assert_eq!(mail.pass(None), Passed { read: 1, marked: 1 });
    assert_eq!(mail.marks(), BTreeSet::from([other.clone()]));
    mail.arrives("inbox", "three", 0, DE);
    assert_eq!(mail.pass(None), Passed { read: 1, marked: 0 }, "the known one again");
    assert_eq!(mail.pass(None), Passed::default(), "nothing is read twice");
    // moved to another folder: the same mail, one mark
    mail.arrives("Bills", "two", 1, GB);
    mail.pass(None);
    assert_eq!(mail.marks(), BTreeSet::from([other]));
}

#[test]
fn old_mail_teaches_and_is_not_marked() {
    let mail = Home::new("fraud-old");
    // filed in the wrong order: the dates count
    mail.arrives("inbox", "new", 1, GB);
    mail.arrives("inbox", "older", 300, GB);
    mail.arrives("inbox", "oldest", 600, DE);
    assert_eq!(mail.pass(None).marked, 0, "the change of last year is history, and its account is known");
}

#[test]
fn the_word_of_the_person_ends_a_mark() {
    let mail = Home::new("fraud-right");
    mail.arrives("inbox", "one", 3, DE);
    let other = mail.arrives("inbox", "two", 1, GB);
    mail.pass(None);
    let root = mail.dir.folder();
    Answers::save(&root, "me", Answer::Right(other)).unwrap();
    mail.pass(None);
    assert_eq!(mail.marks(), BTreeSet::new());
    mail.arrives("inbox", "three", 0, GB);
    assert_eq!(mail.pass(None).marked, 0, "the account is one of the sender's now");
}

#[test]
fn neither_numbers_nor_addresses_are_kept() {
    let mail = Home::new("fraud-clear");
    mail.arrives("inbox", "one", 3, DE);
    mail.pass(None);
    let text = mail.file(iban::FILE) + &mail.file(MARKS);
    for part in ["dora", "firm", "DE89", "3704", "0532"] {
        assert!(!text.contains(part), "{part} in {text}");
    }
    assert_eq!(mail.ring.names(), [key_name("me")], "the key is in the keyring");
    assert!(key_name("me").ends_with("me/bank-accounts"), "{}", key_name("me"));
}

/// A keyring nobody opened yet.
struct Closed;

impl KeyringStore for Closed {
    fn get(&self, _: &str) -> Result<Option<String>, KeyringError> {
        Err(KeyringError::Denied)
    }
    fn set(&self, _: &str, _: &str) -> Result<(), KeyringError> {
        Err(KeyringError::Denied)
    }
    fn delete(&self, _: &str) -> Result<(), KeyringError> {
        Err(KeyringError::Denied)
    }
}

#[test]
fn a_closed_keyring_ends_the_pass_and_the_mail_is_read_the_next_time() {
    let mail = Home::new("fraud-closed");
    mail.arrives("inbox", "one", 3, DE);
    let root = mail.dir.folder();
    let store = MailStore::new(root.clone());
    assert_eq!(after_sync(&root, "me", &store, None, &Closed, NOW), Ok(Passed::default()));
    assert_eq!(mail.pass(None).read, 1);
}

#[test]
fn a_contact_that_is_gone_is_forgotten() {
    let mail = Home::new("fraud-contact");
    mail.arrives("inbox", "one", 3, DE);
    mail.pass(Some(&["dora@firm.example".to_string()]));
    assert!(!mail.file(iban::FILE).contains("{}"));
    mail.pass(None);
    assert!(!mail.memory().is_empty(), "contacts that were not read forget nobody");
    mail.pass(Some(&[]));
    assert!(mail.memory().is_empty());
}

/// No pass begins anew over a file that is there and cannot be used: an empty memory would take the next account it meets for
/// the sender's own.
#[test]
fn a_file_that_cannot_be_used_ends_the_pass_and_nothing_is_written() {
    for name in [iban::FILE, MARKS, ANSWERS] {
        for text in ["not json", "", "{}", "{\"version\":2,\"new_accounts\":[],\"read_to\":{},\"senders\":{},\"honest\":[],\"right\":[]}"] {
            let mail = Home::new("fraud-broken");
            mail.arrives("inbox", "one", 3, DE);
            mail.pass(None);
            mail.arrives("inbox", "two", 1, GB);
            mail.pass(None);
            assert_eq!(mail.marks().len(), 1);
            let root = mail.dir.folder();
            Answers::save(&root, "me", Answer::Honest("a@b.example".into())).unwrap();
            MailStore::new(account::account_dir(&root, "me")).put(name, text.as_bytes()).unwrap();
            let files = || [iban::FILE, MARKS, ANSWERS].map(|name| mail.file(name));
            let before = files();
            mail.arrives("inbox", "three", 0, DE);
            let ended = after_sync(&root, "me", &MailStore::new(root.clone()), None, &mail.ring, NOW);
            assert!(ended.as_ref().is_err_and(|why| why.starts_with(name)), "{name} with {text}: {ended:?}");
            assert_eq!(files(), before, "{name} with {text}");
        }
    }
}

#[test]
fn whom_the_person_wrote_to_is_known() {
    let dir = TempDir::new("fraud-around");
    let sent = "Message-ID: <a@x.example>\r\nDate: Wed, 30 Sep 2026 10:42:00 +0200\r\nFrom: me@musterbau.example\r\nTo: \"Beispiel, Anna\" <anna@hoffmann.example>\r\nSubject: x\r\n\r\nx\r\n";
    send::file_message(&dir.folder(), "sent", sent.as_bytes(), &[], NOW).unwrap();
    let around = surroundings(&MailStore::new(dir.folder()), &["me@musterbau.example".into()], &[("Bernd Muster".into(), "b@kanzlei.example".into())], &Answers::default());
    let from = |sender: &str, text: &str| look(format!("From: {sender}\r\nSubject: x\r\n\r\n{text}\r\n").as_bytes(), &around, &[]).warning;
    assert!(matches!(from("Anna Beispiel <x@mailbox.example>", "I need gift cards"), Some(Warning::Stranger { .. })), "from Sent");
    assert!(matches!(from("Bernd Muster <x@mailbox.example>", "I need gift cards"), Some(Warning::Stranger { .. })), "from the contacts");
    assert_eq!(from("Anna Beispiel <anna@hoffmann.example>", "I need gift cards"), None);
}

#[test]
fn a_mail_that_makes_itself_old_teaches_nothing() {
    let mail = Home::new("fraud-forged-date");
    mail.arrives("inbox", "one", 30, DE);
    mail.pass(None);
    let forged = mail.arrives_dated("inbox", "two", 0, 60, GB);
    assert_eq!(mail.pass(None).marked, 1, "the server's date counts, not the mail's");
    // read again, much later: the server numbered the folder anew
    let own = MailStore::new(account::account_dir(&mail.dir.folder(), "me"));
    kept::write(&own, &Marks::default()).unwrap();
    let later = |days: i64| after_sync(&mail.dir.folder(), "me", &MailStore::new(mail.dir.folder()), None, &mail.ring, NOW + days * DAY).unwrap();
    assert_eq!(later(100).marked, 0, "nobody is told about an old mail");
    let next = mail.arrives("inbox", "three", 0, GB);
    mail.pass(None);
    assert_eq!(mail.marks(), BTreeSet::from([next]), "and its account is still not the sender's");
    assert!(!mail.marks().contains(&forged));
}

#[test]
fn an_answer_is_added_to_what_others_wrote() {
    let mail = Home::new("fraud-answers");
    let root = mail.dir.folder();
    std::thread::scope(|threads| {
        for n in 0..8 {
            let root = root.clone();
            threads.spawn(move || Answers::save(&root, "me", Answer::Honest(format!("a{n}@b.example"))).unwrap());
        }
    });
    assert_eq!(Answers::read(&root, "me").or_empty().unwrap().honest.len(), 8);
    // a file that cannot be read stays as it is, and the person is told
    MailStore::new(account::account_dir(&root, "me")).put(ANSWERS, b"{ broken").unwrap();
    assert!(Answers::save(&root, "me", Answer::Honest("c@d.example".into())).is_err());
    assert_eq!(mail.file(ANSWERS), "{ broken");
}

#[test]
fn a_backdated_mail_is_not_the_first_of_its_sender() {
    let mail = Home::new("fraud-backdated");
    let forged = mail.arrives_dated("inbox", "forged", 1, 2_000, GB);
    mail.arrives("inbox", "one", 300, DE);
    mail.arrives("inbox", "two", 30, DE);
    assert_eq!(mail.pass(None).marked, 1, "the very first pass too goes by the server's dates");
    assert_eq!(mail.marks(), BTreeSet::from([forged]));
}
