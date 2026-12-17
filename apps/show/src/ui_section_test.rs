//! The row over the slides where the title of a section is typed: there only while a pen asked for it, with the section's own title in it.

use std::{collections::HashMap, path::PathBuf};

use super::*;
use crate::{
    args::Args,
    model::{Deck, SlideSize, Theme},
};

fn state() -> AppState {
    let _words = crate::l10n::in_english();
    let mut st = AppState::new(Args::default(), PathBuf::from("data"));
    st.open.push(crate::app::OpenDeck::new(Deck::new("a", "Alpha", Theme::office(), SlideSize::Wide), HashMap::new(), true));
    st
}

fn has_id(dom: &Dom, id: &str) -> bool {
    dom.root.has_id(id) || dom.children.as_ref().iter().any(|c| has_id(c, id))
}

#[test]
fn the_row_is_there_only_while_a_pen_asked_for_it() {
    let _words = crate::l10n::in_english();
    let mut st = state();
    let app = RefAny::new(());
    assert!(rename_row(&app, &st, false).is_none());
    st.renaming_section = Some((st.editor().expect("a deck").deck.slides[0].id, "Introduction".to_string()));
    for phone in [false, true] {
        let row = rename_row(&app, &st, phone).expect("the row");
        assert!(has_id(&row, ids::SECTION_NAME.as_str()), "the line the title is typed in, phone {phone}");
    }
}

#[test]
fn a_section_takes_the_title_typed_as_one_undo_step_and_only_where_a_section_starts() {
    let _words = crate::l10n::in_english();
    let mut st = state();
    let ed = st.editor_mut().expect("a deck");
    assert!(!ed.rename_section(0, "Intro"), "no section starts at slide 1");
    ed.add_section("Introduction");
    assert!(ed.rename_section(0, "Welcome"));
    assert_eq!(ed.deck.slides[0].section.as_deref(), Some("Welcome"));
    assert!(!ed.rename_section(0, "Welcome"), "the same title leaves the section as it is");
    assert!(!ed.rename_section(99, "x"), "no such slide");
    ed.undo();
    assert_eq!(ed.deck.slides[0].section.as_deref(), Some("Introduction"), "one Undo gives the title back");
}

#[test]
fn a_title_typed_over_a_stretch_of_time_goes_to_the_section_it_was_typed_for_wherever_its_slide_stands_now() {
    let _words = crate::l10n::in_english();
    let mut st = state();
    let ed = st.editor_mut().expect("a deck");
    ed.add_section("Introduction");
    let start = ed.deck.slides[0].id;
    // a slide is added in front of the section's slide while the title is typed (a remote edit, an Undo): the slide moves to place 2
    ed.deck.add_slide(0, crate::model::LayoutKind::TitleAndContent);
    assert_eq!(ed.deck.slides[1].id, start, "premise: the section's slide is at place 2 now");
    assert!(ed.rename_section_of(start, "Welcome"));
    assert_eq!(ed.deck.slides[1].section.as_deref(), Some("Welcome"), "the section the title was typed for");
    assert_eq!(ed.deck.slides[0].section, None, "not the slide that stands at the old place");
    // the slide is gone: no section is renamed
    ed.deck.slides.remove(1);
    assert!(!ed.rename_section_of(start, "Gone"));
    assert!(ed.deck.slides.iter().all(|slide| slide.section.is_none()));
}
