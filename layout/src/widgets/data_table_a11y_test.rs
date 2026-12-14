//! What a screen reader is told by the parts of the data table that are not a row: the two scroll bars say where the view is, and the
//! accessibility lint of the DOM finds nothing in a table (a scroll bar without its value is announced as "slider" and never how far
//! along it is). The strings are the keys of the table's words and the places they fill; the tests read them as a window in English
//! (and in German) says them.

use azul_core::a11y::{AccessibilityInfo, AccessibilityRole};
use azul_css::AzString;

use super::{fixtures::small, *};

/// The rows' DOM of `t` in the flat look.
fn rows_of(t: DataTable) -> Dom {
    content_dom(resolve(t.with_theme(crate::widgets::themes::UiTheme::Flat)))
}

/// The scroll bars of a rows' DOM as `(name, value)`, in the order they are built, said in `language`.
fn scroll_bars_in(dom: &Dom, language: &str) -> Vec<(String, String)> {
    dom.children
        .as_ref()
        .iter()
        .filter_map(|c| {
            let info = c.root.get_accessibility_info()?;
            (info.role == AccessibilityRole::ScrollBar).then(|| {
                let say = |text: &AzString| words::spoken(text, c.root.fluent_args.as_deref(), language);
                (
                    info.accessibility_name.as_ref().map_or_else(String::new, say),
                    info.accessibility_value.as_ref().map_or_else(String::new, say),
                )
            })
        })
        .collect()
}

/// The scroll bars as a window in English says them.
fn scroll_bars(dom: &Dom) -> Vec<(String, String)> {
    scroll_bars_in(dom, "en-US")
}

#[test]
fn the_scroll_bars_say_the_first_row_and_the_first_column_in_view() {
    let t = small();
    assert_eq!(
        scroll_bars(&rows_of(t.clone())),
        vec![
            ("Rows".to_string(), "Row 1 of 1,000".to_string()),
            ("Columns".to_string(), "Column 1 of 5".to_string()),
        ],
        "both bars are there (1,000 rows and 490 px of columns in 400 x 300 px) and each says where it stands"
    );

    let mut view = t.view.clone();
    view.top = 500;
    view.left_column = 1;
    let scrolled = scroll_bars(&rows_of(t.clone().with_view(view)));
    assert_eq!(scrolled[0].1, "Row 501 of 1,000", "the value follows the first row in view");
    assert_eq!(scrolled[1].1, "Column 2 of 5", "and the first column in view (the columns are 490 px in 388: one column scrolls away, not more)");

    let mut view = DataTableView::create();
    view.set_filter(3, DataTableSortKind::Text, AzString::from("paris"));
    let plan = plan_of(&view, t.columns.as_slice());
    let filtered = order_now(&t, view, &plan);
    assert_eq!(
        scroll_bars(&rows_of(t.with_view(filtered)))[0].1,
        "Row 1 of 333",
        "the count is the rows shown, not the rows of the app"
    );
}

#[test]
fn the_value_of_a_scroll_bar_is_said_in_the_words_of_the_grids_own_value() {
    let t = small();
    let value = cursor_value(&t.clone().with_view(click_select(&t, &t.view, 41, false, false)), 1000).said("en-US");
    assert!(
        value.starts_with(&words::row_of(41, 1000).said("en-US")),
        "the grid's value `{value}` starts with the words of the bar: {}",
        words::row_of(41, 1000).said("en-US")
    );
    assert_eq!(words::row_of(41, 1000).said("en-US"), "Row 42 of 1,000");
    assert_eq!(words::row_of(0, 500_000).said("en-US"), "Row 1 of 500,000");
    assert_eq!(words::column_of(1, 25).said("en-US"), "Column 2 of 25");
}

#[test]
fn the_scroll_bars_and_the_grid_say_their_words_in_german_in_a_german_window() {
    assert_eq!(
        scroll_bars_in(&rows_of(small()), "de-DE"),
        vec![
            ("Zeilen".to_string(), "Zeile 1 von 1.000".to_string()),
            ("Spalten".to_string(), "Spalte 1 von 5".to_string()),
        ],
        "the names and the values, with the German grouping of the count"
    );
    assert_eq!(words::row_of(0, 500_000).said("de-AT"), "Zeile 1 von 500.000");
    let t = small();
    let value = cursor_value(&t.clone().with_view(click_select(&t, &t.view, 1, false, false)), 1000);
    assert_eq!(value.said("en-US"), "Row 2 of 1,000, Name", "the value of the grid in English: the row, the rows, the column's title");
    assert_eq!(value.said("de-DE"), "Zeile 2 von 1.000, Name");
    assert_eq!(cursor_value(&t, 1000).said("en-US"), "1,000 rows", "no cursor row: how many rows there are");
    assert_eq!(cursor_value(&t, 1000).said("de-DE"), "1.000 Zeilen");
}

#[test]
fn the_accessibility_lint_finds_nothing_in_a_table() {
    use azul_core::styled_dom::StyledDom;

    let _g = azul_core::diagnostics::test_lock().lock();
    azul_core::diagnostics::clear();
    let page = |dom: Dom| StyledDom::create_from_dom(Dom::create_body().with_child(dom));

    // the control: a scroll bar with no value is what the lint reports
    let bare = AccessibilityInfo {
        accessibility_name: Some(AzString::from("Rows")).into(),
        role: AccessibilityRole::ScrollBar,
        ..Default::default()
    };
    crate::dom_lint::warn_a11y_shape_in(&page(Dom::create_div().with_accessibility_info(bare)), 7301);
    assert!(
        azul_core::diagnostics::any_contains("scroll bars with no `accessibility_value`"),
        "the lint says what it is looking for: {:?}",
        azul_core::diagnostics::recorded()
    );
    azul_core::diagnostics::clear();

    // the table: with and without the boxes, sorted, filtered, scrolled, and its own node as well
    let mut view = DataTableView::create();
    view.click_sort(1, false);
    view.top = 10;
    view.left_column = 1;
    view.selection.select_keys(azul_css::corety::U64Vec::from_vec(vec![3, 4]));
    for (scope, t) in [
        (7302, small()),
        (7303, small().with_row_checkboxes(true)),
        (7304, small().with_row_checkboxes(true).with_view(view)),
        (7305, small().with_view(DataTableView::create()).with_row_count(0)),
    ] {
        crate::dom_lint::warn_a11y_shape_in(&page(rows_of(t.clone())), scope);
        crate::dom_lint::warn_a11y_shape_in(&page(t.dom()), scope + 100);
    }
    assert!(
        !azul_core::diagnostics::any_contains("a11y-shape"),
        "the table declares no node the lint reports: {:?}",
        azul_core::diagnostics::recorded()
    );
    azul_core::diagnostics::clear();
}
