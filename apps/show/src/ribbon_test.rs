//! The ribbon's tabs: File is the location, the four bands hold what the old seven did, the Format
//! tab comes with a selection.

use std::{collections::HashMap, path::PathBuf};

use super::*;
use crate::{
    app::OpenDeck,
    args::Args,
    model::{Deck, SlideSize, Theme},
};

fn state() -> AppState {
    let _words = crate::l10n::in_english();
    let mut st = AppState::new(Args::default(), PathBuf::from("data"));
    st.open.push(OpenDeck::new(Deck::new("a", "Alpha", Theme::office(), SlideSize::Wide), HashMap::new(), true));
    st
}

fn labels(tab: &RibbonTab) -> Vec<String> {
    tab.groups.as_slice().iter().map(|g| g.label.as_str().to_string()).collect()
}

fn titles(tabs: &[RibbonTab]) -> Vec<String> {
    tabs.iter().map(|t| t.label.as_str().to_string()).collect()
}

#[test]
fn the_ribbon_has_file_home_insert_design_and_present() {
    let _words = crate::l10n::in_english();
    let st = state();
    let tabs = tabs(&RefAny::new(()), &st, &[], false, 1280.0);
    assert_eq!(titles(&tabs), vec!["FILE", "HOME", "INSERT", "DESIGN", "PRESENT"]);
}

#[test]
fn file_is_the_location_home_leads_its_groups_with_the_band_and_the_others_are_bands() {
    let _words = crate::l10n::in_english();
    let st = state();
    let tabs = tabs(&RefAny::new(()), &st, &[], false, 1280.0);
    assert!(tabs[0].location.is_some(), "File shows the location of the deck");
    assert!(tabs[0].groups.as_slice().is_empty());
    assert!(tabs[1].location.is_some() && !tabs[1].groups.as_slice().is_empty(), "Home: the band, then the groups");
    for tab in &tabs[2..] {
        assert!(tab.location.is_none() && !tab.groups.as_slice().is_empty(), "{}", tab.label.as_str());
    }
}

#[test]
fn file_is_the_selected_tab_while_its_pages_are_the_body_and_home_after_them() {
    assert_eq!(active_tab(true, 3, 5), 0, "the pages are shown: FILE, whatever tab was chosen last");
    assert_eq!(active_tab(false, 0, 5), START_TAB, "a FILE left selected is Home again");
    assert_eq!(active_tab(false, 3, 5), 3);
    assert_eq!(active_tab(false, 5, 5), START_TAB, "the Format tab went away: Home");
    assert_eq!(active_tab(false, 5, 6), 5, "the Format tab");
}

#[test]
fn on_a_phone_home_is_the_band_alone() {
    let _words = crate::l10n::in_english();
    let st = state();
    let tabs = tabs(&RefAny::new(()), &st, &[], true, 1280.0);
    assert!(tabs[1].location.is_some() && tabs[1].groups.as_slice().is_empty(), "Home: the band and nothing after it");
    assert!(tabs[0].location.is_some());
}

#[test]
fn every_tab_names_an_icon_for_the_pills_of_a_phone() {
    let _words = crate::l10n::in_english();
    let mut st = state();
    st.open[0].editor.select_indices(&[0]);
    for tab in tabs(&RefAny::new(()), &st, &[], false, 1280.0) {
        assert!(!tab.icon.as_str().is_empty(), "{}", tab.label.as_str());
    }
}

#[test]
fn home_holds_the_clipboard_the_slides_the_text_the_drawing_and_the_editing_in_that_order() {
    let _words = crate::l10n::in_english();
    let st = state();
    let tabs = tabs(&RefAny::new(()), &st, &[], false, 1280.0);
    assert_eq!(
        labels(&tabs[1]),
        vec!["Clipboard", "Slides", "Font", "Paragraph", "Drawing", "Editing"]
    );
}

#[test]
fn design_holds_the_look_of_the_deck_its_transitions_and_its_animations() {
    let _words = crate::l10n::in_english();
    let st = state();
    let tabs = tabs(&RefAny::new(()), &st, &[], false, 1280.0);
    let groups = labels(&tabs[3]);
    for want in ["Themes", "Variants", "Fonts", "Customize", "Transition to This Slide", "Timing", "Animation"] {
        assert!(groups.iter().any(|g| g == want), "{want} is not in {groups:?}");
    }
    let captions: Vec<&String> = groups.iter().collect();
    for (i, a) in captions.iter().enumerate() {
        assert!(!captions[i + 1..].contains(a), "two groups of one tab are called {a}");
    }
}

#[test]
fn present_holds_the_show_the_presenter_view_the_views_the_notes_and_the_zoom() {
    let _words = crate::l10n::in_english();
    let st = state();
    let tabs = tabs(&RefAny::new(()), &st, &[], false, 1280.0);
    assert_eq!(
        labels(&tabs[4]),
        vec![
            "Start Slide Show",
            "Set Up",
            "Monitors",
            "Presentation Views",
            "Show",
            "Zoom",
            "Window"
        ]
    );
}

#[test]
fn the_format_tab_comes_after_the_five_while_something_is_selected_and_goes_with_it() {
    let _words = crate::l10n::in_english();
    let mut st = state();
    assert_eq!(tabs(&RefAny::new(()), &st, &[], false, 1280.0).len(), 5);
    st.open[0].editor.select_indices(&[0]);
    let with = tabs(&RefAny::new(()), &st, &[], false, 1280.0);
    assert_eq!(with.len(), 6);
    assert_eq!(with[5].label.as_str(), "FORMAT");
    assert!(
        labels(&with[5]).iter().any(|g| g == "Size & Position"),
        "the fields of the old format pane are in the Format tab: {:?}",
        labels(&with[5])
    );
    st.open[0].editor.clear_selection();
    assert_eq!(tabs(&RefAny::new(()), &st, &[], false, 1280.0).len(), 5);
}

#[test]
fn with_no_deck_open_the_ribbon_is_still_built() {
    let _words = crate::l10n::in_english();
    let st = AppState::new(Args::default(), PathBuf::from("data"));
    let tabs = tabs(&RefAny::new(()), &st, &[], false, 1280.0);
    assert_eq!(tabs.len(), 5);
    assert_eq!(tabs[0].label.as_str(), "FILE");
}

#[test]
fn the_new_slide_button_of_the_ribbon_makes_the_same_slide_as_the_rails_plus_and_the_key() {
    assert_eq!(NEW_SLIDE_LAYOUT, LayoutKind::TitleAndContent);
}
