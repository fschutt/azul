//! What the sidebar lists: the open decks with their pies and icons, the slides, the rail's quick
//! access and the status slot; what a quick button runs.

use std::{collections::HashMap, path::PathBuf};

use azul::widgets::SidebarCollab;
use azul_appkit::docs;

use super::*;
use crate::{
    app::OpenDeck,
    args::Args,
    model::{Deck, LayoutKind, PlaceholderRole, SlideSize, Theme},
    quick::TAG_LIMIT,
};

fn state() -> AppState {
    crate::l10n::in_english();
    AppState::new(Args::default(), PathBuf::from("data"))
}

/// A deck whose slides carry the titles `titles`, its file holding what is on screen.
fn deck(id: &str, name: &str, titles: &[&str]) -> OpenDeck {
    let mut deck = Deck::new(id, name, Theme::office(), SlideSize::Wide);
    while deck.slides.len() < titles.len() {
        let at = deck.slides.len();
        deck.add_slide(at, LayoutKind::TitleOnly);
    }
    for (slide, title) in deck.slides.iter_mut().zip(titles) {
        if let Some(body) = slide
            .elements
            .iter_mut()
            .find(|e| e.placeholder == Some(PlaceholderRole::Title))
            .and_then(|e| e.body_mut())
        {
            body.set_text(title);
        }
    }
    OpenDeck::new(deck, HashMap::new(), true)
}

fn titles(sidebar: &Sidebar) -> Vec<String> {
    sidebar.sections.as_slice().iter().map(|s| s.title.as_str().to_string()).collect()
}

fn rows_of(sidebar: &Sidebar, section: usize) -> Vec<SidebarRow> {
    sidebar.sections.as_slice()[section].rows.as_slice().to_vec()
}

#[test]
fn with_nothing_open_the_sidebar_is_the_list_of_open_decks_and_its_new_row_alone() {
    let sidebar = build(&state(), &RefAny::new(()));
    assert_eq!(titles(&sidebar), vec!["Open documents"]);
    let rows = rows_of(&sidebar, 0);
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].label.as_str(), "New or open");
    assert_eq!(rows[0].tag, docs::NEW_TAG);
    assert!(sidebar.statuses.as_slice().is_empty(), "no deck: no save to show");
}

#[test]
fn every_open_deck_is_a_row_with_its_pie_and_its_collaboration_icon() {
    let mut st = state();
    st.open.push(deck("a", "release.show", &["Title"]));
    st.open.push(deck("b", "pitch.show", &["Title"]));
    st.open[1].collab = true;
    st.open[1].editor.dirty = true;
    st.active = 1;
    let rows = rows_of(&build(&st, &RefAny::new(())), 0);
    assert_eq!(rows.len(), 3, "two decks and the New row");
    assert_eq!(rows[0].label.as_str(), "release.show");
    assert_eq!(rows[1].label.as_str(), "pitch.show");
    assert_eq!(rows[0].tag, docs::doc_tag(0));
    assert_eq!(rows[1].tag, docs::doc_tag(1));
    assert!(!rows[0].selected && rows[1].selected, "the shown deck is the selected row");
    assert!(rows[0].has_pie() && rows[1].has_pie());
    assert_eq!(rows[0].pie_fraction, 1.0, "saved: a full pie");
    assert!(rows[1].pie_fraction < 1.0, "changed: a wedge");
    assert_eq!(rows[0].collab, SidebarCollab::Off);
    assert_eq!(rows[1].collab, SidebarCollab::On);
    assert!(rows[0].is_rail_button() && rows[1].is_rail_button(), "the rail keeps the decks' icons");
}

#[test]
fn the_slides_are_listed_under_the_decks_with_their_number_and_title_and_the_shown_one_selected() {
    let mut st = state();
    st.open.push(deck("a", "release.show", &["Title", "Agenda", "Release", "Questions"]));
    st.open[0].editor.go_to(2);
    let sidebar = build(&st, &RefAny::new(()));
    assert_eq!(titles(&sidebar), vec!["Open documents", "Slides"]);
    let rows = rows_of(&sidebar, 1);
    let labels: Vec<&str> = rows.iter().map(|r| r.label.as_str()).collect();
    assert_eq!(labels, vec!["1 Title", "2 Agenda", "3 Release", "4 Questions"]);
    assert_eq!(rows.iter().position(|r| r.selected), Some(2));
    assert_eq!(rows[0].tag, nav::slide_tag(0));
    assert_eq!(rows[3].tag, nav::slide_tag(3));
    assert!(rows.iter().all(|r| !r.is_rail_button()), "a slide row is no button of the rail");
}

#[test]
fn a_slide_without_a_title_is_called_untitled_and_a_hidden_one_says_so() {
    let mut st = state();
    st.open.push(deck("a", "d", &["First", ""]));
    st.open[0].editor.deck.slides[1].hidden = true;
    let rows = rows_of(&build(&st, &RefAny::new(())), 1);
    assert_eq!(rows[1].label.as_str(), "2 Untitled slide");
    assert_eq!(rows[1].badge.as_str(), "hidden");
    assert!(rows[0].badge.as_str().is_empty());
    assert_eq!(rows[0].tooltip.as_str(), "Slide 1: First");
    assert_eq!(rows[1].tooltip.as_str(), "Slide 2");
}

#[test]
fn a_deck_of_more_slides_than_the_cap_lists_the_cap_and_says_how_many_it_leaves_out() {
    let mut st = state();
    st.open.push(deck("a", "d", &["Only"]));
    for _ in 0..nav::MAX_SLIDE_ROWS + 20 {
        let at = st.open[0].editor.deck.slides.len();
        st.open[0].editor.deck.add_slide(at, LayoutKind::Blank);
    }
    let rows = rows_of(&build(&st, &RefAny::new(())), 1);
    assert_eq!(rows.len(), nav::MAX_SLIDE_ROWS + 1);
    let more = &rows[nav::MAX_SLIDE_ROWS];
    assert_eq!(more.label.as_str(), "21 more slides");
    assert_eq!(more.tag, 0, "a row nobody can choose");
}

