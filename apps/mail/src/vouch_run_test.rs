//! Each mail is looked at once, as it arrives, and nothing the person does later asks anybody.

use super::*;
use crate::{
    send,
    testutil::{MailFolder, TempDir},
    vouch::NoAnswer,
};

/// 2026-09-30T08:42:00Z
const NOW: i64 = 1_790_757_720;
const DAY: i64 = 24 * 60 * 60;

/// Counts the questions; the domain's server says no, so that every new mail with a claim against it asks once.
#[derive(Default)]
struct Asked(Vec<String>);

impl Txt for Asked {
    fn txt(&mut self, name: &str) -> Result<Vec<String>, NoAnswer> {
        self.0.push(name.to_string());
        Ok(vec![String::from("v=DMARC1; p=reject")])
    }
}

fn mail(id: &str, date: &str) -> String {
    format!("Authentication-Results: mx.example.org; dmarc=fail\r\nMessage-ID: <{id}@bank.example>\r\nDate: {date}\r\nFrom: boss@bank.example\r\nTo: ada@example.org\r\nSubject: {id}\r\n\r\nPay today\r\n")
}

const TODAY: &str = "Wed, 30 Sep 2026 10:42:00 +0200";

/// Files `text` in `folder` as a Send/Receive does and returns its number.
fn arrives(dir: &TempDir, folder: &str, text: &str) -> u32 {
    send::file_message(&dir.folder(), folder, text.as_bytes(), &[], NOW).unwrap().uid
}

fn pass(store: &MailStore, seen: &mut Seen, now: i64) -> Vec<String> {
    let mut dns = Asked::default();
    let looked = look(store, seen, "imap.example.org", now, &mut dns).unwrap();
    keep(store, &looked).unwrap();
    dns.0
}

fn found(store: &MailStore, folder: &str, uid: u32) -> Option<Vouch> {
    sync::read_index(store, folder).unwrap()[&uid].vouch.clone()
}

fn denied() -> Option<Vouch> {
    Some(Vouch::Denied(String::from("bank.example")))
}

#[test]
fn a_new_mail_is_looked_at_once() {
    let dir = TempDir::new("vouch-once");
    let store = MailStore::new(dir.folder());
    let mut seen = Seen::default();
    let uid = arrives(&dir, "inbox", &mail("a", TODAY));
    assert_eq!(found(&store, "inbox", uid), None);
    assert_eq!(pass(&store, &mut seen, NOW), ["_dmarc.bank.example"]);
    assert_eq!(found(&store, "inbox", uid), denied());
    for later in [60, DAY, 30 * DAY] {
        assert_eq!(pass(&store, &mut seen, NOW + later), Vec::<String>::new(), "after {later} s");
    }
    assert_eq!(found(&store, "inbox", uid), denied(), "and what was found stays");
}

#[test]
fn a_moved_mail_asks_nobody_again() {
    let dir = TempDir::new("vouch-moved");
    let store = MailStore::new(dir.folder());
    let mut seen = Seen::default();
    let text = mail("a", TODAY);
    arrives(&dir, "inbox", &text);
    assert_eq!(pass(&store, &mut seen, NOW).len(), 1);
    // The server gives a moved mail a new number; the category AzMail wrote into its own file is not there.
    let again = arrives(&dir, "Receipts", &text);
    assert_eq!(pass(&store, &mut seen, NOW + 60), Vec::<String>::new());
    assert_eq!(found(&store, "Receipts", again), denied());
    let tagged = crate::emlheader::set(text.as_bytes(), "X-Azlin-Category", "updates");
    let tagged = arrives(&dir, "archive", &String::from_utf8(tagged).unwrap());
    assert_eq!(pass(&store, &mut seen, NOW + 60), Vec::<String>::new());
    assert_eq!(found(&store, "archive", tagged), denied());
}

#[test]
fn mail_in_junk_asks_nobody_also_when_it_is_moved_to_the_inbox() {
    let dir = TempDir::new("vouch-junk");
    let store = MailStore::new(dir.folder());
    let mut seen = Seen::default();
    for folder in ["spam", "trash", "sent", "drafts"] {
        let text = mail(folder, TODAY);
        let uid = arrives(&dir, folder, &text);
        assert_eq!(pass(&store, &mut seen, NOW), Vec::<String>::new(), "{folder}");
        assert_eq!(found(&store, folder, uid), Some(Vouch::Nothing));
        let moved = arrives(&dir, "inbox", &text);
        assert_eq!(pass(&store, &mut seen, NOW + 2 * DAY), Vec::<String>::new(), "{folder} to the Inbox");
        assert_eq!(found(&store, "inbox", moved), Some(Vouch::Nothing));
    }
}

#[test]
fn a_mail_that_comes_when_it_is_opened_was_noted_before() {
    let dir = TempDir::new("vouch-big");
    let store = MailStore::new(dir.folder());
    let mut seen = Seen::default();
    let uid = arrives(&dir, "inbox", &mail("big", TODAY));
    let path = sync::read_index(&store, "inbox").unwrap()[&uid].path.clone();
    let bytes = store.get(&path).unwrap();
    store.delete(&path).unwrap();
    assert_eq!(pass(&store, &mut seen, NOW), Vec::<String>::new());
    store.put(&path, &bytes).unwrap();
    assert_eq!(pass(&store, &mut seen, NOW + 60), Vec::<String>::new(), "opened: its file is here now");
    assert_eq!(found(&store, "inbox", uid), Some(Vouch::Nothing));
}

