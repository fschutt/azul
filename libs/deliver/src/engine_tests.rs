//! The engine against a Stalwart stand-in: new mail, old mail, the acks, the delete rule, and what
//! goes wrong. The sealed files are opened with the key of the request, as a device would.

use std::{cell::RefCell, fs, path::PathBuf, time::SystemTime};

use azlin_content::{pack::pack_name, PackName};
use azlin_drop::{
    handover::{name_of_sealed, FILE_CHANGED},
    ErrNote, Seeded,
};
use azlin_regbase::{RequestId, SignerPublic};
use azlin_requests::{Folder, Mail, PIECE_MOST};
use serde_json::json;

use crate::{
    engine::{Engine, PassReport, Paths},
    fake_jmap::{FakeConnect, Stand, Where},
    journal::{At, Event, Journal, PieceLine, Step},
    letter,
    proof::MAP_FILE,
    rules::{mailbox_id, Backlog, MailboxRule, Rules},
    spool::Spool,
    status,
    test_storage::{Storage, ALL},
    testdir::TestDir,
    time::{Clock, FixedClock},
};

const T0: u64 = 1_765_300_000;
const ADDRESS: &str = "anna@example.org";
const DAY: u64 = 86_400;

struct Harness {
    dir: TestDir,
    stand: Stand,
    clock: FixedClock,
    engine: Engine,
    /// The storage that `drop.json` names.
    storage: RefCell<Storage>,
    paths: Paths,
    restarts: u32,
}

impl Harness {
    fn id(&self) -> String {
        mailbox_id(ADDRESS)
    }

    fn pass(&mut self) -> PassReport {
        self.engine.pass()
    }

    fn restart(&mut self) {
        self.restarts += 1;
        let entropy = Seeded::new(format!("engine run {}", self.restarts).as_bytes());
        self.engine = Engine::new(
            self.paths.clone(),
            Box::new(self.clock.clone()),
            Box::new(FakeConnect {
                stand: self.stand.clone(),
            }),
            Box::new(entropy),
        )
        .unwrap();
        self.engine.set_free(Box::new(|_| Some(u64::MAX)));
    }

    fn rewrite_rules(&self, change: impl FnOnce(&mut Rules)) {
        let mut rules = Rules::parse(&fs::read(&self.paths.rules).unwrap())
            .unwrap()
            .rules;
        change(&mut rules);
        fs::write(&self.paths.rules, rules.to_json()).unwrap();
    }

    fn sealed_names(&self) -> Vec<String> {
        let mut names = Vec::new();
        for entry in fs::read_dir(&self.paths.spool).unwrap().flatten() {
            let file_name = entry.file_name();
            if let Some(name) = name_of_sealed(file_name.to_str().unwrap()) {
                names.push(name.to_string());
            }
        }
        names.sort();
        names
    }

    fn spool(&self) -> Spool {
        Spool::open(&self.paths.spool).unwrap()
    }

    /// The public key with which the server signs its mails.
    fn sender(&self) -> SignerPublic {
        letter::sender(&self.paths.state, &mut Seeded::new(b"is there already")).unwrap().public().clone()
    }

    /// What `azdrive sync` does with every piece that has no ack: it goes to the storage, and all three servers sign.
    fn azdrive(&self) {
        self.azdrive_signed_by(&ALL);
    }

    fn azdrive_signed_by(&self, servers: &[u32]) {
        for name in self.spool().waiting() {
            self.upload(&name, servers);
        }
    }

    fn upload(&self, name: &str, servers: &[u32]) {
        let paper = self.storage.borrow().take_in(&self.spool(), name, &self.sender(), servers);
        self.spool().write_ack(name, &paper).unwrap();
    }

    fn has_ack(&self, name: &str) -> bool {
        self.paths.spool.join(format!("{name}.ack")).exists()
    }

    /// A device opens the mail that this piece of the spool belongs to.
    fn open(&self, name: &str) -> (Mail, Vec<u8>) {
        self.storage.borrow().read_mail(&self.spool(), &self.sealed_names(), name)
    }

    /// The pieces of a message as the journal names them.
    fn pieces(&self, email: &str) -> Vec<PieceLine> {
        let item = self.engine.journal().item(&self.id(), email).unwrap();
        item.pieces.iter().map(|piece| PieceLine { drop: piece.drop, hash: piece.hash }).collect()
    }

    fn deliver(&self, bytes: &[u8]) -> String {
        self.stand
            .deliver(ADDRESS, Where::Inbox, bytes, self.clock.now())
    }

    fn step_of(&self, email: &str) -> Option<Step> {
        self.engine
            .journal()
            .item(&self.id(), email)
            .map(|i| i.step)
    }

    fn status(&self) -> status::Status {
        status::read(&self.paths.state).unwrap()
    }
}

fn harness_with(old_mails: usize, backlog: Backlog, delete: bool, delay: u64) -> Harness {
    let dir = TestDir::new("engine");
    let stand = Stand::new();
    stand.add_account(ADDRESS, "pw");
    for n in 0..old_mails {
        stand.deliver(
            ADDRESS,
            Where::Inbox,
            format!("Subject: old {n}\r\n\r\nold mail {n}\r\n").as_bytes(),
            T0 - 10_000 + n as u64,
        );
    }
    let paths = Paths {
        rules: dir.join("rules.json"),
        drop_file: dir.join("drop.json"),
        spool: dir.join("spool"),
        state: dir.join("state"),
    };
    let password_file = dir.join("anna.secret");
    fs::write(&password_file, "pw\n").unwrap();
    let rule = MailboxRule {
        address: ADDRESS.to_string(),
        login: ADDRESS.to_string(),
        password_file: password_file.to_string_lossy().to_string(),
        delete_after_sync: delete,
        delay_seconds: delay,
        backlog,
    };
    let rules = Rules::with_mailboxes(vec![rule]);
    fs::write(&paths.rules, rules.to_json()).unwrap();
    let storage = Storage::new(1);
    fs::write(&paths.drop_file, storage.dropped.to_json()).unwrap();
    let clock = FixedClock::new(T0);
    let mut engine = Engine::new(
        paths.clone(),
        Box::new(clock.clone()),
        Box::new(FakeConnect {
            stand: stand.clone(),
        }),
        Box::new(Seeded::new(b"engine run 0")),
    )
    .unwrap();
    // The disk of the machine that runs the test is not what is tested.
    engine.set_free(Box::new(|_| Some(u64::MAX)));
    Harness {
        dir,
        stand,
        clock,
        engine,
        storage: RefCell::new(storage),
        paths,
        restarts: 0,
    }
}

fn harness() -> Harness {
    harness_with(0, Backlog::Undecided, true, DAY)
}

/// A harness whose rule deletes at once, with one new message that is sealed and waits in the spool.
fn one_sealed(message: &[u8]) -> (Harness, String) {
    let mut h = harness_with(0, Backlog::Undecided, true, 0);
    h.pass();
    h.clock.advance(1);
    let email = h.deliver(message);
    h.pass();
    assert_eq!(h.step_of(&email), Some(Step::Sealed));
    (h, email)
}

/// The rule: a mail leaves the mail server only when so many different servers of the storage have signed that they hold it as
/// the map of the storage asks for. Here it asks for two of three.
#[test]
fn no_mail_is_deleted_at_the_old_provider_before_enough_receipts() {
    let (mut h, email) = one_sealed(b"Subject: x\r\n\r\ny\r\n");
    let name = h.sealed_names().remove(0);
    // one server has signed, one server has signed five times, and server 9 is not in the map
    for servers in [&[1][..], &[1, 1, 1, 1, 1], &[1, 9]] {
        h.azdrive_signed_by(servers);
        let report = h.pass();
        assert_eq!((report.verified, report.deleted), (0, 0), "{servers:?}: {report:?}");
        let said = report.errors.iter().any(|e| *e == format!("ack-too-few:{name}") || *e == format!("ack-bad:{name}"));
        assert!(said, "{servers:?}: {report:?}");
        assert!(h.stand.has(ADDRESS, &email), "{servers:?}");
        assert!(!h.has_ack(&name), "the upload side asks the storage again");
        assert_eq!(h.sealed_names(), std::slice::from_ref(&name), "the copy here stays too");
    }
    h.azdrive_signed_by(&[1, 3]);
    let report = h.pass();
    assert_eq!((report.verified, report.deleted), (1, 1), "{report:?}");
    assert!(!h.stand.has(ADDRESS, &email));
    assert!(h.sealed_names().is_empty());
}

/// Another key for a request that this server knows can only come from somebody who wants to read the mails. Nothing is sealed to it, and
/// also a mail that is stored already stays until a person has looked at it.
#[test]
fn an_uploader_never_takes_a_second_key_for_his_request() {
    let mut h = harness_with(0, Backlog::Undecided, true, DAY);
    h.pass();
    h.clock.advance(1);
    let stored = h.deliver(b"Subject: stored\r\n\r\nx\r\n");
    h.pass();
    h.azdrive();
    assert_eq!(h.pass().verified, 1);

    let right = h.storage.borrow().dropped.clone();
    let mut wrong = right.clone();
    wrong.key = Storage::new(9).dropped.key;
    fs::write(&h.paths.drop_file, wrong.to_json()).unwrap();
    h.clock.advance(DAY);
    let new = h.deliver(b"Subject: new\r\n\r\nx\r\n");
    for _ in 0..2 {
        let report = h.pass();
        assert_eq!(report.waiting.as_deref(), Some("request-key-changed"));
        assert_eq!((report.sealed, report.deleted), (0, 0), "{report:?}");
        assert!(h.stand.has(ADDRESS, &stored) && h.stand.has(ADDRESS, &new));
        assert!(h.sealed_names().is_empty());
        assert_eq!(h.status().waiting.as_deref(), Some("request-key-changed"));
        h.restart();
    }

    fs::write(&h.paths.drop_file, right.to_json()).unwrap();
    let report = h.pass();
    assert_eq!((report.sealed, report.deleted), (1, 1), "with the right key it goes on: {report:?}");
    assert!(h.stand.has(ADDRESS, &new) && !h.stand.has(ADDRESS, &stored));
    // a new request has a key of its own
    let mut another = right;
    another.place.request = RequestId::from_bytes([77; 16]);
    another.key = wrong.key;
    fs::write(&h.paths.drop_file, another.to_json()).unwrap();
    assert_eq!(h.pass().waiting, None);
}

