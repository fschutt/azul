use std::cell::Cell;

use azul_crypto::{rng::OsRng, sig::SigningKeys};

use super::*;
use crate::{
    frame::{BuiltFor, Facts},
    send::Login,
    server::Fails,
    testing::keys,
    testkit::{wire, Line, Opens, Program, Toy, Wire},
    ClaimNo, Release, Unsure,
};

/// Why the app has no program.
type NoFile = &'static str;

fn run(wire: &Wire, keys: &SigningKeys, kept: Option<Known>) -> Ready<(), NoFile> {
    let sender = Sender { way: wire, login: Login::Root, keys, name: "Anna, laptop" };
    let file = |processor| match processor {
        Processor::X86_64 => Ok(b"the new program".to_vec()),
        Processor::Aarch64 => Err("not released"),
    };
    ready::<Toy, _, _>(&sender, kept, &file, &mut OsRng)
}

fn takes(ready: Ready<(), NoFile>) -> (Known, Came) {
    match ready {
        Ready::Takes { known, came, .. } => (known, came),
        other => panic!("{other:?}"),
    }
}

fn takes_old(ready: Ready<(), NoFile>) -> (Known, Stays<NoFile>) {
    match ready {
        Ready::TakesOld { known, looked, why } if looked.program.version == Release::read("0.0.1").unwrap() => (known, why),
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
    *wire.bed.machine.file.borrow_mut() = b"an old program".to_vec();
    *wire.bed.machine.says.borrow_mut() = Ok(facts(b"the new program"));
    assert_eq!(run(&wire, &keys, Some(known)), Ready::FileOlder { have: Toy::VERSION - 1 });
    assert_eq!(wire.bed.text("/usr/local/bin/toy"), "the new program");
}

fn facts(file: &[u8]) -> Facts {
    Facts { name: "toy".into(), orders: Toy::VERSION, version: Toy::RELEASE, sha384: Digest::of(file), built_for: BuiltFor::THIS }
}

/// A correction in the program that changes no order.
#[test]
fn an_older_version_with_the_same_orders_is_replaced_too() {
    let (wire, keys) = (wire("ready-release"), keys());
    let (known, _) = takes(run(&wire, &keys, None));
    let older = Release::read("0.0.1").unwrap();
    let put = |text: &str| {
        wire.used();
        wire.release.set(older);
        wire.bed.put("/usr/local/bin/toy", text);
        *wire.bed.machine.file.borrow_mut() = text.as_bytes().to_vec();
        *wire.bed.machine.says.borrow_mut() = Ok(facts(b"the new program"));
    };
    put("an old program");
    let (known, came) = takes(run(&wire, &keys, Some(known)));
    assert_eq!((came, wire.used()), (Came::Replaced, ["order", "order"].map(str::to_string).to_vec()));
    assert_eq!(wire.bed.text("/usr/local/bin/toy"), "the new program");

    // the source has nothing newer yet: the same file does not go over the line again, and the machine takes orders
    put("the new program");
    let (known, why) = takes_old(run(&wire, &keys, Some(known)));
    assert_eq!((why, wire.used()), (Stays::NoNewer, vec!["order".to_string()]));

    // the machine does not take it, because it does not start there
    put("an old program");
    *wire.bed.machine.says.borrow_mut() = Err(Fails::NotStarted);
    let (known, why) = takes_old(run(&wire, &keys, Some(known)));
    assert_eq!((why, wire.used()), (Stays::NotTaken(frame::No::ProgramFails), ["order", "order"].map(str::to_string).to_vec()));
    assert_eq!(wire.bed.text("/usr/local/bin/toy"), "an old program");

    // the source cannot be reached
    put("an old program");
    let sender = Sender { way: &wire, login: Login::Root, keys: &keys, name: "Anna, laptop" };
    let none = |_| Err::<Vec<u8>, NoFile>("no network");
    let (known, why) = takes_old(ready::<Toy, _, _>(&sender, Some(known), &none, &mut OsRng));
    assert_eq!(why, Stays::NoFile("no network"));

    // a newer one stays as it is
    wire.release.set(Release::read("0.1.0").unwrap());
    wire.used();
    let (known, came) = takes(run(&wire, &keys, Some(known)));
    assert_eq!((came, wire.used()), (Came::WasThere, vec!["order".to_string()]));

    // with other orders the old one cannot go on
    wire.version.set(Toy::VERSION - 1);
    assert_eq!(ready::<Toy, _, _>(&sender, Some(known), &none, &mut OsRng), Ready::NoFile("no network"));
    *wire.bed.machine.says.borrow_mut() = Err(Fails::NotStarted);
    assert_eq!(run(&wire, &keys, Some(known)), Ready::NotReplaced(Sent::Ended(Ended::No(frame::No::ProgramFails))));
}

/// The key of the app opens only orders, as on each server after its lock down. Such a server gets the next program too.
#[test]
fn a_key_that_opens_only_orders_brings_the_next_program() {
    let (wire, keys) = (wire("ready-only-orders"), keys());
    let (known, _) = takes(run(&wire, &keys, None));
    wire.opens.set(Opens::OnlyOrders);
    for orders in [Toy::VERSION, Toy::VERSION - 1] {
        wire.version.set(orders);
        wire.release.set(Release::read("0.0.1").unwrap());
        *wire.bed.machine.file.borrow_mut() = b"an old program".to_vec();
        *wire.bed.machine.says.borrow_mut() = Ok(facts(b"the new program"));
        wire.bed.put("/usr/local/bin/toy", "an old program");
        wire.used();
        match run(&wire, &keys, Some(known)) {
            Ready::Takes { came: Came::Replaced, .. } if orders == Toy::VERSION => {}
            // the answer about the new program goes through the same wire, so here it is as old as the one before
            Ready::FileOlder { have } if have == orders => {}
            other => panic!("{other:?}"),
        }
        assert_eq!(wire.bed.text("/usr/local/bin/toy"), "the new program");
        assert!(wire.used().iter().all(|door| door == "order"));
    }

    // there is no program for its processor yet: it still takes the orders that both know
    wire.version.set(Toy::VERSION);
    wire.built_for.set(BuiltFor::Linux(Processor::Aarch64));
    let (_, why) = takes_old(run(&wire, &keys, Some(known)));
    assert_eq!(why, Stays::NoFile("not released"));
}

/// Somebody who signs in as another user than root starts the program through `sudo`, and `sudo` ends with 1 when there is none.
#[test]
fn a_machine_without_the_program_gets_it_also_through_sudo() {
    let (wire, keys) = (wire("ready-sudo"), keys());
    let sender = Sender { way: &wire, login: Login::Sudo, keys: &keys, name: "Anna, laptop" };
    let file = |_| Ok::<_, NoFile>(b"the new program".to_vec());
    let (known, _) = takes(ready::<Toy, _, _>(&sender, None, &file, &mut OsRng));
    wire.used();
    wire.program.set(Program::Missing);
    let (known, came) = takes(ready::<Toy, _, _>(&sender, Some(known), &file, &mut OsRng));
    assert_eq!(came, Came::WasThere, "the owner is still written down there");
    assert_eq!(wire.used(), ["order", "missing", "-sm", "copy", "claim", "order", "order"]);

    // it is there and does not answer: that says nothing about what it did, and nothing is copied over it
    wire.program.set(Program::Mute);
    assert_eq!(ready::<Toy, _, _>(&sender, Some(known), &file, &mut OsRng), Ready::NotLooked(Sent::Ended(Ended::NotKnown(Unsure::NoAnswer))));
    assert_eq!(wire.used(), ["order", "missing"]);
}

#[test]
fn a_version_is_three_numbers() {
    let read = Release::read;
    assert!(read("0.10.0") > read("0.9.12") && read("1.0.0") > read("0.99.99"));
    assert_eq!(read("999999999.0.1").unwrap().to_string(), "999999999.0.1");
    for bad in ["", "1", "1.2", "1.2.3.4", "1..3", ".1.2", "1.2.", "1.2.3-beta", "1.2.x", " 1.2.3", "+1.2.3", "9999999999.0.0"] {
        assert_eq!(read(bad), None, "{bad}");
        assert!(serde_json::from_value::<Release>(bad.into()).is_err(), "{bad}");
    }
}

#[test]
fn a_machine_of_somebody_else_stays_as_it_is() {
    let (wire, keys, other) = (wire("ready-other"), keys(), keys());
    takes(run(&wire, &keys, None));
    let list = wire.bed.text("/var/lib/toy/keys");
    assert_eq!(run(&wire, &other, None), Ready::NotBrought(Brought::Claim(Ended::No(ClaimNo::OtherOwner))));
    assert_eq!(wire.bed.text("/var/lib/toy/keys"), list);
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
    let sender = Sender { way: &wire, login: Login::Sudo, keys: &keys, name: "Anna, laptop" };
    let (known, _) = takes(ready::<Toy, _, _>(&sender, None, &file, &mut OsRng));
    takes(ready::<Toy, _, _>(&sender, Some(known), &file, &mut OsRng));
    assert_eq!(asked.get(), 1);
    assert!(wire.commands.borrow().iter().all(|text| text == "uname -sm" || text.starts_with("sudo -n ")));
}

/// Clara has a machine in her app that Anna set up, and her app is newer than the program there.
#[test]
fn an_admin_uses_the_old_program_and_does_not_send_another() {
    let (wire, anna, clara) = (wire("ready-admin"), keys(), keys());
    let (known, _) = takes(run(&wire, &anna, None));
    let mut access = wire.bed.home.access().unwrap();
    let mut lines: Vec<crate::Line> = access.keys.entries().iter().map(|entry| crate::Line { entry: entry.clone(), proof: crate::Proof::WasThere }).collect();
    lines.push(crate::testing::line(known.server, "Clara", Role::Admin, &clara));
    access.keys = access.keys.changed(known.server, &lines).unwrap();
    wire.bed.home.set_access(&access).unwrap();

    // she finds it although her computer never saw it, and is no owner by that
    let (hers, came) = takes(run(&wire, &clara, None));
    assert_eq!((hers.server, came), (known.server, Came::WasThere));
    assert_eq!(wire.bed.home.access().unwrap(), access);
    wire.used();

    wire.release.set(Release::read("0.0.1").unwrap());
    let (hers, why) = takes_old(run(&wire, &clara, Some(hers)));
    assert_eq!((why, wire.used()), (Stays::Refused(Refusal::NotAllowed { needs: Role::Owner }), vec!["order".to_string()]));
    // with other orders she has to wait for an owner
    wire.version.set(Toy::VERSION - 1);
    assert_eq!(run(&wire, &clara, Some(hers)), Ready::NotReplaced(Sent::Ended(Ended::Refused(Refusal::NotAllowed { needs: Role::Owner }))));
    assert_eq!(wire.used(), ["order"]);
}
