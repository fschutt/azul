//! The update of a mail server that is held in memory: it answers the scripts by their first line, and mail from others arrives whenever they reach it.
//! What the scripts themselves do in a shell is tested in `mail_update_scripts_test.rs`.

use std::{
    panic::{catch_unwind, AssertUnwindSafe},
    sync::Mutex,
};

use azlin_update_flow::{
    flow::{self, Bench, Door, Loses, Overtime, Report, Why},
    journal::Place,
    lock,
};
use azul_storage::testing::TempDir;

use super::*;
use crate::{
    mail_check::Signature,
    mail_check_fake::{answer as mail_answer, Sick},
    ssh::HostKey,
    stalwart_files::pinned,
    words::Outcome,
};

const OLD: &str = "v1.3.2-v2.0.1";
const NEW: &str = "v1.4.0-v2.0.1";

fn new_release() -> Release {
    Release { stalwart: "v1.4.0".to_string(), cli: "v2.0.1".to_string() }
}

/// What an update can lose or change.
#[derive(Clone, Default)]
struct Data {
    mails: u32,
    /// The test mailboxes with their password.
    testers: Vec<(String, u32)>,
}

#[derive(Default)]
struct State {
    data: Data,
    copy: Option<Data>,
    /// The mails that the server said yes to: all of them have to be there at the end.
    accepted: u32,
    link: String,
    running: bool,
    /// The rule of the unit is on the disk, and the process that runs has it.
    hold: bool,
    ruled: bool,
    passwords: u32,
    log: Vec<String>,
    /// These scripts fail each time: `(name, exit code, what the script says)`.
    fails: Vec<(&'static str, i32, &'static str)>,
    /// How a script answers in place of this server: `(name, answer)`.
    says: Vec<(&'static str, &'static str)>,
    /// What does not work with the new version, and for how many looks (0: for all).
    sick: Sick,
    sick_looks: u32,
    looks: u32,
    /// The new version ends at its start.
    new_ends: bool,
    /// The new version has another signing key.
    new_key: bool,
    /// Port 465 of the new version answers on the server itself and not to others.
    new_hides: bool,
    /// So many times DNS has the key of the domain; then nobody answers.
    dns: u32,
}

struct Fake(Mutex<State>);

fn ok(stdout: &str) -> Outcome<Output> {
    Ok(Output { code: 0, stdout: stdout.to_string(), ..Output::default() })
}

fn tag_of(script: &str) -> String {
    let first = script.lines().next().unwrap_or_default();
    if let Some(name) = first.strip_prefix("# azlin-mail-update:") {
        return name.to_string();
    }
    if let Some(name) = first.strip_prefix("# azlin-mail-check:") {
        return format!("mail-{name}");
    }
    if script.contains("healthz/ready") {
        return "health".to_string();
    }
    if script.contains("ONLY_FETCH=1") {
        return "fetch".to_string();
    }
    if script.contains("cli query Domain") { "domains".to_string() } else { "other".to_string() }
}

impl State {
    fn is_new(&self) -> bool {
        self.link == NEW
    }

    fn door(&self) -> String {
        let door = match (self.running, self.ruled) {
            (false, _) => "stopped",
            (true, true) => "shut",
            (true, false) => "open:203.0.113.7:25",
        };
        format!("AZ-DOOR={door}\n")
    }

    fn start(&mut self) {
        self.running = !(self.new_ends && self.is_new());
        self.ruled = self.hold;
    }

    fn health(&self) -> String {
        let version = self.link.split_once("-v").map(|(version, _)| version.trim_start_matches('v')).unwrap_or_default();
        if !self.running {
            return format!("SERVICE=failed\nREADY=000\nVERSION=stalwart {version}\n");
        }
        let key = if self.new_key && self.is_new() { "b3RoZXI=" } else { "a2V5" };
        let ports: String = [25, 465, 993, 443].iter().map(|port| format!("LISTEN=[::]:{port} users:((\"stalwart\",pid=1,fd=9))\n")).collect();
        format!("SERVICE=active\nREADY=200\nVERSION=stalwart {version}\n{ports}DOMAIN={{\"name\":\"example.org\",\"id\":\"b\"}}\nDKIM={{\"selector\":\"s1\",\"stage\":\"active\",\"publicKey\":\"{key}\",\"domainId\":\"b\",\"id\":\"k1\"}}\n")
    }

