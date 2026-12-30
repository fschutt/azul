//! A mailbox is copied, deleted, made again and put back: the same bytes, times, folders and flags.

use std::fs;

use azlin_drop::{frame::frame, Seeded};
use azlin_requests::{Folder as InLetter, Mail};

use super::*;
use crate::{
    fake_jmap::{serve, FakeConnect, Stand, Where},
    jmap::HttpConnect,
    letter,
    rules::{Backlog, MailboxRule, Rules},
    spool::Spool,
    test_storage::{Receipts, Storage, ALL},
    testdir::TestDir,
    time::FixedClock,
};

const ANNA: &str = "anna@example.org";
const T0: u64 = 1_765_300_000;

struct Bed {
    _dir: TestDir,
    stand: Stand,
    clock: FixedClock,
    paths: Paths,
    storage: Storage,
    http: bool,
}

/// One message as it is compared: received, folder path, keywords, bytes.
type Seen = (u64, String, Vec<String>, Vec<u8>);

impl Bed {
    fn new(http: bool) -> Bed {
        let dir = TestDir::new("restore");
        let stand = Stand::new();
        stand.add_account(ANNA, "pw");
        let base = if http { serve(&stand).0 } else { "http://127.0.0.1:1".to_string() };
        let paths = Paths {
            rules: dir.join("rules.json"),
            drop_file: dir.join("drop.json"),
            spool: dir.join("spool"),
            state: dir.join("state"),
        };
        let password_file = dir.join("anna.secret");
        fs::write(&password_file, "pw").unwrap();
        let mut rules = Rules::with_mailboxes(vec![MailboxRule {
            address: ANNA.to_string(),
            login: ANNA.to_string(),
            password_file: password_file.to_string_lossy().to_string(),
            delete_after_sync: true,
            delay_seconds: 0,
            backlog: Backlog::Copy,
        }]);
        rules.jmap = base;
        rules.min_free_bytes = 0;
        fs::write(&paths.rules, rules.to_json()).unwrap();
        let storage = Storage::new(1);
        fs::write(&paths.drop_file, storage.dropped.to_json()).unwrap();
        Bed { _dir: dir, stand, clock: FixedClock::new(T0), paths, storage, http }
    }

    fn connect(&self) -> Box<dyn JmapConnect> {
        if self.http {
            Box::new(HttpConnect)
        } else {
            Box::new(FakeConnect { stand: self.stand.clone() })
        }
    }

    fn engine(&self, seed: &str) -> Engine {
        let mut engine = Engine::new(
            self.paths.clone(),
            Box::new(self.clock.clone()),
            self.connect(),
            Box::new(Seeded::new(seed.as_bytes())),
            Box::new(Receipts),
        )
        .unwrap();
        engine.set_free(Box::new(|_| Some(u64::MAX)));
        engine
    }

    /// What the storage holds: every sealed file of the spool, opened as a device does, with its ack.
    fn take_from_spool(&self) -> Vec<(DropMeta, Vec<u8>)> {
        let spool = Spool::open(&self.paths.spool).unwrap();
        let sender = letter::sender(&self.paths.state, &mut Seeded::new(b"is there already")).unwrap();
        let names = spool.waiting();
        let mut out = Vec::new();
        for name in &names {
            let (mail, message) = self.storage.read_mail(&spool, &names, name);
            out.push((line_of(&mail), message));
            let paper = self.storage.take_in(&spool, name, sender.public(), &ALL);
            spool.write_ack(name, &paper).unwrap();
        }
        out
    }

    fn mails(&self) -> Vec<Seen> {
        let folders = self.stand.with(|s| {
            s.accounts[ANNA].folders.iter().map(|(id, name, role, parent)| (id.clone(), name.clone(), role.clone(), parent.clone())).collect::<Vec<_>>()
        });
        let name = |id: &str| -> String {
            match id {
                "mb-inbox" => "inbox".to_string(),
                "mb-junk" => "junk".to_string(),
                id => {
                    let (_, name, role, parent) = folders.iter().find(|(f, ..)| f == id).unwrap();
                    let own = role.clone().unwrap_or_else(|| name.clone());
                    match parent {
                        Some(p) => format!("{}/{own}", folders.iter().find(|(f, ..)| f == p).unwrap().1),
                        None => own,
                    }
                }
            }
        };
        let mut out: Vec<Seen> = self.stand.with(|s| {
            s.accounts[ANNA].mails.iter().map(|m| (m.received, name(&m.folders[0]), m.keywords.clone(), m.bytes.clone())).collect()
        });
        out.sort();
        out
    }

    fn restore(&self, input: &[u8]) -> Result<Restored, String> {
        run(&self.paths, ANNA, &self.clock, self.connect().as_ref(), &mut &input[..])
    }
}

/// The line that goes before the message when it is put back.
fn line_of(mail: &Mail) -> DropMeta {
    let (folder, place) = match mail.folder() {
        InLetter::Inbox => (Folder::Inbox, None),
        InLetter::Junk => (Folder::Spam, None),
        InLetter::Other(place) => (Folder::Inbox, Some(place.as_str())),
    };
    DropMeta::new(mail.received().as_secs(), folder, mail.flags()).of(mail.mailbox().unwrap(), place)
}

