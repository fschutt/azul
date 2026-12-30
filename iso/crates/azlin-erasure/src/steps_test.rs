//! The steps of a deletion, on a registry in memory.

use azlin_sync_node::LockKind;

use super::*;
use crate::spaces::KeptWhy;
use crate::testing::{account, at_day, due, space, Toy, ToyAccount, ToyFault, ToyHold, ToySpace};

const ANNA: AccountId = account(1);

fn rows(count: u32) -> Rows {
    Rows::new(NonZeroU32::new(count).unwrap())
}

/// Anna's account with these spaces, on the day on which her order counts. Bob's account lies beside it.
fn begun(spaces: impl IntoIterator<Item = (u8, ToySpace)>) -> Toy {
    let mut bob = ToyAccount::deleting([(8, ToySpace::with_files(3))]);
    bob.is = AccountIs::InUse;
    let mut toy = Toy::with([(1, ToyAccount::deleting(spaces)), (2, bob)]);
    let order = due(ANNA, at_day(14));
    toy.entry(|toy| begin(toy, &order, at_day(14))).unwrap();
    toy
}

fn step(toy: &mut Toy, now: LeaderTime, most: u32) -> Result<Went, EraseFault<ToyFault>> {
    toy.entry(|toy| go_on(toy, &ANNA, now, rows(most)))
}

/// Steps until there is no more to do at `now`.
fn run(toy: &mut Toy, now: LeaderTime, most: u32) -> Went {
    for _ in 0..100_000 {
        match step(toy, now, most).unwrap() {
            Went::More => {}
            other @ (Went::Waits { .. } | Went::Banned | Went::Gone | Went::NotUnderWay) => {
                return other;
            }
        }
    }
    panic!("it does not end");
}

/// Of Anna only the line is there, and Bob has all he had.
fn only_the_line_is_left(toy: &Toy) {
    assert_eq!(toy.now.accounts.keys().collect::<Vec<_>>(), [&account(2)]);
    let bob = &toy.now.accounts[&account(2)];
    assert_eq!((bob.names_keys, bob.links), (2, 7));
    assert_eq!(bob.spaces[&space(8)], ToySpace::with_files(3));
    assert!(toy.now.erasing.is_empty());
    assert!(toy.now.kept.is_empty());
    assert_eq!(toy.now.lines.keys().collect::<Vec<_>>(), [&ANNA]);
}

#[test]
fn everything_goes_and_the_keys_go_first() {
    let spaces = [(1, ToySpace::with_files(30)), (2, ToySpace::with_files(0))];
    let mut toy = begun(spaces);
    assert_eq!(run(&mut toy, at_day(14), 500), Went::Gone);
    only_the_line_is_left(&toy);
    let of = |number, part| Part::OfSpace(space(number), part);
    let expected = [
        Part::Once(OncePart::NamesKeys),
        Part::Once(OncePart::Links),
        of(1, SpacePart::Keys),
        of(1, SpacePart::Files),
        of(1, SpacePart::Log),
        of(1, SpacePart::Rows),
        of(2, SpacePart::Keys),
        of(2, SpacePart::Files),
        of(2, SpacePart::Log),
        of(2, SpacePart::Rows),
        Part::Last(LastPart::TeamKeys),
        Part::Last(LastPart::Groups),
        Part::Last(LastPart::Devices),
        Part::Last(LastPart::Members),
        Part::Last(LastPart::AccountLog),
        Part::Last(LastPart::Account),
    ];
    assert_eq!(toy.order, expected);
}

#[test]
fn no_step_touches_more_rows_than_it_may() {
    for most in [1, 2, 7, 100] {
        let locked = ToySpace::locked(90, LockKind::Compliance, at_day(20));
        let mut toy = begun([(1, ToySpace::with_files(400)), (2, locked)]);
        toy.count();
        for now in [at_day(14), at_day(20)] {
            loop {
                let went = step(&mut toy, now, most).unwrap();
                let touched = toy.count();
                assert!(touched <= most, "{touched} rows of {most}");
                if went != Went::More {
                    break;
                }
            }
        }
        only_the_line_is_left(&toy);
    }
}

/// The power goes off at the first write of a step, then at the second one, and so on. The step comes again, and the end is the same.
#[test]
fn a_power_cut_anywhere_changes_no_end() {
    let make = || {
        begun([
            (1, ToySpace::with_files(12)),
            (2, ToySpace::held(4)),
            (3, ToySpace::locked(5, LockKind::Compliance, at_day(30))),
        ])
    };
    let mut calm = make();
    let calm_end = run(&mut calm, at_day(14), 4);
    let mut cut = make();
    let mut cuts = 0;
    let end = loop {
        let mut writes = 0;
        let went = loop {
            cut.writes_left = Some(writes);
            match step(&mut cut, at_day(14), 4) {
                Ok(went) => break went,
                Err(fault) => assert_eq!(fault, EraseFault::Store(ToyFault::PowerOff)),
            }
            writes += 1;
            cuts += 1;
        };
        if went != Went::More {
            break went;
        }
    };
    assert_eq!(end, calm_end);
    assert_eq!(cut.now, calm.now);
    assert!(cuts > 20, "only {cuts} cuts");
}