    fn mail(&mut self, tag: &str, script: &str) -> String {
        match tag {
            "mail-begin" => {
                self.passwords += 1;
                for name in script.split("\"name\":\"").skip(1).filter_map(|rest| rest.split('"').next()) {
                    self.data.testers.retain(|(known, _)| known != name);
                    self.data.testers.push((name.to_string(), self.passwords));
                }
                return format!("AZ-SECRET=password-{:032}\nAZ-STATE=changed\n", self.passwords);
            }
            "mail-end" => self.data.testers.retain(|(name, _)| !script.contains(name.as_str())),
            _ => {}
        }
        let mut sick = Sick::Nothing;
        if tag == "mail-ask" {
            if self.is_new() {
                self.looks += 1;
                if self.sick_looks == 0 || self.looks <= self.sick_looks {
                    sick = self.sick;
                }
            }
            // a mailbox that is gone, or one with another password, refuses the sign-in
            let knows = |line: &str| self.data.testers.iter().any(|(name, password)| line.contains(&format!("\"{name}@example.org:password-{password:032}\"")));
            if !script.lines().filter(|line| line.contains("user = \"azlin-check-")).all(knows) {
                sick = Sick::Closed;
            }
        }
        mail_answer(script, sick).unwrap()
    }

    fn answer(&mut self, tag: &str, script: &str) -> Outcome<Output> {
        if let Some((_, code, error)) = self.fails.iter().find(|(name, ..)| *name == tag) {
            return Ok(Output { code: *code, stderr: format!("{error}\n"), ..Output::default() });
        }
        if let Some((_, says)) = self.says.iter().find(|(name, _)| *name == tag) {
            return ok(says);
        }
        let text = match tag {
            "look" => format!("ARCH=x86_64\nCURRENT={}\nDATA_KB=1000\nCONF_KB=20\nBIN_KB=200000\nFREE_COPIES_KB=50000000\nFREE_PROGRAMS_KB=50000000\nONE_DISK=yes\nHOLD=yes\nPLACE=\nAZ-LOOKED=1\n", self.link),
            "size" => "KB=1020\n".to_string(),
            "close" => {
                (self.running, self.hold) = (false, true);
                self.door()
            }
            "door" => self.door(),
            "keep" => {
                assert!(!self.running, "a copy of data that a server writes to");
                self.copy = Some(self.data.clone());
                format!("AZ-COPY=/var/backups/azlin/{OLD}\n")
            }
            "put-in" => {
                assert!(!self.running && self.copy.is_some());
                (self.link, self.hold) = (NEW.to_string(), true);
                self.start();
                String::new()
            }
            "put-back" => {
                (self.running, self.hold) = (false, true);
                self.data = self.copy.clone().expect("a copy");
                self.link = OLD.to_string();
                String::new()
            }
            "start" => {
                if !self.running {
                    self.start();
                }
                String::new()
            }
            "open" => {
                (self.hold, self.ruled) = (false, false);
                self.door()
            }
            "outside" => {
                let answers = |port: u16| if self.running && !self.ruled && !(self.new_hides && self.is_new() && port == 465) { "yes" } else { "no" };
                let ports: String = [25, 443, 465, 993].iter().map(|port| format!("AZ-PORT={port} 4 {}\n", answers(*port))).collect();
                format!("{ports}AZ-CERT=0\nAZ-LOOKED=1\n")
            }
            "administration" if self.running => "AZ-ADMINISTRATION=own\nAZ-SERVICE=active\n".to_string(),
            "administration" => "AZ-ADMINISTRATION=nobody\nAZ-SERVICE=failed\n".to_string(),
            "health" => self.health(),
            "domains" => "DOMAIN={\"name\":\"example.org\",\"id\":\"b\"}\n".to_string(),
            "fetch" | "end" | "may-go-back" => String::new(),
            _ if !self.running => return Ok(Output { code: 7, stderr: "no server\n".to_string(), ..Output::default() }),
            _ => self.mail(tag, script),
        };
        ok(&text)
    }
}

