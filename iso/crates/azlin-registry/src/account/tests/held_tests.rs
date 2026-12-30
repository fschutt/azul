//! An account that takes no more files keeps in mind what it held, so that its owner can still delete.

use azlin_regbase::AccountKind;
use azlin_seams::ByteCount;

use super::support::{account_id, at, day, facts, paid_row, World};
use crate::account::{files, AccountOutcome, Files};
use crate::rows::{AccountRow, AccountState};
use crate::store::MemRegistry;
use crate::testkit::FaultyRead;

/// An account with a plan of 1,000 GiB that was paid until day 100 and has 400 GiB stored.
fn with_400_of_1000() -> World {
    let mut row = paid_row(account_id(1), AccountKind::Personal, day(100));
    row.quota = ByteCount::gib(1_000);
    let mut world = World::with_account(&row);
    world.reg.store_bytes(account_id(1), ByteCount::gib(400));
    world
}

/// The entitlement number `version` for a plan of `gib`.
fn a_plan_of(world: &mut World, version: u64, gib: u32) {
    let mut facts = facts(account_id(1), version);
    facts.quota = ByteCount::gib(gib);
    let answer = world.put(&format!("v{version}"), facts, at(1, 0));
    assert!(matches!(answer, AccountOutcome::Done(_)), "{answer:?}");
}

/// What the account says about files, by its row and its bytes at this step.
fn takes(world: &World, gib: u32) -> Files {
    files(&world.account(&account_id(1)), ByteCount::gib(gib))
}

#[test]
fn a_smaller_plan_stops_the_files_in_the_same_step() {
    let mut world = with_400_of_1000();
    assert_eq!(takes(&world, 400), Files::Fit(ByteCount::gib(600)));
    a_plan_of(&mut world, 1, 100);
    let row = world.account(&account_id(1));
    let held = ByteCount::gib(400);
    assert_eq!((row.quota, row.held), (ByteCount::gib(100), Some(held)));
    assert_eq!(takes(&world, 400), Files::Stopped { held });
    // he has paid, so nothing else is taken from him: this is not the state of an account that nobody pays for
    assert_eq!(row.state, AccountState::Writable);
    assert!(row.holds.is_empty());
}

#[test]
fn after_enough_deletes_it_writes_again() {
    let mut world = with_400_of_1000();
    a_plan_of(&mut world, 1, 100);
    let left = |gib| Files::Stopped {
        held: ByteCount::gib(gib),
    };
    assert_eq!(takes(&world, 150), left(150), "250 GiB are deleted");
    assert_eq!(takes(&world, 90), Files::Fit(ByteCount::gib(10)));
    // somebody who fills his 250 GiB again with entries of the log gets no further than what he has left
    assert_eq!(takes(&world, 500), left(400));
}

#[test]
fn a_bigger_plan_lifts_it_at_once() {
    let mut world = with_400_of_1000();
    a_plan_of(&mut world, 1, 100);
    a_plan_of(&mut world, 2, 500);
    assert_eq!(world.account(&account_id(1)).held, None);
    assert_eq!(takes(&world, 400), Files::Fit(ByteCount::gib(100)));
}

/// Another entitlement while it is still over its plan: what it held goes down with its deletes and never up.
#[test]
fn what_it_held_never_goes_up() {
    let mut world = with_400_of_1000();
    a_plan_of(&mut world, 1, 100);
    for (version, stored, held) in [(2, 300, 300), (3, 350, 300), (4, 200, 200)] {
        world.reg.store_bytes(account_id(1), ByteCount::gib(stored));
        a_plan_of(&mut world, version, 100);
        let row = world.account(&account_id(1));
        assert_eq!(row.held, Some(ByteCount::gib(held)), "{stored} GiB stored");
    }
}

/// Nobody paid for 114 days: the tick stops the files, and what the account held is written down in the same step.
#[test]
fn an_unpaid_account_keeps_in_mind_what_it_held() {
    let mut world = with_400_of_1000();
    assert_eq!(world.sweep(at(114, 1), 10).stepped, 1);
    let row = world.account(&account_id(1));
    assert_eq!(row.state, AccountState::ReadOnly);
    assert_eq!(row.held, Some(ByteCount::gib(400)));
    // and somebody pays
    let mut paid = facts(account_id(1), 1);
    paid.quota = ByteCount::gib(1_000);
    paid.period_until = Some(day(200));
    paid.issued_at = day(115);
    assert!(matches!(
        world.put("v1", paid, at(115, 0)),
        AccountOutcome::Done(_)
    ));
    let row = world.account(&account_id(1));
    assert_eq!((row.state, row.held), (AccountState::Writable, None));
}

/// An account that stops before its first file holds 0, and it stays at 0 whatever is written afterwards. With "what is
/// stored now" in the place of the 0, each head would allow the next one.
#[test]
fn an_empty_account_holds_nothing() {
    let mut world = with_400_of_1000();
    world.reg.store_bytes(account_id(1), ByteCount::ZERO);
    world.sweep(at(114, 1), 10);
    let row = world.account(&account_id(1));
    let nothing = Some(ByteCount::ZERO);
    assert_eq!((row.state, row.held), (AccountState::ReadOnly, nothing));
    let none_held = Files::Stopped {
        held: ByteCount::ZERO,
    };
    assert_eq!(files(&row, ByteCount::ZERO), none_held);
    // heads of a megabyte and of a gigabyte have come since
    assert_eq!(files(&row, ByteCount::new(1 << 20)), none_held);
    assert_eq!(files(&row, ByteCount::gib(1)), none_held);
    // also when the row has lost the number
    let without = AccountRow { held: None, ..row };
    assert_eq!(files(&without, ByteCount::gib(1)), none_held);
}

/// A full account writes the entries of its deletes above its plan. No step has stopped its files, so its row says
/// nothing, and what counts is the plan and not the bytes that grow with each entry.
#[test]
fn a_full_account_holds_its_plan() {
    let world = with_400_of_1000();
    let row = world.account(&account_id(1));
    assert_eq!(row.held, None);
    assert_eq!(takes(&world, 1_000), Files::Fit(ByteCount::ZERO));
    let held = ByteCount::gib(1_000);
    for stored in [1_001, 1_002] {
        assert_eq!(takes(&world, stored), Files::Stopped { held });
    }
}

/// How much it holds could not be read. Then the smaller plan does not begin to count, instead of leaving the owner
/// without his deletes.
#[test]
fn an_unknown_size_is_no_empty_account() {
    let world = with_400_of_1000();
    let row = world.account(&account_id(1));
    let reg: &MemRegistry = &world.reg;
    let first_read_fails = FaultyRead::new(reg, 1);
    assert!(crate::account::held::noted(&first_read_fails, row).is_err());
}
