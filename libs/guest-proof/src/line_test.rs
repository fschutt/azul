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
fn entries_without_a_row_say_nothing() {
    let mut line = Line::default();
    line.made(place(5), 'a');
    assert_eq!(line.at(place(5), None), Held::NotKnown);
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
fn a_row_of_an_older_head_changes_nothing() {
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