/// The names cannot be read any more and the links are dead, but the people, their devices and their keys stay as long as the space does.
#[test]
fn a_space_under_a_hold_stays_until_the_hold_ends() {
    let mut toy = begun([
        (1, ToySpace::with_files(2)),
        (2, ToySpace::held(9)),
        (3, ToySpace::with_files(2)),
    ]);
    let waits = |day| Went::Waits { until: at_day(day) };
    assert_eq!(run(&mut toy, at_day(14), 50), waits(15));
    assert_eq!(toy.spaces_left(ANNA), [space(2)]);
    let anna = &toy.now.accounts[&ANNA];
    assert_eq!((anna.names_keys, anna.links), (0, 0));
    assert_eq!(anna.spaces[&space(2)], ToySpace::held(9));
    assert_eq!(anna.last, ToyAccount::deleting([]).last);
    assert_eq!(toy.now.kept[&(ANNA, space(2))].why, KeptWhy::Hold);

    // Weeks later it is still there.
    for day in 15..40 {
        assert_eq!(run(&mut toy, at_day(day), 50), waits(day + 1));
    }
    let anna = toy.now.accounts.get_mut(&ANNA).unwrap();
    anna.spaces.get_mut(&space(2)).unwrap().hold = ToyHold::None;
    assert_eq!(run(&mut toy, at_day(40), 50), Went::Gone);
    only_the_line_is_left(&toy);
}

#[test]
fn a_compliance_lock_keeps_its_space_to_the_second() {
    let until = at_day(1_000);
    let mut toy = begun([
        (1, ToySpace::locked(700, LockKind::Compliance, until)),
        (2, ToySpace::locked(700, LockKind::Governance, until)),
    ]);
    assert_eq!(run(&mut toy, at_day(14), 100), Went::Waits { until });
    assert_eq!(toy.spaces_left(ANNA), [space(1)]);
    let why = toy.now.kept[&(ANNA, space(1))].why;
    assert_eq!(why, KeptWhy::LockedUntil(until));
    let second_before = LeaderTime::from_secs(until.as_secs() - 1);
    toy.count();
    assert_eq!(run(&mut toy, second_before, 100), Went::Waits { until });
    assert_eq!(
        toy.count(),
        0,
        "a space whose end is known is not read before it"
    );
    assert_eq!(run(&mut toy, until, 100), Went::Gone);
    only_the_line_is_left(&toy);
}

/// After the hold ends, the lock that lies on the same space still counts.
#[test]
fn a_lock_behind_a_hold_is_found() {
    let until = at_day(60);
    let mut both = ToySpace::locked(5, LockKind::Compliance, until);
    both.hold = ToyHold::Stands;
    let mut toy = begun([(1, both)]);
    run(&mut toy, at_day(14), 100);
    let anna = toy.now.accounts.get_mut(&ANNA).unwrap();
    anna.spaces.get_mut(&space(1)).unwrap().hold = ToyHold::None;
    assert_eq!(run(&mut toy, at_day(20), 100), Went::Waits { until });
    assert_eq!(run(&mut toy, until, 100), Went::Gone);
}

/// The space is big, and the hold comes while the steps read it.
#[test]
fn a_hold_that_comes_during_the_look_counts() {
    let mut toy = begun([(1, ToySpace::with_files(100))]);
    while !matches!(
        toy.now.erasing[&ANNA].stage,
        Stage::Looks { from: Some(_), .. }
    ) {
        assert_eq!(step(&mut toy, at_day(14), 10), Ok(Went::More));
    }
    let anna = toy.now.accounts.get_mut(&ANNA).unwrap();
    anna.spaces.get_mut(&space(1)).unwrap().hold = ToyHold::Stands;
    let until = at_day(15);
    assert_eq!(run(&mut toy, at_day(14), 10), Went::Waits { until });
    let anna = &toy.now.accounts[&ANNA];
    assert_eq!(anna.spaces[&space(1)], ToySpace::held(100));
}

#[test]
fn a_hold_that_cannot_be_read_is_not_no_hold() {
    let mut broken = ToySpace::with_files(3);
    broken.hold = ToyHold::NotReadable;
    let mut toy = begun([(1, broken.clone())]);
    let fault = Err(EraseFault::Store(ToyFault::NotRead));
    assert_eq!(step(&mut toy, at_day(14), 100), fault);
    assert_eq!(toy.now.accounts[&ANNA].spaces[&space(1)], broken);
}

