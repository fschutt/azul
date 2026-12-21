//! The engine against a Stalwart stand-in: new mail, old mail, the acks, the delete rule, and what
//! goes wrong. The sealed files are opened with the drive's secret, as a device would.

use std::{fs, path::PathBuf, time::SystemTime};

use azlin_drop::{
    handover::{name_of_sealed, object_key, sha256_hex, Ack},
    plain::{self, DropMeta, Folder},
    DropPublicRecord, DropSecret, Seeded,
};
use serde_json::json;

use crate::{
    engine::{Engine, PassReport, Paths},
    fake_jmap::{FakeConnect, Stand, Where},
    journal::{Journal, Step},
    rules::{mailbox_id, Backlog, MailboxRule, Rules},
    status,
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
    secret: DropSecret,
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

    fn write_link(&self, suite: u16, key_id: &str, public: &str) {
        let drop_file = json!({ "version": 1, "drive": "d_1", "drop": { "suite": suite, "key_id": key_id, "public": public } });
        fs::write(&self.paths.drop_file, drop_file.to_string()).unwrap();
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

    /// What `azdrive` does: upload, read back, write the ack.
    fn azdrive(&self) {
        for name in self.sealed_names() {
            let ack_path = self.paths.spool.join(format!("{name}.ack"));
            if ack_path.exists() {
                continue;
            }
            let bytes = fs::read(self.paths.spool.join(format!("{name}.azx"))).unwrap();
            let ack = Ack {
                object: object_key(&name).unwrap(),
                size: bytes.len() as u64,
                sha256: sha256_hex(&bytes),
                at: 1,
            };
            fs::write(ack_path, ack.to_json()).unwrap();
        }
    }

    /// A device opens a sealed file of the spool.
    fn open(&self, name: &str) -> (DropMeta, Vec<u8>) {
        let bytes = fs::read(self.paths.spool.join(format!("{name}.azx"))).unwrap();
        let plain = azlin_drop::open(
            &self.secret,
            &[5],
            format!("drop:{name}").as_bytes(),
            &bytes,
        )
        .unwrap();
        let (meta, message) = plain::decode(&plain).unwrap();
        (meta, message.to_vec())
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
    let (secret, public) =
        DropSecret::generate(&mut Seeded::new(b"drop key of the drive")).unwrap();
    let record = DropPublicRecord::of(&public);
    fs::write(
        &paths.drop_file,
        json!({ "version": 1, "drive": "d_1", "drop": record }).to_string(),
    )
    .unwrap();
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
        secret,
        paths,
        restarts: 0,
    }
}

fn harness() -> Harness {
    harness_with(0, Backlog::Undecided, true, DAY)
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
    let (meta, plain) = h.open(&names[0]);
    assert_eq!(plain, message);
    assert_eq!((meta.received, meta.folder), (T0 + 60, Folder::Inbox));
    assert_eq!(meta.keywords, vec!["$seen".to_string()]);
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
    let (meta, _) = h.open(&h.sealed_names()[0]);
    assert_eq!(meta.folder, Folder::Spam);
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

#[test]
fn an_ack_with_another_hash_is_not_believed() {
    let mut h = harness_with(0, Backlog::Undecided, true, 0);
    h.pass();
    h.clock.advance(1);
    let email = h.deliver(b"Subject: x\r\n\r\ny\r\n");
    h.pass();
    let name = h.sealed_names().remove(0);
    let wrong = Ack {
        object: object_key(&name).unwrap(),
        size: 10,
        sha256: sha256_hex(b"something else"),
        at: 1,
    };
    fs::write(h.paths.spool.join(format!("{name}.ack")), wrong.to_json()).unwrap();
    let report = h.pass();
    assert_eq!(report.verified, 0);
    assert!(
        report.errors.iter().any(|e| e.starts_with("ack-mismatch:")),
        "{report:?}"
    );
    assert!(h.stand.has(ADDRESS, &email));
    assert!(
        !h.paths.spool.join(format!("{name}.ack")).exists(),
        "the ack is removed so azdrive does it again"
    );
    h.azdrive();
    let report = h.pass();
    assert_eq!((report.verified, report.deleted), (1, 1), "{report:?}");
}

#[test]
fn an_ack_for_another_object_or_a_broken_ack_is_not_believed() {
    let mut h = harness_with(0, Backlog::Undecided, true, 0);
    h.pass();
    h.clock.advance(1);
    h.deliver(b"Subject: x\r\n\r\ny\r\n");
    h.pass();
    let name = h.sealed_names().remove(0);
    let bytes = fs::read(h.paths.spool.join(format!("{name}.azx"))).unwrap();
    let other = Ack {
        object: format!(".azlin/drop/{}", "0".repeat(32)),
        size: bytes.len() as u64,
        sha256: sha256_hex(&bytes),
        at: 1,
    };
    fs::write(h.paths.spool.join(format!("{name}.ack")), other.to_json()).unwrap();
    assert_eq!(h.pass().verified, 0);
    fs::write(h.paths.spool.join(format!("{name}.ack")), "not json").unwrap();
    let report = h.pass();
    assert_eq!(report.verified, 0);
    assert!(
        report.errors.iter().any(|e| e.starts_with("ack-bad:")),
        "{report:?}"
    );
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
    let item = journal.item(&h.id(), &email).unwrap().clone();
    journal
        .append(
            &crate::journal::Event::new(T0 + 2, &h.id(), Step::Sealing)
                .email(&email)
                .hash(&item.hash)
                .object(&name),
        )
        .unwrap();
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
fn a_crash_before_the_file_seals_again_under_the_same_name() {
    let mut h = harness();
    h.pass();
    h.clock.advance(1);
    let email = h.deliver(b"Subject: x\r\n\r\ny\r\n");
    h.pass();
    let name = h.sealed_names().remove(0);
    let mut journal = Journal::open(&h.paths.state).unwrap();
    let item = journal.item(&h.id(), &email).unwrap().clone();
    journal
        .append(
            &crate::journal::Event::new(T0 + 2, &h.id(), Step::Sealing)
                .email(&email)
                .hash(&item.hash)
                .object(&name),
        )
        .unwrap();
    drop(journal);
    fs::remove_file(h.paths.spool.join(format!("{name}.azx"))).unwrap();
    h.restart();
    let report = h.pass();
    assert_eq!(report.sealed, 1, "{report:?}");
    assert_eq!(h.sealed_names(), vec![name.clone()]);
    assert_eq!(h.open(&name).1, b"Subject: x\r\n\r\ny\r\n");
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
    h.write_link(9, &"00".repeat(16), "AAAA");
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
    assert_eq!((report.noticed, report.sealed), (2, 2), "{report:?}");
    assert!(h.step_of(&a).is_some() && h.step_of(&b).is_some());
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
    let ack = Ack {
        object: object_key(&name).unwrap(),
        size: 1,
        sha256: sha256_hex(b"x"),
        at: 1,
    };
    let ack_path: PathBuf = h.paths.spool.join(format!("{name}.ack"));
    fs::write(&ack_path, ack.to_json()).unwrap();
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
    assert_eq!(status.drop_suite, Some(5));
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
