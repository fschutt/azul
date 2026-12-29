use std::{cell::RefCell, fs};

use azul_crypto::{rng::OsRng, sig::SigningKeys};

use super::*;
use crate::{
    seal,
    server::NoTimer,
    testkit::{
        keys,
        machine::{unreadable, Bed, ToyWork, LIMIT, RULE},
        Toy, ToyDone, ToyNo, Way, HOSTILE,
    },
    NoKey, OwnerKey, Part, ServerId, Unsure,
};

type Own = Ended<ToyDone, ToyNo>;

/// A machine with an owner, and the app of that owner.
struct Owned {
    bed: Bed,
    keys: SigningKeys,
    server: ServerId,
    number: RefCell<u64>,
    work: RefCell<ToyWork>,
}

fn claim_with(bed: &Bed, keys: &SigningKeys, program: &[u8]) -> ClaimEnded {
    let bytes = Claim { program: Digest::of(program), owner: OwnerKey::of(&keys.verify_keys()) }.to_bytes().unwrap();
    claim(&bed.home, &bed.machine, &mut OsRng, &mut &bytes[..])
}

impl Owned {
    fn new(name: &str) -> Owned {
        let (bed, keys) = (Bed::new(name), keys());
        let Ended::Done(Claimed::New { server }) = claim_with(&bed, &keys, b"the program") else { panic!("not claimed") };
        bed.put(RULE, "old rule");
        Owned { bed, keys, server, number: RefCell::new(0), work: RefCell::new(ToyWork::default()) }
    }

    /// The bytes of an order with the next number.
    fn bytes(&self, act: Act<Toy>) -> Vec<u8> {
        *self.number.borrow_mut() += 1;
        seal(&self.keys, self.server, Number::new(*self.number.borrow()), &act, &mut OsRng).unwrap().to_vec()
    }

    fn take(&self, bytes: &[u8]) -> Answer<ToyWork> {
        order(&mut *self.work.borrow_mut(), &self.bed.home, &self.bed.machine, &mut &bytes[..])
    }

    fn own(&self, toy: Toy) -> Own {
        read(&self.take(&self.bytes(Act::Own(toy))))
    }

    fn frame(&self, order: frame::Order) -> Ended<frame::Done, frame::No> {
        read(&self.take(&self.bytes(Act::Frame(order))))
    }

    fn rule(&self, rule: &str, way: Way) -> Own {
        self.own(Toy::Rule { rule: rule.to_string(), way })
    }

    fn now(&self) -> Number {
        Number::new(*self.number.borrow())
    }

    fn look(&self) -> Looked {
        match self.frame(frame::Order::Look) {
            Ended::Done(frame::Done::Looked(looked)) => looked,
            other => panic!("{other:?}"),
        }
    }

    fn timer(&self) -> Result<Undo, Refusal> {
        undo(&mut *self.work.borrow_mut(), &self.bed.home, &self.bed.machine)
    }

    fn called(&self, call: &str) -> bool {
        self.bed.machine.calls.borrow().iter().any(|found| found == call)
    }
}

/// As the app reads the line.
fn read<T: serde::de::DeserializeOwned>(answer: &Answer<ToyWork>) -> T {
    crate::read_answer(answer.line().unwrap().as_bytes()).unwrap()
}

fn name(name: &str) -> Toy {
    Toy::Name { name: name.to_string() }
}

#[test]
fn an_order_is_carried_out_with_the_rights_that_it_names_and_no_others() {
    let owned = Owned::new("serve-order");
    for text in HOSTILE {
        assert_eq!(owned.own(name(text)), Ended::Done(ToyDone::Named((*text).to_string())));
    }
    assert!(owned.called("rights []") && !owned.called("rights [Network]"));
    assert_eq!(owned.rule("new rule", Way::Made), Ended::Done(ToyDone::Ruled));
    assert!(owned.called("rights [Network]"));
}

