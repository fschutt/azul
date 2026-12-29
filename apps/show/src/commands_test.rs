//! What the commands do to the state that needs no window: which decks are open and where a new
//! one goes, the cap, the untouched deck that makes room, the names of exports.

use super::*;
use crate::{
    args::Args,
    model::{SlideSize, Theme},
};

fn state() -> AppState {
    AppState::new(Args::default(), std::path::PathBuf::from("data"))
}

fn deck(id: &str, title: &str) -> Deck {
    Deck::new(id, title, Theme::office(), SlideSize::Wide)
}

fn ids(st: &AppState) -> Vec<&str> {
    st.open.iter().map(|d| d.editor.deck.id.as_str()).collect()
}

#[test]
fn a_new_deck_opens_right_after_the_shown_one_and_takes_the_screen() {
    let mut st = state();
    assert!(open_deck(&mut st, deck("a", "Alpha"), HashMap::new(), true));
    assert!(open_deck(&mut st, deck("b", "Beta"), HashMap::new(), true));
    st.show_deck(0);
    st.screen = Screen::Backstage;
    st.sheet_deck = Some(1);
    assert!(open_deck(&mut st, deck("c", "Gamma"), HashMap::new(), true));
    assert_eq!(ids(&st), vec!["a", "c", "b"]);
    assert_eq!(st.active, 1);
    assert_eq!(st.screen, Screen::Editor);
    assert!(st.sheet_deck.is_none());
}

#[test]
fn a_powerpoint_file_opens_on_its_slides_and_any_other_deck_in_the_flow_unless_the_command_line_names_a_view() {
    let mut st = state();
    assert!(open_deck_from(&mut st, deck("a", "Alpha"), HashMap::new(), true, Origin::PowerPoint));
    assert_eq!(st.view, View::Slides);
    assert!(open_deck(&mut st, deck("b", "Beta"), HashMap::new(), true));
    assert_eq!(st.view, View::Flow);
    st.show_deck(0);
    assert_eq!(st.view, View::Slides, "each deck keeps its own");
    st.args.screen = StartScreen::Slides;
    assert!(open_deck(&mut st, deck("c", "Gamma"), HashMap::new(), true));
    assert_eq!(st.view, View::Slides);
}

#[test]
fn a_deck_that_is_open_already_is_shown_again_not_opened_twice() {
    let mut st = state();
    assert!(open_deck(&mut st, deck("a", "Alpha"), HashMap::new(), true));
    assert!(open_deck(&mut st, deck("b", "Beta"), HashMap::new(), true));
    st.open[1].editor.dirty = true;
    assert!(open_deck(&mut st, deck("a", "Alpha, read again"), HashMap::new(), true));
    assert_eq!(st.open.len(), 2);
    assert_eq!(st.active, 0);
    assert_eq!(st.open[0].editor.deck.title, "Alpha", "what is open is kept, not replaced by a read of the file");
    assert!(st.open[1].editor.dirty, "the other deck's changes are untouched");
}

#[test]
fn the_untouched_blank_deck_of_a_new_window_makes_room_for_the_deck_that_replaces_it() {
    let mut st = state();
    assert!(open_deck(&mut st, deck("blank", "Presentation"), HashMap::new(), false));
    st.view = View::Sorter;
    assert!(open_deck(&mut st, deck("a", "Alpha"), HashMap::new(), true));
    assert_eq!(ids(&st), vec!["a"], "no empty deck is left behind");
    assert_eq!(st.view, View::Flow, "the new deck starts in the flow");
}

#[test]
fn a_blank_deck_somebody_changed_or_wrote_stays_open() {
    let mut st = state();
    assert!(open_deck(&mut st, deck("typed", "Presentation"), HashMap::new(), false));
    st.open[0].editor.dirty = true;
    assert!(open_deck(&mut st, deck("a", "Alpha"), HashMap::new(), true));
    assert_eq!(st.open.len(), 2);

    let mut st = state();
    assert!(open_deck(&mut st, deck("written", "Presentation"), HashMap::new(), true));
    assert!(open_deck(&mut st, deck("a", "Alpha"), HashMap::new(), true));
    assert_eq!(st.open.len(), 2);
}