impl SshTransport for Fake {
    fn scan_host_key(&self, _host: &str, _port: u16) -> Outcome<HostKey> {
        Err(Words::new("azworkspace-ssh-unreachable"))
    }

    fn run(&self, _target: &Target, script: &str, _timeout: Duration) -> Outcome<Output> {
        let mut state = self.0.lock().unwrap();
        // others hand in a mail whenever they reach the server
        if state.running && !state.ruled {
            state.data.mails += 1;
            state.accepted += 1;
        }
        let tag = tag_of(script);
        state.log.push(tag.clone());
        state.answer(&tag, script)
    }
}

impl Names for Fake {
    fn signature(&self, _bytes: &[u8], _domain: &str) -> Signature {
        unreachable!("the kept keys are used")
    }

    fn txt(&self, name: &str) -> Option<Vec<String>> {
        let mut state = self.0.lock().unwrap();
        state.dns = state.dns.checked_sub(1)?;
        (name == "s1._domainkey.example.org").then(|| vec!["v=DKIM1; k=ed25519; p=a2V5".to_string()])
    }
}

/// Good when the key of before is known.
fn signed_with(_bytes: &[u8], domain: &str, records: &KeptRecords) -> Signature {
    if records.contains_key(&format!("s1._domainkey.{domain}")) { Signature::Good } else { Signature::Unknown }
}

/// The server, the folder of the record, and what a person was told.
struct Bed {
    server: Fake,
    folder: TempDir,
    told: Mutex<Vec<String>>,
}

impl Bed {
    fn new(change: impl FnOnce(&mut State)) -> Bed {
        let mut state = State { link: OLD.to_string(), running: true, dns: 1, data: Data { mails: 42, ..Data::default() }, accepted: 42, ..State::default() };
        change(&mut state);
        Bed { server: Fake(Mutex::new(state)), folder: TempDir::new("mail-update"), told: Mutex::new(Vec::new()) }
    }

    fn read<T>(&self, get: impl FnOnce(&State) -> T) -> T {
        get(&self.server.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner))
    }

    fn set(&self, change: impl FnOnce(&mut State)) {
        change(&mut self.server.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner));
    }

    fn place(&self) -> Place {
        Place::new(self.folder.path())
    }

    /// Works with new hands, as a program that was started a moment ago.
    fn with<T>(&self, server: Server, on: &mut dyn FnMut(Stage), work: impl FnOnce(&mut MailHands<'_>, &mut Bench<'_>) -> T) -> T {
        let limits = Limits::default();
        let tools = Tools { between: Duration::ZERO, ..Tools::new(&self.server, &self.server, signed_with, &limits) };
        let mut tell = |told: Told<'_>| {
            let line = match told {
                Told::Trouble(trouble) => format!("trouble {}", trouble.stage.word()),
                Told::Waits(end) => format!("waits {}", end.word()),
                Told::TestersLeft(why) => why.to_string(),
            };
            self.told.lock().unwrap().push(line);
        };
        let mut hands = MailHands::new(tools, server, "azci update mail --continue".to_string(), &mut tell);
        let place = self.place();
        work(&mut hands, &mut Bench { place: &place, clock: &|| 1_700_000_000_000, on, overtime: Overtime::EndsItself })
    }

    fn server() -> Server {
        Server { domain: "example.org".to_string(), mail_host: "mail.example.org".to_string() }
    }

    fn update(&self, on: &mut dyn FnMut(Stage)) -> Report {
        self.with(Bed::server(), on, |hands, bench| {
            let task = hands.ready(&new_release(), pinned()).unwrap();
            let turn = lock::take(self.folder.path()).unwrap();
            flow::run(&turn, &task, hands, bench).unwrap()
        })
    }

    /// The program that takes up an update knows its server from the record only.
    fn resume(&self) -> Option<Report> {
        let nobody = Server { domain: String::new(), mail_host: String::new() };
        self.with(nobody, &mut |_| {}, |hands, bench| {
            let turn = lock::take(self.folder.path()).unwrap();
            flow::resume(&turn, hands, bench).unwrap()
        })
    }

    /// Every mail that the server said yes to is there, and it takes mail.
    fn assert_well(&self, link: &str, what: &str) {
        self.read(|s| {
            assert_eq!((s.link.as_str(), s.running, s.ruled, s.hold), (link, true, false, false), "{what}: {:?}", s.log);
            assert_eq!(s.data.mails, s.accepted, "{what}: mail was lost: {:?}", s.log);
            assert!(s.data.testers.is_empty(), "{what}: the test mailboxes are still there: {:?}", s.log);
        });
        assert_eq!(self.place().read().unwrap(), None, "{what}");
    }
}

