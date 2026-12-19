//! The blocks of the first tabs: the location of File, and the band of Home: the title and the search bar.

use std::path::PathBuf;

use azul::{callbacks::RefAny, dom::Dom};

use super::*;
use crate::model::DocumentModel;

fn texts(dom: &Dom, out: &mut Vec<String>) {
    if let Some(t) = dom.root.node_type.get_text().into_option() {
        out.push(t.as_str().to_string());
    }
    for child in dom.children.as_ref() {
        texts(child, out);
    }
}

fn state() -> AppState {
    AppState::new(RefAny::new(()), PathBuf::from("data"), false)
}

#[test]
fn with_nothing_open_the_location_is_the_apps_own_name() {
    assert_eq!(place(&state()), "AzWriter");
}

#[test]
fn the_location_is_the_title_of_the_shown_document() {
    let mut st = state();
    st.open.push(DocumentModel::from_markdown("a".to_string(), "# Quarterly report\n\ntext\n"));
    st.open.push(DocumentModel::from_markdown("b".to_string(), "# Minutes\n"));
    st.active = 1;
    assert_eq!(place(&st), "Minutes");
}

#[test]
fn the_band_names_the_document_and_says_no_count_of_pages_and_words() {
    let _words = crate::l10n::in_english();
    let mut st = state();
    st.open.push(DocumentModel::from_markdown("a".to_string(), "# Quarterly report\n\nSome words here.\n"));
    let dom = band(&RefAny::new(()), &st, true, 400.0);
    let mut all = Vec::new();
    texts(&dom, &mut all);
    assert!(all.iter().any(|t| t == "Quarterly report"), "the title, big: {all:?}");
    assert!(
        !all.iter().any(|t| t.contains("Page 1 of") || t.contains("words")),
        "no line of pages and words over the title: {all:?}"
    );
}

#[test]
fn the_quadrant_holds_bold_italic_underline_and_more() {
    assert_eq!(BAND_QUICK, [Quick::Bold, Quick::Italic, Quick::Underline]);
    assert_eq!(BAND_QUICK.len(), azul_appkit::edit_line_rules::MENU_SLOT, "the fourth cell is the menu");
}

#[test]
fn the_first_line_says_the_page_of_the_caret_and_the_second_is_the_title_in_a_field() {
    let _words = crate::l10n::in_english();
    let mut st = state();
    assert_eq!(jump_place(&st), "", "no document open, no place to name");
    st.open.push(DocumentModel::from_markdown("a".to_string(), "# Quarterly report\n\nSome words here.\n"));
    assert_eq!(jump_place(&st), "1:1pp");
    st.title_draft = Some("Annual report".to_string());
    let dom = band(&RefAny::new(()), &st, false, 900.0);
    let mut all = Vec::new();
    texts(&dom, &mut all);
    assert!(all.iter().any(|t| t == "Annual report"), "the title field shows what is typed: {all:?}");
    assert!(all.iter().any(|t| t == "1:1pp"), "the first line: {all:?}");
    assert!(all.iter().any(|t| t == "5W"), "the words behind the counter: {all:?}");
}