/// A mail of more than 4 MiB lies in the storage in several pieces, and each of them has receipts of its own.
#[test]
fn a_mail_with_one_piece_missing_is_not_deleted() {
    let message = [b"Subject: a film\r\n\r\n".to_vec(), vec![b'x'; 2 * PIECE_MOST]].concat();
    for missing in 0..3 {
        let (mut h, email) = one_sealed(&message);
        let names: Vec<String> = h.pieces(&email).iter().map(|piece| piece.drop.to_string()).collect();
        assert_eq!(names.len(), 3);
        assert_eq!(h.open(&names[0]).1, message);
        for name in names.iter().filter(|name| **name != names[missing]) {
            h.upload(name, &ALL);
        }
        for _ in 0..3 {
            let report = h.pass();
            assert_eq!((report.verified, report.deleted), (0, 0), "piece {missing}: {report:?}");
            h.clock.advance(DAY);
        }
        assert_eq!(h.sealed_names(), std::slice::from_ref(&names[missing]), "only this one waits");
        // the journal still knows it after a rotation and a restart
        h.engine.set_rotate_bytes(1);
        h.pass();
        h.restart();
        h.pass();
        assert!(h.stand.has(ADDRESS, &email), "piece {missing}");
        assert_eq!(h.step_of(&email), Some(Step::Sealed), "piece {missing}");
        h.upload(&names[missing], &ALL);
        let report = h.pass();
        assert_eq!((report.verified, report.deleted), (1, 1), "piece {missing}: {report:?}");
    }
}

/// Whoever took over the program that uploads can put any receipts there that the storage ever gave to anybody.
#[test]
fn receipts_for_something_else_delete_nothing_and_the_mail_is_sealed_again() {
    let hash_of = |h: &Harness, name: &str| pack_name(&h.spool().read_sealed(name, u64::MAX).unwrap());
    let other_bytes = |h: &Harness, _: PackName, name: &str| {
        h.storage.borrow().paper(name.parse().unwrap(), pack_name(b"something else"), &ALL)
    };
    let other_name = |h: &Harness, hash: PackName, _: &str| h.storage.borrow().paper("ab".repeat(16).parse().unwrap(), hash, &ALL);
    let other_space = |_: &Harness, hash: PackName, name: &str| Storage::new(2).paper(name.parse().unwrap(), hash, &ALL);
    type Forged = fn(&Harness, PackName, &str) -> Vec<u8>;
    for (what, forged) in [("bytes", other_bytes as Forged), ("name", other_name), ("space", other_space)] {
        let (mut h, email) = one_sealed(b"Subject: x\r\n\r\ny\r\n");
        let name = h.sealed_names().remove(0);
        let paper = forged(&h, hash_of(&h, &name), &name);
        h.spool().write_ack(&name, &paper).unwrap();
        let report = h.pass();
        assert_eq!((report.verified, report.deleted), (0, 0), "{what}: {report:?}");
        assert!(report.errors.iter().any(|e| e.starts_with("ack-mismatch:")), "{what}: {report:?}");
        assert!(h.stand.has(ADDRESS, &email), "{what}");
        let again = h.sealed_names();
        assert_eq!(again.len(), 1, "{what}");
        assert_ne!(again[0], name, "{what}: what the storage has under the old name is not the message");
        assert_eq!(h.open(&again[0]).1, b"Subject: x\r\n\r\ny\r\n", "{what}");
        h.azdrive();
        let report = h.pass();
        assert_eq!((report.verified, report.deleted), (1, 1), "{what}: {report:?}");
    }
}

/// A server that was taken out of the storage is still in an older map, and its key may be in the wrong hands.
#[test]
fn an_older_map_or_a_second_one_with_the_same_number_deletes_nothing() {
    let (mut h, first) = one_sealed(b"Subject: x\r\n\r\ny\r\n");
    let older = h.storage.borrow().servers.clone();
    h.storage.borrow_mut().servers.next_map();
    let newer = h.storage.borrow().servers.clone();
    let mut another = newer.clone();
    another.another_map_with_this_number();
    h.azdrive();
    assert_eq!(h.pass().deleted, 1);
    assert!(!h.stand.has(ADDRESS, &first));
    h.clock.advance(1);
    let email = h.deliver(b"Subject: z\r\n\r\nz\r\n");
    h.pass();
    for (handed_out, code) in [(older, "map-old:"), (another, "map-two-with-one-number:")] {
        h.storage.borrow_mut().servers = handed_out;
        h.restart();
        h.azdrive();
        let report = h.pass();
        assert_eq!((report.verified, report.deleted), (0, 0), "{report:?}");
        assert!(report.errors.iter().any(|e| e.starts_with(code)), "{report:?}");
        assert!(h.stand.has(ADDRESS, &email));
    }
    h.storage.borrow_mut().servers = newer;
    h.storage.borrow_mut().servers.next_map();
    h.azdrive();
    assert_eq!(h.pass().deleted, 1);
}

/// The file that says which map is the newest is broken: this program cannot see an older one now, so no paper counts.
#[test]
fn a_file_of_the_newest_map_that_cannot_be_read_stops_the_deletion() {
    let (mut h, email) = one_sealed(b"Subject: x\r\n\r\ny\r\n");
    let name = h.sealed_names().remove(0);
    h.azdrive();
    fs::write(h.paths.state.join(MAP_FILE), "{").unwrap();
    let report = h.pass();
    assert_eq!((report.verified, report.deleted), (0, 0), "{report:?}");
    assert!(report.errors.contains(&"map-file-unreadable".to_string()), "{report:?}");
    assert!(h.stand.has(ADDRESS, &email) && h.has_ack(&name), "nothing is asked again, it would say the same");
    fs::remove_file(h.paths.state.join(MAP_FILE)).unwrap();
    assert_eq!(h.pass().deleted, 1);
}

/// The storage takes a later piece only when the first one is there. So when the first one is written last, a stop in between
/// leaves nothing of the mail there.
#[test]
fn a_stop_between_two_pieces_seals_the_whole_message_again() {
    let message = vec![b'x'; PIECE_MOST + 1];
    let (mut h, email) = one_sealed(&message);
    let before = h.pieces(&email);
    assert_eq!(before.len(), 2);
    // as the stop left it: the line `sealing`, and the file of the first piece is missing
    let mut journal = Journal::open(&h.paths.state).unwrap();
    journal.append(&Event::new(T0 + 2, &h.id(), Step::Sealing).email(&email).hash("00").pieces(before.clone())).unwrap();
    drop(journal);
    fs::remove_file(h.paths.spool.join(format!("{}.azx", before[0].drop))).unwrap();
    h.restart();
    h.pass();
    assert_eq!(h.step_of(&email), Some(Step::Sealed));
    let after = h.pieces(&email);
    assert_eq!(after.len(), 2);
    assert!(before.iter().all(|old| after.iter().all(|new| new.drop != old.drop)));
    assert_eq!(h.sealed_names().len(), 2, "the file of the old second piece is gone");
    assert_eq!(h.open(&after[0].drop.to_string()).1, message);
}

#[test]
fn new_mail_is_sealed_and_a_device_opens_it() {
    let mut h = harness();
    let first = h.pass();
    assert_eq!(first, PassReport::default());
    h.clock.advance(60);
    let message = b"From: bob@example.org\r\nSubject: hello\r\n\r\nthe text\r\n";
    let email = h.deliver(message);
    let report = h.pass();
    assert_eq!((report.noticed, report.sealed), (1, 1), "{report:?}");
    assert_eq!(h.step_of(&email), Some(Step::Sealed));
    let names = h.sealed_names();
    assert_eq!(names.len(), 1);
    let (mail, plain) = h.open(&names[0]);
    assert_eq!(plain, message);
    assert_eq!((mail.received().as_secs(), mail.folder()), (T0 + 60, &Folder::Inbox));
    assert_eq!(mail.flags(), ["$seen".to_string()]);
    assert!(
        h.stand.has(ADDRESS, &email),
        "nothing is deleted before the drive has it"
    );
}

#[test]
fn a_message_in_junk_is_marked_as_spam() {
    let mut h = harness();
    h.pass();
    h.clock.advance(5);
    h.stand.deliver(
        ADDRESS,
        Where::Junk,
        b"Subject: win\r\n\r\nmoney\r\n",
        h.clock.now(),
    );
    h.stand.deliver(
        ADDRESS,
        Where::Other,
        b"Subject: draft\r\n\r\nnot read\r\n",
        h.clock.now(),
    );
    let report = h.pass();
    assert_eq!(
        report.sealed, 1,
        "only the inbox and junk are read: {report:?}"
    );
    let (mail, _) = h.open(&h.sealed_names()[0]);
    assert_eq!(mail.folder(), &Folder::Junk);
}