fn worse(why: &Why) -> Vec<&str> {
    match why {
        Why::Worse(all) => all.iter().map(|one| one.name.as_str()).collect(),
        other => panic!("{other}"),
    }
}

#[test]
fn a_good_update_ends_with_the_new_version_open_and_all_mail_there() {
    let bed = Bed::new(|_| {});
    let report = bed.update(&mut |_| {});
    let End::Done { copy, tests } = &report.end else { panic!("{report:?}") };
    assert_eq!((copy.as_str(), report.from.as_str(), report.to.as_str()), ("/var/backups/azlin/v1.3.2-v2.0.1", OLD, NEW));
    assert!(tests.worse.is_empty() && tests.bad_before.is_empty() && tests.good > 15, "{tests:?}");
    bed.assert_well(NEW, "a good update");
    let steps: Vec<String> = bed.read(|s| s.log.iter().filter(|tag| ["fetch", "close", "keep", "put-in", "door", "open", "outside", "mail-end", "end"].contains(&tag.as_str())).cloned().collect());
    assert_eq!(steps, ["fetch", "outside", "close", "keep", "put-in", "door", "open", "outside", "mail-end", "end"]);
}

#[test]
fn a_new_version_that_is_worse_goes_back_before_others_reached_it() {
    let changes: [(&str, fn(&mut State)); 4] = [
        ("strangers are refused", |s| s.sick = Sick::Stranger),
        ("signing key s1 of example.org", |s| s.new_key = true),
        ("mail from another server", |s| s.sick = Sick::Arrival),
        ("answers", |s| s.new_ends = true),
    ];
    for (name, change) in changes {
        let bed = Bed::new(change);
        let report = bed.update(&mut |_| {});
        let End::WentBack { why, tests } = &report.end else { panic!("{name}: {report:?}") };
        assert!(worse(why).contains(&name), "{name}: {why}");
        assert!(tests.worse.is_empty(), "{name}");
        bed.assert_well(OLD, name);
    }
}

#[test]
fn a_test_that_works_when_it_is_asked_again_takes_nothing_back() {
    for looks in [1, LOOKS - 1] {
        let bed = Bed::new(|s| (s.sick, s.sick_looks) = (Sick::Arrival, looks));
        assert!(matches!(bed.update(&mut |_| {}).end, End::Done { .. }));
        bed.assert_well(NEW, "red for a moment");
    }
}

#[test]
fn a_fault_that_only_others_see_leaves_the_choice_to_a_person() {
    let bed = Bed::new(|s| s.new_hides = true);
    let report = bed.update(&mut |_| {});
    let End::Undecided { why, loses, door, to_type, .. } = &report.end else { panic!("{report:?}") };
    assert_eq!((worse(why), loses, door, to_type.as_str()), (vec!["port 465 from outside over IPv4"], &Loses::SinceOpened, &Door::Open, "azci update mail --continue"));
    assert_eq!(*bed.told.lock().unwrap(), ["waits undecided"]);
    // the new version goes on and takes mail
    bed.read(|s| assert!(s.is_new() && s.running && !s.ruled && s.data.mails == s.accepted && s.data.testers.len() == 2));
    // the port is mended, and the person goes on
    bed.set(|s| s.new_hides = false);
    assert!(matches!(bed.resume().unwrap().end, End::Done { .. }));
    bed.assert_well(NEW, "after the choice");
}