#[test]
fn old_mail_is_left_alone() {
    let dir = TempDir::new("vouch-old");
    let store = MailStore::new(dir.folder());
    let mut seen = Seen::default();
    let old = arrives(&dir, "inbox", &mail("old", "Tue, 1 Sep 2026 10:42:00 +0200"));
    assert_eq!(pass(&store, &mut seen, NOW), Vec::<String>::new());
    assert_eq!(found(&store, "inbox", old), None);
}

#[test]
fn another_text_under_the_same_header_is_another_mail() {
    let dir = TempDir::new("vouch-copy");
    let store = MailStore::new(dir.folder());
    let mut seen = Seen::default();
    let text = mail("a", TODAY);
    arrives(&dir, "inbox", &text);
    seen.mails.insert(vouch::identity(text.as_bytes()), Look { at: NOW, vouch: Vouch::Sent(String::from("bank.example")) });
    let forged = arrives(&dir, "inbox", &text.replace("Pay today", "Pay me today"));
    pass(&store, &mut seen, NOW);
    assert_eq!(found(&store, "inbox", forged), denied(), "a mark is not handed on to a changed copy");
}

#[test]
fn a_mail_moved_away_during_the_lookups_gets_no_line_back() {
    let dir = TempDir::new("vouch-race");
    let store = MailStore::new(dir.folder());
    let (first, second) = (arrives(&dir, "inbox", &mail("a", TODAY)), arrives(&dir, "inbox", &mail("b", TODAY)));
    let looked = look(&store, &mut Seen::default(), "imap.example.org", NOW, &mut Asked::default()).unwrap();
    let mut index = sync::read_index(&store, "inbox").unwrap();
    index.remove(&first);
    let left: Vec<IndexEntry> = index.into_values().collect();
    store.put(&store::index_key("inbox"), store::index_to_jsonl(&left).as_bytes()).unwrap();
    assert_eq!(keep(&store, &looked).unwrap(), 1);
    let index = sync::read_index(&store, "inbox").unwrap();
    assert_eq!(index.keys().copied().collect::<Vec<_>>(), [second]);
}

#[test]
fn what_is_remembered_has_an_end() {
    let mut seen = Seen::default();
    for n in 0..(MOST_REMEMBERED as i64 + 50) {
        seen.mails.insert(format!("{n:032x}"), Look { at: NOW - n, vouch: Vouch::Nothing });
    }
    seen.mails.insert(String::from("old"), Look { at: NOW - 9 * DAY, vouch: Vouch::Nothing });
    seen.forget(NOW);
    assert_eq!(seen.mails.len(), MOST_REMEMBERED);
    assert!(seen.mails.contains_key(&format!("{:032x}", 0)) && !seen.mails.contains_key("old"));
    let dir = TempDir::new("vouch-file");
    let store = MailStore::new(dir.folder());
    assert_eq!(Seen::read(&store), Seen::default());
    seen.write(&store).unwrap();
    assert_eq!(Seen::read(&store), seen);
    store.put(FILE, b"{ broken").unwrap();
    assert_eq!(Seen::read(&store), Seen::default());
}

#[test]
fn a_mail_dated_ahead_is_noted_at_once_and_never_asked_for() {
    let dir = TempDir::new("vouch-ahead");
    let store = MailStore::new(dir.folder());
    let mut seen = Seen::default();
    let uid = arrives(&dir, "inbox", &mail("ahead", "Wed, 7 Oct 2026 10:42:00 +0200"));
    for day in 0..12 {
        assert_eq!(pass(&store, &mut seen, NOW + day * DAY), Vec::<String>::new(), "day {day}");
    }
    assert_eq!(found(&store, "inbox", uid), Some(Vouch::Nothing));
}

/// Gmail has every mail in All Mail once more, and its key stands before that of the Inbox.
#[test]
fn a_mail_that_stands_in_all_mail_too_is_looked_at_for_the_inbox() {
    let dir = TempDir::new("vouch-all");
    let store = MailStore::new(dir.folder());
    let text = mail("a", TODAY);
    let (all, inbox) = (arrives(&dir, Role::All.key().unwrap(), &text), arrives(&dir, "inbox", &text));
    assert_eq!(pass(&store, &mut Seen::default(), NOW).len(), 1);
    assert_eq!((found(&store, "inbox", inbox), found(&store, Role::All.key().unwrap(), all)), (denied(), denied()));
}

#[test]
fn of_a_flood_of_mail_all_is_noted_and_only_a_part_asked_for() {
    let dir = TempDir::new("vouch-flood");
    let store = MailStore::new(dir.folder());
    let mut seen = Seen::default();
    let mut lines = Vec::new();
    for n in 0..MOST_PER_FOLDER as u32 + 5 {
        let (path, text) = (format!("mail/inbox/2026/09/{n}.eml"), mail(&n.to_string(), TODAY));
        store.put(&path, text.as_bytes()).unwrap();
        lines.push(crate::message::index_entry(n + 1, text.as_bytes(), &[], Some(NOW), &path));
    }
    arrives(&dir, "inbox", &mail("first", TODAY));
    store.put(&store::index_key("inbox"), store::index_to_jsonl(&lines).as_bytes()).unwrap();
    assert_eq!(pass(&store, &mut seen, NOW).len(), MOST_PER_FOLDER);
    assert!(sync::read_index(&store, "inbox").unwrap().values().all(|entry| entry.vouch.is_some()));
    assert_eq!(pass(&store, &mut seen, NOW + 60), Vec::<String>::new());
}
