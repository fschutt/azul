use std::{fs, rc::Rc};

use azul_crypto::{rng::OsRng, sig::SigningKeys};

use super::*;
use crate::{
    seal,
    server::NoTimer,
    testing::{claim_with, content, keys, line, read, unreadable, Bed, Owned, HOSTILE},
    testkit::{owned, Toy, ToyDone, ToyNo, ToyWork, Way, LIMIT, RULE},
    HexBytes, NoKey, NoKeys, Part, Proof, PublicKey, ServerId, Unsure,
};

type Own = Ended<ToyDone, ToyNo>;

fn rule(owned: &Owned<ToyWork>, rule: &str, way: Way) -> Own {
    owned.own(Toy::Rule { rule: rule.to_string(), way })
}

fn name(name: &str) -> Toy {
    Toy::Name { name: name.to_string() }
}

#[test]
fn an_order_is_carried_out_with_the_rights_that_it_names_and_no_others() {
    let owned = owned("serve-order");
    for text in HOSTILE {
        assert_eq!(owned.own(name(text)), Ended::Done(ToyDone::Named((*text).to_string())));
    }
    assert!(owned.called("rights []") && !owned.called("rights [Network]"));
    assert_eq!(rule(&owned, "new rule", Way::Made), Ended::Done(ToyDone::Ruled));
    assert!(owned.called("rights [Network]"));
}

#[test]
fn an_order_does_not_work_twice() {
    let owned = owned("serve-twice");
    let bytes = owned.bytes(&Act::Own(name("clara")));
    assert_eq!(read::<_, Own>(&owned.take(&bytes)), Ended::Done(ToyDone::Named("clara".into())));
    assert_eq!(read::<_, Own>(&owned.take(&bytes)), Ended::Refused(Refusal::Used { last: Number::new(1) }));
    // an older one that never arrived
    let (late, next) = (owned.bytes(&Act::Own(name("late"))), owned.bytes(&Act::Own(name("next"))));
    assert_eq!(read::<_, Own>(&owned.take(&next)), Ended::Done(ToyDone::Named("next".into())));
    assert_eq!(read::<_, Own>(&owned.take(&late)), Ended::Refused(Refusal::Used { last: Number::new(3) }));
}

#[test]
fn an_order_of_somebody_else_or_for_another_machine_is_refused() {
    let owned = owned("serve-other");
    let sealed = |keys: &SigningKeys, server| seal::<Toy>(keys, server, Number::new(9), &Act::Own(name("a")), &mut OsRng).unwrap();
    assert_eq!(read::<_, Own>(&owned.take(&sealed(&keys(), owned.server))), Ended::Refused(Refusal::NotSigned));
    assert_eq!(read::<_, Own>(&owned.take(&sealed(&owned.keys, ServerId([0; 32])))), Ended::Refused(Refusal::OtherServer));
    assert_eq!(read::<_, Own>(&owned.take(b"reboot now\n")), Ended::Refused(Refusal::Unreadable(Part::Envelope)));
    assert_eq!(read::<_, Own>(&owned.take(b"")), Ended::Refused(Refusal::Unreadable(Part::Cut)));
    assert_eq!(owned.look().last, LastOrder::None, "none of them is in the record");
    owned.bed.machine.user.set(12345);
    assert_eq!(owned.own(name("a")), Ended::Refused(Refusal::NotRoot));
}

/// The app looks once a minute, and the owner wants to know who changed something last.
#[test]
fn an_order_that_only_looks_uses_its_number_and_leaves_the_record_of_the_last_change() {
    let owned = owned("serve-look");
    assert_eq!(owned.own(name("first")), Ended::Done(ToyDone::Named("first".into())));
    let last = owned.look().last;
    let before = owned.bed.home.record().unwrap().number;
    let bytes = owned.bytes(&Act::Own(Toy::Look));
    assert_eq!(read::<_, Own>(&owned.take(&bytes)), Ended::Done(ToyDone::Named("looked".into())));
    assert!(owned.bed.home.record().unwrap().number > before);
    // nobody can send the same look a second time
    assert_eq!(read::<_, Own>(&owned.take(&bytes)), Ended::Refused(Refusal::Used { last: owned.now() }));
    assert_eq!(owned.look().last, last);
    assert!(matches!(last, LastOrder::Was(last) if last.order == "name"));
}