#[test]
fn an_update_without_a_mailbox_for_tests_is_not_begun() {
    let bed = Bed::new(|s| s.fails.push(("mail-begin", 1, "no space")));
    let report = bed.update(&mut |_| {});
    let End::StayedOld { why: Why::NotReady(why) } = &report.end else { panic!("{report:?}") };
    assert!(why.to_string().contains("no space"), "{why}");
    assert!(bed.read(|s| !s.log.iter().any(|tag| tag == "close" || tag == "start")), "the server went on");
    bed.assert_well(OLD, "not begun");
}

#[test]
fn a_step_that_fails_before_the_new_version_leaves_the_old_one_open() {
    let stays: [(&str, fn(&mut State)); 5] = [
        ("does not stop", |s| s.fails.push(("close", 31, "AZ-ERROR=stop"))),
        ("does not say whether it stopped", |s| s.fails.push(("close", 31, "AZ-ERROR=not-known"))),
        ("the ports are not known", |s| s.says.push(("close", "AZ-DOOR=unknown:ports\n"))),
        ("the disk is full", |s| s.fails.push(("keep", 33, "AZ-ERROR=copy"))),
        ("the copy says no place", |s| s.says.push(("keep", "\n"))),
    ];
    for (what, change) in stays {
        let bed = Bed::new(change);
        let report = bed.update(&mut |_| {});
        assert!(matches!(report.end, End::StayedOld { .. }), "{what}: {report:?}");
        bed.assert_well(OLD, what);
    }
    // the new program was changed on the disk since it was checked
    let bed = Bed::new(|s| s.fails.push(("put-in", 26, "AZ-ERROR=new-program")));
    let report = bed.update(&mut |_| {});
    let End::WentBack { why: Why::NotPutIn(why), .. } = &report.end else { panic!("{report:?}") };
    assert!(why.to_string().contains(NEW), "{why}");
    bed.assert_well(OLD, "not put in");
}

#[test]
fn a_server_that_others_reach_during_the_tests_is_left_to_a_person_when_it_is_worse() {
    let leaks = |s: &mut State| s.says.push(("door", "AZ-DOOR=open:203.0.113.7:25\n"));
    // it is good: it is opened as planned
    let bed = Bed::new(leaks);
    assert!(matches!(bed.update(&mut |_| {}).end, End::Done { .. }));
    // it is worse, and others may have handed in mail
    let bed = Bed::new(|s| {
        leaks(s);
        s.sick = Sick::Stranger;
    });
    let report = bed.update(&mut |_| {});
    let End::Undecided { loses: Loses::Said(loses), .. } = &report.end else { panic!("{report:?}") };
    assert!(loses.to_string().contains("mail since 20"), "{loses}");
    assert!(bed.read(|s| s.is_new() && !s.log.iter().any(|tag| tag == "put-back")));
}

#[test]
fn a_server_that_nobody_reaches_after_the_opening_stays_closed_and_a_person_is_told() {
    let bed = Bed::new(|s| s.says.push(("open", "AZ-DOOR=shut\n")));
    let report = bed.update(&mut |_| {});
    assert!(matches!(&report.end, End::Undecided { why: Why::NotOpened(_), loses: Loses::PerhapsSinceOpened, .. }), "{report:?}");
    assert!(bed.read(|s| s.is_new() && !s.running && s.hold && s.data.mails == s.accepted));
    assert_eq!(*bed.told.lock().unwrap(), ["waits undecided"]);
}

