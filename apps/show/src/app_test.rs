//! The app's state: the open decks and which one is shown, what each row of the sidebar says of
//! its deck, the view each deck keeps, closing and discarding, the notes pane, the tabs.

use azul_appkit::docs::DocSync;

use super::*;
use crate::model::{Deck, Theme};

fn state() -> AppState {
    AppState::new(Args::default(), PathBuf::from("data"))
}

/// An open deck whose file holds what is on screen.
fn saved(id: &str, title: &str) -> OpenDeck {
    OpenDeck::new(Deck::new(id, title, Theme::office(), SlideSize::Wide), HashMap::new(), true)
}

/// An open deck with changes no file has.
fn changed(id: &str, title: &str) -> OpenDeck {
    let mut d = saved(id, title);
    d.editor.dirty = true;
    d
}

fn ids(st: &AppState) -> Vec<&str> {
    st.open.iter().map(|d| d.editor.deck.id.as_str()).collect()
}

#[test]
fn nothing_is_open_in_a_fresh_state() {
    let st = state();
    assert!(st.deck().is_none() && st.editor().is_none());
    assert!(!st.any_dirty() && !st.is_saving());
    assert!(st.doc_rows().is_empty());
    assert_eq!(st.sync_of(0), DocSync::Saved, "no deck: nothing to say");
    assert!(st.can_open_more());
    assert!(!st.pane_shown(), "the notes pane is closed by default");
    assert!(st.thumbs, "the thumbnails show at the start: beside the slide on a desktop, under it on a phone");
    assert_eq!(st.ribbon_tab, START_TAB);
}

#[test]
fn the_shown_deck_is_the_one_at_active_and_an_index_past_the_list_shows_nothing() {
    let mut st = state();
    st.open.push(saved("a", "Alpha"));
    st.open.push(saved("b", "Beta"));
    st.active = 1;
    assert_eq!(st.deck().map(|d| d.editor.deck.id.as_str()), Some("b"));
    assert_eq!(st.editor().map(|e| e.deck.title.as_str()), Some("Beta"));
    assert_eq!(st.index_of("a"), Some(0));
    assert_eq!(st.index_of("zzz"), None);
    st.active = 7;
    assert!(st.deck().is_none() && st.editor_mut().is_none(), "no panic past the end");
}

#[test]
fn a_row_says_where_the_save_of_its_deck_stands() {
    let mut st = state();
    st.open.push(saved("a", "Alpha"));
    st.open.push(changed("b", "Beta"));
    st.open.push(saved("c", "Gamma"));
    assert_eq!(st.sync_of(0), DocSync::Saved);
    assert_eq!(st.sync_of(1), DocSync::Unsaved, "changes no file has");
    st.open[1].saving = true;
    assert_eq!(st.sync_of(1), DocSync::Saving, "a write on its way wins");
    assert_eq!(st.sync_of(0), DocSync::Saved, "another deck's write is not this one's");
    st.open[1].saving = false;
    st.open[2].save_failed = true;
    assert_eq!(st.sync_of(2), DocSync::Failed);
}

#[test]
fn the_sidebar_lists_the_open_decks_with_the_shown_one_selected() {
    let mut st = state();
    st.open.push(saved("a", "release.show"));
    st.open.push(saved("b", "pitch.show"));
    st.open[1].collab = true;
    st.active = 1;
    let rows = st.doc_rows();
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].name, "release.show");
    assert!(!rows[0].selected && rows[1].selected);
    assert!(!rows[0].collab && rows[1].collab);
}

#[test]
fn at_most_the_most_decks_may_be_open() {
    let mut st = state();
    for i in 0..limits::MAX_OPEN_DECKS {
        assert!(st.can_open_more(), "deck {i}");
        st.open.push(saved(&format!("d{i}"), "Deck"));
    }
    assert!(!st.can_open_more());
}

#[test]
fn some_deck_with_changes_or_a_write_on_its_way_is_what_the_close_guard_asks_about() {
    let mut st = state();
    st.open.push(saved("a", "Alpha"));
    st.open.push(changed("b", "Beta"));
    st.active = 0;
    assert!(st.any_dirty(), "the shown one is clean, another one is not: closing would lose it");
    st.open[1].editor.dirty = false;
    assert!(!st.any_dirty());
    st.open[1].saving = true;
    assert!(st.any_dirty() && st.is_saving(), "a write not answered yet is not a file yet");
}