#[test]
fn the_rails_quick_access_is_the_five_of_the_card_with_undo_nearest_the_thumb() {
    let mut st = state();
    st.open.push(deck("a", "d", &["Title"]));
    let quick = build(&st, &RefAny::new(())).quick_access.as_slice().to_vec();
    let labels: Vec<&str> = quick.iter().map(|q| q.label.as_str()).collect();
    assert_eq!(labels, vec!["New Slide", "Next layout", "Next theme colour", "Start the show", "Undo"]);
    assert_eq!(quick.last().map(|q| q.tag), Some(Quick::Undo.tag()));
    assert!(quick.iter().all(|q| q.tag < TAG_LIMIT));
    assert_eq!(TAG_LIMIT, azul_appkit::flow_rules::TAG_LIMIT, "the same limit the kit's quick buttons keep");
}

#[test]
fn undo_waits_for_an_edit_and_the_rest_are_ready_while_a_deck_is_open() {
    let mut st = state();
    st.open.push(deck("a", "d", &["Title"]));
    assert_eq!(quick_state(Quick::NewSlide, &st), SidebarQuickState::Plain);
    assert_eq!(quick_state(Quick::Layout, &st), SidebarQuickState::Plain);
    assert_eq!(quick_state(Quick::ThemeColour, &st), SidebarQuickState::Plain);
    assert_eq!(quick_state(Quick::Play, &st), SidebarQuickState::Plain);
    assert_eq!(quick_state(Quick::Undo, &st), SidebarQuickState::Disabled, "nothing to undo yet");
    st.open[0].editor.new_slide(LayoutKind::TitleOnly);
    assert_eq!(quick_state(Quick::Undo, &st), SidebarQuickState::Plain);
}

#[test]
fn with_no_deck_the_quick_access_is_disabled() {
    let st = state();
    let sidebar = build(&st, &RefAny::new(()));
    assert!(sidebar.quick_access.as_slice().iter().all(|q| q.state == SidebarQuickState::Disabled));
    for quick in SHOW_QUICK {
        assert_eq!(quick_state(quick, &st), SidebarQuickState::Disabled);
    }
}

#[test]
fn a_deck_at_the_slide_cap_cannot_take_a_new_slide_from_the_rail() {
    let mut st = state();
    st.open.push(deck("a", "d", &["Only"]));
    let first = st.open[0].editor.deck.slides[0].clone();
    while st.open[0].editor.deck.slides.len() < limits::MAX_SLIDES {
        st.open[0].editor.deck.slides.push(first.clone());
    }
    assert_eq!(quick_state(Quick::NewSlide, &st), SidebarQuickState::Disabled);
}

#[test]
fn the_theme_colour_button_carries_a_bar_of_the_decks_accent() {
    let mut st = state();
    st.open.push(deck("a", "d", &["Title"]));
    let quick = build(&st, &RefAny::new(())).quick_access.as_slice().to_vec();
    let accent = st.open[0].editor.deck.theme.colors.accent;
    let swatch = quick[2].swatch.into_option().expect("a bar on the theme colour button");
    assert_eq!((swatch.r, swatch.g, swatch.b), (accent.r, accent.g, accent.b));
    assert!(quick[0].swatch.is_none() && quick[4].swatch.is_none(), "no other button has one");
}

#[test]
fn every_quick_button_runs_the_command_of_the_ribbon() {
    assert_eq!(quick_command(Quick::NewSlide), Command::NewSlide(LayoutKind::TitleAndContent));
    assert_eq!(quick_command(Quick::Layout), Command::NextLayout);
    assert_eq!(quick_command(Quick::ThemeColour), Command::NextTheme);
    assert_eq!(quick_command(Quick::Play), Command::StartShow { from_current: false });
    assert_eq!(quick_command(Quick::Undo), Command::Undo);
}

#[test]
fn the_status_slot_holds_the_shown_decks_save_and_its_slide_count() {
    let mut st = state();
    st.open.push(deck("a", "d", &["One", "Two", "Three"]));
    let sidebar = build(&st, &RefAny::new(()));
    let statuses = sidebar.statuses.as_slice();
    assert_eq!(statuses.len(), 2);
    assert_eq!(statuses[0].text.as_str(), "Saved");
    assert_eq!(statuses[1].text.as_str(), "3", "three slides");
    st.open[0].saving = true;
    let again = build(&st, &RefAny::new(()));
    assert_eq!(again.statuses.as_slice()[0].text.as_str(), "Saving");
}

#[test]
fn the_sidebar_starts_where_the_state_says() {
    let mut st = state();
    st.open.push(deck("a", "d", &["Title"]));
    st.sidebar = SidebarState::Expanded;
    assert_eq!(build(&st, &RefAny::new(())).state, SidebarState::Expanded);
    st.sidebar = SidebarState::Rail;
    assert_eq!(build(&st, &RefAny::new(())).state, SidebarState::Rail);
}

#[test]
fn the_drawer_of_a_phone_closes_once_something_was_chosen_and_a_desktops_sidebar_stays() {
    let mut st = state();
    st.sidebar = SidebarState::Expanded;
    st.phone = false;
    after_choice(&mut st);
    assert_eq!(st.sidebar, SidebarState::Expanded);
    st.phone = true;
    after_choice(&mut st);
    assert_eq!(st.sidebar, SidebarState::Rail);
}
