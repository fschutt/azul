//! What the sidebar lists: the open decks with their pies and icons, the slides, the rail's quick
//! access and the status slot; what a quick button runs.

use std::{collections::HashMap, path::PathBuf};

use azul::widgets::{SidebarCollab, SidebarQuickState, SidebarRow, SidebarToolPlace};
use azul_appkit::docs;

use super::*;
use crate::{
    app::OpenDeck,
    args::Args,
    model::{Deck, LayoutKind, PlaceholderRole, SlideSize, Theme},
    quick::TAG_LIMIT,
};

fn state() -> AppState {
    let _words = crate::l10n::in_english();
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
    let _words = crate::l10n::in_english();
    let sidebar = build(&state(), &RefAny::new(()));
    assert_eq!(titles(&sidebar), vec!["Open documents"]);
    let rows = rows_of(&sidebar, 0);
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].label.as_str(), "New or open");
    assert_eq!(rows[0].tag, docs::NEW_TAG);
    assert!(sidebar.statuses.as_slice().is_empty(), "no deck: no save to show");
}

#[test]
fn every_open_deck_is_a_row_and_only_news_is_marked_on_it() {
    let _words = crate::l10n::in_english();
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
    assert!(rows[0].has_pie() && rows[0].pie_tone == azul::widgets::PieTone::Good, "saved: the green dot");
    assert!(rows[1].has_pie() && rows[1].pie_tone == azul::widgets::PieTone::Warning, "changed: the yellow dot");
    assert_eq!(rows[0].collab, SidebarCollab::None, "not shared: no invitation");
    assert_eq!(rows[1].collab, SidebarCollab::On, "shared: the people glyph");
    assert_eq!(rows[0].tooltip.as_str(), "release.show, Saved", "the state stays in the name");
    assert!(rows[0].is_rail_button() && rows[1].is_rail_button(), "the rail keeps the decks' icons");
}