#[test]
fn an_order_does_not_work_twice() {
    let owned = Owned::new("serve-twice");
    let bytes = owned.bytes(Act::Own(name("clara")));
    assert_eq!(read::<Own>(&owned.take(&bytes)), Ended::Done(ToyDone::Named("clara".into())));
    assert_eq!(read::<Own>(&owned.take(&bytes)), Ended::Refused(Refusal::Used { last: Number::new(1) }));
    // an older one that never arrived
    let (late, next) = (owned.bytes(Act::Own(name("late"))), owned.bytes(Act::Own(name("next"))));
    assert_eq!(read::<Own>(&owned.take(&next)), Ended::Done(ToyDone::Named("next".into())));
    assert_eq!(read::<Own>(&owned.take(&late)), Ended::Refused(Refusal::Used { last: Number::new(3) }));
}

#[test]
fn an_order_of_somebody_else_or_for_another_machine_is_refused() {
    let owned = Owned::new("serve-other");
    let sealed = |keys: &SigningKeys, server| seal::<Toy>(keys, server, Number::new(9), &Act::Own(name("a")), &mut OsRng).unwrap();
    assert_eq!(read::<Own>(&owned.take(&sealed(&keys(), owned.server))), Ended::Refused(Refusal::NotSigned));
    assert_eq!(read::<Own>(&owned.take(&sealed(&owned.keys, ServerId([0; 32])))), Ended::Refused(Refusal::OtherServer));
    assert_eq!(read::<Own>(&owned.take(b"reboot now\n")), Ended::Refused(Refusal::Unreadable(Part::Envelope)));
    assert_eq!(read::<Own>(&owned.take(b"")), Ended::Refused(Refusal::Unreadable(Part::Cut)));
    assert_eq!(owned.look().last, LastOrder::None, "none of them is in the record");
    owned.bed.machine.user.set(12345);
    assert_eq!(owned.own(name("a")), Ended::Refused(Refusal::NotRoot));
}

/// Otherwise anybody who can start the program could use up all numbers and lock the owner out.
#[test]
fn only_an_order_of_the_owner_uses_up_a_number() {
    let owned = Owned::new("serve-numbers");
    let highest = Number::new(u64::MAX);
    let foreign = seal::<Toy>(&keys(), owned.server, highest, &Act::Own(name("a")), &mut OsRng).unwrap();
    assert_eq!(read::<Own>(&owned.take(&foreign)), Ended::Refused(Refusal::NotSigned));
    let mut changed = seal::<Toy>(&owned.keys, owned.server, highest, &Act::Own(name("a")), &mut OsRng).unwrap().to_vec();
    let last = changed.len() - 1;
    changed[last] ^= 1;
    assert!(matches!(read::<Own>(&owned.take(&changed)), Ended::Refused(Refusal::NotSigned | Refusal::Unreadable(_))));
    // signed by the owner, for another machine
    let elsewhere = seal::<Toy>(&owned.keys, ServerId([0; 32]), highest, &Act::Own(name("a")), &mut OsRng).unwrap();
    assert_eq!(read::<Own>(&owned.take(&elsewhere)), Ended::Refused(Refusal::OtherServer));
    assert_eq!(owned.bed.home.record().unwrap(), Record { number: Number::NONE, last: LastOrder::None });
    assert_eq!(owned.own(name("first")), Ended::Done(ToyDone::Named("first".into())));
    assert_eq!(owned.bed.home.record().unwrap().number, Number::new(1));
}

#[test]
fn a_file_is_taken_only_when_it_is_the_signed_one() {
    let owned = Owned::new("serve-file");
    let package = |bytes| Toy::Package { sha384: Digest::of(b"the package"), bytes };
    let send = |toy: Toy, file: &[u8]| read::<Own>(&owned.take(&[&owned.bytes(Act::Own(toy))[..], file].concat()));
    assert_eq!(send(package(11), b"the package"), Ended::Done(ToyDone::Has(Digest::of(b"the package"))));
    assert_eq!(send(package(11), b"THE package"), Ended::Refused(Refusal::OtherFile { found: Digest::of(b"THE package") }));
    assert_eq!(send(package(1001), &[0; 1001]), Ended::Refused(Refusal::NoRoom));
    // the connection broke, and somebody sends the same order later with the whole file
    let bytes = owned.bytes(Act::Own(package(11)));
    assert_eq!(read::<Own>(&owned.take(&bytes)), Ended::Refused(Refusal::Unreadable(Part::Cut)));
    let again = [&bytes[..], b"the package"].concat();
    assert_eq!(read::<Own>(&owned.take(&again)), Ended::Refused(Refusal::Used { last: owned.now() }));
    let LastOrder::Was(last) = owned.look().last else { panic!() };
    assert_eq!((last.order.as_str(), last.came_to), ("package", CameTo::Nothing));
}

