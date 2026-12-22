//! The sidebar's tools: their order, their tags, the two views of the switch, the going round of "next".

use super::*;

#[test]
fn the_tools_are_the_view_switch_the_notes_the_zoom_and_the_theme_colour_in_that_order() {
    assert_eq!(
        SHOW_QUICK,
        [Quick::ViewSwitch, Quick::Notes, Quick::ZoomOut, Quick::ZoomFit, Quick::ZoomIn, Quick::ThemeColour]
    );
}

#[test]
fn the_view_switch_goes_from_the_flow_to_the_slides_and_back() {
    assert_eq!(next_view(View::Flow), View::Slides);
    assert_eq!(next_view(View::Slides), View::Flow);
    assert_eq!(next_view(View::Sorter), View::Slides);
    assert_eq!(next_view(View::NotesPage), View::Slides);
}

#[test]
fn the_view_switch_draws_and_names_the_view_the_next_tap_goes_to() {
    assert_eq!(Quick::ViewSwitch.icon(View::Flow), View::Slides.icon());
    assert_eq!(Quick::ViewSwitch.icon(View::Slides), View::Flow.icon());
    assert_eq!(Quick::ViewSwitch.key(View::Flow), "azshow-view-slides");
    assert_eq!(Quick::ViewSwitch.key(View::Slides), "azshow-view-flow");
}

#[test]
fn the_other_tools_keep_their_glyph_and_name_in_every_view() {
    for view in View::ALL {
        assert_eq!(Quick::Notes.icon(view), "notes");
        assert_eq!(Quick::ZoomOut.icon(view), "zoom_out");
        assert_eq!(Quick::ZoomFit.icon(view), "fit_screen");
        assert_eq!(Quick::ZoomIn.icon(view), "zoom_in");
        assert_eq!(Quick::ThemeColour.key(view), "azshow-quick-next-theme");
    }
}

#[test]
fn every_button_has_its_own_tag_from_the_limit_on_and_the_tag_finds_it_again() {
    for (i, a) in SHOW_QUICK.iter().enumerate() {
        assert!(a.tag() >= TAG_LIMIT, "{a:?}");
        assert_eq!(Quick::of_tag(a.tag()), Some(*a));
        for b in &SHOW_QUICK[i + 1..] {
            assert_ne!(a.tag(), b.tag(), "{a:?} and {b:?} share a tag");
        }
    }
}

#[test]
fn a_tag_that_is_no_quick_button_names_none() {
    assert_eq!(Quick::of_tag(0), None, "the tags below the limit are the kit's tools of a text");
    assert_eq!(Quick::of_tag(TAG_LIMIT + SHOW_QUICK.len()), None);
    assert_eq!(Quick::of_tag(usize::MAX), None);
}

#[test]
fn every_button_names_an_icon_and_a_word_of_the_apps_resources() {
    for view in View::ALL {
        for quick in SHOW_QUICK {
            assert!(!quick.icon(view).is_empty(), "{quick:?}");
            assert!(quick.key(view).starts_with("azshow-"), "{quick:?}: {}", quick.key(view));
        }
    }
    let keys: Vec<&str> = SHOW_QUICK.iter().map(|q| q.key(View::Flow)).collect();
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
