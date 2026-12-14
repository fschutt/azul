//! The menu of the slides the rail has selected: what it holds, in which order, and when an entry is greyed.

use super::*;
use crate::{
    limits::MAX_SLIDES,
    model::{sample_deck, LayoutKind, Theme},
};

fn editor() -> Editor {
    Editor::new(sample_deck("t", Theme::office()))
}

fn entry<'a>(entries: &'a [SlideMenuEntry], label: &str) -> &'a SlideMenuEntry {
    entries.iter().find(|e| e.label == label).unwrap_or_else(|| panic!("no entry {label}"))
}

#[test]
fn the_menu_holds_the_commands_that_act_on_slides_in_powerpoints_order() {
    let ed = editor();
    let entries = slide_menu_entries(&ed, false);
    let held: Vec<(&str, &Command)> = entries.iter().map(|e| (e.label, &e.command)).collect();
    assert_eq!(
        held,
        vec![
            ("azshow-new-slide", &Command::NewSlide(NEW_SLIDE_LAYOUT)),
            ("azshow-slide-duplicate", &Command::DuplicateSlides),
            ("azshow-slide-delete", &Command::DeleteSlides),
            ("azshow-slide-add-section", &Command::AddSection),
            ("azshow-slide-reset", &Command::ResetSlide),
            ("azshow-hide-slide", &Command::ToggleHidden),
        ]
    );
    let rules: Vec<&str> = entries.iter().filter(|e| e.rule).map(|e| e.label).collect();
    assert_eq!(rules, vec!["azshow-slide-add-section"], "one line: the slides' own commands, then the section and the slide's state");
    assert!(entries.iter().all(|e| !e.greyed), "a deck that is open and has room: every entry runs");
}

#[test]
fn a_deck_that_is_still_opening_can_be_read_and_not_changed() {
    let ed = editor();
    assert!(slide_menu_entries(&ed, true).iter().all(|e| e.greyed));
}

#[test]
fn a_deck_with_the_most_slides_it_can_hold_gets_no_other_one() {
    let mut ed = editor();
    while ed.deck.slides.len() < MAX_SLIDES {
        ed.deck.add_slide(ed.deck.slides.len(), LayoutKind::Blank);
    }
    let entries = slide_menu_entries(&ed, false);
    assert!(entry(&entries, "azshow-new-slide").greyed);
    assert!(entry(&entries, "azshow-slide-duplicate").greyed);
    assert!(!entry(&entries, "azshow-slide-delete").greyed, "a slide can still go");
    assert!(!entry(&entries, "azshow-hide-slide").greyed);
}

#[test]
fn a_copy_of_every_selected_slide_must_fit_the_limit() {
    let mut ed = editor();
    while ed.deck.slides.len() < MAX_SLIDES - 1 {
        ed.deck.add_slide(ed.deck.slides.len(), LayoutKind::Blank);
    }
    ed.rail_select(0, false, false);
    assert!(!entry(&slide_menu_entries(&ed, false), "azshow-slide-duplicate").greyed, "one copy fits");
    ed.rail_select(1, true, false);
    assert!(entry(&slide_menu_entries(&ed, false), "azshow-slide-duplicate").greyed, "two copies do not");
    assert!(!entry(&slide_menu_entries(&ed, false), "azshow-new-slide").greyed, "one new slide does");
}

#[test]
fn the_last_slide_of_a_deck_cannot_be_deleted() {
    let mut ed = editor();
    while ed.deck.slides.len() > 1 {
        ed.rail_select(0, false, false);
        ed.delete_slides();
    }
    assert_eq!(ed.deck.slides.len(), 1);
    assert!(entry(&slide_menu_entries(&ed, false), "azshow-slide-delete").greyed);
}

#[test]
fn the_hide_entry_is_a_switch_that_shows_whether_the_slide_is_hidden() {
    let mut ed = editor();
    assert_eq!(entry(&slide_menu_entries(&ed, false), "azshow-hide-slide").checked, Some(false));
    ed.toggle_hidden();
    assert_eq!(entry(&slide_menu_entries(&ed, false), "azshow-hide-slide").checked, Some(true));
    assert!(
        slide_menu_entries(&ed, false).iter().filter(|e| e.checked.is_some()).count() == 1,
        "no other entry is a switch"
    );
}
