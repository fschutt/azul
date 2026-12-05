//! The File tab's band: where the person is, the document's title, the search line.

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
fn the_band_says_where_the_person_is_names_the_document_and_has_a_search_line() {
    crate::l10n::in_english();
    let mut st = state();
    st.open.push(DocumentModel::from_markdown("a".to_string(), "# Quarterly report\n\nSome words here.\n"));
    let dom = band(&RefAny::new(()), &st, true);
    let mut all = Vec::new();
    texts(&dom, &mut all);
    assert!(all.iter().any(|t| t == "Quarterly report"), "the title, big: {all:?}");
    assert!(all.iter().any(|t| t.starts_with("Page 1 of 1")), "where the person is: {all:?}");
}

#[test]
fn the_other_button_goes_to_the_view_that_is_not_shown() {
    assert_eq!(other_view(View::Flow), View::Pages);
    assert_eq!(other_view(View::Pages), View::Flow);
}

#[test]
fn with_nothing_open_the_band_says_there_is_no_document() {
    crate::l10n::in_english();
    assert_eq!(where_text(&state()), "NO DOCUMENT");
}