#[test]
fn an_update_that_breaks_off_at_any_step_is_ended_by_the_next_program() {
    let mut stage = Some(Stage::FIRST);
    while let Some(cut) = stage {
        // the stages of the way back come only with a version that is worse
        for sick in [Sick::Nothing, Sick::Stranger] {
            let bed = Bed::new(|s| s.sick = sick);
            let what = format!("{} {sick:?}", cut.word());
            let broke = catch_unwind(AssertUnwindSafe(|| {
                let _ended = bed.update(&mut |stage| {
                    if stage == cut {
                        std::panic::panic_any("the power is gone");
                    }
                });
            }))
            .is_err();
            if !broke {
                continue;
            }
            // the computer starts again, and with it the service, unless its program is being exchanged
            bed.set(|s| s.start());
            let report = bed.resume().unwrap_or_else(|| panic!("{what}: the record is gone"));
            let link = match (&report.end, cut, sick) {
                (End::StayedOld { .. }, Stage::Known | Stage::Closing | Stage::Keeping, _) | (End::WentBack { .. }, Stage::PuttingIn, _) => OLD,
                (End::Done { .. }, Stage::PutIn | Stage::Opening | Stage::Opened, Sick::Nothing) => NEW,
                (End::WentBack { .. }, Stage::PutIn | Stage::GoingBack | Stage::OldInPlace, Sick::Stranger) => OLD,
                _ => panic!("{what}: {report:?}"),
            };
            bed.assert_well(link, &what);
        }
        stage = cut.next();
    }
}

#[test]
fn the_signature_is_checked_with_the_key_of_before() {
    // DNS answers once, before the update
    let bed = Bed::new(|s| s.dns = 1);
    let report = bed.update(&mut |stage| {
        if stage == Stage::Closing {
            let journal = bed.place().read().unwrap().unwrap();
            assert_eq!(journal.before.get("signature of sent mail"), Some(&Finding::Works));
        }
    });
    assert!(matches!(&report.end, End::Done { tests, .. } if tests.not_tested.is_empty()), "{report:?}");
    // a domain without a key in DNS: not tested before, so not compared
    let bed = Bed::new(|s| s.dns = 0);
    let report = bed.update(&mut |_| {});
    let End::Done { tests, .. } = &report.end else { panic!("{report:?}") };
    assert_eq!(tests.not_tested.iter().map(|(name, _)| name.as_str()).collect::<Vec<_>>(), ["signature of sent mail"]);
}

#[test]
fn an_update_that_cannot_work_is_refused_while_the_server_goes_on() {
    let look = |from: &'static str, to: &'static str| -> &'static str {
        let good = "ARCH=x86_64\nCURRENT=v1.3.2-v2.0.1\nDATA_KB=1000\nCONF_KB=20\nBIN_KB=200000\nFREE_COPIES_KB=50000000\nFREE_PROGRAMS_KB=50000000\nONE_DISK=yes\nHOLD=yes\nPLACE=\n";
        assert!(good.contains(from), "{from}");
        Box::leak(good.replace(from, to).into_boxed_str())
    };
    let refusals = [
        (look("FREE_COPIES_KB=50000000", "FREE_COPIES_KB=900"), "not enough space"),
        // an answer that is missing is no zero
        (look("DATA_KB=1000", "DATA_KB="), "not complete (DATA_KB)"),
        (look("FREE_COPIES_KB=50000000\n", ""), "not complete (FREE_COPIES_KB)"),
        (look("HOLD=yes", "HOLD=no"), "cannot keep others out"),
        (look("HOLD=yes\n", ""), "cannot keep others out"),
        (look("PLACE=", "PLACE=/var/lib/stalwart/data"), "/var/lib/stalwart/data"),
        (look("CURRENT=v1.3.2-v2.0.1", "CURRENT="), "which mail server version"),
        (look("CURRENT=v1.3.2", "CURRENT=v1.4.0"), "already runs v1.4.0"),
        (look("ARCH=x86_64", "ARCH=riscv64"), "riscv64"),
    ];
    for (says, why) in refusals {
        let bed = Bed::new(|s| s.says.push(("look", says)));
        let refused = bed.with(Bed::server(), &mut |_| {}, |hands, _| hands.ready(&new_release(), pinned())).unwrap_err();
        assert!(refused.to_string().contains(why), "{why}: {refused}");
        assert_eq!(bed.read(|s| s.log.clone()), ["look"], "{why}");
    }
    let bed = Bed::new(|_| {});
    let unknown = bed.with(Bed::server(), &mut |_| {}, |hands, _| hands.ready(&Release { stalwart: "v9.9.9".to_string(), cli: "v2.0.1".to_string() }, pinned())).unwrap_err();
    assert!(unknown.to_string().contains("has not checked version v9.9.9"), "{unknown}");
    let bed = Bed::new(|s| s.fails.push(("fetch", 21, "AZ-ERROR=checksum:stalwart.tar.gz")));
    let changed = bed.with(Bed::server(), &mut |_| {}, |hands, _| hands.ready(&new_release(), pinned())).unwrap_err();
    assert!(changed.to_string().contains("does not match its checksum"), "{changed}");
}

