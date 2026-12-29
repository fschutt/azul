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
        done(self.ends(&self.ring, contacts, 0))
    }

    fn ends(&self, ring: &dyn KeyringStore, contacts: Option<&[String]>, days_later: i64) -> Pass {
        after_sync(&self.dir.folder(), "me", &MailStore::new(self.dir.folder()), contacts, ring, NOW + days_later * DAY)
    }

    /// A mail with this body, of today.
    fn arrives_with(&self, id: &str, kind: &str, body: &str) -> String {
        let date = chrono::DateTime::from_timestamp(NOW, 0).unwrap().to_rfc2822();
        let text = format!("Received: from a by b; {date}\r\nMessage-ID: <{id}@firm.example>\r\nDate: {date}\r\nFrom: Dora <dora@firm.example>\r\nTo: me@musterbau.example\r\nSubject: {id}\r\nMIME-Version: 1.0\r\nContent-Type: {kind}; charset=utf-8\r\n\r\n{body}\r\n");
        send::file_message(&self.dir.folder(), "inbox", text.as_bytes(), &[], NOW).unwrap();
        identity(text.as_bytes())
    }

    /// The number of each mail of the inbox, the first one first.
    fn numbers(&self) -> Vec<u32> {
        sync::read_index(&MailStore::new(self.dir.folder()), "inbox").unwrap().into_keys().collect()
    }

    fn looked(&self, uid: u32) -> Looked {
        Marks::read(&self.dir.folder(), "me").or_empty().unwrap().looked(&MailStore::new(self.dir.folder()), "inbox", uid)
    }

    /// The folder's state, as the server's side changes it.
    fn server_says(&self, change: impl Fn(&mut FolderState)) {
        let store = MailStore::new(self.dir.folder());
        let mut state = state_of(&store, "inbox");
        assert!(!state.format.is_empty(), "the folder has a state");
        change(&mut state);
        store.put(&store::state_key("inbox"), state.to_json().as_bytes()).unwrap();
    }

    /// Gives the mail `from` of the inbox the number `to`.
    fn renumber(&self, from: u32, to: u32) {
        let store = MailStore::new(self.dir.folder());
        let mut index = sync::read_index(&store, "inbox").unwrap();
        let mut entry = index.remove(&from).unwrap();
        let path = store::message_key("inbox", 2026, 9, to);
        store.put(&path, &store.get(&entry.path).unwrap()).unwrap();
        store.delete(&entry.path).unwrap();
        (entry.uid, entry.path) = (to, path);
        index.insert(to, entry);
        self.write_index(index);
    }

    /// The last mail of the inbox so many times more.
    fn repeat_last(&self, times: usize) {
        let mut index = sync::read_index(&MailStore::new(self.dir.folder()), "inbox").unwrap();
        let mut entry = index.values().next_back().unwrap().clone();
        for _ in 0..times {
            entry.uid += 1;
            index.insert(entry.uid, entry.clone());
        }
        self.write_index(index);
    }

    fn write_index(&self, index: BTreeMap<u32, IndexEntry>) {
        let store = MailStore::new(self.dir.folder());
        let entries: Vec<IndexEntry> = index.into_values().collect();
        store.put(&store::index_key("inbox"), store::index_to_jsonl(&entries).as_bytes()).unwrap();
    }

    fn beside(&self) -> BTreeSet<String> {
        Marks::read(&self.dir.folder(), "me").or_empty().unwrap().beside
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

fn done(pass: Pass) -> Passed {
    match pass {
        Pass::Done(passed) => passed,
        Pass::NotRun(why) => panic!("the pass did not run: {why}"),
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
    let ended = mail.ends(&Closed, None, 0);
    assert!(matches!(ended, Pass::NotRun(NotRun::KeyringClosed(_))), "{ended:?}");
    let uid = mail.numbers()[0];
    assert_eq!(mail.looked(uid), Looked::NotYet);
    assert_eq!(mail.pass(None).read, 1);
    assert_eq!(mail.looked(uid), Looked::Yes);
}

/// Two AzMails at once: the later one wrote its list over the account that the other had just learned.
#[test]
fn a_pass_does_not_run_beside_that_of_another_azmail() {
    let mail = Home::new("fraud-two");
    mail.arrives("inbox", "one", 3, DE);
    let held = lock(&account::account_dir(&mail.dir.folder(), "me"), MARKS, LOCK_WAIT).unwrap();
    assert_eq!(mail.ends(&mail.ring, None, 0), Pass::NotRun(NotRun::Another));
    drop(held);
    assert_eq!(mail.pass(None).read, 1, "the next one reads the mail");
}

/// A new key would know nobody and take the next account of each sender for their first one.
#[test]
fn a_lost_key_ends_the_pass_until_the_person_starts_a_new_list() {
    let mut mail = Home::new("fraud-key-lost");
    mail.arrives("inbox", "one", 30, DE);
    mail.pass(None);
    mail.ring = MemoryKeyring::new();
    let forged = mail.arrives("inbox", "two", 1, GB);
    assert_eq!(mail.ends(&mail.ring, None, 0), Pass::NotRun(NotRun::KeyLost));
    assert!(mail.ring.names().is_empty(), "no key is made");
    assert_eq!(put_aside(&mail.dir.folder(), "me", NOW), Aside::Done);
    assert_eq!(mail.pass(None), Passed { read: 2, marked: 1 }, "the mail that is here teaches again");
    assert_eq!(mail.marks(), BTreeSet::from([forged]));
    assert_eq!(put_aside(&mail.dir.folder(), "other", NOW), Aside::Done, "nothing to put aside");
}

#[test]
fn a_mail_that_was_not_there_is_read_once_it_is() {
    let mail = Home::new("fraud-not-here");
    mail.arrives("inbox", "one", 3, DE);
    mail.pass(None);
    let forged = mail.arrives("inbox", "two", 1, GB);
    let store = MailStore::new(mail.dir.folder());
    let uid = mail.numbers()[1];
    let path = sync::read_index(&store, "inbox").unwrap()[&uid].path.clone();
    let bytes = store.get(&path).unwrap();
    store.delete(&path).unwrap();
    assert_eq!(mail.pass(None), Passed::default(), "a mail that was not read is not counted");
    assert_eq!(mail.looked(uid), Looked::LeftOut(NotLooked::NotHere));
    store.put(&path, &bytes).unwrap();
    assert_eq!(mail.pass(None), Passed { read: 1, marked: 1 });
    assert_eq!((mail.looked(uid), mail.marks()), (Looked::Yes, BTreeSet::from([forged])));
    assert_eq!(Marks::default().looked(&store, "trash", 1), Looked::OtherFolder);
}

/// White on white beside the new number, or the old one in the mail that is quoted: neither makes the new one known.
#[test]
fn a_known_account_that_nobody_sees_does_not_vouch_for_a_new_one() {
    for (at, body) in [
        format!("<p>Please pay to {GB}</p><p style=\"display:none\">{DE}</p>"),
        format!("<p>Please pay to our new account {GB}</p><blockquote>{DE}</blockquote>"),
    ]
    .iter()
    .enumerate()
    {
        let mail = Home::new(&format!("fraud-hidden-{at}"));
        mail.arrives("inbox", "one", 30, DE);
        mail.pass(None);
        let forged = mail.arrives_with("two", "text/html", body);
        assert_eq!(mail.pass(None).marked, 1, "{body}");
        assert_eq!(mail.marks(), BTreeSet::from([forged]));
        mail.arrives("inbox", "three", 0, GB);
        assert_eq!(mail.pass(None).marked, 1, "and it is not known afterwards");
    }
}

#[test]
fn an_answer_that_quotes_the_persons_own_account_is_not_marked() {
    let mail = Home::new("fraud-own-number");
    mail.arrives("inbox", "one", 30, DE);
    mail.pass(None);
    let sent = format!("Message-ID: <s@musterbau.example>\r\nDate: Wed, 30 Sep 2026 10:42:00 +0200\r\nFrom: me@musterbau.example\r\nTo: dora@firm.example\r\nSubject: x\r\n\r\nPlease pay to {GB}\r\n");
    send::file_message(&mail.dir.folder(), "sent", sent.as_bytes(), &[], NOW).unwrap();
    mail.arrives_with("two", "text/plain", &format!("Paid today.\r\n\r\n> Please pay to {GB}"));
    assert_eq!(mail.pass(None), Passed { read: 1, marked: 0 });
    mail.arrives("inbox", "three", 0, GB);
    assert_eq!(mail.pass(None).marked, 1, "a quote makes it no account of the sender's");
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
            let ended = mail.ends(&mail.ring, None, 0);
            assert!(matches!(&ended, Pass::NotRun(NotRun::Failed(why)) if why.starts_with(name)), "{name} with {text}: {ended:?}");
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
    assert_eq!(done(mail.ends(&mail.ring, None, 100)).marked, 1, "marks that are lost come back");
    let next = mail.arrives("inbox", "three", 0, GB);
    mail.pass(None);
    assert_eq!(mail.marks(), BTreeSet::from([forged, next]), "its account is still not the sender's");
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

/// The person was away for a month: the mail is old when it is compared the first time, and it is as false as on its first day.
#[test]
fn a_mail_that_waited_for_the_pass_is_marked_however_old_it_is() {
    let mail = Home::new("fraud-away");
    mail.arrives("inbox", "one", 90, DE);
    mail.pass(None);
    let forged = mail.arrives("inbox", "two", 30, GB);
    assert_eq!(mail.pass(None).marked, 1);
    assert_eq!(mail.marks(), BTreeSet::from([forged]));
}

/// "Load older mail" brings mail with lower numbers; what this computer files has the highest of all.
#[test]
fn each_mail_counts_and_not_the_highest_number() {
    let mail = Home::new("fraud-numbers");
    mail.arrives("inbox", "one", 30, DE);
    let local = mail.numbers()[0];
    mail.renumber(local, 500);
    mail.server_says(|state| (state.uidvalidity, state.last_uid) = (7, 500));
    mail.pass(None);
    // one that was filed here, with a number above every one of the server's
    mail.arrives("inbox", "report", 0, "nobody");
    assert_eq!(mail.pass(None).read, 1);
    let forged = mail.arrives("inbox", "two", 1, GB);
    let last = mail.numbers()[2];
    mail.renumber(last, 501);
    mail.server_says(|state| state.last_uid = 501);
    assert_eq!(mail.looked(501), Looked::NotYet);
    assert_eq!(mail.pass(None), Passed { read: 1, marked: 1 });
    // older mail that is loaded later is of the time before: it teaches, and marks nothing
    const AT: &str = "AT61 1904 3002 3457 3201";
    mail.arrives("inbox", "older", 400, AT);
    let last = *mail.numbers().last().unwrap();
    mail.renumber(last, 20);
    assert_eq!(mail.looked(20), Looked::NotYet);
    assert_eq!(mail.pass(None), Passed { read: 1, marked: 0 });
    mail.arrives("inbox", "three", 0, AT);
    assert_eq!(mail.pass(None).marked, 0, "an account of last year");
    assert_eq!(mail.marks(), BTreeSet::from([forged]));
    // under another numbering the numbers are other mails
    mail.server_says(|state| state.uidvalidity = 8);
    assert_eq!(mail.looked(20), Looked::NotYet);
    assert_eq!(mail.pass(None).marked, 0);
    assert_eq!(mail.looked(20), Looked::Yes);
}

#[test]
fn runs_of_numbers_hold_what_was_there_and_no_gap() {
    let seen = Seen::of(&FolderState::default(), [1, 2, 3, 7, 9, 10, u32::MAX - 1, u32::MAX].into_iter());
    assert_eq!(seen.mails, [(1, 3), (7, 7), (9, 10), (u32::MAX - 1, u32::MAX)]);
    for there in [1, 2, 3, 7, 9, 10, u32::MAX] {
        assert!(seen.had(there), "{there}");
    }
    for not_there in [0, 4, 6, 8, 11, u32::MAX - 2] {
        assert!(!seen.had(not_there), "{not_there}");
    }
    assert!(!Seen::default().had(0));
}

/// The first pass does not come to an old mail: a new account of these days is not the sender's first one because of it.
#[test]
fn a_recent_account_waits_until_the_older_mail_is_read() {
    let mail = Home::new("fraud-many");
    mail.arrives("inbox", "old", 200, DE);
    mail.arrives("inbox", "many", 100, "nobody");
    mail.repeat_last(MOST_READ - 1);
    let forged = mail.arrives("inbox", "forged", 1, GB);
    assert_eq!(mail.pass(None), Passed { read: MOST_READ, marked: 0 });
    let last = *mail.numbers().last().unwrap();
    assert_eq!(mail.looked(last), Looked::LeftOut(NotLooked::History));
    assert_eq!(mail.pass(None).marked, 1, "the old mail knows another one");
    assert_eq!((mail.looked(last), mail.marks()), (Looked::Yes, BTreeSet::from([forged])));
}

#[test]
fn an_account_beside_the_known_one_is_noted_until_the_person_says_it_is_right() {
    let mail = Home::new("fraud-beside");
    mail.arrives("inbox", "one", 30, DE);
    mail.pass(None);
    let two = mail.arrives("inbox", "two", 1, &format!("{DE} or {GB}"));
    assert_eq!(mail.pass(None), Passed { read: 1, marked: 0 });
    assert_eq!((mail.beside(), mail.marks()), (BTreeSet::from([two.clone()]), BTreeSet::new()));
    let three = mail.arrives("inbox", "three", 0, GB);
    assert_eq!(mail.pass(None).marked, 1, "alone it is a new one still");
    Answers::save(&mail.dir.folder(), "me", Answer::Right(two)).unwrap();
    mail.pass(None);
    assert_eq!((mail.beside(), mail.marks()), (BTreeSet::new(), BTreeSet::from([three])));
    mail.arrives("inbox", "four", 0, GB);
    assert_eq!(mail.pass(None).marked, 0, "now it is one of the sender's");
}

/// A new list is no answer: what is marked stays marked, and what cannot be used at all goes.
#[test]
fn a_new_list_keeps_the_marks_and_ends_a_broken_file_of_answers() {
    let mail = Home::new("fraud-new-list");
    mail.arrives("inbox", "one", 60, DE);
    mail.pass(None);
    let forged = mail.arrives("inbox", "two", 30, GB);
    mail.pass(None);
    let root = mail.dir.folder();
    let own = MailStore::new(account::account_dir(&root, "me"));
    own.put(ANSWERS, b"{ broken").unwrap();
    assert_eq!(put_aside(&root, "me", NOW), Aside::Done);
    assert_eq!(own.get(&format!("{ANSWERS}.old-{NOW}")).unwrap(), b"{ broken");
    mail.pass(None);
    assert_eq!(mail.marks(), BTreeSet::from([forged]), "it is old, and it teaches nothing");
    let next = mail.arrives("inbox", "three", 0, GB);
    mail.pass(None);
    assert!(mail.marks().contains(&next));
    // the file of a newer AzMail is of use to that one
    own.put(MARKS, b"{\"version\":2}").unwrap();
    assert!(matches!(put_aside(&root, "me", NOW + 1), Aside::Failed(why) if why.contains(MARKS)));
    assert_eq!(mail.file(MARKS), "{\"version\":2}");
    assert!(!mail.memory().is_empty(), "nothing else is put aside either");
}

/// The list is made new, the old invoices are gone, and nobody has answered: neither the marked mail nor the next one makes its
/// account the sender's first.
#[test]
fn a_marked_mail_is_not_the_first_of_its_sender() {
    let mail = Home::new("fraud-first-marked");
    mail.arrives("inbox", "one", 60, DE);
    mail.pass(None);
    let forged = mail.arrives("inbox", "two", 30, GB);
    mail.pass(None);
    let mut index = sync::read_index(&MailStore::new(mail.dir.folder()), "inbox").unwrap();
    index.pop_first();
    mail.write_index(index);
    let root = mail.dir.folder();
    assert_eq!(put_aside(&root, "me", NOW), Aside::Done);
    mail.pass(None);
    let next = mail.arrives("inbox", "three", 0, GB);
    assert_eq!(mail.pass(None).marked, 1);
    assert_eq!(mail.marks(), BTreeSet::from([forged, next.clone()]));
    Answers::save(&root, "me", Answer::Right(next)).unwrap();
    mail.pass(None);
    mail.arrives("inbox", "four", 0, GB);
    assert_eq!(mail.pass(None).marked, 0, "the person has said whose it is");
}

/// A mail that lay in Junk was never compared. In a folder that is new it is no old mail when it came after the first pass.
#[test]
fn a_new_folder_makes_no_old_mail_of_what_came_after_the_first_pass() {
    let mail = Home::new("fraud-new-folder");
    mail.arrives("inbox", "one", 60, DE);
    mail.pass(None);
    let own = MailStore::new(account::account_dir(&mail.dir.folder(), "me"));
    let marks = Marks { first_pass: Some(NOW - 40 * DAY), ..Marks::read(&mail.dir.folder(), "me").or_empty().unwrap() };
    kept::write(&own, &marks).unwrap();
    let forged = mail.arrives("Bills", "two", 15, GB);
    assert_eq!(mail.pass(None).marked, 1);
    assert_eq!(mail.marks(), BTreeSet::from([forged]));
    // what came before it is old mail, as in a folder that the computer gets later
    mail.arrives("Archive2024", "three", 50, GB);
    assert_eq!(mail.pass(None).marked, 0);
    mail.arrives("inbox", "four", 0, GB);
    assert_eq!(mail.pass(None).marked, 0);
}

/// A page with one account and a text part with a second one, every month: the person is asked once.
#[test]
fn a_second_account_that_only_the_text_names_is_asked_about_once() {
    let mail = Home::new("fraud-text-part");
    mail.arrives("inbox", "one", 60, DE);
    mail.pass(None);
    let body = format!("<p>Please pay to {DE}</p><p style=\"display:none\">{GB}</p>");
    let two = mail.arrives_with("two", "text/html", &body);
    assert_eq!(mail.pass(None).marked, 1);
    Answers::save(&mail.dir.folder(), "me", Answer::Right(two)).unwrap();
    mail.pass(None);
    mail.arrives_with("three", "text/html", &body);
    assert_eq!((mail.pass(None).marked, mail.marks()), (0, BTreeSet::new()));
    mail.arrives("inbox", "four", 0, GB);
    assert_eq!(mail.pass(None).marked, 1, "where it is seen it is new");
}

/// The words for a picture are what the window shows in its place.
#[test]
fn an_account_in_the_words_for_a_picture_is_marked() {
    let mail = Home::new("fraud-picture");
    mail.arrives("inbox", "one", 60, DE);
    mail.pass(None);
    let body = format!("<noscript>{}</noscript><img src=x alt=\"Please pay to {GB}\">", "filler ".repeat(40));
    mail.arrives_with("two", "text/html", &body);
    assert_eq!(mail.pass(None).marked, 1);
}

/// An answer about a mail that is deleted before the pass ends its mark, and nothing is searched again.
#[test]
fn the_mark_of_a_deleted_mail_ends_with_its_answer() {
    let mail = Home::new("fraud-deleted");
    mail.arrives("inbox", "one", 60, DE);
    mail.pass(None);
    let two = mail.arrives("inbox", "two", 1, GB);
    mail.pass(None);
    let mut index = sync::read_index(&MailStore::new(mail.dir.folder()), "inbox").unwrap();
    index.pop_last();
    mail.write_index(index);
    Answers::save(&mail.dir.folder(), "me", Answer::Right(two)).unwrap();
    mail.pass(None);
    assert_eq!(mail.marks(), BTreeSet::new());
}
