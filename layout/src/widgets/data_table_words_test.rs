//! The table's words on the screen, in the language of the window: the notice of a table with no rows, the hint of a cut copy and the
//! placeholder of an empty filter are keys of the engine's words, and the window's DOM pass says them in its language (a German window
//! says German, any other says English). The names a screen reader reads come from the same words
//! (`data_table_a11y_test.rs`, `data_table_check_test.rs`, and `e2e/data_table_words_ops_tests.rs` on a headless window).

use azul_core::{dom::Dom, geom::LogicalSize, resources::RendererResources, styled_dom::StyledDom};

use super::{fixtures::small, *};
use crate::{callbacks::ExternalSystemCallbacks, window::LayoutWindow, window_state::FullWindowState};

/// Every text a window of `language` (None: what the system reports, English) shows for `table`, laid out in a real layout window.
fn texts_in(language: Option<&str>, table: DataTable) -> Vec<String> {
    let mut dom = Dom::create_body()
        .with_css("margin: 0px;")
        .with_child(table.with_theme(crate::widgets::themes::UiTheme::Flat).dom());
    let styled = StyledDom::create(&mut dom, azul_css::css::Css::empty());
    let mut lw = LayoutWindow::new(rust_fontconfig::FcFontCache::default()).expect("a layout window");
    lw.locale_override = language.map(|tag| azul_css::system::SystemLanguage::new(tag, false));
    let mut ws = FullWindowState::default();
    ws.size.dimensions = LogicalSize::new(400.0, 300.0);
    lw.current_window_state = ws.clone();
    lw.layout_new_generation(
        styled,
        &ws,
        &RendererResources::default(),
        &ExternalSystemCallbacks::rust_internal(),
        &mut None,
    )
    .expect("the page lays out");
    lw.layout_results
        .values()
        .flat_map(|result| result.styled_dom.node_data.as_ref().iter())
        .filter_map(|node| match node.get_node_type() {
            azul_core::dom::NodeType::Text(text) => Some(text.as_str().to_string()),
            _ => None,
        })
        .collect()
}

#[test]
fn a_table_with_no_rows_says_so_in_the_language_of_the_window() {
    let none = || small().with_row_count(0);
    let english = texts_in(None, none());
    assert!(english.iter().any(|t| t == "No rows"), "{english:?}");
    assert!(english.iter().any(|t| t == "Filter"), "the filter cells hold the placeholder: {english:?}");
    let german = texts_in(Some("de-DE"), none());
    assert!(german.iter().any(|t| t == "Keine Zeilen"), "{german:?}");
    assert!(!german.iter().any(|t| t == "No rows"), "nothing is left in English: {german:?}");
    let austrian = texts_in(Some("de-AT"), none());
    assert!(austrian.iter().any(|t| t == "Keine Zeilen"), "every German language says German: {austrian:?}");
    let french = texts_in(Some("fr-FR"), none());
    assert!(french.iter().any(|t| t == "No rows"), "a language the table does not speak says English: {french:?}");
}

#[test]
fn the_hint_of_a_cut_copy_is_written_with_the_grouping_of_the_language() {
    let cut = || {
        let mut view = DataTableView::create();
        view.copied_rows = 50_000;
        view.copied_of = 500_000;
        small().with_row_count(500_000).with_view(view)
    };
    let english = texts_in(None, cut());
    assert!(english.iter().any(|t| t == "50,000 of 500,000 rows copied"), "{english:?}");
    let german = texts_in(Some("de-DE"), cut());
    assert!(german.iter().any(|t| t == "50.000 von 500.000 Zeilen kopiert"), "{german:?}");
}

#[test]
fn the_notice_of_filters_that_leave_nothing_is_a_word_of_its_own_in_both_languages() {
    let filtered = || {
        let mut view = DataTableView::create();
        view.set_filter(3, DataTableSortKind::Text, AzString::from("nowhere"));
        let t = small();
        let plan = plan_of(&view, t.columns.as_slice());
        let view = order_now(&t, view, &plan);
        t.with_view(view)
    };
    assert!(texts_in(None, filtered()).iter().any(|t| t == "No rows match the filters"));
    assert!(texts_in(Some("de"), filtered()).iter().any(|t| t == "Keine Zeile passt zu den Filtern"));
}