#[test]
fn a_deck_whose_first_write_is_on_its_way_stays_open_when_another_opens() {
    // leaving a deck with changes writes it: it is clean from there and has no file yet
    let mut st = state();
    assert!(open_deck(&mut st, deck("a", "Presentation"), HashMap::new(), false));
    st.open[0].saving = true;
    assert!(open_deck(&mut st, deck("b", "Beta"), HashMap::new(), true));
    assert_eq!(ids(&st), vec!["a", "b"]);
}

#[test]
fn one_deck_more_than_the_most_is_refused_with_a_notice_and_nothing_opens() {
    let _words = crate::l10n::in_english();
    let mut st = state();
    for i in 0..limits::MAX_OPEN_DECKS {
        assert!(open_deck(&mut st, deck(&format!("d{i}"), "Deck"), HashMap::new(), true));
    }
    assert_eq!(st.open.len(), limits::MAX_OPEN_DECKS);
    let shown = st.active;
    assert!(!open_deck(&mut st, deck("extra", "One too many"), HashMap::new(), true));
    assert_eq!(st.open.len(), limits::MAX_OPEN_DECKS);
    assert_eq!(st.active, shown, "the shown deck stays shown");
    assert!(st.message.contains(&limits::MAX_OPEN_DECKS.to_string()), "{}", st.message);
}

#[test]
fn the_slide_of_the_command_line_is_for_the_first_deck_only() {
    let mut st = state();
    st.args.slide = Some(2);
    let mut first = deck("a", "Alpha");
    first.add_slide(1, LayoutKind::TitleOnly);
    assert!(open_deck(&mut st, first, HashMap::new(), true));
    assert_eq!(st.editor().map(|e| e.current), Some(1), "--slide 2 is the second slide");
    assert!(open_deck(&mut st, deck("b", "Beta"), HashMap::new(), true));
    assert_eq!(st.editor().map(|e| e.current), Some(0), "the next deck starts on its first slide");
}

#[test]
fn opening_a_deck_marks_whether_its_file_exists() {
    let mut st = state();
    assert!(open_deck(&mut st, deck("a", "Alpha"), HashMap::new(), true));
    assert!(open_deck(&mut st, deck("b", "Beta"), HashMap::new(), false));
    assert!(st.open[0].written);
    assert!(!st.open[1].written, "a new deck has no file until it is written");
    assert_eq!(st.open[1].sync(), azul_appkit::docs::DocSync::Saved, "untouched: nothing to lose");
}

#[test]
fn an_export_is_named_after_the_deck_with_what_a_file_system_refuses_replaced() {
    assert_eq!(export_name("Quarterly plan", "show"), "Quarterly plan.show");
    assert_eq!(export_name("Q1/Q2: plan", "pdf"), "Q1_Q2_ plan.pdf");
    assert_eq!(export_name("", "pdf"), "presentation.pdf");
}

#[test]
fn a_new_slide_from_the_rails_plus_is_the_ribbons_new_slide() {
    assert_eq!(
        Command::NewSlide(crate::app::NEW_SLIDE_LAYOUT),
        Command::NewSlide(LayoutKind::TitleAndContent)
    );
}

#[test]
fn the_command_collaboration_switches_it_for_the_shown_deck_and_says_what_this_version_cannot() {
    let _words = crate::l10n::in_english();
    let mut st = state();
    assert!(open_deck(&mut st, deck("a", "Alpha"), HashMap::new(), true));
    assert!(open_deck(&mut st, deck("b", "Beta"), HashMap::new(), true));
    st.show_deck(1);
    assert_eq!(toggle_collab(&mut st), Update::RefreshDom);
    assert!(!st.open[0].collab && st.open[1].collab, "only the shown deck");
    assert_eq!(st.message, "This version cannot edit a document together yet.", "the status says why nothing is connected");
    assert_eq!(toggle_collab(&mut st), Update::RefreshDom);
    assert!(!st.open[1].collab, "the same command switches it off again");
    assert!(st.message.is_empty());
}

#[test]
fn the_command_collaboration_with_no_deck_open_does_nothing() {
    let mut st = state();
    st.open.clear();
    assert_eq!(toggle_collab(&mut st), Update::DoNothing);
}