#[test]
fn the_ack_verifies_the_message_and_it_is_deleted_after_the_delay() {
    let mut h = harness();
    h.pass();
    h.clock.advance(10);
    let email = h.deliver(b"Subject: a\r\n\r\nb\r\n");
    h.pass();
    h.azdrive();
    let report = h.pass();
    assert_eq!(report.verified, 1, "{report:?}");
    assert_eq!(h.step_of(&email), Some(Step::Verified));
    assert!(
        h.sealed_names().is_empty(),
        "the files go once the journal says verified"
    );
    assert!(h.stand.has(ADDRESS, &email), "the delay has not passed");
    h.clock.advance(DAY - 1);
    h.pass();
    assert!(h.stand.has(ADDRESS, &email), "one second early");
    h.clock.advance(1);
    let report = h.pass();
    assert_eq!(report.deleted, 1, "{report:?}");
    assert!(!h.stand.has(ADDRESS, &email));
    assert_eq!(h.step_of(&email), Some(Step::Deleted));
    assert_eq!(h.status().mailboxes[0].counts.deleted, 1);
}

#[test]
fn a_delay_of_zero_deletes_in_the_pass_that_verifies() {
    let mut h = harness_with(0, Backlog::Undecided, true, 0);
    h.pass();
    h.clock.advance(1);
    let email = h.deliver(b"Subject: x\r\n\r\ny\r\n");
    h.pass();
    h.azdrive();
    let report = h.pass();
    assert_eq!((report.verified, report.deleted), (1, 1), "{report:?}");
    assert!(!h.stand.has(ADDRESS, &email));
}

/// The sync side sees that a file is not the one that the question speaks of, and says so.
#[test]
fn a_file_that_was_exchanged_in_the_spool_is_sealed_again() {
    let (mut h, email) = one_sealed(b"Subject: x\r\n\r\ny\r\n");
    let name = h.sealed_names().remove(0);
    fs::write(h.paths.spool.join(format!("{name}.azx")), b"something else").unwrap();
    let note = ErrNote { code: FILE_CHANGED.to_string(), at: 1, tries: 1 };
    h.spool().write_note(&name, &note.to_json()).unwrap();
    let report = h.pass();
    assert_eq!((report.verified, report.deleted), (0, 0), "{report:?}");
    assert!(h.stand.has(ADDRESS, &email));
    let again = h.sealed_names();
    assert_eq!(again.len(), 1);
    assert_ne!(again[0], name);
    assert_eq!(h.open(&again[0]).1, b"Subject: x\r\n\r\ny\r\n");
    h.azdrive();
    let report = h.pass();
    assert_eq!((report.verified, report.deleted), (1, 1), "{report:?}");
}

/// The same exchange in the moment after a crash, when the journal has no line yet that the file is there, and
/// after a rotation of the journal.
#[test]
fn an_exchanged_file_is_not_taken_for_the_message_after_a_crash_or_a_rotation() {
    let mut h = harness_with(0, Backlog::Undecided, true, 0);
    h.pass();
    h.clock.advance(1);
    let email = h.deliver(b"Subject: x\r\n\r\ny\r\n");
    h.pass();
    let name = h.sealed_names().remove(0);
    let mut journal = Journal::open(&h.paths.state).unwrap();
    let pieces = h.pieces(&email);
    assert_eq!(pieces.len(), 1);
    journal.append(&Event::new(T0 + 2, &h.id(), Step::Sealing).email(&email).pieces(pieces.clone())).unwrap();
    assert!(journal.rotate_if_over(0, T0 + 3).unwrap());
    let kept = &journal.item(&h.id(), &email).unwrap().pieces[0];
    assert_eq!((kept.drop, kept.hash, kept.at), (pieces[0].drop, pieces[0].hash, At::Spool));
    drop(journal);
    fs::write(h.paths.spool.join(format!("{name}.azx")), b"something else").unwrap();
    h.restart();
    h.pass();
    assert_eq!(h.open(&h.sealed_names()[0]).1, b"Subject: x\r\n\r\ny\r\n");
    assert!(h.stand.has(ADDRESS, &email));
}

#[test]
fn an_ack_that_is_no_paper_is_not_believed() {
    let (mut h, email) = one_sealed(b"Subject: x\r\n\r\ny\r\n");
    let name = h.sealed_names().remove(0);
    // the second is the word of the upload side, which was enough in the first version of the spool
    for text in ["not json", "{\"object\":\"x\",\"size\":1,\"sha256\":\"00\",\"at\":1}", ""] {
        h.spool().write_ack(&name, text.as_bytes()).unwrap();
        let report = h.pass();
        assert_eq!((report.verified, report.deleted), (0, 0), "{text:?}: {report:?}");
        assert!(report.errors.iter().any(|e| e == &format!("ack-bad:{name}")), "{text:?}: {report:?}");
        assert!(h.stand.has(ADDRESS, &email) && !h.has_ack(&name), "{text:?}");
    }
}

#[test]
fn when_the_rule_says_keep_nothing_is_deleted() {
    let mut h = harness_with(0, Backlog::Undecided, false, 0);
    h.pass();
    h.clock.advance(1);
    let email = h.deliver(b"Subject: x\r\n\r\ny\r\n");
    h.pass();
    h.azdrive();
    h.pass();
    h.clock.advance(10 * DAY);
    let report = h.pass();
    assert_eq!(report.deleted, 0);
    assert!(h.stand.has(ADDRESS, &email));
    let mailbox = &h.status().mailboxes[0];
    assert_eq!((mailbox.counts.kept, mailbox.counts.verified), (1, 0));
    assert_eq!(
        h.stand.with(|s| s.faults.destroy_calls),
        0,
        "no destroy was even asked for"
    );
}

/// A link that leads to itself stands for a disk that does not answer.
#[cfg(unix)]
#[test]
fn a_flag_that_cannot_be_looked_at_holds() {
    let h = harness_with(0, Backlog::Undecided, true, 0);
    fs::create_dir_all(&h.paths.state).unwrap();
    assert!(!h.engine.held(&h.id()));
    for flag in [h.paths.hold(None), h.paths.hold(Some(&h.id()))] {
        std::os::unix::fs::symlink(&flag, &flag).unwrap();
        assert!(h.engine.held(&h.id()));
        fs::remove_file(flag).unwrap();
    }
}

#[test]
fn a_hold_flag_stops_deleting_and_releasing_it_goes_on() {
    let mut h = harness_with(0, Backlog::Undecided, true, 0);
    h.pass();
    h.clock.advance(1);
    let email = h.deliver(b"Subject: x\r\n\r\ny\r\n");
    h.pass();
    h.azdrive();
    fs::write(h.paths.hold(None), "held").unwrap();
    let report = h.pass();
    assert_eq!((report.verified, report.deleted), (1, 0), "{report:?}");
    assert!(h.stand.has(ADDRESS, &email));
    assert!(h.status().mailboxes[0].held);
    fs::remove_file(h.paths.hold(None)).unwrap();
    fs::write(h.paths.hold(Some(&h.id())), "held").unwrap();
    assert_eq!(h.pass().deleted, 0, "the flag of the mailbox holds too");
    fs::remove_file(h.paths.hold(Some(&h.id()))).unwrap();
    assert_eq!(h.pass().deleted, 1);
    assert!(!h.stand.has(ADDRESS, &email));
}

#[test]
fn a_refused_destroy_leaves_the_message_verified() {
    let mut h = harness_with(0, Backlog::Undecided, true, 0);
    h.pass();
    h.clock.advance(1);
    let email = h.deliver(b"Subject: x\r\n\r\ny\r\n");
    h.pass();
    h.azdrive();
    h.stand.with(|s| s.faults.refuse_destroy = true);
    let report = h.pass();
    assert_eq!(report.deleted, 0);
    assert!(
        report.errors.iter().any(|e| e.starts_with("jmap-refused:")),
        "{report:?}"
    );
    assert!(h.stand.has(ADDRESS, &email));
    assert_eq!(h.step_of(&email), Some(Step::Verified));
    h.stand.with(|s| s.faults.refuse_destroy = false);
    assert_eq!(h.pass().deleted, 1);
}

#[test]
fn a_cut_download_is_tried_again_in_the_next_pass() {
    let mut h = harness();
    h.pass();
    h.clock.advance(1);
    let email = h.deliver(b"Subject: x\r\n\r\ny\r\n");
    h.stand.with(|s| s.faults.cut_downloads = 1);
    let report = h.pass();
    assert!(report.down, "{report:?}");
    assert_eq!(report.errors, vec![format!("jmap-down:{}", h.id())]);
    assert_eq!(report.exit_hint(), 75);
    assert_eq!(h.step_of(&email), Some(Step::Seen));
    assert!(h.sealed_names().is_empty());
    assert_eq!(h.status().mailboxes[0].jmap, "down");
    let report = h.pass();
    assert_eq!(report.sealed, 1, "{report:?}");
    assert_eq!(h.status().mailboxes[0].jmap, "ok");
}

#[test]
fn a_download_that_keeps_failing_is_given_up_and_the_message_stays() {
    let mut h = harness();
    h.pass();
    h.clock.advance(1);
    let email = h.deliver(b"Subject: x\r\n\r\ny\r\n");
    h.stand.with(|s| s.faults.broken_downloads = true);
    for _ in 0..4 {
        assert_eq!(h.pass().errors.len(), 0);
        assert_eq!(h.step_of(&email), Some(Step::Seen));
    }
    let report = h.pass();
    assert_eq!(report.errors, vec![format!("download-failed:{}", h.id())]);
    assert_eq!(h.step_of(&email), Some(Step::Failed));
    assert!(h.stand.has(ADDRESS, &email));
    assert_eq!(h.status().mailboxes[0].counts.failed, 1);
}