#[test]
fn a_change_stays_after_a_yes_over_a_new_connection() {
    let owned = Owned::new("serve-keep");
    assert_eq!(owned.rule("new rule", Way::Made), Ended::Done(ToyDone::Ruled));
    let of = owned.now();
    assert_eq!(owned.look().undo, Undo::Waits { of });
    assert_eq!(owned.own(name("a")), Ended::Refused(Refusal::Waiting { of }));
    assert_eq!(owned.frame(frame::Order::Keep { of }), Ended::No(frame::No::OldConnection));
    owned.bed.machine.connected.set(unreadable());
    assert_eq!(owned.frame(frame::Order::Keep { of }), Ended::No(frame::No::ConnectionNotKnown));
    owned.bed.later(LIMIT / 2);
    assert_eq!(owned.frame(frame::Order::Keep { of: Number::new(77) }), Ended::No(frame::No::OtherWaits { of }));
    assert_eq!(owned.timer(), Ok(Undo::Waits { of }));
    assert_eq!(owned.frame(frame::Order::Keep { of }), Ended::Done(frame::Done::Kept));
    owned.bed.later(LIMIT * 2);
    assert_eq!(owned.timer(), Ok(Undo::Quiet));
    assert_eq!(owned.bed.text(RULE), "new rule");
    assert!(owned.called("wake toy") && owned.called("rest toy"));
    assert_eq!(owned.frame(frame::Order::Keep { of }), Ended::No(frame::No::NothingWaits));
}

#[test]
fn a_change_without_a_yes_goes_back() {
    let owned = Owned::new("serve-back");
    assert_eq!(owned.rule("new rule", Way::Made), Ended::Done(ToyDone::Ruled));
    let of = owned.now();
    owned.bed.later(LIMIT);
    // the service does not take the old rule at first
    owned.work.borrow_mut().fails = true;
    assert_eq!(owned.timer(), Ok(Undo::Fails { of }));
    assert_eq!(owned.look().undo, Undo::Fails { of });
    assert_eq!(owned.own(name("a")), Ended::Refused(Refusal::Waiting { of }));
    assert_eq!(owned.frame(frame::Order::Keep { of }), Ended::No(frame::No::GoesBack));
    owned.work.borrow_mut().fails = false;
    assert_eq!(owned.timer(), Ok(Undo::CameBack { of }));
    assert_eq!((owned.bed.text(RULE).as_str(), owned.work.borrow().reloaded), ("old rule", 1));
    assert_eq!(owned.look().undo, Undo::CameBack { of });
    assert_eq!(owned.own(name("a")), Ended::Done(ToyDone::Named("a".into())));
}

#[test]
fn a_file_that_was_not_there_goes_again_and_a_restart_does_not_wait() {
    let owned = Owned::new("serve-restart");
    fs::remove_file(owned.bed.at(RULE)).unwrap();
    assert_eq!(owned.rule("new rule", Way::Made), Ended::Done(ToyDone::Ruled));
    let of = owned.now();
    *owned.bed.machine.boot.borrow_mut() = Read::Known(super::super::Boot("second".into()));
    // the order that comes first finds it, also before the timer
    assert_eq!(owned.look().undo, Undo::CameBack { of });
    assert!(!owned.bed.at(RULE).exists());
}