/// Otherwise anybody who can start the program could use up all numbers and lock the owner out.
#[test]
fn only_an_order_of_the_owner_uses_up_a_number() {
    let owned = owned("serve-numbers");
    let highest = Number::new(u64::MAX);
    let foreign = seal::<Toy>(&keys(), owned.server, highest, &Act::Own(name("a")), &mut OsRng).unwrap();
    assert_eq!(read::<_, Own>(&owned.take(&foreign)), Ended::Refused(Refusal::NotSigned));
    let mut changed = seal::<Toy>(&owned.keys, owned.server, highest, &Act::Own(name("a")), &mut OsRng).unwrap().to_vec();
    let last = changed.len() - 1;
    changed[last] ^= 1;
    assert!(matches!(read::<_, Own>(&owned.take(&changed)), Ended::Refused(Refusal::NotSigned | Refusal::Unreadable(_))));
    // signed by the owner, for another machine
    let elsewhere = seal::<Toy>(&owned.keys, ServerId([0; 32]), highest, &Act::Own(name("a")), &mut OsRng).unwrap();
    assert_eq!(read::<_, Own>(&owned.take(&elsewhere)), Ended::Refused(Refusal::OtherServer));
    assert_eq!(owned.bed.home.record().unwrap(), Record { number: Number::NONE, last: LastOrder::None });
    assert_eq!(owned.own(name("first")), Ended::Done(ToyDone::Named("first".into())));
    assert_eq!(owned.bed.home.record().unwrap().number, Number::new(1));
}

/// An admin with a grudge gives one order with the highest number of all, and no owner could take their key out any more.
#[test]
fn nobody_uses_up_all_numbers_at_once() {
    let mut owned = owned("serve-far");
    let anna = owned.keys.clone();
    owned.keys = owned.let_in("Clara", Role::Admin);
    let last = owned.now();
    for number in [u64::MAX, last.get() + Number::AHEAD_MOST + 1] {
        let far = seal::<Toy>(&owned.keys, owned.server, Number::new(number), &Act::Own(name("a")), &mut OsRng).unwrap();
        assert_eq!(read::<_, Own>(&owned.take(&far)), Ended::Refused(Refusal::TooFar { last }));
    }
    assert_eq!(owned.bed.home.record().unwrap().number, last);
    owned.keys = anna;
    assert_eq!(owned.set_keys(owned.lines()[..1].to_vec()), Ended::Done(frame::Done::KeysSet));
}

#[test]
fn a_file_is_taken_only_when_it_is_the_signed_one() {
    let owned = owned("serve-file");
    let package = |bytes| Toy::Package { sha384: Digest::of(b"the package"), bytes };
    let send = |toy: Toy, file: &[u8]| read::<_, Own>(&owned.take(&[&owned.bytes(&Act::Own(toy))[..], file].concat()));
    assert_eq!(send(package(11), b"the package"), Ended::Done(ToyDone::Has(Digest::of(b"the package"))));
    assert_eq!(send(package(11), b"THE package"), Ended::Refused(Refusal::OtherFile { found: Digest::of(b"THE package") }));
    assert_eq!(send(package(1001), &[0; 1001]), Ended::Refused(Refusal::NoRoom));
    // the connection broke, and somebody sends the same order later with the whole file
    let bytes = owned.bytes(&Act::Own(package(11)));
    assert_eq!(read::<_, Own>(&owned.take(&bytes)), Ended::Refused(Refusal::Unreadable(Part::Cut)));
    let again = [&bytes[..], b"the package"].concat();
    assert_eq!(read::<_, Own>(&owned.take(&again)), Ended::Refused(Refusal::Used { last: owned.now() }));
    let LastOrder::Was(last) = owned.look().last else { panic!() };
    assert_eq!((last.order.as_str(), last.came_to), ("package", CameTo::Nothing));
}

/// A connection over which the file of an order comes slowly: something else happens on the machine meanwhile.
struct Slow<'a> {
    order: &'a [u8],
    file: &'a [u8],
    meanwhile: Option<Box<dyn FnOnce() + 'a>>,
}

impl Input for Slow<'_> {
    fn read(&mut self, into: &mut [u8]) -> std::io::Result<usize> {
        if !self.order.is_empty() {
            return self.order.read(into);
        }
        if let Some(meanwhile) = self.meanwhile.take() {
            meanwhile();
        }
        self.file.read(into)
    }
}