#[test]
fn a_restart_does_not_seal_the_same_message_again() {
    let mut h = harness();
    h.pass();
    h.clock.advance(1);
    h.deliver(b"Subject: x\r\n\r\ny\r\n");
    h.pass();
    let downloads = h.stand.with(|s| s.faults.downloads);
    h.restart();
    let report = h.pass();
    assert_eq!((report.noticed, report.sealed), (0, 0), "{report:?}");
    assert_eq!(h.stand.with(|s| s.faults.downloads), downloads);
    assert_eq!(h.sealed_names().len(), 1);
}

#[test]
fn a_crash_between_the_file_and_its_line_finds_the_file_again() {
    let mut h = harness();
    h.pass();
    h.clock.advance(1);
    let email = h.deliver(b"Subject: x\r\n\r\ny\r\n");
    h.pass();
    let name = h.sealed_names().remove(0);
    // The journal as a crash would have left it: `sealing` is the last line of the message.
    let state = h.paths.state.clone();
    let mut journal = Journal::open(&state).unwrap();
    journal.append(&Event::new(T0 + 2, &h.id(), Step::Sealing).email(&email).pieces(h.pieces(&email))).unwrap();
    drop(journal);
    let downloads = h.stand.with(|s| s.faults.downloads);
    h.restart();
    assert_eq!(h.step_of(&email), Some(Step::Sealing));
    let report = h.pass();
    assert_eq!(report.sealed, 1, "{report:?}");
    assert_eq!(h.step_of(&email), Some(Step::Sealed));
    assert_eq!(
        h.stand.with(|s| s.faults.downloads),
        downloads,
        "the file was there, so nothing was downloaded"
    );
    assert_eq!(h.sealed_names(), vec![name]);
}

#[test]
fn a_crash_before_the_file_seals_again() {
    let mut h = harness();
    h.pass();
    h.clock.advance(1);
    let email = h.deliver(b"Subject: x\r\n\r\ny\r\n");
    h.pass();
    let name = h.sealed_names().remove(0);
    let mut journal = Journal::open(&h.paths.state).unwrap();
    journal.append(&Event::new(T0 + 2, &h.id(), Step::Sealing).email(&email).pieces(h.pieces(&email))).unwrap();
    drop(journal);
    fs::remove_file(h.paths.spool.join(format!("{name}.azx"))).unwrap();
    h.restart();
    let report = h.pass();
    assert_eq!(report.sealed, 1, "{report:?}");
    let names = h.sealed_names();
    assert_eq!(names.len(), 1);
    assert_eq!(h.open(&names[0]).1, b"Subject: x\r\n\r\ny\r\n");
}

#[test]
fn a_spool_file_that_was_removed_is_sealed_again_under_a_new_name_after_a_restart() {
    let mut h = harness();
    h.pass();
    h.clock.advance(1);
    let email = h.deliver(b"Subject: x\r\n\r\ny\r\n");
    h.pass();
    let name = h.sealed_names().remove(0);
    fs::remove_file(h.paths.spool.join(format!("{name}.azx"))).unwrap();
    h.restart();
    let report = h.pass();
    assert_eq!(report.sealed, 1, "{report:?}");
    let names = h.sealed_names();
    assert_eq!(names.len(), 1);
    assert_ne!(names[0], name);
    assert_eq!(h.step_of(&email), Some(Step::Sealed));
    assert_eq!(h.open(&names[0]).1, b"Subject: x\r\n\r\ny\r\n");
}

#[test]
fn an_unknown_suite_in_the_link_seals_nothing_and_deletes_nothing() {
    let mut h = harness_with(0, Backlog::Undecided, true, 0);
    h.pass();
    h.clock.advance(1);
    let first = h.deliver(b"Subject: first\r\n\r\ny\r\n");
    h.pass();
    h.azdrive();
    // The drop file changes to a suite this build does not know, before the verified message is deleted.
    let known = fs::read_to_string(&h.paths.drop_file).unwrap();
    let mut file: serde_json::Value = serde_json::from_str(&known).unwrap();
    file["key"] = json!("AAkA"); // the suite 9, and one byte
    fs::write(&h.paths.drop_file, file.to_string()).unwrap();
    h.clock.advance(5);
    let second = h.deliver(b"Subject: second\r\n\r\ny\r\n");
    let report = h.pass();
    assert_eq!(report.waiting.as_deref(), Some("drop-suite-unknown:9"));
    assert_eq!((report.sealed, report.verified, report.deleted), (0, 0, 0));
    assert!(h.stand.has(ADDRESS, &first) && h.stand.has(ADDRESS, &second));
    assert_eq!(h.status().state, "waiting");
    assert_eq!(h.status().waiting.as_deref(), Some("drop-suite-unknown:9"));
}

#[test]
fn a_missing_rule_file_makes_the_program_wait_and_it_goes_on_when_the_file_comes() {
    let mut h = harness();
    let rules = fs::read(&h.paths.rules).unwrap();
    fs::remove_file(&h.paths.rules).unwrap();
    let report = h.pass();
    assert_eq!(report.waiting.as_deref(), Some("rules-missing"));
    assert_eq!(h.status().state, "waiting");
    fs::write(&h.paths.rules, rules).unwrap();
    let report = h.pass();
    assert_eq!(report.waiting, None);
    assert_eq!(h.status().state, "running");
    fs::remove_file(&h.paths.drop_file).unwrap();
    assert_eq!(h.pass().waiting.as_deref(), Some("drop-file-missing"));
}

#[test]
fn a_rule_file_with_a_higher_version_or_a_remote_address_is_refused() {
    let mut h = harness();
    fs::write(
        &h.paths.rules,
        json!({ "version": 2, "mailboxes": [] }).to_string(),
    )
    .unwrap();
    assert_eq!(h.pass().waiting.as_deref(), Some("rules-bad:version"));
    fs::write(
        &h.paths.rules,
        json!({ "version": 1, "jmap": "http://192.0.2.1:8080", "mailboxes": [] }).to_string(),
    )
    .unwrap();
    assert_eq!(h.pass().waiting.as_deref(), Some("rules-bad:jmap"));
    fs::write(&h.paths.rules, "{").unwrap();
    assert_eq!(h.pass().waiting.as_deref(), Some("rules-bad:json"));
    let mut seen = 0;
    h.engine.run(&mut |report, poll| {
        seen += 1;
        assert_eq!(report.waiting.as_deref(), Some("rules-bad:json"));
        assert_eq!(
            poll, 20,
            "a waiting program looks again after the default time"
        );
        seen < 3
    });
    assert_eq!(seen, 3);
}

#[test]
fn old_mail_is_left_alone_until_the_user_chooses() {
    let mut h = harness_with(3, Backlog::Undecided, true, 0);
    let report = h.pass();
    assert_eq!((report.noticed, report.sealed), (0, 0), "{report:?}");
    h.azdrive();
    h.pass();
    assert_eq!(h.stand.count(ADDRESS), 3);
    assert!(h.sealed_names().is_empty());
    let counts = h.engine.backlog_counts().unwrap();
    assert_eq!((counts[0].inbox, counts[0].old), (3, 3));
    // New mail follows the delete rule at once, old mail does not.
    h.clock.advance(1);
    h.deliver(b"Subject: new\r\n\r\ny\r\n");
    h.pass();
    h.azdrive();
    h.pass();
    assert_eq!(
        h.stand.count(ADDRESS),
        3,
        "only the new message was deleted"
    );
    let counts = h.engine.backlog_counts().unwrap();
    assert_eq!((counts[0].inbox, counts[0].old), (3, 3));
}

#[test]
fn old_mail_is_copied_and_kept_when_the_user_chooses_copy() {
    let mut h = harness_with(3, Backlog::Copy, true, 0);
    let report = h.pass();
    assert_eq!((report.noticed, report.sealed), (3, 3), "{report:?}");
    h.azdrive();
    let report = h.pass();
    assert_eq!((report.verified, report.deleted), (3, 0), "{report:?}");
    h.clock.advance(10 * DAY);
    assert_eq!(h.pass().deleted, 0);
    assert_eq!(h.stand.count(ADDRESS), 3);
    let mailbox = &h.status().mailboxes[0];
    assert_eq!(
        (
            mailbox.counts.kept,
            mailbox.counts.verified,
            mailbox.backlog_done,
            mailbox.backlog_total
        ),
        (3, 0, true, 3)
    );
    // The user changes the choice later: the copies that are verified are deleted then.
    h.rewrite_rules(|rules| rules.mailboxes[0].backlog = Backlog::CopyDelete);
    assert_eq!(h.pass().deleted, 3);
    assert_eq!(h.stand.count(ADDRESS), 0);
}

#[test]
fn old_mail_is_copied_then_deleted_when_the_user_chooses_copy_and_delete() {
    let mut h = harness_with(2, Backlog::CopyDelete, true, 3600);
    h.pass();
    h.azdrive();
    h.pass();
    assert_eq!(
        h.stand.count(ADDRESS),
        2,
        "the delay counts for old mail too"
    );
    h.clock.advance(3600);
    assert_eq!(h.pass().deleted, 2);
    assert_eq!(h.stand.count(ADDRESS), 0);
}

#[test]
fn copy_and_delete_without_the_delete_rule_deletes_nothing() {
    let mut h = harness_with(2, Backlog::CopyDelete, false, 0);
    h.pass();
    h.azdrive();
    h.pass();
    h.clock.advance(DAY);
    assert_eq!(h.pass().deleted, 0);
    assert_eq!(h.stand.count(ADDRESS), 2);
}