#[test]
fn many_spaces_that_stay_do_not_stop_the_others() {
    let spaces = (1..=60).map(|number| {
        let space = match number % 3 {
            0 => ToySpace::held(5),
            1 => ToySpace::locked(5, LockKind::Compliance, at_day(50)),
            _ => ToySpace::with_files(5),
        };
        (number, space)
    });
    let mut toy = begun(spaces);
    let until = at_day(15);
    assert_eq!(run(&mut toy, at_day(14), 9), Went::Waits { until });
    assert_eq!(toy.spaces_left(ANNA).len(), 40);
    let until = at_day(51);
    assert_eq!(run(&mut toy, at_day(50), 9), Went::Waits { until });
    assert_eq!(toy.spaces_left(ANNA).len(), 20);
}

#[test]
fn no_deletion_begins_without_the_word_of_the_registry() {
    let order = due(ANNA, at_day(14));
    let begins = |toy: &mut Toy, now| toy.entry(|toy| begin(toy, &order, now)).map(|_| ());
    let mut toy = Toy::with([(1, ToyAccount::deleting([]))]);
    assert_eq!(begins(&mut toy, at_day(13)), Err(NotBegun::TooEarly));
    toy.now.accounts.get_mut(&ANNA).unwrap().is = AccountIs::InUse;
    assert_eq!(begins(&mut toy, at_day(14)), Err(NotBegun::InUse));
    toy.now.accounts.get_mut(&ANNA).unwrap().is = AccountIs::Banned;
    assert_eq!(begins(&mut toy, at_day(14)), Err(NotBegun::Banned));
    assert!(toy.now.lines.is_empty() && toy.now.erasing.is_empty());
    toy.now.accounts.get_mut(&ANNA).unwrap().is = AccountIs::Deleting;
    assert_eq!(begins(&mut toy, at_day(14)), Ok(()));
    assert_eq!(begins(&mut toy, at_day(14)), Err(NotBegun::UnderWay));
    let mut empty = Toy::default();
    assert_eq!(begins(&mut empty, at_day(14)), Err(NotBegun::NoAccount));
}

/// A court closes the account while half of it is gone. The rest stays until the ban ends.
#[test]
fn a_ban_stops_the_steps() {
    let mut toy = begun([(1, ToySpace::with_files(100))]);
    for _ in 0..12 {
        assert_eq!(step(&mut toy, at_day(14), 10), Ok(Went::More));
    }
    toy.now.accounts.get_mut(&ANNA).unwrap().is = AccountIs::Banned;
    let before = toy.now.clone();
    assert_eq!(run(&mut toy, at_day(900), 10), Went::Banned);
    assert_eq!(toy.now, before);
    toy.now.accounts.get_mut(&ANNA).unwrap().is = AccountIs::InUse;
    assert_eq!(run(&mut toy, at_day(901), 10), Went::Gone);
    only_the_line_is_left(&toy);
}

#[test]
fn an_entry_that_comes_twice_does_no_harm() {
    let mut toy = begun([]);
    assert_eq!(run(&mut toy, at_day(14), 100), Went::Gone);
    let before = toy.now.clone();
    assert_eq!(run(&mut toy, at_day(14), 100), Went::NotUnderWay);
    assert_eq!(toy.now, before);
}

/// A space stays for a year, and the payments service sends a newer paper in the meantime.
#[test]
fn the_line_has_the_last_paper_and_the_first_day() {
    let until = at_day(400);
    let mut toy = begun([(1, ToySpace::locked(1, LockKind::Compliance, until))]);
    let line = |toy: &Toy| toy.now.lines[&ANNA];
    let first = Erased {
        account: ANNA,
        paper: EntitlementVersion(3),
        day: DayStart::of(at_day(14)),
    };
    assert_eq!(line(&toy), first);
    run(&mut toy, at_day(14), 100);
    toy.now.accounts.get_mut(&ANNA).unwrap().paper = EntitlementVersion(9);
    assert_eq!(run(&mut toy, until, 1), Went::Gone);
    let last = Erased {
        paper: EntitlementVersion(9),
        ..first
    };
    assert_eq!(line(&toy), last);
}

/// A registry that gives the same place again would let the leader write such steps for ever, and nobody would hear of it.
#[test]
fn a_look_that_does_not_advance_is_a_fault() {
    let mut toy = begun([(1, ToySpace::with_files(100))]);
    toy.circles = true;
    let mut steps = (0..100).map(|_| step(&mut toy, at_day(14), 10));
    let end = steps.find(|went| *went != Ok(Went::More));
    assert_eq!(end, Some(Err(EraseFault::Circles(space(1)))));
}

#[test]
fn a_registry_that_takes_no_row_is_a_fault() {
    let mut toy = begun([]);
    toy.broken = true;
    let stuck = EraseFault::Stuck(Part::Once(OncePart::NamesKeys));
    assert_eq!(step(&mut toy, at_day(14), 100), Err(stuck));
}