#[test]
fn leaving_a_deck_keeps_its_view_and_zoom_and_showing_it_again_hands_them_back() {
    let mut st = state();
    st.open.push(saved("a", "Alpha"));
    st.open.push(saved("b", "Beta"));
    st.view = View::Sorter;
    st.zoom = Some(150.0);
    st.show_deck(1);
    assert_eq!(st.active, 1);
    assert_eq!((st.view, st.zoom), (View::Normal, None), "the second deck was never left: the defaults");
    st.view = View::Outline;
    st.show_deck(0);
    assert_eq!((st.view, st.zoom), (View::Sorter, Some(150.0)), "the first deck as it was left");
    st.show_deck(1);
    assert_eq!(st.view, View::Outline);
}

#[test]
fn showing_a_deck_drops_what_belonged_to_the_deck_left() {
    let mut st = state();
    st.open.push(saved("a", "Alpha"));
    st.open.push(saved("b", "Beta"));
    st.marquee = Some(AdornerFrame {
        x: 1.0,
        y: 1.0,
        width: 2.0,
        height: 2.0,
        rotation: 0.0,
    });
    st.focus_text = Some("host".to_string());
    st.renaming = true;
    st.show_deck(1);
    assert!(st.marquee.is_none() && st.focus_text.is_none() && !st.renaming);
}

#[test]
fn showing_an_index_past_the_list_changes_nothing() {
    let mut st = state();
    st.open.push(saved("a", "Alpha"));
    st.view = View::Sorter;
    st.show_deck(5);
    assert_eq!((st.active, st.view), (0, View::Sorter));
}

#[test]
fn closing_the_shown_deck_shows_the_neighbour_that_slid_into_its_place_with_its_own_view() {
    let mut st = state();
    st.open.push(saved("a", "Alpha"));
    st.open.push(saved("b", "Beta"));
    st.open.push(saved("c", "Gamma"));
    st.open[2].view = View::NotesPage;
    st.active = 1;
    let removed = st.remove_deck(1).expect("deck b");
    assert_eq!(removed.editor.deck.id, "b");
    assert_eq!(ids(&st), vec!["a", "c"]);
    assert_eq!(st.active, 1, "Gamma slid into the place of Beta");
    assert_eq!(st.view, View::NotesPage, "and brought its own view");
}

#[test]
fn closing_the_last_deck_falls_back_to_the_one_before_and_a_deck_before_the_shown_one_keeps_it_shown() {
    let mut st = state();
    st.open.push(saved("a", "Alpha"));
    st.open.push(saved("b", "Beta"));
    st.open.push(saved("c", "Gamma"));
    st.active = 2;
    let _ = st.remove_deck(2);
    assert_eq!(st.active, 1);
    st.open.push(saved("d", "Delta"));
    st.active = 2;
    let _ = st.remove_deck(0);
    assert_eq!(ids(&st), vec!["b", "d"]);
    assert_eq!(st.active, 1, "Delta is still the shown deck");
    assert_eq!(st.editor().map(|e| e.deck.id.as_str()), Some("d"));
}

#[test]
fn closing_the_only_deck_leaves_nothing_open_and_the_defaults() {
    let mut st = state();
    st.open.push(saved("a", "Alpha"));
    st.view = View::Outline;
    st.zoom = Some(80.0);
    assert!(st.remove_deck(0).is_some());
    assert!(st.open.is_empty() && st.deck().is_none());
    assert_eq!((st.active, st.view, st.zoom), (0, View::Normal, None));
    assert!(st.remove_deck(0).is_none(), "nothing left to close");
}

#[test]
fn dont_save_drops_the_decks_with_changes_so_the_close_it_asks_for_is_not_held_again() {
    let mut st = state();
    st.open.push(saved("a", "Alpha"));
    st.open.push(changed("b", "Beta"));
    st.open.push(changed("c", "Gamma"));
    st.active = 2;
    st.asking_close = true;
    st.discard_dirty();
    assert!(!st.any_dirty(), "the guard judges the close by the DOM rebuilt after the answer");
    assert!(!st.asking_close, "the question is answered");
    assert_eq!(ids(&st), vec!["a"], "the clean deck stays open");
    assert_eq!(st.active, 0, "the shown index stays inside the list");
}

#[test]
fn dont_save_on_the_only_deck_leaves_nothing_open() {
    let mut st = state();
    st.open.push(changed("a", "Alpha"));
    st.discard_dirty();
    assert!(st.open.is_empty() && !st.any_dirty());
    assert_eq!(st.active, 0);
}

#[test]
fn a_deck_nobody_touched_and_nobody_wrote_is_pristine_and_any_other_is_not() {
    let blank = OpenDeck::new(Deck::new("a", "Presentation", Theme::office(), SlideSize::Wide), HashMap::new(), false);
    assert!(blank.is_pristine());
    assert!(!saved("b", "Opened from its file").is_pristine());
    let mut edited = blank;
    edited.editor.dirty = true;
    assert!(!edited.is_pristine());
}

