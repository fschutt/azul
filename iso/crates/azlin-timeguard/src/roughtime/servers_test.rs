//! The list of servers.

use super::*;
use crate::roughtime::testing::key;

fn entry(source: u16, operator: u16) -> ServerEntry {
    ServerEntry {
        source: SourceId::new(source),
        operator: OperatorId::new(operator),
        key: key(u8::try_from(source).unwrap()),
        address: SmallText::new("time.example.com:5319").unwrap(),
    }
}

/// Servers 1, 2, 3 and so on, with these operators.
fn list(operators: &[u16]) -> Result<ServerList, ListFault> {
    ServerList::new(
        (1..)
            .zip(operators)
            .map(|(source, operator)| entry(source, *operator))
            .collect(),
    )
}

fn picked(list: &ServerList, random: u64, count: usize) -> Vec<u16> {
    list.pick(random, count)
        .iter()
        .map(|entry| entry.operator.get())
        .collect()
}

#[test]
fn operators_are_counted_and_not_servers() {
    assert_eq!(list(&[1, 1, 1, 2, 2]), Err(ListFault::TooFewOperators(2)));
    assert_eq!(list(&[]), Err(ListFault::TooFewOperators(0)));
    assert_eq!(list(&[1, 1, 1, 2, 3]).unwrap().operators(), 3);
}

#[test]
fn a_server_is_listed_once() {
    let twice = |change: fn(&mut ServerEntry)| {
        let mut fourth = entry(4, 4);
        change(&mut fourth);
        ServerList::new(vec![entry(1, 1), entry(2, 2), entry(3, 3), fourth])
    };
    assert!(twice(|_| {}).is_ok());
    assert_eq!(
        twice(|fourth| fourth.source = SourceId::new(1)),
        Err(ListFault::Twice(SourceId::new(1)))
    );
    // The same key under another number would give one server two voices.
    assert_eq!(
        twice(|fourth| fourth.key = key(1)),
        Err(ListFault::Twice(SourceId::new(4)))
    );
    assert_eq!(
        twice(|fourth| fourth.address = SmallText::empty()),
        Err(ListFault::NoAddress(SourceId::new(4)))
    );
}

#[test]
fn a_list_has_a_largest_length() {
    let operators: Vec<u16> = (1..=33).collect();
    assert!(list(&operators[..32]).is_ok());
    assert_eq!(list(&operators), Err(ListFault::TooLong(33)));
}

#[test]
fn the_picked_servers_are_of_different_operators() {
    let list = list(&[1, 1, 1, 1, 1, 1, 2, 3, 3, 4]).unwrap();
    for random in 0..200 {
        let mut three = picked(&list, random, 3);
        three.sort_unstable();
        three.dedup();
        assert_eq!(three.len(), 3, "{random}");

        // The fifth server is the first that can be of an operator that was taken already.
        let mut five = picked(&list, random, 5);
        five.truncate(4);
        five.sort_unstable();
        assert_eq!(five, [1, 2, 3, 4], "{random}");
    }
}

#[test]
fn the_random_number_decides_and_three_is_the_least() {
    let list = list(&[1, 2, 3, 4, 5, 6]).unwrap();
    assert_eq!(list.pick(5, 3), list.pick(5, 3));
    let all: Vec<Vec<u16>> = (0..100).map(|random| picked(&list, random, 3)).collect();
    // Every operator is asked at some time.
    assert!((1..=6).all(|operator| all.iter().any(|three| three.contains(&operator))));
    assert_eq!(picked(&list, 1, 0).len(), 3);
    assert_eq!(picked(&list, 1, 100).len(), 6);
}