#[test]
fn a_long_backlog_is_noticed_over_several_passes() {
    let mut h = harness_with(0, Backlog::Copy, true, 0);
    h.engine.set_notice_budget(10);
    for n in 0..15 {
        h.stand.deliver(
            ADDRESS,
            Where::Inbox,
            b"Subject: x\r\n\r\ny\r\n",
            T0 - 100_000 + n,
        );
    }
    let first = h.pass();
    assert_eq!((first.noticed, first.sealed), (10, 10), "{first:?}");
    assert!(!h.status().mailboxes[0].backlog_done);
    let second = h.pass();
    assert_eq!((second.noticed, second.sealed), (5, 5), "{second:?}");
    assert!(!h.status().mailboxes[0].backlog_done, "the end is a look that finds nothing new");
    assert_eq!(h.pass().noticed, 0);
    assert!(h.status().mailboxes[0].backlog_done);
    assert_eq!(h.status().mailboxes[0].backlog_total, 15);
    assert_eq!(h.pass().noticed, 0, "a finished scan is not done again");
}

#[test]
fn when_stalwart_forgets_the_state_the_new_mail_is_found_by_listing() {
    let mut h = harness_with(2, Backlog::Undecided, true, DAY);
    h.pass();
    h.clock.advance(60);
    let a = h.deliver(b"Subject: a\r\n\r\ny\r\n");
    h.clock.advance(60);
    let b = h.deliver(b"Subject: b\r\n\r\ny\r\n");
    h.stand.forget_changes(ADDRESS);
    let report = h.pass();
    assert_eq!((report.noticed, report.sealed), (4, 2), "the two old ones are known now, and wait for the person's choice: {report:?}");
    assert_eq!((h.step_of(&a), h.step_of(&b)), (Some(Step::Sealed), Some(Step::Sealed)));
    h.clock.advance(60);
    let c = h.deliver(b"Subject: c\r\n\r\ny\r\n");
    let report = h.pass();
    assert_eq!(
        report.noticed, 1,
        "the cursor moved to the state of the listing: {report:?}"
    );
    assert!(h.step_of(&c).is_some());
}

#[test]
fn a_message_over_the_cap_stays_on_the_server_and_is_counted_as_skipped() {
    let mut h = harness();
    h.rewrite_rules(|rules| rules.max_message_bytes = 100);
    h.pass();
    h.clock.advance(1);
    let big = h.deliver(&vec![b'x'; 500]);
    let small = h.deliver(b"Subject: s\r\n\r\ny\r\n");
    let report = h.pass();
    assert_eq!((report.skipped, report.sealed), (1, 1), "{report:?}");
    assert_eq!(h.step_of(&big), Some(Step::Skipped));
    assert_eq!(h.step_of(&small), Some(Step::Sealed));
    assert!(h.stand.has(ADDRESS, &big));
    assert_eq!(h.status().mailboxes[0].counts.skipped, 1);
}

#[test]
fn a_full_disk_stops_sealing_and_the_mail_stays_in_stalwart() {
    let mut h = harness();
    h.pass();
    h.clock.advance(1);
    let email = h.deliver(b"Subject: x\r\n\r\ny\r\n");
    h.engine.set_free(Box::new(|_| Some(0)));
    let report = h.pass();
    assert_eq!(report.sealed, 0);
    assert!(
        report.errors.contains(&"disk-low".to_string()),
        "{report:?}"
    );
    assert!(h.status().disk_low);
    assert_eq!(h.step_of(&email), Some(Step::Seen));
    h.engine.set_free(Box::new(|_| Some(u64::MAX)));
    assert_eq!(h.pass().sealed, 1);
}

#[test]
fn a_full_spool_stops_sealing() {
    let mut h = harness();
    h.pass();
    h.clock.advance(1);
    h.deliver(b"Subject: x\r\n\r\ny\r\n");
    // 16 MiB is the least the cap can be; fill the spool with one file that is not the program's.
    fs::create_dir_all(&h.paths.spool).unwrap();
    fs::write(
        h.paths.spool.join(format!("{}.azx", "ab".repeat(16))),
        vec![0u8; 17 * 1024 * 1024],
    )
    .unwrap();
    h.rewrite_rules(|rules| rules.spool_max_bytes = 16 * 1024 * 1024);
    let report = h.pass();
    assert_eq!(report.sealed, 0);
    assert!(
        report.errors.contains(&"spool-full".to_string()),
        "{report:?}"
    );
    assert!(h.status().spool_full);
    assert_eq!(h.status().notes, Vec::<String>::new());
}

#[test]
fn a_foreign_ack_is_counted_and_removed_when_old() {
    let mut h = harness();
    let name = "cd".repeat(16);
    fs::create_dir_all(&h.paths.spool).unwrap();
    let paper = h.storage.borrow().paper(name.parse().unwrap(), pack_name(b"x"), &ALL);
    let ack_path: PathBuf = h.paths.spool.join(format!("{name}.ack"));
    fs::write(&ack_path, paper).unwrap();
    h.pass();
    assert_eq!(h.status().foreign_acks, 1);
    assert!(ack_path.exists(), "a young foreign ack is left");
    let real_now = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap()
        .as_secs();
    h.clock.set(real_now + 8 * DAY);
    h.pass();
    assert!(!ack_path.exists(), "after a week it is removed");
}

#[test]
fn a_missing_password_file_and_a_wrong_password_are_codes_not_crashes() {
    let mut h = harness();
    let rules: Rules = Rules::parse(&fs::read(&h.paths.rules).unwrap())
        .unwrap()
        .rules;
    let password_file = rules.mailboxes[0].password_file.clone();
    fs::write(&password_file, "wrong\n").unwrap();
    let report = h.pass();
    assert_eq!(report.errors, vec![format!("jmap-denied:{}", h.id())]);
    assert_eq!(h.status().mailboxes[0].jmap, "denied");
    assert!(!report.down);
    fs::remove_file(&password_file).unwrap();
    let report = h.pass();
    assert_eq!(report.errors, vec![format!("password-missing:{}", h.id())]);
    fs::write(&password_file, "").unwrap();
    assert_eq!(h.pass().errors, vec![format!("password-bad:{}", h.id())]);
    fs::write(&password_file, "pw\r\n").unwrap();
    assert_eq!(
        h.pass().errors,
        Vec::<String>::new(),
        "a trailing line break is not part of the password"
    );
}

#[test]
fn one_mailbox_that_is_down_does_not_stop_the_other() {
    let mut h = harness();
    h.stand.add_account("bob@example.org", "pw");
    let password_file = h.dir.join("bob.secret");
    fs::write(&password_file, "wrong\n").unwrap();
    h.rewrite_rules(|rules| {
        rules.mailboxes.push(MailboxRule {
            address: "bob@example.org".to_string(),
            login: "bob@example.org".to_string(),
            password_file: password_file.to_string_lossy().to_string(),
            delete_after_sync: true,
            delay_seconds: DAY,
            backlog: Backlog::Undecided,
        });
    });
    h.pass();
    h.clock.advance(1);
    h.deliver(b"Subject: x\r\n\r\ny\r\n");
    h.stand.deliver(
        "bob@example.org",
        Where::Inbox,
        b"Subject: b\r\n\r\ny\r\n",
        h.clock.now(),
    );
    let report = h.pass();
    assert_eq!(report.sealed, 1, "{report:?}");
    let status = h.status();
    assert_eq!(status.mailboxes.len(), 2);
    assert_eq!(
        (
            status.mailboxes[0].jmap.as_str(),
            status.mailboxes[1].jmap.as_str()
        ),
        ("ok", "denied")
    );
}

#[test]
fn the_journal_holds_no_address_and_no_subject() {
    let mut h = harness();
    h.pass();
    h.clock.advance(1);
    h.deliver(b"Subject: very secret subject\r\nFrom: carol@example.org\r\n\r\nbody\r\n");
    h.pass();
    h.azdrive();
    h.pass();
    let text = fs::read_to_string(h.paths.state.join("journal.jsonl")).unwrap();
    assert!(!text.contains('@'), "{text}");
    assert!(!text.contains("secret"), "{text}");
    assert!(text.contains(&h.id()));
    let status_text = fs::read_to_string(h.paths.state.join("deliver-status.json")).unwrap();
    assert!(!status_text.contains("secret"));
}

#[test]
fn the_journal_is_rotated_and_the_open_messages_go_on() {
    let mut h = harness();
    h.pass();
    h.clock.advance(1);
    let email = h.deliver(b"Subject: x\r\n\r\ny\r\n");
    h.pass();
    h.engine.set_rotate_bytes(1);
    h.clock.advance(1);
    let report = h.pass();
    assert!(
        !report.errors.contains(&"journal-rotate".to_string()),
        "{report:?}"
    );
    let rotated = fs::read_dir(&h.paths.state)
        .unwrap()
        .flatten()
        .any(|e| e.file_name().to_string_lossy().starts_with("journal-"));
    assert!(rotated);
    assert_eq!(h.step_of(&email), Some(Step::Sealed));
    h.azdrive();
    assert_eq!(h.pass().verified, 1);
}

#[test]
fn the_status_file_says_what_the_page_shows() {
    let mut h = harness();
    h.pass();
    h.clock.advance(7);
    h.deliver(b"Subject: x\r\n\r\ny\r\n");
    h.pass();
    let status = h.status();
    assert_eq!(status.state, "running");
    assert_eq!(status.drop_suite, Some(azlin_regbase::new_key_suite().0));
    assert_eq!(status.spool_files, 1);
    assert!(status.spool_bytes > 1668);
    let mailbox = &status.mailboxes[0];
    assert_eq!(
        (
            mailbox.counts.sealed,
            mailbox.jmap.as_str(),
            mailbox.oldest_unverified_age
        ),
        (1, "ok", Some(0))
    );
    h.clock.advance(30);
    h.pass();
    assert_eq!(h.status().mailboxes[0].oldest_unverified_age, Some(30));
}

