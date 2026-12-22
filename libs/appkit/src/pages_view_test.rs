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

#[test]
fn the_only_page_of_an_app_has_no_list_and_the_only_one_a_search_found_keeps_it() {
    let _words = crate::l10n::keep(&crate::l10n::sources(&[]));
    let ids = |(pages, at): (Vec<Page>, usize)| {
        let mut ids = Vec::new();
        ids_of(&pages_view(pages, at, false), &mut ids);
        ids
    };
    assert!(ids(found_pages(vec![page("Settings", &[]).with_row_id("one")], 0, "")).is_empty());
    let two = vec![page("Info", &[]).with_row_id("info"), page("Export", &[]).with_row_id("export")];
    assert_eq!(ids(found_pages(two, 0, "exp")), vec!["export".to_string()]);
}

#[test]
fn a_phone_shows_the_selected_page_first_and_the_others_in_their_order() {
    let _words = crate::l10n::keep(&crate::l10n::sources(&[]));
    let named = |name: &str| {
        Page::create(name, "info", Dom::create_div().with_id(name), RefAny::new(()), nothing as ButtonOnClickCallbackType)
    };
    let mut ids = Vec::new();
    ids_of(&pages_view(vec![named("a"), named("b"), named("c")], 1, true), &mut ids);
    assert_eq!(ids, ["b", "a", "c"].map(String::from).to_vec());
    ids.clear();
    ids_of(&pages_view(vec![named("a"), named("b")], 7, true), &mut ids);
    assert_eq!(ids, ["a", "b"].map(String::from).to_vec(), "a number that is no page moves nothing");
}

fn ids_of(dom: &Dom, out: &mut Vec<String>) {
    for c in dom.root.get_ids_and_classes().as_ref() {
        if let azul::dom::IdOrClass::Id(name) = c {
            out.push(name.as_str().to_string());
        }
    }
    for child in dom.children.as_ref() {
        ids_of(child, out);
    }
}

#[test]
fn a_row_with_an_id_carries_it_on_a_desktop_and_a_row_without_has_none() {
    let _words = crate::l10n::keep(&crate::l10n::sources(&[]));
    let pages = vec![page("Info", &[]).with_row_id("pages-info"), page("New", &[])];
    let mut ids = Vec::new();
    ids_of(&pages_view(pages, 0, false), &mut ids);
    assert_eq!(ids, vec!["pages-info".to_string()]);
}

#[test]
fn a_word_left_in_the_bar_hides_no_page_of_a_phone() {
    use crate::command_bar::{Command, Ctx, Registry};
    let commands = [Command::new("save", 0)];
    let ctx = Ctx::plain(Registry::new(&commands, false, 10));
    let mut bar = BarState::default();
    bar.set_text("milk", &ctx);
    assert_eq!(needle_of(&bar, false), "milk");
    assert_eq!(needle_of(&bar, true), "");
}