/// Clara is about to lose her key, and sends a file byte by byte.
#[test]
fn a_file_that_does_not_end_holds_up_no_order_without_one() {
    let mut owned = owned("serve-slow");
    let (anna, before) = (owned.keys.clone(), owned.lines());
    let clara = owned.let_in("Clara", Role::Owner);
    let slowly = |owned: &Owned<ToyWork>, meanwhile: Box<dyn FnOnce() + '_>| {
        let order = Toy::Package { sha384: Digest::of(b"the package"), bytes: 11 };
        let bytes = seal(&clara, owned.server, Number::new(owned.now().get() + 1), &Act::Own(order), &mut OsRng).unwrap();
        let mut slow = Slow { order: &bytes, file: b"the package", meanwhile: Some(meanwhile) };
        read::<_, Own>(&super::order(&mut ToyWork::default(), &owned.bed.home, &owned.bed.machine, &mut slow))
    };
    owned.keys = anna;
    let skip_one = |owned: &Owned<ToyWork>| drop(owned.bytes(&Act::Own(Toy::Look)));

    // somebody looks: that changes nothing for her
    let looks = Box::new(|| {
        skip_one(&owned);
        assert_eq!(owned.own(Toy::Look), Ended::Done(ToyDone::Named("looked".into())));
    });
    assert_eq!(slowly(&owned, looks), Ended::Done(ToyDone::Has(Digest::of(b"the package"))));

    // a file may be alone on its way, and another change makes this one void
    let changes = Box::new(|| {
        skip_one(&owned);
        assert_eq!(owned.bed.home.lock_within("file", Duration::ZERO).err(), Some(Refusal::Busy));
        assert_eq!(owned.own(name("a")), Ended::Done(ToyDone::Named("a".into())));
    });
    assert_eq!(slowly(&owned, changes), Ended::Refused(Refusal::Busy));

    let takes_out = Box::new(|| {
        skip_one(&owned);
        assert_eq!(owned.set_keys(before.clone()), Ended::Done(frame::Done::KeysSet));
    });
    assert_eq!(slowly(&owned, takes_out), Ended::Refused(Refusal::NotSigned));
    assert!(matches!(owned.look().last, LastOrder::Was(last) if last.order == "set-keys"));
}

#[test]
fn a_change_stays_after_a_yes_over_a_new_connection() {
    let owned = owned("serve-keep");
    assert_eq!(rule(&owned, "new rule", Way::Made), Ended::Done(ToyDone::Ruled));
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
    let owned = owned("serve-back");
    assert_eq!(rule(&owned, "new rule", Way::Made), Ended::Done(ToyDone::Ruled));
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
    let owned = owned("serve-restart");
    fs::remove_file(owned.bed.at(RULE)).unwrap();
    assert_eq!(rule(&owned, "new rule", Way::Made), Ended::Done(ToyDone::Ruled));
    let of = owned.now();
    *owned.bed.machine.boot.borrow_mut() = Read::Known(super::super::Boot("second".into()));
    // the order that comes first finds it, also before the timer
    assert_eq!(owned.look().undo, Undo::CameBack { of });
    assert!(!owned.bed.at(RULE).exists());
}

#[test]
fn after_a_restart_inside_the_time_the_timer_puts_it_back_and_a_yes_comes_too_late() {
    let owned = owned("serve-restart-timer");
    assert_eq!(rule(&owned, "new rule", Way::Made), Ended::Done(ToyDone::Ruled));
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
    let owned = owned("serve-stops");
    assert_eq!(rule(&owned, "half", Way::Stops), Ended::Stopped { why: ToyNo::Broken, left: Left::AsBefore });
    assert_eq!(owned.bed.text(RULE), "old rule");
    assert_eq!(rule(&owned, "half", Way::Forgets), Ended::NotKnown(Unsure::NotSeen));
    assert_eq!(owned.bed.text(RULE), "old rule");
    assert_eq!(rule(&owned, "half", Way::WritesAnother), Ended::Stopped { why: ToyNo::Broken, left: Left::AsBefore });
    assert!(!owned.bed.at("/etc/other.conf").exists());
    // and when it does not go back, the answer does not say that it did
    owned.work.borrow_mut().fails = true;
    assert_eq!(rule(&owned, "half", Way::Stops), Ended::Stopped { why: ToyNo::Broken, left: Left::NotKnown });
}