impl PassReport {
    /// The exit code `once` gives for this report.
    fn exit_hint(&self) -> i32 {
        crate::cli::exit_of(self)
    }
}

#[test]
fn every_folder_but_the_drafts_is_copied_with_its_path_and_only_incoming_mail_is_deleted() {
    let mut h = harness_with(0, Backlog::Copy, true, 0);
    h.stand.add_folder(ADDRESS, "f-sent", "Sent Items", Some("sent"), None);
    h.stand.add_folder(ADDRESS, "f-work", "Work", None, None);
    h.stand.add_folder(ADDRESS, "f-2026", "2026", None, Some("f-work"));
    let old = h.stand.deliver(ADDRESS, Where::In("f-2026"), b"Subject: filed\r\n\r\nold\r\n", T0 - 500);
    h.pass();
    h.clock.advance(60);
    let sent = h.stand.deliver(ADDRESS, Where::In("f-sent"), b"Subject: sent\r\n\r\nmine\r\n", h.clock.now());
    let new = h.deliver(b"Subject: new\r\n\r\nin\r\n");
    h.stand.deliver(ADDRESS, Where::Other, b"Subject: draft\r\n\r\nno\r\n", h.clock.now());
    h.pass();
    let mails: Vec<Mail> = h.sealed_names().iter().map(|name| h.open(name).0).collect();
    assert!(mails.iter().all(|mail| mail.mailbox() == Some(ADDRESS)));
    let places: Vec<&Folder> = mails.iter().map(Mail::folder).collect();
    assert_eq!(places.len(), 3);
    for place in [Folder::Inbox, Folder::Other("Sent".to_string()), Folder::Other("Work/2026".to_string())] {
        assert!(places.contains(&&place), "{place:?} is not in {places:?}");
    }
    h.azdrive();
    h.clock.advance(60);
    h.pass();
    h.pass();
    assert!(!h.stand.has(ADDRESS, &new), "the rule deletes incoming mail");
    assert!(h.stand.has(ADDRESS, &sent) && h.stand.has(ADDRESS, &old), "a folder keeps its mail");
    let status = h.status();
    let mailbox = &status.mailboxes[0];
    assert_eq!((mailbox.counts.kept, mailbox.counts.deleted, mailbox.counts.verified), (2, 1, 0));
    assert!(mailbox.last_verified_at.is_some());
    // a restart reads the same out of the journal
    h.restart();
    h.clock.advance(DAY);
    h.pass();
    assert!(h.stand.has(ADDRESS, &sent) && h.stand.has(ADDRESS, &old));
}

/// The ids of a mailbox that was made again start anew. The journal of the old one said `verified` for
/// the first id, and after the delay the new message with that id was deleted and never copied.
#[test]
fn a_mailbox_that_was_made_again_starts_anew_and_loses_nothing() {
    let mut h = harness_with(0, Backlog::Copy, true, DAY);
    h.pass();
    h.clock.advance(60);
    let first = h.deliver(b"Subject: one\r\n\r\nthe old mailbox\r\n");
    h.pass();
    h.azdrive();
    h.pass();
    assert_eq!(h.step_of(&first), Some(Step::Verified));

    h.stand.remove_account(ADDRESS);
    h.stand.add_account(ADDRESS, "pw");
    h.clock.advance(2 * DAY);
    let again = h.deliver(b"Subject: two\r\n\r\nthe new mailbox\r\n");
    assert_eq!(again, first, "the stand-in gives the same id, as a server may");
    let report = h.pass();
    assert_eq!(report.deleted, 0, "{report:?}");
    assert!(h.stand.has(ADDRESS, &again), "not deleted before it is copied");
    h.pass();
    let names = h.sealed_names();
    assert_eq!(names.len(), 1, "the new message is copied");
    assert_eq!(h.open(&names[0]).1, b"Subject: two\r\n\r\nthe new mailbox\r\n");
    // the same after a restart, which reads both accounts from the journal
    h.restart();
    h.pass();
    assert!(h.stand.has(ADDRESS, &again));
}

#[test]
fn a_second_program_on_the_same_journal_is_refused() {
    let h = harness();
    let held = crate::engine::lock_state(&h.paths.state).unwrap();
    assert_eq!(crate::engine::lock_state(&h.paths.state).err().as_deref(), Some("busy"));
    drop(held);
    assert!(crate::engine::lock_state(&h.paths.state).is_ok());
}

/// The storage has something else under the name: the sync side says so, the message gets a new name.
#[test]
fn a_message_whose_object_name_is_taken_is_sealed_again() {
    let mut h = harness();
    h.pass();
    h.clock.advance(60);
    let email = h.deliver(b"Subject: x\r\n\r\nx\r\n");
    h.pass();
    let before = h.sealed_names();
    assert_eq!(before.len(), 1);
    let note = ErrNote { code: azlin_drop::handover::OBJECT_TAKEN.to_string(), at: 1, tries: 1 };
    fs::write(h.paths.spool.join(format!("{}.err", before[0])), note.to_json()).unwrap();
    h.pass();
    let after = h.sealed_names();
    assert_eq!(after.len(), 1);
    assert_ne!(after, before);
    assert_eq!(h.open(&after[0]).1, b"Subject: x\r\n\r\nx\r\n");
    h.azdrive();
    h.pass();
    assert_eq!(h.step_of(&email), Some(Step::Verified));
}

/// A message that arrives in the very second of the first look, before the state is read.
#[test]
fn mail_of_the_second_of_the_first_look_is_copied() {
    let mut h = harness_with(0, Backlog::Copy, true, DAY);
    let email = h.deliver(b"Subject: just in time\r\n\r\nx\r\n");
    let report = h.pass();
    assert_eq!((report.noticed, report.sealed), (1, 1), "{report:?}");
    h.pass();
    assert_eq!(h.sealed_names().len(), 1);
    assert_eq!(h.step_of(&email), Some(Step::Sealed));
}

/// Four failed downloads of the old mailbox's message are not counted for the new one's with the same id.
#[test]
fn a_mailbox_that_was_made_again_has_all_its_tries() {
    let mut h = harness_with(0, Backlog::Copy, true, DAY);
    h.pass();
    h.clock.advance(60);
    h.deliver(b"Subject: one\r\n\r\nold\r\n");
    h.stand.with(|s| s.faults.broken_downloads = true);
    for _ in 1..crate::engine::MAX_ATTEMPTS {
        h.pass();
    }
    h.stand.remove_account(ADDRESS);
    h.stand.add_account(ADDRESS, "pw");
    let again = h.deliver(b"Subject: two\r\n\r\nnew\r\n");
    h.pass();
    assert_eq!(h.step_of(&again), Some(Step::Seen), "one failed try is not the last");
    h.stand.with(|s| s.faults.broken_downloads = false);
    h.pass();
    assert_eq!(h.step_of(&again), Some(Step::Sealed));
}

/// A storage that calls every name taken gets a few copies of a message, not one more in every pass.
#[test]
fn a_storage_that_calls_every_name_taken_is_not_filled() {
    let mut h = harness();
    h.pass();
    h.clock.advance(60);
    let email = h.deliver(b"Subject: x\r\n\r\nx\r\n");
    h.pass();
    let mut names = std::collections::BTreeSet::new();
    let mut last = Vec::new();
    for _ in 0..20 {
        let now = h.sealed_names();
        assert_eq!(now.len(), 1);
        names.insert(now[0].clone());
        let note = ErrNote { code: azlin_drop::handover::OBJECT_TAKEN.to_string(), at: 1, tries: 1 };
        fs::write(h.paths.spool.join(format!("{}.err", now[0])), note.to_json()).unwrap();
        last = h.pass().errors;
    }
    assert_eq!(names.len(), 1 + crate::engine::MAX_RESEALS as usize);
    assert!(last.iter().any(|e| e.starts_with("object-taken:")), "and it is said: {last:?}");
    assert_eq!(h.step_of(&email), Some(Step::Sealed), "the message stays on the server");
}

/// Stalwart takes a message in that it would not take back from us: it is copied, and it is never deleted.
#[test]
fn a_message_the_server_would_not_take_back_is_copied_and_stays() {
    let mut h = harness_with(0, Backlog::Copy, true, DAY);
    h.stand.with(|s| s.faults.max_upload = Some(40));
    h.pass();
    h.clock.advance(60);
    let small = h.deliver(b"Subject: a\r\n\r\nx\r\n");
    let big = h.deliver(format!("Subject: b\r\n\r\n{}\r\n", "y".repeat(100)).as_bytes());
    h.pass();
    h.azdrive();
    h.pass();
    assert_eq!((h.step_of(&small), h.step_of(&big)), (Some(Step::Verified), Some(Step::Verified)));
    h.clock.advance(3 * DAY);
    h.pass();
    assert_eq!((h.step_of(&small), h.step_of(&big)), (Some(Step::Deleted), Some(Step::Verified)));
}

/// The sync side is another user. What it could leave in the folder in place of its notes does not stop this side.
#[cfg(unix)]
#[test]
fn a_pipe_or_a_link_in_place_of_a_note_is_not_waited_for() {
    let mut h = harness();
    h.pass();
    h.clock.advance(60);
    h.deliver(b"Subject: x\r\n\r\nx\r\n");
    h.pass();
    let name = h.sealed_names().remove(0);
    let spool = crate::spool::Spool::open(&h.paths.spool).unwrap();
    for end in ["err", "ack"] {
        azul_testroom::named_pipe(&h.paths.spool.join(format!("{name}.{end}")));
    }
    assert_eq!(spool.note_code(&name), None);
    assert!(spool.read_ack(&name).is_err());
    fs::remove_file(h.paths.spool.join(format!("{name}.err"))).unwrap();
    std::os::unix::fs::symlink("/etc/hostname", h.paths.spool.join(format!("{name}.err"))).unwrap();
    assert_eq!(spool.note_code(&name), None);
    h.pass();
}