fn fill(bed: &Bed) {
    let stand = &bed.stand;
    stand.add_folder(ANNA, "f-sent", "Gesendete Elemente", Some("sent"), None);
    stand.add_folder(ANNA, "f-work", "Kunden", None, None);
    stand.add_folder(ANNA, "f-sub", "a/b 100%25", None, Some("f-work"));
    stand.deliver(ANNA, Where::Inbox, b"Subject: 1\r\n\r\none\r\n", T0 - 9000);
    stand.deliver(ANNA, Where::Inbox, b"Subject: 2\r\n\r\ntwo\r\n", T0 - 9000);
    stand.deliver(ANNA, Where::Junk, b"Subject: 3\r\n\r\nspam\r\n", T0 - 8000);
    stand.deliver(ANNA, Where::In("f-sent"), b"Subject: 4\n\nno carriage return, \xff bytes\n", T0 - 7000);
    stand.deliver(ANNA, Where::In("f-sub"), b"Subject: 5\r\n\r\n", T0 - 6000);
}

fn there_and_back(http: bool) {
    let bed = Bed::new(http);
    fill(&bed);
    let before = bed.mails();
    assert_eq!(before.len(), 5);
    let mut engine = bed.engine("first");
    let report = engine.pass();
    assert_eq!((report.noticed, report.sealed), (5, 5), "{report:?}");
    let copies = bed.take_from_spool();
    engine.pass();
    drop(engine);
    assert!(copies.iter().all(|(meta, _)| meta.mailbox.as_deref() == Some(ANNA)));

    // the mailbox is deleted and made again, empty
    bed.stand.remove_account(ANNA);
    bed.stand.add_account(ANNA, "pw");
    assert!(bed.mails().is_empty());
    let mut input = Vec::new();
    for (meta, message) in &copies {
        input.extend(frame(meta, message).unwrap());
    }
    let done = bed.restore(&input).unwrap();
    assert_eq!((done.restored, done.present, done.failed), (5, 0, 0), "{done:?}");
    assert_eq!(bed.mails(), before);

    // a second run changes nothing
    let done = bed.restore(&input).unwrap();
    assert_eq!((done.restored, done.present, done.failed), (0, 5, 0), "{done:?}");
    assert_eq!(bed.mails(), before);

    // the copy program leaves what was put back: no second copy, no deleting, although the rule deletes at once
    let mut engine = bed.engine("second");
    for _ in 0..3 {
        bed.clock.advance(3600);
        let report = engine.pass();
        assert_eq!((report.noticed, report.sealed, report.deleted), (0, 0, 0), "{report:?}");
    }
    assert_eq!(bed.mails(), before);
    // and new mail is copied as always
    bed.stand.deliver(ANNA, Where::Inbox, b"Subject: 6\r\n\r\nsix\r\n", bed.clock.now());
    let report = engine.pass();
    assert_eq!((report.noticed, report.sealed), (1, 1), "{report:?}");
}

#[test]
fn a_deleted_mailbox_comes_back_the_same() {
    there_and_back(false);
}

#[test]
fn a_deleted_mailbox_comes_back_the_same_over_http() {
    there_and_back(true);
}

/// A run that stopped after the import and before its line in the journal: the next run sees the message
/// and makes the line good, so the copy program does not take it for new mail that it may delete.
#[test]
fn a_run_that_stopped_is_run_again() {
    let bed = Bed::new(false);
    let message = b"Subject: x\r\n\r\nx\r\n";
    bed.stand.deliver(ANNA, Where::Inbox, message, T0 - 50);
    let input = frame(&DropMeta::new(T0 - 50, Folder::Inbox, &[]), message).unwrap();
    let done = bed.restore(&input).unwrap();
    assert_eq!((done.restored, done.present), (0, 1));
    let mut engine = bed.engine("after");
    let report = engine.pass();
    assert_eq!((report.noticed, report.deleted), (0, 0), "{report:?}");
}

#[test]
fn an_input_that_is_cut_or_wrong_is_refused_and_what_came_before_it_stays() {
    let bed = Bed::new(false);
    let good = frame(&DropMeta::new(T0 - 50, Folder::Inbox, &[]), b"Subject: x\r\n\r\nx\r\n").unwrap();
    let mut cut = good.clone();
    cut.extend(&frame(&DropMeta::new(T0 - 40, Folder::Inbox, &[]), b"Subject: y\r\n\r\ny\r\n").unwrap()[..70]);
    assert!(matches!(bed.restore(&cut).err().as_deref(), Some("frame-cut" | "frame-bad")));
    assert_eq!(bed.mails().len(), 1);
    assert_eq!(bed.restore(b"{\"len\":1}\n1").err().as_deref(), Some("frame-bad"));
    let huge = format!("{{\"len\":{},\"meta\":{{\"v\":1,\"received\":1,\"folder\":\"Inbox\"}}}}\n", MAX_MESSAGE_BYTES + 1);
    assert_eq!(bed.restore(huge.as_bytes()).err().as_deref(), Some("frame-bad"));
    assert_eq!(bed.restore(&vec![b'x'; MAX_LINE_BYTES + 2]).err().as_deref(), Some("frame-bad"));
}

#[test]
fn nothing_is_put_back_while_the_copy_program_runs_or_for_an_unknown_mailbox() {
    let bed = Bed::new(false);
    let held = lock_state(&bed.paths.state).unwrap();
    assert_eq!(bed.restore(b"").err().as_deref(), Some("busy"));
    drop(held);
    let connect = bed.connect();
    let answer = run(&bed.paths, "ben@example.org", &bed.clock, connect.as_ref(), &mut &b""[..]);
    assert_eq!(answer.err().as_deref(), Some("mailbox-unknown"));
}
