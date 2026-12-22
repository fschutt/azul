//! The File pages inside the frame.

use std::path::PathBuf;

use azul_appkit::{command_bar::BarHost, pages_view::SEARCH_SCOPE};

use super::*;
use crate::args::Args;

fn state() -> AppState {
    AppState::new(Args::default(), PathBuf::from("data"))
}

/// Every text node under `dom`, in document order.
fn texts(dom: &Dom, out: &mut Vec<String>) {
    if let Some(t) = dom.root.node_type.get_text().into_option() {
        out.push(t.as_str().to_string());
    }
    for child in dom.children.as_ref() {
        texts(child, out);
    }
}

fn has_id(dom: &Dom, id: &str) -> bool {
    dom.root.has_id(id) || dom.children.as_ref().iter().any(|c| has_id(c, id))
}

#[test]
fn the_pages_are_the_body_only_while_file_is_asked_for() {
    let mut st = state();
    assert!(!shown(&st), "a window starts in the deck");
    st.screen = Screen::Backstage;
    assert!(shown(&st));
}

#[test]
fn a_desktop_lists_the_nine_pages_in_order() {
    let _words = crate::l10n::in_english();
    let mut st = state();
    st.screen = Screen::Backstage;
    let mut all = Vec::new();
    texts(&backstage(&RefAny::new(()), &st, false), &mut all);
    let order = ["Info", "New", "Open", "Save", "Export", "Template", "Close", "Settings", "About"];
    let mut at = 0;
    for name in order {
        let found = all[at..].iter().position(|t| t == name).unwrap_or_else(|| panic!("{name} missing or out of order: {all:?}"));
        at += found + 1;
    }
}

#[test]
fn a_desktop_shows_the_selected_page_and_a_phone_shows_every_page_each_with_its_stable_id() {
    let _words = crate::l10n::in_english();
    let mut st = state();
    st.screen = Screen::Backstage;
    st.page = BackstagePage::Export;
    let app = RefAny::new(());
    let desktop = backstage(&app, &st, false);
    assert!(has_id(&desktop, "__azshow_backstage-export"));
    assert!(!has_id(&desktop, "__azshow_backstage-info"), "one page beside the list");
    let phone = backstage(&app, &st, true);
    for page in BackstagePage::NAV {
        let id = format!("__azshow_backstage-{}", page.label().to_lowercase());
        assert!(has_id(&phone, &id), "{id}");
    }
}

#[test]
fn the_page_ids_are_the_names_in_lower_case() {
    assert_eq!(ids::backstage_page("Info").as_str(), "__azshow_backstage-info");
    assert_eq!(ids::backstage_page("Save As").as_str(), "__azshow_backstage-save-as");
}

#[test]
fn a_page_has_a_glyph_and_the_settings_stand_apart_after_close() {
    let glyphs: Vec<&str> = BackstagePage::NAV.iter().map(|p| p.icon()).collect();
    assert!(glyphs.iter().all(|g| !g.is_empty()));
    assert_eq!(BackstagePage::NAV[6], BackstagePage::Close);
    assert_eq!(BackstagePage::NAV[7], BackstagePage::Options);
}

#[test]
fn the_bars_line_searches_the_pages_while_they_are_shown() {
    let mut st = state();
    assert_eq!(st.scope(), "azshow-search-name");
    st.screen = Screen::Backstage;
    assert_eq!(st.scope(), SEARCH_SCOPE);
}