// ---- what the review for loss of mail found: each of these was red before ----

use crate::jmap::{Changes, Destroyed, EmailInfo, Folders, Jmap, JmapConnect, JmapError, NewEmail, QueryPage, When};

/// Something that happens on the server between two calls of the program.
type Hook = Box<dyn Fn(&Stand, &str)>;

struct Between {
    inner: Box<dyn Jmap>,
    stand: Stand,
    hook: std::rc::Rc<Hook>,
}

struct BetweenConnect {
    stand: Stand,
    hook: std::rc::Rc<Hook>,
}

impl JmapConnect for BetweenConnect {
    fn connect(&self, base: &str, login: &str, password: &str) -> Result<Box<dyn Jmap>, JmapError> {
        let inner = FakeConnect { stand: self.stand.clone() }.connect(base, login, password)?;
        Ok(Box::new(Between { inner, stand: self.stand.clone(), hook: self.hook.clone() }))
    }
}

impl Jmap for Between {
    fn account(&self) -> String {
        self.inner.account()
    }
    fn max_upload(&self) -> Option<u64> {
        self.inner.max_upload()
    }
    fn folders(&mut self) -> Result<Folders, JmapError> {
        let out = self.inner.folders();
        (self.hook)(&self.stand, "folders");
        out
    }
    fn email_state(&mut self) -> Result<String, JmapError> {
        self.inner.email_state()
    }
    fn changes(&mut self, since: &str, max: usize) -> Result<Changes, JmapError> {
        self.inner.changes(since, max)
    }
    fn query(&mut self, folder: &str, when: When, position: usize, limit: usize) -> Result<QueryPage, JmapError> {
        let out = self.inner.query(folder, when, position, limit);
        (self.hook)(&self.stand, "query");
        out
    }
    fn get(&mut self, ids: &[String]) -> Result<Vec<EmailInfo>, JmapError> {
        self.inner.get(ids)
    }
    fn download(&mut self, blob_id: &str, max: usize) -> Result<Vec<u8>, JmapError> {
        self.inner.download(blob_id, max)
    }
    fn destroy(&mut self, ids: &[String], seen: &str) -> Result<Destroyed, JmapError> {
        (self.hook)(&self.stand, "destroy");
        self.inner.destroy(ids, seen)
    }
    fn folder_for(&mut self, place: &str) -> Result<String, JmapError> {
        self.inner.folder_for(place)
    }
    fn import(&mut self, email: &NewEmail) -> Result<String, JmapError> {
        let out = self.inner.import(email);
        (self.hook)(&self.stand, "import");
        if self.stand.with(|s| s.faults.refuse_destroy) {
            return Err(JmapError::Down("the answer is lost".to_string()));
        }
        out
    }
}

fn hooked(h: &mut Harness, hook: Hook) {
    h.engine = Engine::new(
        h.paths.clone(),
        Box::new(h.clock.clone()),
        Box::new(BetweenConnect { stand: h.stand.clone(), hook: std::rc::Rc::new(hook) }),
        Box::new(Seeded::new(b"hooked")),
    )
    .unwrap();
    h.engine.set_free(Box::new(|_| Some(u64::MAX)));
}

fn move_to(h: &Harness, email: &str, folder: &str) {
    h.stand.move_to(ADDRESS, email, folder);
}

#[test]
fn a_message_filed_in_a_folder_of_its_own_after_the_copy_is_not_deleted_from_there() {
    let mut h = harness_with(0, Backlog::Copy, true, DAY);
    h.stand.add_folder(ADDRESS, "f-work", "Work", None, None);
    h.pass();
    h.clock.advance(60);
    let email = h.deliver(b"Subject: contract\r\n\r\nx\r\n");
    h.pass();
    h.azdrive();
    h.pass();
    move_to(&h, &email, "f-work");
    h.clock.advance(DAY);
    h.pass();
    assert!(h.stand.has(ADDRESS, &email), "deleted out of the folder Work");
}

#[test]
fn a_draft_that_is_sent_later_is_copied() {
    let mut h = harness_with(0, Backlog::Copy, true, DAY);
    h.stand.add_folder(ADDRESS, "f-sent", "Sent Items", Some("sent"), None);
    h.pass();
    h.clock.advance(60);
    let email = h.stand.deliver(ADDRESS, Where::Other, b"Subject: offer\r\n\r\nx\r\n", h.clock.now());
    h.pass();
    move_to(&h, &email, "f-sent");
    for _ in 0..3 {
        h.clock.advance(60);
        h.pass();
    }
    assert!(h.step_of(&email).is_some(), "never noticed; status: {:?}", h.status().last_error);
}

#[test]
fn a_cut_line_of_the_journal_does_not_turn_old_mail_into_new_mail() {
    let mut h = harness_with(3, Backlog::Copy, true, 0);
    h.engine.set_notice_budget(1);
    h.pass();
    // the power goes in the middle of a line: what is left has no end
    let path = h.paths.state.join("journal.jsonl");
    let mut text = fs::read_to_string(&path).unwrap();
    text.push_str("{\"t\":1765300000,\"m\":\"ab");
    fs::write(&path, text).unwrap();
    for _ in 0..4 {
        h.restart();
        h.pass();
        h.azdrive();
        h.pass();
        h.clock.advance(60);
    }
    assert_eq!(h.stand.count(ADDRESS), 3, "old mail is copied and kept");
}

#[test]
fn the_first_scan_misses_nothing_when_the_user_deletes_meanwhile() {
    let mut h = harness_with(1200, Backlog::Copy, false, 0);
    let done = std::cell::Cell::new(false);
    hooked(&mut h, Box::new(move |stand, call| {
        if call == "query" && !done.replace(true) {
            stand.with(|s| {
                let account = s.accounts.get_mut(ADDRESS).unwrap();
                account.mails.sort_by(|a, b| b.received.cmp(&a.received));
                account.mails.drain(..20);
            });
        }
    }));
    for _ in 0..20 {
        h.pass();
    }
    let known = h.stand.with(|s| s.accounts[ADDRESS].mails.iter().map(|m| m.id.clone()).collect::<Vec<_>>());
    let missed = known.iter().filter(|id| h.step_of(id).is_none()).count();
    assert_eq!(missed, 0, "of {}; backlog_done: {}", known.len(), h.status().mailboxes[0].backlog_done);
}

#[test]
fn a_server_that_cannot_give_the_bytes_for_five_passes_loses_no_copy() {
    let mut h = harness_with(0, Backlog::Copy, true, DAY);
    h.pass();
    h.clock.advance(60);
    let email = h.deliver(b"Subject: x\r\n\r\nx\r\n");
    h.stand.with(|s| s.faults.broken_downloads = true);
    for _ in 0..5 {
        h.pass();
        h.clock.advance(20);
    }
    h.stand.with(|s| s.faults.broken_downloads = false);
    h.clock.advance(DAY);
    h.pass();
    h.restart();
    h.pass();
    assert_eq!(h.step_of(&email), Some(Step::Sealed));
}

/// `drop.json` names another space from now on.
fn another_drive(h: &Harness) {
    let other = Storage::new(2);
    fs::write(&h.paths.drop_file, other.dropped.to_json()).unwrap();
    h.storage.replace(other);
}

#[test]
fn mail_that_only_another_drive_has_is_not_deleted() {
    let mut h = harness_with(1, Backlog::Copy, true, DAY);
    h.pass();
    h.clock.advance(60);
    let email = h.deliver(b"Subject: x\r\n\r\nx\r\n");
    h.pass();
    h.azdrive();
    h.pass();
    another_drive(&h);
    h.restart();
    h.clock.advance(DAY);
    h.pass();
    let new_drive_got = h.sealed_names().len();
    assert!(h.stand.has(ADDRESS, &email), "deleted; the new drive was sent {new_drive_got} messages");
}

#[test]
fn what_goes_to_the_new_drive_opens_with_its_key() {
    let mut h = harness_with(0, Backlog::Copy, true, 0);
    h.pass();
    h.clock.advance(60);
    let email = h.deliver(b"Subject: x\r\n\r\nx\r\n");
    h.pass();
    another_drive(&h);
    h.restart();
    h.pass();
    let name = h.sealed_names().remove(0);
    assert_eq!(h.open(&name).1, b"Subject: x\r\n\r\nx\r\n");
    h.azdrive();
    h.pass();
    assert!(h.stand.has(ADDRESS, &email), "it is old mail for the new space, which is copied and stays");
}

#[test]
fn a_message_brought_back_is_not_deleted_when_the_answer_was_lost() {
    let mut h = harness_with(0, Backlog::Copy, true, 0);
    h.pass();
    h.clock.advance(60);
    let raw = b"Subject: precious\r\n\r\nx\r\n";
    let meta = azlin_drop::DropMeta::new(T0 - 9000, azlin_drop::Folder::Inbox, &[]).of(ADDRESS, None);
    let frames = azlin_drop::frame::frame(&meta, raw).unwrap();
    let restore = |h: &Harness| {
        let connect = BetweenConnect { stand: h.stand.clone(), hook: std::rc::Rc::new(Box::new(|_: &Stand, _: &str| {}) as Hook) };
        crate::restore::run(&h.paths, ADDRESS, &h.clock, &connect, &mut &frames[..])
    };
    h.stand.with(|s| s.faults.refuse_destroy = true); // here: the answer of the import is lost
    assert!(restore(&h).is_err());
    h.stand.with(|s| s.faults.refuse_destroy = false);
    h.restart();
    h.pass();
    let again = restore(&h).unwrap();
    assert_eq!(again.present, 1);
    h.restart();
    h.azdrive();
    h.pass();
    h.clock.advance(60);
    h.pass();
    assert_eq!(h.stand.count(ADDRESS), 1, "what came back is not deleted by the rule");
}