#[test]
fn a_change_that_could_not_go_back_is_not_begun() {
    let owned = owned("serve-no-timer");
    owned.bed.machine.timer.set(Err(NoTimer::NoSystemd));
    assert_eq!(rule(&owned, "new rule", Way::Made), Ended::No(ToyNo::NoUndo));
    owned.bed.machine.timer.set(Ok(()));
    owned.bed.machine.now.set(unreadable());
    assert_eq!(rule(&owned, "new rule", Way::Made), Ended::No(ToyNo::NoUndo));
    assert_eq!((owned.bed.text(RULE).as_str(), owned.look().undo), ("old rule", Undo::Quiet));
}

#[test]
fn a_program_that_stopped_in_the_middle_is_seen_and_its_change_goes_back() {
    let owned = owned("serve-crash");
    let number = Number::new(1);
    {
        let by = Digest::of(b"a key");
        let desk = Desk::<ToyWork> { home: &owned.bed.home, machine: &owned.bed.machine, number, by, file: FileOf::Nothing, work: PhantomData };
        let mut change = desk.with_undo(&[Path::new(RULE)], Vec::new(), LIMIT).unwrap();
        change.put(Path::new(RULE), &content("half")).unwrap();
        let last = Last { number, order: "rule".into(), by: Signer { name: "Anna".into(), key: by }, came_to: CameTo::Begun };
        owned.bed.home.set_record(&Record { number, last: LastOrder::Was(last) }).unwrap();
    }
    owned.number.set(1);
    let looked = owned.look();
    assert_eq!(looked.undo, Undo::CameBack { of: number });
    assert_eq!(owned.bed.text(RULE), "old rule");
    let LastOrder::Was(last) = looked.last else { panic!() };
    assert_eq!(last.came_to, CameTo::Begun);
    assert_eq!(owned.look().last, LastOrder::Was(last), "a look does not replace it");
}

#[test]
fn a_new_program_starts_here_and_is_the_right_one_before_it_counts() {
    let owned = owned("serve-program");
    let place = "/usr/local/bin/toy";
    assert_eq!(owned.bed.text(place), "the program");
    let send = |file: &[u8]| {
        let act = Act::Frame(frame::Order::NewProgram { sha384: Digest::of(file), bytes: file.len() as u64 });
        read::<_, Ended<frame::Done, frame::No>>(&owned.take(&[&owned.bytes(&act)[..], file].concat()))
    };
    let facts = |name: &str, file: &[u8]| Facts { name: name.to_string(), orders: 8, version: Toy::RELEASE, sha384: Digest::of(file), built_for: BuiltFor::THIS };
    for says in [Err(Fails::NotStarted), Ok(facts("azproxy", b"newer")), Ok(facts("toy", b"another"))] {
        *owned.bed.machine.says.borrow_mut() = says;
        assert_eq!(send(b"newer"), Ended::No(frame::No::ProgramFails));
        assert_eq!(owned.bed.text(place), "the program");
        assert!(!owned.bed.at("/usr/local/bin/toy.new").exists());
    }
    *owned.bed.machine.says.borrow_mut() = Ok(Facts { version: crate::Release::read("0.0.1").unwrap(), ..facts("toy", b"newer") });
    assert_eq!(send(b"newer"), Ended::No(frame::No::OlderProgram));
    assert_eq!(owned.bed.text(place), "the program");
    *owned.bed.machine.says.borrow_mut() = Ok(facts("toy", b"newer"));
    assert_eq!(send(b"newer"), Ended::Done(frame::Done::Replaced { program: facts("toy", b"newer") }));
    assert_eq!(owned.bed.text(place), "newer");
}

