//! Whole stories: a deletion, a fire, and a copy from before it.

use azlin_regbase::{AccountId, DayStart, LeaderTime};

use crate::journal::{standing, Journal, Standing, There};
use crate::order::{due_in, NotDue};
use crate::steps::{begin, begin_again, go_on, NotAgain, Rows, Went};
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

/// The copy is older than the order, so there is no order in it. The operator signs the day that stands in the line.
#[test]
fn the_operators_word_erases_an_account_that_came_back() {
    let day = DayStart::of(at_day(14));
    let mut toy = day_thirteen();
    let monday = toy.now.clone();
    let before = toy.entry(|toy| begin_again(toy, ANNA, day, at_day(14)));
    assert_eq!(before, Err(NotAgain::NotErased), "she was never erased");
    assert_eq!(toy.now, monday);
    erase(&mut toy, at_day(14));
    let gone = toy.now.clone();
    let twice = toy.entry(|toy| begin_again(toy, ANNA, day, at_day(15)));
    assert_eq!(twice, Err(NotAgain::Gone));

    let mut restored = restored(monday, &file(&toy));
    let another = DayStart::of(at_day(13));
    let went = restored.entry(|toy| begin_again(toy, ANNA, another, at_day(20)));
    assert_eq!(went, Err(NotAgain::NotErased), "the line has another day");
    restored
        .entry(|toy| begin_again(toy, ANNA, day, at_day(20)))
        .unwrap();
    assert_eq!(says(&restored.now), Standing::Erasing);
    let twice = restored.entry(|toy| begin_again(toy, ANNA, day, at_day(20)));
    assert_eq!(twice, Err(NotAgain::UnderWay));
    while restored
        .entry(|toy| go_on(toy, &ANNA, at_day(20), Rows::PLAN))
        .unwrap()
        == Went::More
    {}
    // The line keeps its first day too.
    assert_eq!(restored.now, gone);
}

/// An operator had banned the account when the copy was made. A ban keeps all of it, also here.
#[test]
fn a_banned_account_does_not_go_with_that_word_either() {
    let mut toy = day_thirteen();
    toy.now.accounts.get_mut(&ANNA).unwrap().is = AccountIs::Banned;
    let banned = toy.now.clone();
    toy.now.accounts.get_mut(&ANNA).unwrap().is = AccountIs::Deleting;
    erase(&mut toy, at_day(14));
    let mut restored = restored(banned, &file(&toy));
    let day = DayStart::of(at_day(14));
    let went = restored.entry(|toy| begin_again(toy, ANNA, day, at_day(20)));
    assert_eq!(went, Err(NotAgain::Banned));
    assert_eq!(says(&restored.now), Standing::SetAside);
}

/// The payments service sends all its papers again. The registry asks for the line first, and that is there in every copy.
#[test]
fn the_line_with_the_last_paper_is_in_every_copy() {
    let mut toy = day_thirteen();
    let copy = toy.now.clone();
    let last = toy.now.accounts[&ANNA].paper;
    erase(&mut toy, at_day(14));
    for tables in [&toy.now, &restored(copy, &file(&toy)).now] {
        assert_eq!(tables.lines[&ANNA].paper, last);
        assert_ne!(says(tables), Standing::NotErased);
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
