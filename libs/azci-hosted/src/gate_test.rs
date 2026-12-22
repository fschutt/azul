use std::{
    cell::RefCell,
    collections::VecDeque,
    sync::atomic::{AtomicU32, Ordering},
};

use azlin_credits::server::ticket::TicketKey;

use super::*;
use crate::keys::Key;

const NOW: u64 = 1_797_933_600;

/// A folder of its own, removed at the end.
struct Dir(PathBuf);

impl Dir {
    fn new() -> Dir {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let name = format!("azci-hosted-gate-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed));
        let dir = std::env::temp_dir().join(name);
        fs::create_dir_all(&dir).unwrap();
        Dir(dir)
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _gone = fs::remove_dir_all(&self.0);
    }
}

/// A token server that answers by a script and writes down what it was asked; without a script it says yes.
#[derive(Default)]
struct Fake {
    says: RefCell<VecDeque<Option<Why>>>,
    asked: RefCell<Vec<String>>,
}

impl Fake {
    fn saying(answers: Vec<Option<Why>>) -> Fake {
        Fake { says: RefCell::new(answers.into()), asked: RefCell::default() }
    }

    fn ask(&self, what: String) -> Result<(), Why> {
        self.asked.borrow_mut().push(what);
        self.says.borrow_mut().pop_front().flatten().map_or(Ok(()), Err)
    }

    fn asked(&self) -> Vec<String> {
        std::mem::take(&mut self.asked.borrow_mut())
    }
}

impl Ledger for Fake {
    fn start(&self, hold: &str) -> Result<StartAnswer, Why> {
        self.ask(format!("start {hold}"))?;
        Ok(StartAnswer { hold: hold.into(), stop_at: NOW + 500 })
    }

    fn settle(&self, r: &SettleRequest) -> Result<SettleAnswer, Why> {
        self.ask(format!("settle {} {} {}", r.hold, r.cpu_s, r.egress_bytes))?;
        Ok(SettleAnswer { hold: r.hold.clone(), currency: "EUR".into(), cost_micros: r.cpu_s * 100, released_micros: 0 })
    }

    fn release(&self, hold: &str) -> Result<(), Why> {
        self.ask(format!("release {hold}"))
    }
}

fn later() -> Option<Why> {
    Some(Why::Later("no answer".into()))
}

fn no() -> Option<Why> {
    Some(Why::Refused { code: "hold_taken".into(), message: "Another server has this job.".into() })
}

struct Rig {
    dir: Dir,
    list: NodeList,
    entry: Key,
    ticket: TicketKey,
    spec: String,
    device: String,
}

impl Rig {
    fn new() -> Rig {
        let (entry, ticket) = (Key::generate().unwrap(), TicketKey::generate().unwrap());
        let (suite, keys) = ticket.public();
        let node = |digit: &str| Node {
            id: digit.repeat(64),
            class: "linux-x86-64".into(),
            cores: 4,
            memory_mb: 1024,
            key: entry.public(),
            addresses: vec!["203.0.113.7:7447".parse().unwrap()],
        };
        let list = NodeList {
            serial: 1,
            issued_at: NOW,
            expires_at: NOW + 1000,
            entry: entry.public(),
            ticket: Public { suite, keys },
            nodes: vec![node("a"), node("b")],
        };
        Rig { dir: Dir::new(), list, entry, ticket, spec: format!("sha384:{}", "0".repeat(96)), device: "d".repeat(64) }
    }

    fn gate(&self) -> Gate {
        Gate::open(&self.dir.0, &self.list, &"a".repeat(64)).unwrap()
    }

    fn offer(&self, hold: &str, change: impl FnOnce(&mut Ticket, &mut Placement)) -> Offer {
        let mut ticket = Ticket {
            hold: hold.into(),
            cap_micros: 6_000,
            currency: "EUR".into(),
            class: "linux-x86-64".into(),
            cpu_s: 60,
            cpu_nanos: 100_000,
            egress_micros: 10_000,
            expires_at: NOW + 600,
        };
        let mut placement = Placement {
            hold: hold.into(),
            spec: self.spec.clone(),
            device: self.device.clone(),
            node: "a".repeat(64),
            expires_at: NOW + 300,
        };
        change(&mut ticket, &mut placement);
        let (text, signature) = ticket.sign(&self.ticket, NOW).unwrap();
        let (placement, placement_signature) = placement.sign(&self.entry, NOW).unwrap();
        Offer { ticket: text, signature, placement, placement_signature }
    }