/// Anna gives her machine to Clara, and is not in the list any more.
#[test]
fn a_new_key_brings_a_proof_for_this_machine_and_this_role() {
    let mut owned = owned("serve-owner");
    let (anna, clara) = (owned.lines().remove(0), Rc::new(keys()));
    let mut other_role = line(owned.server, "Clara", Role::Admin, &clara);
    other_role.entry.role = Role::Owner;
    let mut none = other_role.clone();
    none.proof = Proof::WasThere;
    let mut cut = line(owned.server, "Clara", Role::Owner, &clara);
    cut.proof = Proof::Signed(HexBytes(Vec::new()));
    let other_machine = line(ServerId([9; 32]), "Clara", Role::Owner, &clara);
    for wrong in [other_role, none, cut, other_machine] {
        assert_eq!(owned.set_keys(vec![anna.clone(), wrong]), Ended::No(frame::No::NoProof));
    }
    assert_eq!(owned.lines(), [anna]);
    assert_eq!(owned.set_keys(vec![line(owned.server, "Clara", Role::Owner, &clara)]), Ended::Done(frame::Done::KeysSet));
    assert_eq!(owned.own(name("a")), Ended::Refused(Refusal::NotSigned));
    owned.keys = clara;
    assert_eq!(owned.own(name("a")), Ended::Done(ToyDone::Named("a".into())));
}

#[test]
fn an_admin_gives_no_order_of_an_owner() {
    let mut owned = owned("serve-admin");
    owned.keys = owned.let_in("Clara", Role::Admin);
    let lines = owned.lines();
    let needs = Role::Owner;
    // her own line as an owner, with a good proof, and a friend as an admin
    let up = vec![lines[0].clone(), line(owned.server, "Clara", Role::Owner, &owned.keys)];
    let friend = [lines.clone(), vec![line(owned.server, "Dora", Role::Admin, &keys())]].concat();
    for new in [up, friend, lines.clone()] {
        assert_eq!(owned.set_keys(new), Ended::Refused(Refusal::NotAllowed { needs }));
    }
    assert_eq!(owned.lines(), lines);

    *owned.bed.machine.says.borrow_mut() = Ok(Facts { name: "toy".into(), orders: 8, version: Toy::RELEASE, sha384: Digest::of(b"hers"), built_for: BuiltFor::THIS });
    let program = [&owned.bytes(&Act::Frame(frame::Order::NewProgram { sha384: Digest::of(b"hers"), bytes: 4 }))[..], b"hers"].concat();
    assert_eq!(read::<_, Ended<frame::Done, frame::No>>(&owned.take(&program)), Ended::Refused(Refusal::NotAllowed { needs }));
    assert_eq!(owned.bed.text("/usr/local/bin/toy"), "the program");
    // and one of the program's own list
    let package = [&owned.bytes(&Act::Own(Toy::Package { sha384: Digest::of(b"hers"), bytes: 4 }))[..], b"hers"].concat();
    assert_eq!(read::<_, Own>(&owned.take(&package)), Ended::Refused(Refusal::NotAllowed { needs }));

    assert_eq!(owned.own(name("a")), Ended::Done(ToyDone::Named("a".into())));
    let looked = owned.look();
    let LastOrder::Was(last) = looked.last else { panic!() };
    assert_eq!((last.by, last.order.as_str()), (lines[1].entry.signer(), "name"), "the record says who it was");
    assert_eq!(looked.keys.entries().len(), 2);
}

#[test]
fn a_list_that_was_changed_in_between_or_has_no_owner_is_refused() {
    let owned = owned("serve-list");
    let before = owned.bed.home.access().unwrap().keys.digest();
    owned.let_in("Clara", Role::Admin);
    let lines = owned.lines();
    // it was made before Clara came in, and would take her out unseen
    assert_eq!(owned.frame(frame::Order::SetKeys { was: before, keys: vec![lines[0].clone()] }), Ended::No(frame::No::ListChanged));
    assert_eq!(owned.set_keys(vec![lines[1].clone()]), Ended::No(frame::No::Keys(NoKeys::NoOwner)));
    let mut down = lines.clone();
    down[0].entry.role = Role::Admin;
    assert_eq!(owned.set_keys(down), Ended::No(frame::No::Keys(NoKeys::NoOwner)));
    assert_eq!(owned.set_keys(Vec::new()), Ended::No(frame::No::Keys(NoKeys::NoOwner)));
    assert_eq!(owned.set_keys(vec![lines[0].clone(), lines[0].clone()]), Ended::No(frame::No::Keys(NoKeys::Twice)));
    assert_eq!(owned.lines(), lines);
}