#[test]
fn after_a_restart_inside_the_time_the_timer_puts_it_back_and_a_yes_comes_too_late() {
    let owned = Owned::new("serve-restart-timer");
    assert_eq!(owned.rule("new rule", Way::Made), Ended::Done(ToyDone::Ruled));
    let of = owned.now();
    // the machine starts again. Its clock begins at nothing, so the moments from before say nothing any more
    *owned.bed.machine.boot.borrow_mut() = Read::Known(super::super::Boot("second".into()));
    owned.bed.machine.now.set(Read::Known(super::super::Moment(60_000)));
    owned.bed.machine.connected.set(Read::Known(super::super::Moment(50_000)));
    assert_eq!(owned.timer(), Ok(Undo::CameBack { of }));
    assert_eq!((owned.bed.text(RULE).as_str(), owned.work.borrow().reloaded), ("old rule", 1));
    assert_eq!(owned.frame(frame::Order::Keep { of }), Ended::No(frame::No::NothingWaits));
    assert_eq!(owned.bed.text(RULE), "old rule");
}

#[test]
fn a_change_that_the_order_did_not_finish_is_back_before_the_answer() {
    let owned = Owned::new("serve-stops");
    assert_eq!(owned.rule("half", Way::Stops), Ended::Stopped { why: ToyNo::Broken, left: Left::AsBefore });
    assert_eq!(owned.bed.text(RULE), "old rule");
    assert_eq!(owned.rule("half", Way::Forgets), Ended::NotKnown(Unsure::NotSeen));
    assert_eq!(owned.bed.text(RULE), "old rule");
    assert_eq!(owned.rule("half", Way::WritesAnother), Ended::Stopped { why: ToyNo::Broken, left: Left::AsBefore });
    assert!(!owned.bed.at("/etc/other.conf").exists());
    // and when it does not go back, the answer does not say that it did
    owned.work.borrow_mut().fails = true;
    assert_eq!(owned.rule("half", Way::Stops), Ended::Stopped { why: ToyNo::Broken, left: Left::NotKnown });
}

#[test]
fn a_change_that_could_not_go_back_is_not_begun() {
    let owned = Owned::new("serve-no-timer");
    owned.bed.machine.timer.set(Err(NoTimer::NoSystemd));
    assert_eq!(owned.rule("new rule", Way::Made), Ended::No(ToyNo::NoUndo));
    owned.bed.machine.timer.set(Ok(()));
    owned.bed.machine.now.set(unreadable());
    assert_eq!(owned.rule("new rule", Way::Made), Ended::No(ToyNo::NoUndo));
    assert_eq!((owned.bed.text(RULE).as_str(), owned.look().undo), ("old rule", Undo::Quiet));
}

#[test]
fn a_program_that_stopped_in_the_middle_is_seen_and_its_change_goes_back() {
    let owned = Owned::new("serve-crash");
    let number = Number::new(1);
    {
        let desk = Desk::<ToyWork> { home: &owned.bed.home, machine: &owned.bed.machine, number, file: FileOf::Nothing, work: PhantomData };
        let mut change = desk.with_undo(&[Path::new(RULE)], Vec::new(), LIMIT).unwrap();
        change.put(Path::new(RULE), &crate::testkit::machine::content("half")).unwrap();
        let last = Last { number, order: "rule".into(), came_to: CameTo::Begun };
        owned.bed.home.set_record(&Record { number, last: LastOrder::Was(last) }).unwrap();
    }
    *owned.number.borrow_mut() = 1;
    let looked = owned.look();
    assert_eq!(looked.undo, Undo::CameBack { of: number });
    assert_eq!(owned.bed.text(RULE), "old rule");
    let LastOrder::Was(last) = looked.last else { panic!() };
    assert_eq!(last.came_to, CameTo::Begun);
    assert_eq!(owned.look().last, LastOrder::Was(last), "a look does not replace it");
}