#[test]
fn a_deck_left_with_changes_is_no_longer_pristine_while_its_first_write_is_on_its_way() {
    // switching away saves the deck: dirty is false from there, the write has not answered yet
    let mut d = OpenDeck::new(Deck::new("a", "Presentation", Theme::office(), SlideSize::Wide), HashMap::new(), false);
    d.editor.dirty = false;
    d.saving = true;
    assert!(!d.is_pristine(), "the deck stays open: its write is not a file yet");
    d.saving = false;
    d.save_failed = true;
    assert!(!d.is_pristine(), "a failed write is not an untouched deck either");
}

#[test]
fn the_zoom_wins_over_the_fit_and_the_fit_is_the_rooms() {
    let mut st = state();
    st.open.push(saved("a", "Alpha"));
    let room = pane::Room { width: 960.0, height: 1000.0 };
    let fitted = st.canvas_scale(room, false);
    assert!((fitted - 0.5).abs() < 0.001, "{fitted}: 960 px for a 1920 px slide");
    assert!((st.zoom_percent(room, false) - 50.0).abs() < 0.001);
    st.zoom = Some(200.0);
    assert!((st.canvas_scale(room, false) - 2.0).abs() < 0.001);
}

#[test]
fn the_pane_shows_for_the_notes_or_a_find_and_not_for_the_notes_on_their_own_page() {
    let mut st = state();
    assert!(!st.pane_shown() && !st.pane_holds_notes());
    st.notes_open = true;
    assert!(st.pane_shown() && st.pane_holds_notes());
    st.view = View::NotesPage;
    assert!(!st.pane_shown() && !st.pane_holds_notes(), "the page has the notes");
    st.view = View::Normal;
    st.notes_open = false;
    st.find = Some(crate::find::FindState::default());
    assert!(st.pane_shown() && !st.pane_holds_notes(), "a Find takes the pane without the notes");
}

#[test]
fn the_ribbon_has_the_five_tabs_of_the_card_and_every_tab_names_an_icon() {
    assert_eq!(TABS.len(), 5);
    assert_eq!(TABS[0], "azshow-tab-file");
    assert_eq!(
        &TABS[1..],
        ["azshow-tab-home", "azshow-tab-insert", "azshow-tab-design", "azshow-tab-present"]
    );
    assert_eq!(TAB_ICONS.len(), TABS.len() + 1, "the contextual Format tab names one too");
    assert!(TAB_ICONS.iter().all(|i| !i.is_empty()));
    assert_eq!(START_TAB, 1, "the window starts on Home, the three rows of the band");
    assert_eq!(FORMAT_TAB, "azshow-tab-format");
}

#[test]
fn a_new_slide_from_the_ribbon_the_key_and_the_rail_is_the_same_command() {
    assert_eq!(Command::NewSlide(NEW_SLIDE_LAYOUT), Command::NewSlide(LayoutKind::TitleAndContent));
}

#[test]
fn a_deck_that_closes_goes_when_its_write_landed_and_stays_when_it_did_not() {
    let mut st = AppState::new(Args::default(), std::path::PathBuf::from("data"));
    let deck = Deck::new("a", "Alpha", crate::model::Theme::office(), crate::model::SlideSize::Wide);
    st.open.push(OpenDeck::new(deck, HashMap::new(), true));
    assert!(!st.may_go(0), "nobody closed it");
    st.open[0].closing = true;
    st.open[0].saving = true;
    assert!(!st.may_go(0), "its write is on the way");
    st.open[0].saving = false;
    assert!(st.may_go(0));
    st.open[0].save_failed = true;
    assert!(!st.may_go(0), "a full disk: the deck stays open");
    st.open[0].save_failed = false;
    st.open[0].editor.dirty = true;
    assert!(!st.may_go(0), "it was edited while it was written");
    assert!(!st.may_go(7));
}

#[test]
fn the_presenters_window_opens_only_where_it_does_not_cover_the_slides() {
    let on = |monitors: &[u32], choice: PresenterMonitor| presenter_has_room(monitors.len(), choice.resolve(monitors, Some(0)));
    assert!(!on(&[0], PresenterMonitor::Automatic), "one screen");
    assert!(on(&[0, 1], PresenterMonitor::Automatic));
    assert!(on(&[0], PresenterMonitor::Monitor(0)), "the person chose the screen");
    assert!(presenter_has_room(0, None), "nobody knows how many there are");
}
