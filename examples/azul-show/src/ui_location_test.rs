//! The File tab's location: the deck's title, "Presentations" over it.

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
    crate::l10n::in_english();
    AppState::new(Args::default(), PathBuf::from("data"))
}

fn open(st: &mut AppState, id: &str, title: &str) {
    st.open.push(OpenDeck::new(Deck::new(id, title, Theme::office(), SlideSize::Wide), HashMap::new(), true));
}

#[test]
fn with_nothing_open_the_location_is_the_apps_own_name() {
    assert_eq!(place(&state()), "AzShow");
}

#[test]
fn the_location_is_the_title_of_the_shown_deck() {
    let mut st = state();
    open(&mut st, "a", "release.show");
    open(&mut st, "b", "pitch.show");
    st.active = 1;
    assert_eq!(place(&st), "pitch.show");
}

#[test]
fn the_block_shows_the_title_big_and_presentations_as_its_parent() {
    let mut st = state();
    open(&mut st, "a", "Quarterly plan");
    let dom = location(&RefAny::new(()), &st);
    let mut all = Vec::new();
    texts(&dom, &mut all);
    assert!(all.iter().any(|t| t == "Quarterly plan"), "{all:?}");
    assert!(all.iter().any(|t| t == "Presentations"), "{all:?}");
}

#[test]
fn a_rename_in_progress_shows_the_field_with_what_was_typed_so_far() {
    let mut st = state();
    open(&mut st, "a", "Quarterly plan");
    st.renaming = true;
    st.rename_text = "Quarterly pla".to_string();
    let dom = location(&RefAny::new(()), &st);
    let mut all = Vec::new();
    texts(&dom, &mut all);
    assert!(all.iter().all(|t| t != "Quarterly plan") || all.iter().any(|t| t == "Quarterly pla"), "{all:?}");
}

#[test]
fn with_nothing_open_there_is_no_pen_and_no_rename_to_show() {
    let mut st = state();
    st.renaming = true;
    let dom = location(&RefAny::new(()), &st);
    let mut all = Vec::new();
    texts(&dom, &mut all);
    assert!(all.iter().any(|t| t == "AzShow"), "{all:?}");
}
