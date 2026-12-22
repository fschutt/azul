//! What stands beside the slide in each view and form of the window.

use std::{collections::HashMap, path::PathBuf};

use super::*;
use crate::{
    args::Args,
    model::{Deck, SlideSize, Theme},
    pane::Room,
};

/// One open deck on its slides.
fn state() -> AppState {
    let _words = crate::l10n::in_english();
    let mut st = AppState::new(Args::default(), PathBuf::from("data"));
    st.open.push(OpenDeck::new(Deck::new("a", "Alpha", Theme::office(), SlideSize::Wide), HashMap::new(), true));
    st.view = View::Slides;
    st
}

fn has_id(dom: &Dom, id: &str) -> bool {
    dom.root.has_id(id) || dom.children.as_ref().iter().any(|c| has_id(c, id))
}

const ROOM: Room = Room { width: 800.0, height: 500.0 };

#[test]
fn a_desktops_slide_has_the_column_of_thumbnails_beside_it_while_they_show() {
    let _words = crate::l10n::in_english();
    let mut st = state();
    assert_eq!(beside(&st, 1000.0, false), pane::THUMBS_WIDTH);
    st.thumbs = false;
    assert_eq!(beside(&st, 1000.0, false), 0.0);
}

#[test]
fn the_notes_pane_takes_its_width_from_the_slide_on_a_desktop_only() {
    let _words = crate::l10n::in_english();
    let mut st = state();
    st.thumbs = false;
    st.notes_open = true;
    assert_eq!(beside(&st, 1000.0, false), pane::PANE_WIDTH_DEFAULT);
    st.notes_size = 450.0;
    assert_eq!(beside(&st, 1000.0, false), 450.0);
    assert_eq!(beside(&st, 1000.0, true), 0.0, "a phone's pane is the bottom pane: the slide keeps its width");
}

#[test]
fn the_flow_and_the_sorter_take_the_whole_view() {
    let _words = crate::l10n::in_english();
    let mut st = state();
    st.view = View::Flow;
    assert_eq!(beside(&st, 1000.0, false), 0.0);
    st.view = View::Sorter;
    assert_eq!(beside(&st, 1000.0, false), 0.0);
}

#[test]
fn on_the_notes_page_the_notes_toggle_takes_no_width() {
    let _words = crate::l10n::in_english();
    let mut st = state();
    st.thumbs = false;
    st.notes_open = true;
    st.view = View::NotesPage;
    assert_eq!(beside(&st, 1000.0, false), 0.0);
}

#[test]
fn the_slides_view_is_the_thumbnails_beside_the_slide_on_a_desktop() {
    let _words = crate::l10n::in_english();
    let st = state();
    let d = st.deck().expect("a deck");
    let dom = main_view(&RefAny::new(()), &st, d, 0.4, ROOM, false);
    assert_eq!(dom.children.as_ref().len(), 2, "the column and the canvas");
    assert!(has_id(&dom, ids::THUMBS.as_str()));
    assert!(has_id(&dom, crate::ids::CANVAS.as_str()));
}

#[test]
fn a_phone_shows_the_slide_and_under_it_its_thumbnails_unless_they_were_switched_off() {
    let _words = crate::l10n::in_english();
    let mut st = state();
    assert!(st.thumbs, "they are on at the start");
    let d = st.deck().expect("a deck");
    let with = main_view(&RefAny::new(()), &st, d, 0.2, ROOM, true);
    assert_eq!(with.children.as_ref().len(), 2, "the slide, then its thumbnails");
    assert!(has_id(&with.children.as_ref()[0], crate::ids::CANVAS.as_str()), "the slide stands first");
    assert!(has_id(&with.children.as_ref()[1], ids::THUMBS.as_str()), "the thumbnails stand under it");
    st.thumbs = false;
    let d = st.deck().expect("a deck");
    let alone = main_view(&RefAny::new(()), &st, d, 0.2, ROOM, true);
    assert_eq!(alone.children.as_ref().len(), 1);
    assert!(!has_id(&alone, ids::THUMBS.as_str()));
}

#[test]
fn every_view_is_built_for_both_forms() {
    let _words = crate::l10n::in_english();
    let mut st = state();
    for view in View::ALL {
        st.view = view;
        flow_ui::prepare(&mut st);
        for phone in [false, true] {
            let d = st.deck().expect("a deck");
            let dom = main_view(&RefAny::new(()), &st, d, 0.3, ROOM, phone);
            assert!(!dom.children.as_ref().is_empty(), "{view:?} on a phone: {phone}");
        }
    }
}

#[test]
fn the_notes_page_is_the_only_place_of_the_notes_field_in_its_view() {
    let _words = crate::l10n::in_english();
    let mut st = state();
    st.view = View::NotesPage;
    let d = st.deck().expect("a deck");
    let dom = main_view(&RefAny::new(()), &st, d, 0.3, ROOM, false);
    assert!(has_id(&dom, ids::NOTES.as_str()), "the page of the shown slide has its notes field");
}

#[test]
fn the_flow_is_the_scroll_box_with_the_one_document_in_it() {
    let _words = crate::l10n::in_english();
    let mut st = state();
    st.view = View::Flow;
    flow_ui::prepare(&mut st);
    for phone in [false, true] {
        let d = st.deck().expect("a deck");
        let dom = main_view(&RefAny::new(()), &st, d, 0.3, ROOM, phone);
        assert!(has_id(&dom, ids::FLOW.as_str()), "the scroll box, phone {phone}");
        assert!(has_id(&dom, crate::flow_view::HOST_ID), "the document, phone {phone}");
        assert!(!has_id(&dom, ids::CANVAS.as_str()), "no slide beside it");
    }
}

#[test]
fn the_organizing_view_is_one_endless_column_of_slides_with_a_plus_at_its_end() {
    let _words = crate::l10n::in_english();
    let mut st = state();
    st.view = View::Sorter;
    for phone in [false, true] {
        let d = st.deck().expect("a deck");
        let dom = main_view(&RefAny::new(()), &st, d, 0.3, ROOM, phone);
        assert!(has_id(&dom, ids::SORTER.as_str()), "the column, phone {phone}");
        assert!(has_id(&dom, ids::SORTER_ADD.as_str()), "the plus that adds a slide, phone {phone}");
        assert!(dom.root.has_id(ids::SORTER.as_str()), "the column is the view itself");
    }
}

#[test]
fn a_slide_of_the_organizing_view_is_as_wide_as_the_room_lets_it_be_between_two_limits() {
    assert_eq!(views::sorter_slide_width(2000.0), views::SORTER_MAX_SLIDE_PX);
    assert_eq!(views::sorter_slide_width(100.0), views::SORTER_MIN_SLIDE_PX);
    let mid = views::sorter_slide_width(400.0);
    assert!(mid > views::SORTER_MIN_SLIDE_PX && mid < views::SORTER_MAX_SLIDE_PX, "{mid}");
}
