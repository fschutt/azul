//! The rail's quick access: its order, its tags, the going round of "next".

use super::*;

#[test]
fn the_rail_has_the_theme_colour_and_the_groups_of_the_insert_tab_in_the_order_of_the_tab() {
    assert_eq!(SHOW_QUICK.len(), 1 + crate::insert::GROUPS.len());
    assert_eq!(SHOW_QUICK[0], Quick::ThemeColour);
    for (quick, group) in SHOW_QUICK[1..].iter().zip(crate::insert::GROUPS) {
        assert_eq!(*quick, Quick::Insert(group));
    }
    assert_eq!(SHOW_QUICK.last(), Some(&Quick::Insert(Group::Media)), "the last button is the nearest to the thumb");
}

#[test]
fn a_group_button_is_named_by_its_action_and_shows_the_groups_icon() {
    assert_eq!(Quick::Insert(Group::Tables).key(), "azshow-table");
    assert_eq!(Quick::Insert(Group::Illustrations).key(), "azshow-illustrations");
    assert_eq!(Quick::Insert(Group::Media).icon(), "movie");
}

#[test]
fn every_button_has_its_own_tag_below_the_limit_and_the_tag_finds_it_again() {
    for (i, a) in SHOW_QUICK.iter().enumerate() {
        assert!(a.tag() < TAG_LIMIT, "{a:?}");
        assert_eq!(Quick::of_tag(a.tag()), Some(*a));
        for b in &SHOW_QUICK[i + 1..] {
            assert_ne!(a.tag(), b.tag(), "{a:?} and {b:?} share a tag");
        }
    }
}

#[test]
fn a_tag_that_is_no_quick_button_names_none() {
    assert_eq!(Quick::of_tag(SHOW_QUICK.len()), None);
    assert_eq!(Quick::of_tag(TAG_LIMIT), None, "the tags of an app's own rows start there");
    assert_eq!(Quick::of_tag(usize::MAX), None);
}

#[test]
fn every_button_names_an_icon_and_a_word_of_the_apps_resources() {
    for quick in SHOW_QUICK {
        assert!(!quick.icon().is_empty(), "{quick:?}");
        assert!(quick.key().starts_with("azshow-"), "{quick:?}: {}", quick.key());
    }
    let keys: Vec<&str> = SHOW_QUICK.iter().map(|q| q.key()).collect();
    for (i, a) in keys.iter().enumerate() {
        assert!(!keys[i + 1..].contains(a), "two buttons say {a}");
    }
}

#[test]
fn next_goes_round_the_list() {
    assert_eq!(next_index(0, 7), 1);
    assert_eq!(next_index(5, 7), 6);
    assert_eq!(next_index(6, 7), 0, "after the last comes the first");
    assert_eq!(next_index(0, 1), 0, "a list of one stays on it");
}

#[test]
fn next_never_leaves_the_list_whatever_it_is_given() {
    assert_eq!(next_index(0, 0), 0, "a list of nothing");
    assert_eq!(next_index(9, 0), 0);
    assert_eq!(next_index(40, 7), 0, "an index past the end starts again");
    assert_eq!(next_index(usize::MAX, 3), 0, "the largest index does not wrap");
    assert_eq!(next_index(usize::MAX - 1, usize::MAX), 0);
}
