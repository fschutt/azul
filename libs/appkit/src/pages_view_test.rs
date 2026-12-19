//! The File and settings pages inside the frame.

use super::*;

#[test]
fn the_selected_row_has_the_inactive_selection_and_the_others_none() {
    assert!(row_css(true, false).contains("background: system:selection-background-inactive;"));
    assert!(row_css(false, false).contains("background: transparent;"));
    assert!(row_css(false, false).contains("height: 40px;"));
    assert!(row_css(false, true).contains("margin: 16px 0px 0px 0px;"), "the last row stands apart");
}

#[test]
fn the_list_is_240_px_and_a_page_at_most_640_px() {
    assert_eq!((LIST_PX, ROW_PX, CONTENT_MAX_PX), (240, 40, 640));
}

extern "C" fn nothing(_: RefAny, _: azul::callbacks::CallbackInfo) -> azul::callbacks::Update {
    azul::callbacks::Update::DoNothing
}

fn page(name: &str, terms: &[&str]) -> Page {
    Page::create(name, "info", Dom::create_div(), RefAny::new(()), nothing as ButtonOnClickCallbackType).with_terms(terms)
}

#[test]
fn a_search_keeps_the_pages_whose_name_or_settings_hold_the_words() {
    let pages = vec![page("Info", &[]), page("Export", &["PDF", "Word"]), page("Options", &["Theme", "Language"])];
    let (found, at) = found_pages(pages, 2, "lang");
    assert_eq!(found.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(), vec!["Options"]);
    assert_eq!(at, 0, "the selected page is found and stays selected");
    let pages = vec![page("Info", &[]), page("Export", &["PDF", "Word"]), page("Options", &["Theme"])];
    let (found, at) = found_pages(pages, 0, "pdf");
    assert_eq!(found.len(), 1);
    assert_eq!(at, 0, "the first page found is shown when the selected one is not");
}

#[test]
fn an_empty_search_keeps_every_page_and_the_selection() {
    let pages = vec![page("Info", &[]), page("Export", &[]), page("Options", &[])];
    let (found, at) = found_pages(pages, 1, "  ");
    assert_eq!((found.len(), at), (3, 1));
}
