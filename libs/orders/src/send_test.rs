//! The app and the program together: the way between them is a function call.

use std::cell::RefCell;

use azul_crypto::rng::OsRng;

use super::*;
use crate::{
    server,
    testkit::{
        keys,
        machine::{Bed, ToyWork},
        Toy, ToyDone, HOSTILE,
    },
    ClaimNo, Claimed,
};

/// What becomes of the connection.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Line {
    Good,
    /// The answer is lost.
    LosesTheAnswer,
    Closed,
    /// Only a part of the file arrives.
    Cuts,
}

struct Wire {
    bed: Bed,
    line: RefCell<Line>,
    commands: RefCell<Vec<String>>,
}

impl Way for Wire {
    type Error = ();

    fn start(&self, command: Command, input: Zeroizing<Vec<u8>>) -> Reached<()> {
        let line = *self.line.borrow();
        if line == Line::Closed {
            return Reached::NotStarted(());
        }
        self.commands.borrow_mut().push(command.text());
        let (home, machine) = (&self.bed.home, &self.bed.machine);
        let printed = match command.door {
            Door::Place => {
                let end = if line == Line::Cuts { input.len() / 2 } else { input.len() };
                *machine.file.borrow_mut() = input[..end].to_vec();
                Vec::new()
            }
            Door::Claim => crate::answer_line(&server::claim(home, machine, &mut OsRng, &mut &input[..])).unwrap().into_bytes(),
            Door::Order => server::order(&mut ToyWork::default(), home, machine, &mut &input[..]).line().unwrap().into_bytes(),
        };
        if line == Line::LosesTheAnswer { Reached::Broke(()) } else { Reached::Ran { code: 0, printed } }
    }
}

fn wire(name: &str) -> Wire {
    Wire { bed: Bed::new(name), line: RefCell::new(Line::Good), commands: RefCell::new(Vec::new()) }
}

fn claimed(wire: &Wire, keys: &SigningKeys) -> Known {
    match bring::<Toy, _>(wire, Login::Root, b"program", OwnerKey::of(&keys.verify_keys())) {
        Brought::Claim(Ended::Done(claimed)) => Known { server: claimed.server(), last: Number::NONE },
        other => panic!("{other:?}"),
    }
}

fn name(name: &str) -> Toy {
    Toy::Name { name: name.to_string() }
}

fn named(name: &str) -> Sent<ToyDone, crate::testkit::ToyNo, ()> {
    Sent::Ended(Ended::Done(ToyDone::Named(name.to_string())))
}

#[test]
fn a_new_machine_gets_the_program_and_an_owner_and_no_value_is_in_a_command() {
    let (wire, keys) = (wire("send-all"), keys());
    let mut known = claimed(&wire, &keys);
    let sender = Sender { way: &wire, login: Login::Root, keys: &keys };
    for text in HOSTILE {
        assert_eq!(sender.own(&mut known, name(text), &[], &mut OsRng), named(text));
    }
    let mut commands = wire.commands.borrow().clone();
    commands.dedup();
    assert_eq!(
        commands,
        [
            "sh -c 'umask 077 && cat > /usr/local/bin/toy.new && chmod 700 /usr/local/bin/toy.new'",
            "/usr/local/bin/toy.new claim",
            "/usr/local/bin/toy order",
        ]
    );
    assert_eq!(Command::order::<Toy>(Login::of("ubuntu")).text(), "sudo -n /usr/local/bin/toy order");
}

#[test]
fn two_computers_of_one_owner_take_turns() {
    let (wire, keys) = (wire("send-two"), keys());
    let mut one = claimed(&wire, &keys);
    let mut two = one;
    let sender = Sender { way: &wire, login: Login::Root, keys: &keys };
    for _ in 0..3 {
        assert_eq!(sender.own(&mut one, name("one"), &[], &mut OsRng), named("one"));
    }
    assert_eq!(sender.own(&mut two, name("two"), &[], &mut OsRng), named("two"));
    assert_eq!(two.last, Number::new(4));
    assert_eq!(sender.own(&mut one, name("one"), &[], &mut OsRng), named("one"));
}

#[test]
fn an_answer_that_does_not_come_is_not_known_and_a_look_tells_it() {
    let (wire, keys) = (wire("send-lost"), keys());
    let mut known = claimed(&wire, &keys);
    let sender = Sender { way: &wire, login: Login::Root, keys: &keys };
    *wire.line.borrow_mut() = Line::LosesTheAnswer;
    assert_eq!(sender.own(&mut known, name("a"), &[], &mut OsRng), Sent::Ended(Ended::NotKnown(Unsure::NoAnswer)));
    let of = known.last;
    *wire.line.borrow_mut() = Line::Good;
    let Sent::Ended(Ended::Done(frame::Done::Looked(looked))) = sender.frame::<Toy>(&mut known, frame::Order::Look, &[], &mut OsRng) else { panic!() };
    let frame::LastOrder::Was(last) = looked.last else { panic!() };
    assert_eq!((last.number, last.came_to), (of, frame::CameTo::Done));

    *wire.line.borrow_mut() = Line::Closed;
    assert_eq!(sender.own(&mut known, name("a"), &[], &mut OsRng), Sent::NotStarted(()));
}

#[test]
fn a_program_that_arrived_in_part_takes_no_owner() {
    let (wire, keys) = (wire("send-cut"), keys());
    let owner = || OwnerKey::of(&keys.verify_keys());
    *wire.line.borrow_mut() = Line::Cuts;
    let found = Digest::of(b"pro");
    assert_eq!(bring::<Toy, _>(&wire, Login::Root, b"program", owner()), Brought::Claim(Ended::No(ClaimNo::OtherProgram { found })));
    *wire.line.borrow_mut() = Line::Good;
    let Brought::Claim(Ended::Done(Claimed::New { server })) = bring::<Toy, _>(&wire, Login::Root, b"program", owner()) else { panic!() };
    let again = bring::<Toy, _>(&wire, Login::Root, b"program", owner());
    assert_eq!(again, Brought::Claim(Ended::Done(Claimed::Already { server, program: Digest::of(b"program") })));
}

#[test]
fn the_highest_number_of_all_is_not_taken_from_a_machine() {
    struct Liar;
    impl Way for Liar {
        type Error = ();
        fn start(&self, _command: Command, _input: Zeroizing<Vec<u8>>) -> Reached<()> {
            let last = Number::new(u64::MAX);
            Reached::Ran { code: 0, printed: crate::answer_line(&Ended::<(), ()>::Refused(Refusal::Used { last })).unwrap().into_bytes() }
        }
    }
    let keys = keys();
    let mut known = Known { server: ServerId([1; 32]), last: Number::NONE };
    let sender = Sender { way: &Liar, login: Login::Root, keys: &keys };
    assert_eq!(sender.own(&mut known, name("a"), &[], &mut OsRng), Sent::NoNumber);
    assert_eq!(known.last, Number::new(1), "and what the app keeps stays usable");
}