#[test]
fn moved_in_mail_with_old_dates_is_found_when_the_server_forgot_the_changes() {
    let mut h = harness_with(0, Backlog::Copy, false, 0);
    h.stand.add_folder(ADDRESS, "f-work", "Work", None, None);
    h.pass();
    h.clock.advance(60);
    let email = h.stand.deliver(ADDRESS, Where::In("f-work"), b"Subject: of last year\r\n\r\nx\r\n", T0 - 300 * DAY);
    h.stand.forget_changes(ADDRESS);
    for _ in 0..3 {
        h.pass();
        h.clock.advance(60);
    }
    assert!(h.step_of(&email).is_some(), "neither old nor new");
}

#[test]
fn a_message_with_a_date_ahead_of_the_first_look_is_copied() {
    let mut h = harness_with(0, Backlog::Copy, false, 0);
    let email = h.stand.deliver(ADDRESS, Where::Inbox, b"Subject: from a wrong clock\r\n\r\nx\r\n", T0 + 3600);
    for _ in 0..3 {
        h.pass();
        h.clock.advance(3 * DAY);
    }
    assert!(h.step_of(&email).is_some(), "neither old nor new");
}

#[test]
fn mail_of_a_folder_made_during_the_pass_is_copied() {
    let mut h = harness_with(0, Backlog::Copy, false, 0);
    h.pass();
    let done = std::cell::Cell::new(false);
    let now = h.clock.now();
    hooked(&mut h, Box::new(move |stand, call| {
        if call == "folders" && !done.replace(true) {
            stand.add_folder(ADDRESS, "f-new", "Projects", None, None);
            stand.deliver(ADDRESS, Where::In("f-new"), b"Subject: filed\r\n\r\nx\r\n", now);
        }
    }));
    for _ in 0..3 {
        h.pass();
        h.clock.advance(60);
    }
    assert_eq!(h.sealed_names().len(), 1);
}

/// Thrown away, in two folders at once, or moved in the very moment of the deletion: the person has decided.
#[test]
fn only_a_message_that_is_in_the_inbox_or_the_junk_folder_and_nowhere_else_is_deleted() {
    let mut h = harness_with(0, Backlog::Copy, true, DAY);
    h.stand.add_folder(ADDRESS, "f-work", "Work", None, None);
    h.pass();
    h.clock.advance(60);
    let raw = |n: u8| format!("Subject: {n}\r\n\r\nx\r\n").into_bytes();
    let (stays, trash, both, late) = (h.deliver(&raw(1)), h.deliver(&raw(2)), h.deliver(&raw(3)), h.deliver(&raw(4)));
    h.pass();
    h.azdrive();
    h.pass();
    move_to(&h, &trash, "mb-other");
    move_to(&h, &both, "mb-inbox");
    h.stand.with(|s| s.accounts.get_mut(ADDRESS).unwrap().mails.iter_mut().find(|m| m.id == both).unwrap().folders.push("f-work".to_string()));
    h.clock.advance(DAY);
    let moved = late.clone();
    let done = std::cell::Cell::new(false);
    hooked(&mut h, Box::new(move |stand, call| {
        if call == "destroy" && !done.replace(true) {
            stand.move_to(ADDRESS, &moved, "f-work");
        }
    }));
    h.pass();
    assert_eq!(h.stand.count(ADDRESS), 4, "the server refused: something moved since the look");
    h.pass();
    assert!(!h.stand.has(ADDRESS, &stays), "the one that stayed in the Inbox goes");
    assert!(h.stand.has(ADDRESS, &trash) && h.stand.has(ADDRESS, &both) && h.stand.has(ADDRESS, &late));
    h.clock.advance(30 * DAY);
    h.pass();
    assert_eq!(h.stand.count(ADDRESS), 3);
}

/// Mail that a person moves in from another provider has old dates. It is copied, and the rule does not delete it.
#[test]
fn mail_that_is_moved_in_with_old_dates_is_copied_and_stays() {
    let mut h = harness_with(0, Backlog::Copy, true, 0);
    h.pass();
    h.clock.advance(60);
    let email = h.stand.deliver(ADDRESS, Where::Inbox, b"Subject: of last year\r\n\r\nx\r\n", T0 - 300 * DAY);
    h.pass();
    h.azdrive();
    for _ in 0..3 {
        h.pass();
        h.clock.advance(DAY);
    }
    assert_eq!(h.step_of(&email), Some(Step::Verified));
    assert!(h.stand.has(ADDRESS, &email));
}

/// The storage before confirmed them; the new one gets every message that is on the server, and keeps the rule for
/// what arrives from now on.
#[test]
fn another_storage_gets_everything_that_is_on_the_server() {
    let mut h = harness_with(2, Backlog::Copy, true, 0);
    h.pass();
    h.pass();
    h.clock.advance(60);
    let email = h.deliver(b"Subject: x\r\n\r\nx\r\n");
    h.pass();
    another_drive(&h);
    h.pass();
    h.pass();
    assert_eq!(h.sealed_names().len(), 3, "sealed again for the new one, and the files for the one before are gone");
    h.azdrive();
    h.pass();
    h.clock.advance(DAY);
    h.pass();
    assert!(h.stand.has(ADDRESS, &email) && h.stand.count(ADDRESS) == 3, "all of it is old mail for the new storage");
    let fresh = h.deliver(b"Subject: later\r\n\r\nx\r\n");
    h.pass();
    h.azdrive();
    h.pass();
    h.pass();
    assert!(!h.stand.has(ADDRESS, &fresh));
}

/// Stalwart takes 1000 uploads in an hour. The rest is not "failed": the run ends, and the next one goes on.
#[test]
fn an_upload_quota_ends_the_run_and_loses_no_message() {
    let h = harness_with(0, Backlog::Copy, true, 0);
    let mut frames = Vec::new();
    for n in 0..5u64 {
        let meta = azlin_drop::DropMeta::new(T0 - 9000 + n, azlin_drop::Folder::Inbox, &[]).of(ADDRESS, None);
        frames.extend(azlin_drop::frame::frame(&meta, format!("Subject: {n}\r\n\r\nx\r\n").as_bytes()).unwrap());
    }
    let restore = || crate::restore::run(&h.paths, ADDRESS, &h.clock, &FakeConnect { stand: h.stand.clone() }, &mut &frames[..]);
    h.stand.with(|s| s.faults.uploads_left = Some(3));
    assert_eq!(restore().unwrap_err(), format!("jmap-quota:{}", h.id()));
    h.stand.with(|s| s.faults.uploads_left = None);
    let done = restore().unwrap();
    assert_eq!((done.restored, done.present, done.failed), (2, 3, 0));
}

// ---- the second look ----

#[test]
fn half_a_line_of_a_failed_write_does_not_swallow_a_new_message() {
    use std::io::Write;
    let mut h = harness_with(0, Backlog::Copy, false, 0);
    h.pass();
    h.pass();
    assert!(h.status().mailboxes[0].backlog_done);
    let mut file = fs::OpenOptions::new().append(true).open(h.paths.state.join("journal.jsonl")).unwrap();
    file.write_all(b"{\"t\":1765300000,\"m\":\"ab").unwrap();
    drop(file);
    h.clock.advance(60);
    let email = h.deliver(b"Subject: while the disk is nearly full\r\n\r\nx\r\n");
    h.engine.set_free(Box::new(|_| Some(0)));
    h.pass();
    assert_eq!(h.step_of(&email), Some(Step::Seen));
    h.restart();
    for _ in 0..3 {
        h.clock.advance(60);
        h.pass();
    }
    assert!(h.step_of(&email).is_some(), "never copied; status: {:?}", h.status().last_error);
}

/// The storage changes while the ack of the one before lies in the spool, and the rule does not wait.
#[test]
fn an_ack_of_the_storage_before_deletes_nothing() {
    for restart in [false, true] {
        let mut h = harness_with(0, Backlog::Copy, true, 0);
        h.pass();
        h.clock.advance(60);
        let email = h.deliver(b"Subject: x\r\n\r\nx\r\n");
        h.pass();
        h.azdrive();
        another_drive(&h);
        if restart {
            h.restart();
        }
        for _ in 0..4 {
            h.pass();
            h.clock.advance(60);
        }
        assert!(h.stand.has(ADDRESS, &email), "restart: {restart}");
        assert_eq!(h.sealed_names().len(), 1, "restart: {restart}");
    }
}

/// The mark of a message the person filed, and the storage, outlive a rotation of the journal and a restart.
#[test]
fn a_filed_message_stays_after_a_rotation_and_a_restart_also_when_it_comes_back_to_the_inbox() {
    let mut h = harness_with(0, Backlog::Copy, true, DAY);
    h.stand.add_folder(ADDRESS, "f-work", "Work", None, None);
    h.pass();
    h.clock.advance(60);
    let email = h.deliver(b"Subject: x\r\n\r\nx\r\n");
    h.pass();
    h.azdrive();
    h.pass();
    move_to(&h, &email, "f-work");
    h.clock.advance(DAY);
    h.pass();
    move_to(&h, &email, "mb-inbox");
    h.engine.set_rotate_bytes(10);
    h.pass();
    h.restart();
    for _ in 0..3 {
        h.clock.advance(DAY);
        h.pass();
    }
    assert!(h.stand.has(ADDRESS, &email));
    assert!(h.sealed_names().is_empty(), "and it is not copied again");
}