#[test]
fn a_new_program_starts_here_and_is_the_right_one_before_it_counts() {
    let owned = Owned::new("serve-program");
    let place = "/usr/local/bin/toy";
    assert_eq!(owned.bed.text(place), "the program");
    let send = |file: &[u8]| {
        let act = Act::Frame(frame::Order::NewProgram { sha384: Digest::of(file), bytes: file.len() as u64 });
        read::<Ended<frame::Done, frame::No>>(&owned.take(&[&owned.bytes(act)[..], file].concat()))
    };
    let facts = |name: &str, file: &[u8]| Facts { name: name.to_string(), orders: 8, version: "0.0.2".into(), sha384: Digest::of(file) };
    for says in [Err(Fails::NotStarted), Ok(facts("azproxy", b"newer")), Ok(facts("toy", b"another"))] {
        *owned.bed.machine.says.borrow_mut() = says;
        assert_eq!(send(b"newer"), Ended::No(frame::No::ProgramFails));
        assert_eq!(owned.bed.text(place), "the program");
        assert!(!owned.bed.at("/usr/local/bin/toy.new").exists());
    }
    *owned.bed.machine.says.borrow_mut() = Ok(facts("toy", b"newer"));
    assert_eq!(send(b"newer"), Ended::Done(frame::Done::Replaced { program: facts("toy", b"newer") }));
    assert_eq!(owned.bed.text(place), "newer");
}

#[test]
fn a_machine_goes_to_a_new_owner_and_the_old_one_is_out() {
    let mut owned = Owned::new("serve-owner");
    let new = keys();
    let proof_for = |server| frame::Order::new_owner(server, &new, &mut OsRng).unwrap();
    assert_eq!(owned.frame(proof_for(ServerId([9; 32]))), Ended::No(frame::No::NoProof));
    assert_eq!(owned.frame(proof_for(owned.server)), Ended::Done(frame::Done::OwnerChanged));
    assert_eq!(owned.own(name("a")), Ended::Refused(Refusal::NotSigned));
    owned.keys = new;
    assert_eq!(owned.own(name("a")), Ended::Done(ToyDone::Named("a".into())));
}

#[test]
fn a_machine_takes_one_owner_once() {
    let (bed, first, second) = (Bed::new("serve-claim"), keys(), keys());
    assert_eq!(claim_with(&bed, &first, b"a longer program"), Ended::No(ClaimNo::OtherProgram { found: Digest::of(b"the program") }));
    assert!(!bed.at("/var/lib/toy").exists(), "a copy that broke off changes nothing");
    let Ended::Done(Claimed::New { server }) = claim_with(&bed, &first, b"the program") else { panic!() };
    // the answer was lost, and the app asks again
    assert_eq!(claim_with(&bed, &first, b"the program"), Ended::Done(Claimed::Already { server, program: Digest::of(b"the program") }));
    assert_eq!(claim_with(&bed, &second, b"the program"), Ended::No(ClaimNo::OtherOwner));

    let weak = Claim { program: Digest::of(b"the program"), owner: OwnerKey { suite: 1, key: crate::HexBytes(vec![1; 32]) } }.to_bytes().unwrap();
    assert_eq!(claim(&bed.home, &bed.machine, &mut OsRng, &mut &weak[..]), Ended::No(ClaimNo::Key(NoKey::Kind)));
    // a damaged record does not make it a new machine
    bed.put("/var/lib/toy/owner", "{}");
    assert_eq!(claim_with(&bed, &second, b"the program"), Ended::Refused(Refusal::State(StatePart::Owner)));
}

#[test]
fn a_record_that_cannot_be_read_stops_everything() {
    let owned = Owned::new("serve-damaged");
    for (file, part) in [("undo", StatePart::Undo), ("last", StatePart::LastOrder), ("owner", StatePart::Owner)] {
        owned.bed.put(&format!("/var/lib/toy/{file}"), "{");
        assert_eq!(owned.own(name("a")), Ended::Refused(Refusal::State(part)), "{file}");
        assert!(check::<ToyWork>(&owned.bed.home, &owned.bed.machine).is_err(), "{file}");
        if file == "undo" {
            fs::remove_file(owned.bed.at("/var/lib/toy/undo")).unwrap();
        }
    }
}