#[test]
fn the_password_of_the_administrator_goes_to_the_mail_server_alone() {
    // these scripts sign in as the administrator
    let signs_in = |tag: &str| matches!(tag, "health" | "domains" | "mail-begin" | "mail-end");
    // somebody else listens on the port already: the update is not begun
    let bed = Bed::new(|s| s.says.push(("administration", "AZ-ADMINISTRATION=other\nAZ-SERVICE=active\n")));
    let report = bed.update(&mut |_| {});
    let End::StayedOld { why: Why::NotReady(why) } = &report.end else { panic!("{report:?}") };
    assert!(why.to_string().contains("port 8080"), "{why}");
    assert!(bed.read(|s| !s.log.iter().any(|tag| signs_in(tag) || tag == "close")), "{:?}", bed.read(|s| s.log.clone()));
    // an answer that nobody understands counts the same
    let bed = Bed::new(|s| s.says.push(("administration", "\n")));
    assert!(matches!(bed.update(&mut |_| {}).end, End::StayedOld { .. }));
    assert!(bed.read(|s| !s.log.iter().any(|tag| signs_in(tag))));
    // each round of tests asks again before it signs in: the server was stopped in between
    let bed = Bed::new(|_| {});
    assert!(matches!(bed.update(&mut |_| {}).end, End::Done { .. }));
    let log = bed.read(|s| s.log.clone());
    let mut asked = false;
    for tag in &log {
        match tag.as_str() {
            "administration" => asked = true,
            "close" | "put-in" | "open" => asked = false,
            other => assert!(asked || !signs_in(other), "{other}: {log:?}"),
        }
    }
}

#[test]
fn test_mailboxes_that_stay_are_told() {
    let bed = Bed::new(|s| s.says.push(("mail-end", "AZ-LEFT=unknown\n")));
    assert!(matches!(bed.update(&mut |_| {}).end, End::Done { .. }));
    let told = bed.told.lock().unwrap().clone();
    assert!(told.len() == 1 && told[0].contains("azlin-check-"), "{told:?}");
}

#[test]
fn each_step_has_a_time_and_a_size_that_is_not_known_gets_the_most() {
    let bed = Bed::new(|s| s.says.push(("size", "\n")));
    bed.with(Bed::server(), &mut |_| {}, |hands, _| {
        let journal = Journal::new(PART, OLD, NEW, 1);
        hands.begins(&journal);
        assert_eq!(hands.kb, None);
        assert!(hands.limit(Stage::Keeping) >= Duration::from_secs(MOST_COPY_SECONDS));
        // 100 GB
        hands.kb = Some(100_000_000);
        assert_eq!(hands.limit(Stage::Keeping), Duration::from_secs(10_000 + 300));
        let mut stage = Some(Stage::FIRST);
        while let Some(at) = stage {
            assert!(hands.limit(at) >= Duration::from_secs(600), "{}", at.word());
            stage = at.next();
        }
    });
}
