//! The File tab's band: the deck's title and the search line; where the person is is said on demand.

use std::{collections::HashMap, path::PathBuf};

use azul::{callbacks::RefAny, dom::Dom};

use super::*;
use crate::{
    app::OpenDeck,
    args::Args,
    model::{Deck, SlideSize, Theme},
};

fn texts(dom: &Dom, out: &mut Vec<String>) {
    if let Some(t) = dom.root.node_type.get_text().into_option() {
        out.push(t.as_str().to_string());
    }
    for child in dom.children.as_ref() {
        texts(child, out);
    }
}

fn state() -> AppState {
    let _words = crate::l10n::in_english();
    AppState::new(Args::default(), PathBuf::from("data"))
}

fn open(st: &mut AppState, id: &str, title: &str) {
    st.open.push(OpenDeck::new(Deck::new(id, title, Theme::office(), SlideSize::Wide), HashMap::new(), true));
}

#[test]
fn with_nothing_open_the_location_is_the_apps_own_name() {
    let _words = crate::l10n::in_english();
    assert_eq!(place(&state()), "AzShow");
}

#[test]
fn the_location_is_the_title_of_the_shown_deck() {
    let _words = crate::l10n::in_english();
    let mut st = state();
    open(&mut st, "a", "release.show");
    open(&mut st, "b", "pitch.show");
    st.active = 1;
    assert_eq!(place(&st), "pitch.show");
}

#[test]
fn the_band_has_the_slide_counter_over_the_title_and_the_count_in_words_is_there_on_demand() {
    let _words = crate::l10n::in_english();
    let mut st = state();
    assert_eq!(slide_counter(&st), None, "no deck: line 1 is hidden");
    open(&mut st, "a", "Quarterly plan");
    assert_eq!(where_text(&st), "Slide 1 of 1", "what /slide count says");
    assert_eq!(slide_counter(&st), Some("1:1sl".to_string()));
    let dom = band(&RefAny::new(()), &st, true, 400.0);
    let mut all = Vec::new();
    texts(&dom, &mut all);
    assert!(all.iter().any(|t| t == "1:1sl"), "the counter stands over the title: {all:?}");
    assert!(!all.iter().any(|t| t == "Slide 1 of 1"), "the count in words is not on the band: {all:?}");
}

#[test]
fn the_slide_counter_reads_the_slide_shown_of_all_the_slides() {
    let _words = crate::l10n::in_english();
    assert_eq!(azul_appkit::edit_line_rules::counter(1, 12, "sl"), "1:12sl");
    let mut st = state();
    open(&mut st, "a", "Alpha");
    let first = st.open[0].editor.deck.slides[0].clone();
    while st.open[0].editor.deck.slides.len() < 12 {
        st.open[0].editor.deck.slides.push(first.clone());
    }
    st.open[0].editor.current = 2;
    assert_eq!(slide_counter(&st), Some("3:12sl".to_string()));
}

#[test]
fn with_nothing_open_the_band_says_there_is_no_presentation() {
    let _words = crate::l10n::in_english();
    let st = state();
    assert_eq!(where_text(&st), "NO PRESENTATION");
    assert_eq!(place(&st), "AzShow");
}

#[test]
fn a_deck_at_the_slide_cap_has_the_new_slide_button_of_the_band_idle_and_says_why() {
    let _words = crate::l10n::in_english();
    let mut st = state();
    assert_eq!(new_slide_reason(&st), None, "no deck: the button has nothing to add to");
    open(&mut st, "a", "Alpha");
    assert_eq!(new_slide_reason(&st), None, "a slide can be added");
    let first = st.open[0].editor.deck.slides[0].clone();
    while st.open[0].editor.deck.slides.len() < limits::MAX_SLIDES - 1 {
        st.open[0].editor.deck.slides.push(first.clone());
    }
    assert_eq!(new_slide_reason(&st), None, "one more still fits");
    st.open[0].editor.deck.slides.push(first);
    assert_eq!(new_slide_reason(&st), Some("azshow-new-slide-full"), "the cap is reached");
    assert_ne!(t("azshow-new-slide-full"), "azshow-new-slide-full", "the reason has its words");
}

#[test]
fn the_four_buttons_of_the_band_are_the_plus_the_text_a_new_slide_and_the_shapes() {
    let _words = crate::l10n::in_english();
    let mut st = state();
    open(&mut st, "a", "Alpha");
    let grid = quadrant(&st);
    let commands: Vec<Command> = grid.iter().map(|(_, _, cmd, _)| cmd.clone()).collect();
    assert_eq!(
        commands,
        vec![
            Command::Overflow(Overflow::Insert),
            Command::Overflow(Overflow::Text),
            Command::NewSlide(NEW_SLIDE_LAYOUT),
            Command::Overflow(Overflow::Shapes)
        ]
    );
    for (icon, key, _, _) in grid {
        assert!(!icon.is_empty());
        assert_ne!(t(key), key, "{key} has its words");
    }
}
