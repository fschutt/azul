use std::cell::Cell;

use azul_crypto::{rng::OsRng, sig::SigningKeys};

use super::*;
use crate::{
    frame::Facts,
    send::Login,
    testing::keys,
    testkit::{wire, Line, Toy, Wire},
    ClaimNo,
};

/// Why the app has no program.
type NoFile = &'static str;

fn run(wire: &Wire, keys: &SigningKeys, kept: Option<Known>) -> Ready<(), NoFile> {
    let sender = Sender { way: wire, login: Login::Root, keys };
    let file = |processor| match processor {
        Processor::X86_64 => Ok(b"the new program".to_vec()),
        Processor::Aarch64 => Err("not released"),
    };
    ready::<Toy, _, _>(&sender, kept, &file, &mut OsRng)
}

fn takes(ready: Ready<(), NoFile>) -> (Known, Came) {
    match ready {
        Ready::Takes { known, came } => (known, came),
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_new_machine_gets_the_program_once() {
    let (wire, keys) = (wire("ready-new"), keys());
    let (known, came) = takes(run(&wire, &keys, None));
    assert_eq!((came, known.last), (Came::Brought, Number::new(1)));
    assert_eq!(wire.used(), ["-sm", "copy", "claim", "order"]);
    // from then on it only looks
    let (known, came) = takes(run(&wire, &keys, Some(known)));
    assert_eq!((came, known.last), (Came::WasThere, Number::new(2)));
    assert_eq!(wire.used(), ["order"]);
    // another computer of the owner remembers nothing: it finds the owner's machine, and then the number, with a second look
    let (again, came) = takes(run(&wire, &keys, None));
    assert_eq!((again.server, came, again.last), (known.server, Came::WasThere, Number::new(3)));
    assert_eq!(wire.used(), ["-sm", "copy", "claim", "order", "order"]);
}

#[test]
fn a_machine_that_was_set_up_anew_is_a_new_machine() {
    let (before, keys) = (wire("ready-before"), keys());
    let (known, _) = takes(run(&before, &keys, None));
    let after = wire("ready-after");
    let (new, came) = takes(run(&after, &keys, Some(known)));
    assert_eq!(came, Came::Brought);
    assert_ne!(new.server, known.server);
    assert_eq!(after.used(), ["order", "-sm", "copy", "claim", "order"]);
}

#[test]
fn an_older_program_is_replaced_and_a_newer_one_stays() {
    let (wire, keys) = (wire("ready-versions"), keys());
    let (known, _) = takes(run(&wire, &keys, None));
    wire.used();
    wire.version.set(Toy::VERSION + 1);
    assert_eq!(run(&wire, &keys, Some(known)), Ready::AppOlder { have: Toy::VERSION + 1 });
    assert_eq!(wire.used(), ["order"], "nothing is copied over a newer one");

    // the answer about the new program goes through the same wire, so here it is as old as the one before
    wire.version.set(Toy::VERSION - 1);
    wire.bed.put("/usr/local/bin/toy", "an old program");
    let facts = |orders| Facts { name: "toy".into(), orders, version: "0.0.2".into(), sha384: Digest::of(b"the new program") };
    *wire.bed.machine.says.borrow_mut() = Ok(facts(Toy::VERSION));
    assert_eq!(run(&wire, &keys, Some(known)), Ready::FileOlder { have: Toy::VERSION - 1 });
    assert_eq!(wire.bed.text("/usr/local/bin/toy"), "the new program");
}

#[test]
fn a_machine_of_somebody_else_stays_as_it_is() {
    let (wire, keys, other) = (wire("ready-other"), keys(), keys());
    takes(run(&wire, &keys, None));
    let owner = wire.bed.text("/var/lib/toy/owner");
    assert_eq!(run(&wire, &other, None), Ready::NotBrought(Brought::Claim(Ended::No(ClaimNo::OtherOwner))));
    assert_eq!(wire.bed.text("/var/lib/toy/owner"), owner);
}

#[test]
fn nothing_is_copied_without_a_program_for_this_machine() {
    let keys = keys();
    for (is, answer) in [("Linux aarch64", Ready::NoFile("not released")), ("Linux armv7l", Ready::OtherMachine), ("Darwin arm64", Ready::OtherMachine)] {
        let wire = wire("ready-no-file");
        wire.is.set(is);
        assert_eq!(run(&wire, &keys, None), answer, "{is}");
        assert_eq!(wire.used(), ["-sm"], "{is}");
    }
    let wire = wire("ready-closed");
    wire.line.set(Line::Closed);
    assert_eq!(run(&wire, &keys, None), Ready::NotStarted(()));
    wire.line.set(Line::LosesTheAnswer);
    assert_eq!(run(&wire, &keys, None), Ready::NoAnswer);
}

#[test]
fn a_program_that_can_be_had_again_is_asked_for_only_when_it_is_needed() {
    let (wire, keys) = (wire("ready-asked"), keys());
    let asked = Cell::new(0);
    let file = |_| {
        asked.set(asked.get() + 1);
        Ok::<_, NoFile>(b"the new program".to_vec())
    };
    let sender = Sender { way: &wire, login: Login::Sudo, keys: &keys };
    let (known, _) = takes(ready::<Toy, _, _>(&sender, None, &file, &mut OsRng));
    takes(ready::<Toy, _, _>(&sender, Some(known), &file, &mut OsRng));
    assert_eq!(asked.get(), 1);
    assert!(wire.commands.borrow().iter().all(|text| text == "uname -sm" || text.starts_with("sudo -n ")));
}
