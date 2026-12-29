use super::*;

static SHARES: Shares = Shares { root: 4, account: 2, accounts: 5 };

fn list(things: &[(u32, &str)]) -> Found<Vec<String>> {
    let mut out = Shared::new(SHARES);
    for (number, name) in things {
        out.put(Whose::of(*number), (*name).to_string(), || Some(()));
    }
    out.end().map(|seen| seen.into_keys().collect())
}

fn names(names: &[&str]) -> Vec<String> {
    names.iter().map(|name| (*name).to_string()).collect()
}

fn account(number: u32) -> Whose {
    Whose::Account { number }
}

#[test]
fn an_account_with_one_thing_too_many_takes_no_place_from_root() {
    assert_eq!(list(&[(1_001, "a"), (1_001, "b"), (0, "z")]), Found::Whole(names(&["a", "b", "z"])));
    let left = Left::from([(account(1_001), 1)]);
    assert_eq!(list(&[(1_001, "a"), (1_001, "b"), (1_001, "c"), (0, "z")]), Found::Part { seen: names(&["a", "b", "z"]), left });
}

#[test]
fn the_same_things_stay_in_whatever_order_they_come() {
    let first = list(&[(7, "a"), (7, "b"), (7, "c"), (7, "d")]);
    assert_eq!(first, Found::Part { seen: names(&["a", "b"]), left: Left::from([(account(7), 2)]) });
    assert_eq!(list(&[(7, "d"), (7, "b"), (7, "c"), (7, "a")]), first);
    assert_eq!(list(&[(7, "a"), (7, "a"), (7, "a")]), Found::Whole(names(&["a"])), "the same thing again takes no second place");
}

#[test]
fn when_all_accounts_together_have_too_many_the_first_ones_keep_their_places() {
    let things = [(1_002, "g"), (1_002, "h"), (33, "c"), (33, "d"), (1_001, "e"), (1_001, "f"), (0, "a")];
    assert_eq!(list(&things), Found::Part { seen: names(&["a", "c", "d", "e", "f", "g"]), left: Left::from([(account(1_002), 1)]) });
}

#[test]
fn the_high_numbers_have_one_share_together() {
    let things = [(100_000, "a"), (100_001, "b"), (165_535, "c")];
    assert_eq!(list(&things), Found::Part { seen: names(&["a", "b"]), left: Left::from([(Whose::HighNumbers, 1)]) });
}

#[test]
fn what_is_left_out_is_not_read() {
    let mut read = 0;
    let mut out = Shared::new(SHARES);
    for name in ["a", "b", "c", "d"] {
        out.put(Whose::of(7), name, || {
            read += 1;
            Some(())
        });
    }
    out.put(Whose::of(8), "gone", || None);
    assert_eq!(out.end().both(), (BTreeMap::from([("a", ()), ("b", ())]), Left::from([(account(7), 2)])));
    assert_eq!(read, 2);
}

#[test]
fn a_thing_of_an_unknown_account_makes_the_whole_list_unsure() {
    let left = Left::from([(account(7), 1)]);
    assert_eq!([7, 8].map(|number| is_left_out(&left, account(number))), [true, false]);
    assert!(is_left_out(&Left::from([(Whose::NotKnown, 1)]), Whose::Root));
}
