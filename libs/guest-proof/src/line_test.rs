use super::{Held, Line};
use azlin_seams::ChainSeq;

fn place(n: u64) -> ChainSeq {
    ChainSeq::new(n)
}

/// Made at 5, changed at 20, and the head at 30 says the same as the entry at 20.
fn shown_in_full() -> Line<char> {
    let mut line = Line::default();
    line.made(place(5), 'a');
    line.changed(place(20), 'b');
    line.row(place(30), 'b', None);
    line
}

#[test]
fn the_entries_say_what_held_at_each_place_up_to_the_head() {
    let line = shown_in_full();
    let held = |n| line.at(place(n), None);
    assert_eq!(held(4), Held::NotYet);
    assert_eq!(held(5), Held::Was(&'a'));
    assert_eq!(held(19), Held::Was(&'a'));
    assert_eq!(held(20), Held::Was(&'b'));
    assert_eq!(held(30), Held::Was(&'b'));
    assert_eq!(held(31), Held::NotKnown, "no head has shown that place");
}

#[test]
fn entries_without_a_row_leave_it_open() {
    let mut line = Line::default();
    line.made(place(5), 'a');
    assert_eq!(line.at(place(5), None), Held::NotKnown);
}

/// Bob was in a group from entry 5 to entry 20. The entry that took him out is signed, so nobody has to show that he
/// has no row there.
#[test]
fn an_entry_that_ended_it_needs_no_row() {
    let mut line = Line::default();
    line.made(place(5), 'a');
    line.ended(place(20), 'z');
    let held = |n| line.at(place(n), None);
    assert_eq!(held(4), Held::NotYet);
    assert_eq!(held(19), Held::Was(&'a'));
    assert_eq!(held(20), Held::Was(&'z'));
    assert_eq!(held(21), Held::NotKnown, "he may have come back");
    // The same entry comes once more, after a row has shown that he did come back.
    line.changed(place(25), 'a');
    line.row(place(30), 'a', None);
    line.ended(place(20), 'z');
    let held = |n| line.at(place(n), None);
    assert_eq!(held(20), Held::Was(&'z'));
    assert_eq!(held(26), Held::Was(&'a'));
}

/// Anna was in a group from entry 5 on and left the account at entry 40. Then she has no row in the group.
#[test]
fn until_somebody_left_the_account_the_entries_say_it() {
    let mut line = Line::default();
    line.made(place(5), 'a');
    let held = |n| line.at(place(n), Some(place(40)));
    assert_eq!(held(39), Held::Was(&'a'));
    assert_eq!(held(40), Held::NotKnown);
}

/// The server leaves out the entry that changed it. From the newest entry that it shows up to the head nobody
/// can say what held.
#[test]
fn an_entry_that_was_left_out_makes_the_places_behind_it_not_known() {
    let mut line = Line::default();
    line.made(place(5), 'a');
    line.changed(place(10), 'b');
    line.row(place(30), 'c', None);
    let held = |n| line.at(place(n), None);
    assert_eq!(held(7), Held::Was(&'a'));
    assert_eq!(held(10), Held::Was(&'b'));
    assert_eq!(held(11), Held::NotKnown);
    assert_eq!(held(29), Held::NotKnown);
    assert_eq!(held(30), Held::Was(&'c'));
}

#[test]
fn a_row_that_names_its_last_change_holds_from_there_on() {
    let mut line = Line::default();
    line.row(place(30), 'c', Some(place(12)));
    let held = |n| line.at(place(n), None);
    assert_eq!(held(11), Held::NotKnown);
    assert_eq!(held(12), Held::Was(&'c'));
    assert_eq!(held(30), Held::Was(&'c'));
}

#[test]
fn a_row_of_an_older_head_is_left_out() {
    let mut line = shown_in_full();
    line.row(place(25), 'x', None);
    assert_eq!(line, shown_in_full());
}

/// Anna was in the group from 5 on and was taken out of the account at 20.
#[test]
fn what_ends_with_the_person_held_until_then() {
    let mut line = Line::default();
    line.made(place(5), 'i');
    line.row(place(30), 'o', None);
    assert_eq!(line.at(place(19), Some(place(20))), Held::Was(&'i'));
    assert_eq!(line.at(place(19), None), Held::NotKnown);
    assert_eq!(line.at(place(20), Some(place(20))), Held::NotKnown);
}
