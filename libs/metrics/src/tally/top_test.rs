use std::collections::BTreeMap;

use super::{
    dice::Dice,
    top::{Counter, Item, TopList, TopSum, FACES, HELD, KEPT},
};

/// Names as they come: name `n` about twice as often as name `2 n`.
fn names(dice: &mut Dice, count: usize, different: u64) -> Vec<String> {
    (0..count).map(|_| format!("/p/{}", different / (1 + dice.below(different)))).collect()
}

fn real(names: &[String]) -> BTreeMap<&str, u64> {
    let mut out = BTreeMap::new();
    for name in names {
        *out.entry(name.as_str()).or_insert(0) += 1;
    }
    out
}

#[test]
fn a_count_is_never_too_small_and_says_how_much_too_great_it_may_be() {
    let mut dice = Dice(5);
    // Far more names than there are places: single pages between the frequent ones.
    let mut all = names(&mut dice, 20_000, 400);
    all.extend((0..5_000).map(|at| format!("/once/{at}")));
    for at in (1..all.len()).rev() {
        let other = usize::try_from(dice.below(at as u64 + 1)).unwrap();
        all.swap(at, other);
    }
    let mut counter = Counter::default();
    all.iter().for_each(|name| counter.note(name, 1, &[]));
    let (list, real) = (counter.list(0), real(&all));
    assert_eq!((list.seen, list.items.len()), (25_000, KEPT));
    for item in &list.items {
        let truth = real[item.name.as_str()];
        assert!(item.count >= truth && item.count - item.over <= truth, "{item:?} came {truth} times");
    }
    let listed = |name: &str| list.items.iter().any(|item| item.name == name);
    assert!(real.iter().all(|(name, truth)| listed(name) || *truth <= list.floor), "a frequent name is missing");
    assert!(real.iter().filter(|(_, truth)| **truth > 25_000 / HELD as u64 * 2).count() >= 10, "the test has frequent names");
}

#[test]
fn a_page_that_few_people_opened_is_not_listed() {
    let mut counter = Counter::default();
    counter.note("/offer/for-one-person", 40, &[1]);
    counter.note("/two", 9, &[1, 2, 1, 2]);
    counter.note("/three", 1, &[1]);
    counter.note("/three", 1, &[2]);
    assert_eq!(counter.list(3).items, []);
    counter.note("/three", 1, &[3, 4, 5, 6, 7, 8]);
    let list = counter.list(3);
    assert_eq!(list.items, [Item { name: "/three".to_string(), count: 3, over: 0 }]);
    assert_eq!(list.seen, 52, "the others are in the sum");
    assert!(counter.list(u8::try_from(FACES).unwrap()).items.len() == 1);
}

#[test]
fn a_counter_goes_on_from_its_list() {
    let mut counter = Counter::default();
    counter.note("/a", 5, &[1, 2, 3]);
    let list = counter.list(3);
    let mut next = Counter::of(&list);
    assert_eq!(next.list(3), list);
    next.note("/a", 1, &[]);
    next.note("/b", 1, &[1]);
    let of = |list: &TopList| (list.seen, list.items.len(), list.items[0].count);
    assert_eq!(of(&next.list(3)), (7, 1, 5), "what one visitor did since is in the sum and not at the name");
    next.note("/a", 2, &[7, 8]);
    assert_eq!(of(&next.list(3)), (9, 1, 5));
    next.note("/a", 1, &[9]);
    assert_eq!(of(&next.list(3)), (10, 1, 9), "with the third one all of it is shown");
    assert_eq!(of(&next.list(3)), (10, 1, 9));
}

#[test]
fn a_name_that_comes_back_after_it_made_room_counts_what_it_may_have_missed() {
    let mut counter = Counter::default();
    (0..HELD).for_each(|at| counter.note(&format!("/{at:04}"), 2, &[]));
    counter.note("/new", 1, &[]);
    counter.note("/0000", 5, &[]);
    let list = counter.list(0);
    // "/new" is not listed: it came once, and may have come twice before it was held.
    assert_eq!(list.floor, 3);
    let back = &list.items[0];
    assert_eq!((back.name.as_str(), back.count, back.over, back.surely()), ("/0000", 7, 2, 5), "it came seven times");
}

#[test]
fn names_that_are_too_long_or_empty_are_not_counted() {
    let mut counter = Counter::default();
    counter.note("", 1, &[1]);
    counter.note(&"x".repeat(201), 1, &[1]);
    counter.note("/x", 0, &[1]);
    counter.note("/x\ny", 1, &[1]);
    assert_eq!(counter.seen(), 0);
}

#[test]
fn the_later_copy_of_a_list_stands_in_any_order() {
    let mut counter = Counter::default();
    let copies: Vec<TopList> = (0..6u32).map(|at| {
        counter.note(&format!("/{}", at % 3), 1 + u64::from(at), &[at, at + 1, at + 2]);
        counter.list(3)
    }).collect();
    for order in [[0, 1, 2, 3, 4, 5], [5, 4, 3, 2, 1, 0], [3, 5, 5, 0, 1, 3]] {
        let mut held = TopList::default();
        order.iter().for_each(|at| { held.join(&copies[*at]); });
        assert_eq!(held, copies[5], "{order:?}");
    }
}

#[test]
fn a_sum_of_lists_is_the_same_in_any_order_and_holds_the_truth_between_its_ends() {
    let mut dice = Dice(8);
    let parts: Vec<Vec<String>> = (0..4).map(|_| names(&mut dice, 5_000, 3_000)).collect();
    let lists: Vec<TopList> = parts.iter().map(|part| {
        let mut counter = Counter::default();
        part.iter().for_each(|name| counter.note(name, 1, &[]));
        counter.list(0)
    }).collect();
    let sum = |order: &[usize]| {
        let mut out = TopSum::default();
        order.iter().for_each(|at| out.add(&lists[*at]));
        out
    };
    let whole = sum(&[0, 1, 2, 3]);
    assert_eq!(whole, sum(&[3, 1, 0, 2]));
    let mut halves = sum(&[2, 0]);
    halves.add_sum(&sum(&[1, 3]));
    assert_eq!(whole, halves);
    let all = parts.concat();
    let real = real(&all);
    assert_eq!(whole.seen(), 20_000);
    for best in whole.best(20) {
        let truth = real[best.name.as_str()];
        assert!(best.count - best.over <= truth && truth <= best.count + best.missed, "{best:?} came {truth} times");
    }
    assert_eq!(whole.best(3).len(), 3);
}