#[test]
fn a_key_that_was_taken_out_gives_no_order_also_none_from_before_when_it_is_back() {
    let mut owned = owned("serve-out");
    let anna = owned.keys.clone();
    let clara = owned.let_in("Clara", Role::Admin);
    owned.keys = clara.clone();
    let kept = owned.bytes(&Act::Own(name("from before")));
    owned.keys = anna.clone();
    let alone = owned.lines()[..1].to_vec();
    assert_eq!(owned.set_keys(alone.clone()), Ended::Done(frame::Done::KeysSet));
    assert_eq!(read::<_, Own>(&owned.take(&kept)), Ended::Refused(Refusal::NotSigned));
    owned.keys = clara.clone();
    assert_eq!(owned.own(name("a")), Ended::Refused(Refusal::NotSigned));
    owned.keys = anna;
    assert_eq!(owned.set_keys([alone, vec![line(owned.server, "Clara", Role::Admin, &clara)]].concat()), Ended::Done(frame::Done::KeysSet));
    assert_eq!(read::<_, Own>(&owned.take(&kept)), Ended::Refused(Refusal::Used { last: owned.now() }));
}

/// The question is whether Clara still gets in, and Anna cannot answer it.
#[test]
fn a_change_gets_its_yes_only_from_who_made_it() {
    let mut owned = owned("serve-other-yes");
    let anna = owned.keys.clone();
    let clara = owned.let_in("Clara", Role::Admin);
    owned.keys = clara.clone();
    assert_eq!(rule(&owned, "new rule", Way::Made), Ended::Done(ToyDone::Ruled));
    let of = owned.now();
    owned.bed.later(LIMIT / 2);
    owned.keys = anna.clone();
    assert_eq!(owned.frame(frame::Order::Keep { of }), Ended::No(frame::No::OtherKey));
    assert_eq!(owned.look().undo, Undo::Waits { of });
    owned.keys = clara;
    assert_eq!(owned.frame(frame::Order::Keep { of }), Ended::Done(frame::Done::Kept));

    // while a change waits, an owner can take the key out that made it. Then nobody can say yes, and it goes back
    assert_eq!(rule(&owned, "hers", Way::Made), Ended::Done(ToyDone::Ruled));
    let of = owned.now();
    owned.keys = anna;
    assert_eq!(owned.set_keys(owned.lines()[..1].to_vec()), Ended::Done(frame::Done::KeysSet));
    owned.bed.later(LIMIT);
    assert_eq!(owned.timer(), Ok(Undo::CameBack { of }));
    assert_eq!(owned.bed.text(RULE), "new rule");
}

#[test]
fn a_machine_takes_one_owner_once() {
    let (bed, first, second) = (Bed::new("serve-claim", "toy"), keys(), keys());
    assert_eq!(claim_with(&bed, &first, b"a longer program"), Ended::No(ClaimNo::OtherProgram { found: Digest::of(b"the program") }));
    assert!(!bed.at("/var/lib/toy").exists(), "a copy that broke off changes nothing");
    let Ended::Done(Claimed::New { server }) = claim_with(&bed, &first, b"the program") else { panic!() };
    // the answer was lost, and the app asks again
    assert_eq!(claim_with(&bed, &first, b"the program"), Ended::Done(Claimed::Already { server, program: Digest::of(b"the program") }));
    assert_eq!(claim_with(&bed, &second, b"the program"), Ended::No(ClaimNo::OtherOwner));

    let weak = Claim { program: Digest::of(b"the program"), name: "Anna".into(), key: PublicKey { suite: 1, key: HexBytes(vec![1; 32]) } }.to_bytes().unwrap();
    assert_eq!(claim(&bed.home, &bed.machine, &mut OsRng, &mut &weak[..]), Ended::No(ClaimNo::Key(NoKey::Kind)));
    // a damaged record does not make it a new machine
    bed.put("/var/lib/toy/keys", "{}");
    assert_eq!(claim_with(&bed, &second, b"the program"), Ended::Refused(Refusal::State(StatePart::Keys)));
}

#[test]
fn a_record_that_cannot_be_read_stops_everything() {
    let owned = owned("serve-damaged");
    for (file, part) in [("undo", StatePart::Undo), ("last", StatePart::LastOrder), ("keys", StatePart::Keys)] {
        owned.bed.put(&format!("/var/lib/toy/{file}"), "{");
        assert_eq!(owned.own(name("a")), Ended::Refused(Refusal::State(part)), "{file}");
        assert!(check::<ToyWork>(&owned.bed.home, &owned.bed.machine).is_err(), "{file}");
        if file == "undo" {
            fs::remove_file(owned.bed.at("/var/lib/toy/undo")).unwrap();
        }
    }
}
