use super::*;
use crate::fakes_test::Roll;

fn place(text: &str) -> Place {
    Place::try_from(text.to_owned()).unwrap()
}

#[test]
fn a_place_lies_between_its_neighbours() {
    let mut dice = Roll(1);
    let mut all = vec![Place::between(None, None, &mut dice)];
    for _ in 0..3_000 {
        let at = dice.below(all.len() + 1);
        let (a, b) = (at.checked_sub(1).map(|n| &all[n]), all.get(at));
        let new = Place::between(a, b, &mut dice);
        assert!(a.is_none_or(|a| *a < new) && b.is_none_or(|b| new < *b), "{a:?} {new:?} {b:?}");
        assert_eq!(Place::try_from(new.as_str().to_owned()), Ok(new.clone()));
        all.insert(at, new);
    }
}

#[test]
fn a_backlog_that_only_grows_has_short_places() {
    let mut dice = Roll(2);
    let (mut first, mut last) = (Place::between(None, None, &mut dice), Place::between(None, None, &mut dice));
    for _ in 0..50_000 {
        (first, last) = (Place::between(None, Some(&first), &mut dice), Place::between(Some(&last), None, &mut dice));
    }
    assert!(first.as_str().len() <= 8 && last.as_str().len() <= 8, "{first:?} {last:?}");
}

#[test]
fn many_places_at_once_are_in_order_and_short() {
    let mut dice = Roll(3);
    let (a, b) = (place("V1"), place("V2"));
    for (a, b) in [(None, None), (Some(&a), None), (None, Some(&b)), (Some(&a), Some(&b))] {
        let places = Place::spread(a, b, 1_000, &mut dice);
        assert_eq!(places.len(), 1_000);
        assert!(places.windows(2).all(|two| two[0] < two[1]));
        assert!(a.is_none_or(|a| *a < places[0]) && b.is_none_or(|b| places[999] < *b));
        assert!(places.iter().all(|place| place.as_str().len() <= 48));
    }
}

#[test]
fn a_task_always_dragged_into_the_same_gap_keeps_the_order() {
    let mut dice = Roll(4);
    let mut order: Vec<(Uid, Place)> = Place::spread(None, None, 5, &mut dice).into_iter().zip(1..).map(|(place, n)| (Uid(n), place)).collect();
    for n in 0..2_000 {
        // The last one goes to the second row, over and over.
        let (moved, before) = (order[4].0, order[1].0);
        for (uid, place) in put(&order, &[moved], Some(before), &mut dice) {
            order.iter_mut().find(|(other, _)| *other == uid).unwrap().1 = place;
        }
        order.sort_by(|a, b| a.1.cmp(&b.1));
        assert_eq!((order[1].0, order[2].0), (moved, before), "round {n}");
        assert!(order.iter().all(|(_, place)| place.as_str().len() <= LONG));
    }
}

#[test]
fn there_is_room_between_two_tasks_with_one_place() {
    let mut dice = Roll(5);
    let order: Vec<(Uid, Place)> = (1..=9).map(|n| (Uid(n), place("V5"))).collect();
    let new = put(&order, &[Uid(9)], Some(Uid(4)), &mut dice);
    let mut after: BTreeMapOrder = order.into_iter().collect();
    after.extend(new);
    let mut after: Vec<(Place, Uid)> = after.into_iter().map(|(uid, place)| (place, uid)).collect();
    after.sort();
    let order: Vec<u128> = after.into_iter().map(|(_, uid)| uid.0).collect();
    assert_eq!(order, [1, 2, 3, 9, 4, 5, 6, 7, 8]);
}

type BTreeMapOrder = std::collections::BTreeMap<Uid, Place>;

#[test]
fn a_place_from_a_file_is_looked_at() {
    for bad in ["", "A0", "A-", "ä", &"a".repeat(201)] {
        assert_eq!(Place::try_from(bad.to_owned()), Err(BadId), "{bad}");
    }
}
