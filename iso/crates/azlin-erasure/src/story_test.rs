//! Whole stories: a deletion, a fire, and a copy from before it.

use azlin_regbase::{AccountId, LeaderTime};
use azlin_teamlog::EntitlementVersion;

use crate::journal::{standing, Journal, Paper, Standing, There};
use crate::order::{due_in, NotDue};
use crate::steps::{begin, go_on, Rows, Went};
use crate::store::AccountIs;
use crate::testing::{account, at_day, due, order_of, place, Tables, Toy, ToyAccount, ToySpace};

const ANNA: AccountId = account(1);

/// Anna's account, which has waited 13 days.
fn day_thirteen() -> Toy {
    let mut anna = ToyAccount::deleting([(1, ToySpace::with_files(40))]);
    anna.is = AccountIs::InUse;
    Toy::with([(1, anna)])
}

/// The order counts at `now`, and the account goes.
fn erase(toy: &mut Toy, now: LeaderTime) {
    toy.now.accounts.get_mut(&ANNA).unwrap().is = AccountIs::Deleting;
    let order = due(ANNA, now);
    toy.entry(|toy| begin(toy, &order, now)).unwrap();
    while toy.entry(|toy| go_on(toy, &ANNA, now, Rows::PLAN)).unwrap() == Went::More {}
}

fn says(tables: &Tables) -> Standing {
    let row = if tables.accounts.contains_key(&ANNA) {
        There::Yes
    } else {
        There::No
    };
    standing(tables.lines.get(&ANNA), tables.erasing.get(&ANNA), row).unwrap()
}

/// The file that each server keeps beside its database.
fn file(toy: &Toy) -> Vec<u8> {
    let mut journal = Journal::default();
    for line in toy.now.lines.values() {
        journal.add_line(*line);
    }
    journal.to_bytes()
}

/// The servers are set back to `copy`, and the lines of the journal are written into it before it answers anybody.
fn restored(copy: Tables, file: &[u8]) -> Toy {
    let mut toy = Toy::of(copy);
    let mut journal = Journal::from_bytes(file).unwrap();
    for line in toy.now.lines.values() {
        journal.add_line(*line);
    }
    toy.now.lines = journal.lines().map(|line| (line.account, *line)).collect();
    toy
}

#[test]
fn a_set_back_copy_brings_no_erased_account_back() {
    let mut toy = day_thirteen();
    let monday = toy.now.clone();
    assert_eq!(says(&monday), Standing::NotErased);
    erase(&mut toy, at_day(14));
    assert_eq!(says(&toy.now), Standing::Gone);

    let mut after_the_fire = restored(monday, &file(&toy));
    // All rows are back, and nobody gets in.
    assert_eq!(says(&after_the_fire.now), Standing::SetAside);
    // The copy has the order too. It counts within a day.
    let order = order_of(7, at_day(0));
    let still = due_in(ANNA, None, [&order].into_iter(), at_day(13));
    let until = at_day(14);
    assert_eq!(still, Err(NotDue::Waits { until }));
    erase(&mut after_the_fire, until);
    assert_eq!(says(&after_the_fire.now), Standing::Gone);
    assert_eq!(after_the_fire.now, toy.now);
}

/// A journal in which somebody has put a line for Bob. Bob cannot sign in until an operator takes the good journal, but his files are there.
#[test]
fn a_line_alone_erases_no_account() {
    let mut toy = day_thirteen();
    let bob = toy.now.clone();
    erase(&mut toy, at_day(14));
    let mut closed = restored(bob.clone(), &file(&toy));
    assert_eq!(says(&closed.now), Standing::SetAside);
    let went = closed.entry(|toy| go_on(toy, &ANNA, at_day(900), Rows::PLAN));
    assert_eq!(went, Ok(Went::NotUnderWay));
    assert_eq!(closed.now.accounts, bob.accounts);
    let no_order = due_in(ANNA, None, [].into_iter(), at_day(900));
    assert_eq!(no_order, Err(NotDue::NoOrder));
}

/// The payments service sends all its papers again. The one from before the deletion makes no account.
#[test]
fn an_old_paper_makes_no_erased_account_again() {
    let mut toy = day_thirteen();
    let copy = toy.now.clone();
    let last = toy.now.accounts[&ANNA].paper;
    erase(&mut toy, at_day(14));
    let newer = EntitlementVersion(last.0 + 1);
    for tables in [&toy.now, &restored(copy, &file(&toy)).now] {
        let line = tables.lines[&ANNA];
        for old in 0..=last.0 {
            assert_eq!(line.paper_is(EntitlementVersion(old)), Paper::Old);
        }
        assert_eq!(line.paper_is(newer), Paper::New);
    }
}

/// The copy is from the middle of the deletion. The steps go on where they were.
#[test]
fn a_copy_from_the_middle_goes_on() {
    let mut toy = day_thirteen();
    toy.now.accounts.get_mut(&ANNA).unwrap().is = AccountIs::Deleting;
    let order = due(ANNA, at_day(14));
    assert_eq!(order.order(), place(7));
    toy.entry(|toy| begin(toy, &order, at_day(14))).unwrap();
    let middle = toy.now.clone();
    let mut toy = restored(middle, &file(&toy));
    assert_eq!(says(&toy.now), Standing::Erasing);
    while toy
        .entry(|toy| go_on(toy, &ANNA, at_day(20), Rows::PLAN))
        .unwrap()
        == Went::More
    {}
    assert_eq!(says(&toy.now), Standing::Gone);
}