#[test]
fn the_slides_are_listed_under_the_decks_with_their_number_and_title_and_the_shown_one_selected() {
    let _words = crate::l10n::in_english();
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
    let _words = crate::l10n::in_english();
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
    let _words = crate::l10n::in_english();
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
fn the_tools_are_the_view_switch_the_notes_the_zoom_and_the_theme_colour_and_keep_the_kits_tag_limit() {
    let _words = crate::l10n::in_english();
    let mut st = state();
    st.open.push(deck("a", "d", &["Title"]));
    let quick = build(&st, &RefAny::new(())).quick_access.as_slice().to_vec();
    let tags: Vec<usize> = quick.iter().map(|q| q.tag).collect();
    let wanted: Vec<usize> = SHOW_QUICK.iter().map(|q| q.tag()).collect();
    assert_eq!(tags, wanted, "in the order of the list");
    let icons: Vec<&str> = quick.iter().map(|q| q.icon.as_str()).collect();
    assert_eq!(icons, vec!["view_compact", "notes", "zoom_out", "fit_screen", "zoom_in", "palette"]);
    assert!(quick.iter().all(|q| q.tag >= TAG_LIMIT), "the tags below are the kit's tools of a text");
    assert!(quick.iter().all(|q| q.group.as_str().is_empty()), "no Insert group: the Insert tab has them");
}

#[test]
fn the_rail_holds_the_view_switch_and_the_notes_and_the_zoom_and_the_theme_colour_are_in_the_tools_zone_only() {
    let _words = crate::l10n::in_english();
    let mut st = state();
    st.open.push(deck("a", "d", &["Title"]));
    let quick = build(&st, &RefAny::new(())).quick_access.as_slice().to_vec();
    let places: Vec<SidebarToolPlace> = quick.iter().map(|q| q.place).collect();
    assert_eq!(
        places,
        vec![
            SidebarToolPlace::Both,
            SidebarToolPlace::Both,
            SidebarToolPlace::Zone,
            SidebarToolPlace::Zone,
            SidebarToolPlace::Zone,
            SidebarToolPlace::Zone
        ]
    );
}

#[test]
fn the_view_switch_names_the_view_it_goes_to_and_is_never_lit() {
    let _words = crate::l10n::in_english();
    let mut st = state();
    st.open.push(deck("a", "d", &["Title"]));
    let first = |st: &AppState| build(st, &RefAny::new(())).quick_access.as_slice()[0].clone();
    let flow = first(&st);
    assert_eq!(flow.label.as_str(), "Slides");
    assert_eq!(flow.icon.as_str(), View::Slides.icon());
    assert_eq!(flow.state, SidebarQuickState::Plain);
    st.view = View::Slides;
    let slides = first(&st);
    assert_eq!(slides.label.as_str(), "Flow");
    assert_eq!(slides.state, SidebarQuickState::Plain);
}

#[test]
fn the_flow_has_no_zoom() {
    let _words = crate::l10n::in_english();
    let mut st = state();
    st.open.push(deck("a", "d", &["Title"]));
    for zoom in [Quick::ZoomOut, Quick::ZoomFit, Quick::ZoomIn] {
        st.view = View::Flow;
        assert_eq!(quick_state(zoom, &st), ToolState::Disabled, "{zoom:?}");
        st.view = View::Slides;
        assert_eq!(quick_state(zoom, &st), ToolState::Plain, "{zoom:?}");
    }
}

#[test]
fn the_notes_tool_is_lit_while_the_pane_holds_the_notes() {
    let _words = crate::l10n::in_english();
    let mut st = state();
    st.open.push(deck("a", "d", &["Title"]));
    assert_eq!(quick_state(Quick::Notes, &st), ToolState::Off);
    st.notes_open = true;
    assert_eq!(quick_state(Quick::Notes, &st), ToolState::On);
}

#[test]
fn the_theme_colour_is_ready_while_a_deck_is_open() {
    let _words = crate::l10n::in_english();
    let mut st = state();
    assert_eq!(quick_state(Quick::ThemeColour, &st), ToolState::Disabled, "no deck");
    st.open.push(deck("a", "d", &["Title"]));
    assert_eq!(quick_state(Quick::ThemeColour, &st), ToolState::Plain);
}

#[test]
fn with_no_deck_the_quick_access_is_disabled() {
    let _words = crate::l10n::in_english();
    let st = state();
    let sidebar = build(&st, &RefAny::new(()));
    assert!(sidebar.quick_access.as_slice().iter().all(|q| q.state == SidebarQuickState::Disabled));
    for quick in SHOW_QUICK {
        assert_eq!(quick_state(quick, &st), ToolState::Disabled);
    }
}

#[test]
fn the_theme_colour_button_carries_a_bar_of_the_decks_accent() {
    let _words = crate::l10n::in_english();
    let mut st = state();
    st.open.push(deck("a", "d", &["Title"]));
    let quick = build(&st, &RefAny::new(())).quick_access.as_slice().to_vec();
    let accent = st.open[0].editor.deck.theme.colors.accent;
    let swatch = quick[Quick::ThemeColour.tag() - TAG_LIMIT].swatch.into_option().expect("a bar on the theme colour button");
    assert_eq!((swatch.r, swatch.g, swatch.b), (accent.r, accent.g, accent.b));
}

#[test]
fn the_tool_runs_the_command_of_the_ribbon() {
    let _words = crate::l10n::in_english();
    let mut st = state();
    st.open.push(deck("a", "d", &["Title"]));
    assert_eq!(quick_command(Quick::ViewSwitch, &st), Command::View(View::Slides));
    st.view = View::Slides;
    assert_eq!(quick_command(Quick::ViewSwitch, &st), Command::View(View::Flow));
    assert_eq!(quick_command(Quick::Notes, &st), Command::ToggleNotes);
    assert_eq!(quick_command(Quick::ZoomOut, &st), Command::Zoom(-10));
    assert_eq!(quick_command(Quick::ZoomFit, &st), Command::ZoomFit);
    assert_eq!(quick_command(Quick::ZoomIn, &st), Command::Zoom(10));
    assert_eq!(quick_command(Quick::ThemeColour, &st), Command::NextTheme);
}

#[test]
fn a_short_phone_keeps_every_tool_and_the_rest_of_the_sidebar_is_as_it_was() {
    let _words = crate::l10n::in_english();
    let mut st = state();
    st.open.push(deck("a", "d", &["Title"]));
    st.phone = true;
    let note = azul_appkit::rail_budget_rules::RailNote::default();
    let sidebar = azul_appkit::rail_budget::fit_to(build(&st, &RefAny::new(())), OWN_QUICK, 0, "AzShow", &note);
    let quick = sidebar.quick_access.as_slice();
    assert_eq!(quick.len(), SHOW_QUICK.len() + 1);
    assert_eq!(quick.last().map(|q| q.tag), Some(TextTool::Undo.tag()), "a phone takes a slip back with Undo on the rail");
    assert_eq!(titles(&sidebar), vec!["Open documents", "Slides"]);
}

#[test]
fn the_sidebar_has_no_status_slot_and_the_decks_save_is_the_dot_on_its_icon() {
    let _words = crate::l10n::in_english();
    let mut st = state();
    st.open.push(deck("a", "d", &["One", "Two", "Three"]));
    let sidebar = build(&st, &RefAny::new(()));
    assert!(sidebar.statuses.as_slice().is_empty(), "the slide count stands in the status bar, not in the sidebar");
    st.open[0].saving = true;
    let again = build(&st, &RefAny::new(()));
    assert_eq!(rows_of(&again, 0)[0].pie_tone, azul::widgets::PieTone::Warning, "being written: the yellow dot");
}

#[test]
fn the_sidebar_starts_where_the_state_says() {
    let _words = crate::l10n::in_english();
    let mut st = state();
    st.open.push(deck("a", "d", &["Title"]));
    st.sidebar = SidebarState::Expanded;
    assert_eq!(build(&st, &RefAny::new(())).state, SidebarState::Expanded);
    st.sidebar = SidebarState::Rail;
    assert_eq!(build(&st, &RefAny::new(())).state, SidebarState::Rail);
}

#[test]
fn the_drawer_of_a_phone_closes_once_something_was_chosen_and_a_desktops_sidebar_stays() {
    let _words = crate::l10n::in_english();
    let mut st = state();
    st.sidebar = SidebarState::Expanded;
    st.phone = false;
    after_choice(&mut st);
    assert_eq!(st.sidebar, SidebarState::Expanded);
    st.phone = true;
    after_choice(&mut st);
    assert_eq!(st.sidebar, SidebarState::Rail);
}
