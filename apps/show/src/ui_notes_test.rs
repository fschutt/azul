//! The pane on demand: closed by default, the notes of the shown slide in it, a Find in it.

use std::{collections::HashMap, path::PathBuf};

use azul::dom::{Dom, IdOrClass};
use azul::widgets::PreviewDock;

use super::*;
use crate::{
    app::{OpenDeck, View},
    args::Args,
    model::{Deck, SlideSize, Theme},
};

fn has_id(dom: &Dom, id: &str) -> bool {
    dom.root.has_id(id) || dom.children.as_ref().iter().any(|c| has_id(c, id))
}

fn state() -> AppState {
    let _words = crate::l10n::in_english();
    let mut st = AppState::new(Args::default(), PathBuf::from("data"));
    st.open.push(OpenDeck::new(Deck::new("a", "Alpha", Theme::office(), SlideSize::Wide), HashMap::new(), true));
    st
}

#[test]
fn the_pane_is_closed_by_default_so_the_frame_gets_none_and_the_slide_has_all_the_room() {
    let _words = crate::l10n::in_english();
    let st = state();
    assert!(pane(&RefAny::new(()), &st).is_none());
}

#[test]
fn asked_for_the_pane_comes_with_the_notes_of_the_shown_slide() {
    let _words = crate::l10n::in_english();
    let mut st = state();
    st.notes_open = true;
    st.open[0].editor.set_notes("Say hello");
    let preview = pane(&RefAny::new(()), &st).expect("the pane");
    assert!(preview.open, "it is open: the app decides, the widget never closes itself");
    assert_eq!(preview.title.as_str(), "", "the card of the notes carries no title: the field says what it is for");
    assert_eq!(preview.accessibility_name.as_str(), "Speaker notes", "and a screen reader hears what the card holds");
    assert!(has_id(&preview.pane, ids::NOTES.as_str()), "the notes field");
    assert!(preview.header_end.is_some(), "the close button stands at the end of the header");
    assert_eq!(preview.dom_id.as_str(), ids::PANE.as_str());
}

#[test]
fn the_close_button_stands_at_the_end_of_the_header_with_the_id_scripts_find_it_by() {
    let _words = crate::l10n::in_english();
    let mut st = state();
    st.notes_open = true;
    let preview = pane(&RefAny::new(()), &st).expect("the pane");
    let close = preview.header_end.into_option().expect("a close button");
    assert!(has_id(&close, ids::PANE_CLOSE.as_str()));
}

#[test]
fn the_pane_keeps_the_size_the_person_dragged_it_to_and_docks_by_the_form_of_the_window() {
    let _words = crate::l10n::in_english();
    let mut st = state();
    st.notes_open = true;
    st.notes_size = 410.0;
    let preview = pane(&RefAny::new(()), &st).expect("the pane");
    assert_eq!(preview.size, 410.0);
    assert_eq!(preview.dock, PreviewDock::Auto, "the frame's form chooses: right on a desktop, bottom on a phone");
}

#[test]
fn on_the_notes_page_the_notes_toggle_opens_no_pane() {
    let _words = crate::l10n::in_english();
    let mut st = state();
    st.notes_open = true;
    st.view = View::NotesPage;
    assert!(pane(&RefAny::new(()), &st).is_none(), "the page holds the notes itself");
}

#[test]
fn a_find_opens_the_pane_without_the_notes() {
    let _words = crate::l10n::in_english();
    let mut st = state();
    st.find = Some(crate::find::FindState::default());
    let preview = pane(&RefAny::new(()), &st).expect("the pane");
    assert_eq!(preview.title.as_str(), "Find and replace");
    assert!(!has_id(&preview.pane, ids::NOTES.as_str()), "the notes were not asked for");
}

#[test]
fn both_in_one_pane_the_find_over_the_notes() {
    let _words = crate::l10n::in_english();
    let mut st = state();
    st.notes_open = true;
    st.find = Some(crate::find::FindState::default());
    let preview = pane(&RefAny::new(()), &st).expect("the pane");
    assert_eq!(preview.title.as_str(), "Find and replace", "a Find in the card gives it the Find's title");
    assert!(has_id(&preview.pane, ids::NOTES.as_str()));
}

#[test]
fn with_no_deck_there_is_no_pane() {
    let _words = crate::l10n::in_english();
    let mut st = AppState::new(Args::default(), PathBuf::from("data"));
    st.notes_open = true;
    assert!(pane(&RefAny::new(()), &st).is_none());
}

#[test]
fn the_pane_says_what_it_holds() {
    assert_eq!(title_key(false), None, "the notes alone have no title");
    assert_eq!(title_key(true), Some("azshow-pane-find"));
}

#[test]
fn the_notes_field_is_calmet_ui_italic_with_no_box_and_its_hint_says_what_it_is_for() {
    let _words = crate::l10n::in_english();
    for css in [views::notes_box_css(), views::notes_line_css()] {
        assert!(css.contains("Calmet UI"), "the family: {css}");
        assert!(css.contains("font-style: italic"), "the face: {css}");
    }
    assert!(views::notes_box_css().contains("border: none") && views::notes_box_css().contains("background: transparent"));
    assert_eq!(azul_appkit::l10n::t("azshow-notes-prompt"), "Speaker notes");
    let style = azul_appkit::edit_line::bare_style_with_hint(&views::notes_line_css(), views::NOTES_HINT_CSS);
    let plain = azul_appkit::edit_line::bare_style(&views::notes_line_css());
    assert!(style.as_slice().len() > plain.as_slice().len(), "the hint has its own ink on top of the text's");
}

#[test]
fn the_close_button_is_the_icon_alone_without_a_border() {
    let _words = crate::l10n::in_english();
    let mut st = state();
    st.notes_open = true;
    let preview = pane(&RefAny::new(()), &st).expect("the pane");
    let close = preview.header_end.into_option().expect("a close button");
    assert!(has_class_part(&close, "btn-link"), "a link button is drawn with no border");
}

fn has_class_part(dom: &Dom, part: &str) -> bool {
    dom.root.get_ids_and_classes().as_ref().iter().any(|c| match c {
        IdOrClass::Class(name) => name.as_str().contains(part),
        IdOrClass::Id(_) => false,
    })
        || dom.children.as_ref().iter().any(|c| has_class_part(c, part))
}