    fn admit(&self, gate: &Gate, hold: &str) -> Admitted {
        gate.admit(&self.offer(hold, |_, _| ()), &self.device, &self.spec, NOW).unwrap()
    }

    fn stage(&self, hold: &str) -> Stage {
        self.gate().read(hold).unwrap().stage
    }
}

#[test]
fn a_job_runs_once_and_its_receipt_is_sent() {
    let (rig, fake) = (Rig::new(), Fake::default());
    let gate = rig.gate();
    let job = rig.admit(&gate, "h_1");
    let meter = gate.start(&fake, &job).unwrap();
    assert_eq!((meter.stop_at, meter.cores), (NOW + 500, 4));
    gate.measured("h_1", 7, 0).unwrap();
    let paid = gate.end(&fake, &meter, 12_300, 5).unwrap().unwrap();
    assert_eq!(paid.cost_micros, 1300);
    assert_eq!(fake.asked(), ["start h_1", "settle h_1 13 5"]);
    assert_eq!(rig.stage("h_1"), Stage::Settled);
    // the same ticket again, also after a restart
    for gate in [&gate, &rig.gate()] {
        let again = gate.admit(&rig.offer("h_1", |_, _| ()), &rig.device, &rig.spec, NOW + 1);
        assert!(again.unwrap_err().contains("used on this server already"));
    }
    assert!(rig.gate().recover(&fake, &[], NOW + 60).is_empty());
    assert!(fake.asked().is_empty(), "nothing is open");
}

#[test]
fn only_this_job_of_this_client_on_this_server_is_let_in() {
    let rig = Rig::new();
    let gate = rig.gate();
    let refused = |offer: &Offer, device: &str, spec: &str, now: u64| gate.admit(offer, device, spec, now).unwrap_err();
    let good = rig.offer("h_1", |_, _| ());
    assert!(refused(&good, &"e".repeat(64), &rig.spec, NOW).contains("another machine"));
    assert!(refused(&good, &rig.device, &format!("sha384:{}", "1".repeat(96)), NOW).contains("another job"));
    assert!(refused(&good, &rig.device, &rig.spec, NOW + 301).contains("placement"));
    assert!(refused(&good, &rig.device, &rig.spec, NOW + 601).contains("ticket"));
    let there = rig.offer("h_1", |_, p| p.node = "b".repeat(64));
    assert!(refused(&there, &rig.device, &rig.spec, NOW).contains("another server"));
    let arm = rig.offer("h_1", |t, _| t.class = "linux-arm64".into());
    assert!(refused(&arm, &rig.device, &rig.spec, NOW).contains("linux-arm64"));
    let two = rig.offer("h_1", |_, p| p.hold = "h_2".into());
    assert!(refused(&two, &rig.device, &rig.spec, NOW).contains("two jobs"));
    let path = rig.offer("../h_1", |_, _| ());
    assert!(refused(&path, &rig.device, &rig.spec, NOW).contains("two jobs"));
    // a ticket with more credit in it than was signed, and one of another key
    let rich = Offer { ticket: good.ticket.replace("cap_micros=6000", "cap_micros=9000"), ..good.clone() };
    assert!(refused(&rich, &rig.device, &rig.spec, NOW).contains("ticket"));
    let theirs = Rig::new().offer("h_1", |_, _| ());
    assert!(refused(&theirs, &rig.device, &rig.spec, NOW).contains("ticket"));
    let mixed = Offer { placement: theirs.placement, placement_signature: theirs.placement_signature, ..good };
    assert!(refused(&mixed, &rig.device, &rig.spec, NOW).contains("placement"));
    assert_eq!(fs::read_dir(&rig.dir.0).unwrap().count(), 0, "nothing was noted");
    assert!(Gate::open(&rig.dir.0, &rig.list, &"c".repeat(64)).is_err(), "a machine that is not on the list");
}

#[test]
fn a_start_that_another_server_has_runs_nothing_and_releases_nothing() {
    let (rig, fake) = (Rig::new(), Fake::saying(vec![no()]));
    let gate = rig.gate();
    let job = rig.admit(&gate, "h_1");
    assert_eq!(gate.start(&fake, &job).unwrap_err(), "Another server has this job.");
    assert_eq!(fake.asked(), ["start h_1"]);
    assert!(gate.recover(&fake, &[], NOW).is_empty() && fake.asked().is_empty());
    assert_eq!(rig.stage("h_1"), Stage::Refused);
}

#[test]
fn a_start_without_an_answer_is_asked_again_and_then_given_back() {
    // the second time it answers
    let (rig, fake) = (Rig::new(), Fake::saying(vec![later(), None]));
    let gate = rig.gate();
    let job = rig.admit(&gate, "h_1");
    assert!(gate.start(&fake, &job).is_ok());
    assert_eq!(fake.asked(), ["start h_1", "start h_1"]);
    // never: the job does not run, and the hold is released when somebody answers again
    let fake = Fake::saying(vec![later(); 6]);
    let job = rig.admit(&gate, "h_2");
    assert!(gate.start(&fake, &job).unwrap_err().contains("not started"));
    assert_eq!(rig.stage("h_2"), Stage::Asked);
    fake.asked();
    assert!(gate.recover(&fake, &["h_1".into()], NOW).is_empty());
    assert_eq!(fake.asked(), ["release h_2"]);
    assert_eq!(rig.stage("h_2"), Stage::Released);
}

/// The server dies in every phase: after its restart each hold is settled when the job ran and released when it did not,
/// once, and never both.
#[test]
fn a_server_that_dies_ends_every_hold_after_its_restart() {
    let rig = Rig::new();
    let up = Fake::default();
    {
        let gate = rig.gate();
        rig.admit(&gate, "h_taken");
        let asked = rig.admit(&gate, "h_asked");
        gate.change(&asked.ticket.hold, |r| r.stage = Stage::Asked).unwrap();
        let ran = rig.admit(&gate, "h_ran");
        gate.start(&up, &ran).unwrap();
        gate.measured("h_ran", 21, 9).unwrap();
        gate.measured("h_ran", 20, 0).unwrap();
        let fresh = rig.admit(&gate, "h_fresh");
        gate.start(&up, &fresh).unwrap();
        let sent = rig.admit(&gate, "h_sent");
        let meter = gate.start(&up, &sent).unwrap();
        let down = Fake::saying(vec![later(); 3]);
        assert_eq!(gate.end(&down, &meter, 30_000, 0), Ok(None), "the receipt waits");
    }
    up.asked();
    let gate = rig.gate();
    assert!(gate.recover(&up, &[], NOW + 60).is_empty());
    let mut asked = up.asked();
    asked.sort();
    assert_eq!(asked, ["release h_asked", "release h_taken", "settle h_fresh 0 0", "settle h_ran 21 9", "settle h_sent 30 0"]);
    assert!(gate.recover(&up, &[], NOW + 120).is_empty());
    assert!(up.asked().is_empty(), "each once");
}

#[test]
fn a_receipt_that_comes_too_late_is_azlins_loss_and_is_said() {
    let (rig, fake) = (Rig::new(), Fake::default());
    let gate = rig.gate();
    let job = rig.admit(&gate, "h_1");
    gate.start(&fake, &job).unwrap();
    fake.asked();
    let said = gate.recover(&fake, &[], NOW + 600 + RECEIPT_S + 1);
    assert_eq!(said, ["h_1: ended without a receipt"]);
    assert!(fake.asked().is_empty() && rig.stage("h_1") == Stage::Lost);
    // a receipt the token server refuses for good is not sent for ever
    let job = rig.admit(&gate, "h_2");
    let meter = gate.start(&fake, &job).unwrap();
    assert!(gate.end(&Fake::saying(vec![no()]), &meter, 1, 0).is_err());
    assert_eq!(rig.stage("h_2"), Stage::Lost);
}

#[test]
fn a_job_whose_files_never_came_costs_nothing_and_old_notes_go() {
    let (rig, fake) = (Rig::new(), Fake::default());
    let gate = rig.gate();
    let job = rig.admit(&gate, "h_1");
    gate.never_ran(&fake, &job);
    assert_eq!((fake.asked(), rig.stage("h_1")), (vec!["release h_1".to_string()], Stage::Released));
    gate.tidy(NOW + 600 + RECEIPT_S);
    assert!(gate.read("h_1").is_ok());
    gate.tidy(NOW + 601 + RECEIPT_S);
    assert!(gate.read("h_1").is_err());
}

#[test]
fn a_damaged_note_stops_nobody_else() {
    let (rig, fake) = (Rig::new(), Fake::default());
    let gate = rig.gate();
    rig.admit(&gate, "h_1");
    fs::write(rig.dir.0.join("h_0.json"), b"{").unwrap();
    fs::write(rig.dir.0.join("h_1.next"), b"{\"half").unwrap();
    assert!(gate.recover(&fake, &[], NOW).is_empty());
    assert_eq!(fake.asked(), ["release h_1"]);
}
