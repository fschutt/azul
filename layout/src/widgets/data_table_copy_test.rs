//! The data table's copy: the rows that go onto the clipboard are at most the table's limit (`set_copy_rows`), the `Copy` event says how
//! many went and how many were selected, and a copy that was cut says so at the foot of the rows until the next action. The real
//! Ctrl+C through the engine's dispatcher is `e2e/data_table_copy_ops_tests.rs`.

use azul_core::a11y::AccessibilityRole;

use super::{fixtures::small, *};

/// The rows' DOM of `t` in the flat look.
fn rows_of(t: DataTable) -> Dom {
    content_dom(resolve(t.with_theme(crate::widgets::themes::UiTheme::Flat)))
}

/// The big table of the yardstick: 500,000 rows, all selected.
fn all_of_half_a_million() -> DataTable {
    let mut t = small();
    t.row_count = 500_000;
    t.view.selection.select_all(500_000);
    t
}

/// The live-region notices of a rows' DOM: `(text, is a live region)` of every static text node among its children.
fn notices(dom: &Dom) -> Vec<(String, bool)> {
    dom.children
        .as_ref()
        .iter()
        .filter_map(|c| {
            let info = c.root.get_accessibility_info()?;
            (info.role == AccessibilityRole::StaticText).then(|| {
                (
                    info.accessibility_name
                        .as_ref()
                        .map_or_else(String::new, |n| words::spoken(n, c.root.fluent_args.as_deref(), "en-US")),
                    info.is_live_region,
                )
            })
        })
        .collect()
}

#[test]
fn a_copy_of_half_a_million_selected_rows_is_cut_at_50_000_and_says_so() {
    let t = all_of_half_a_million();
    assert_eq!(t.copy_rows, DATA_TABLE_COPY_ROWS, "the default limit is 50,000 rows");
    let copied = copied_rows(&t);
    assert_eq!((copied.copied(), copied.selected), (50_000, 500_000), "50,000 of the 500,000 selected rows");
    assert_eq!(copied.rows.len(), 50_001, "the titles and the rows");
    let tsv = crate::widgets::cell_grid::cells_to_tsv(&copied.rows);
    let event = copy_event(&t, &copied, tsv);
    assert_eq!(event.kind, DataTableEventKind::Copy);
    assert_eq!((event.index, event.total), (50_000, 500_000), "the event says rows copied and rows selected");
    assert_eq!(event.text.as_str().lines().count(), 50_001, "the text on the clipboard is the cut copy");
    assert_eq!((event.view.copied_rows, event.view.copied_of), (50_000, 500_000), "the view keeps the note for the hint");
    assert_eq!(event.view.selection.len(), 500_000, "a copy changes no selection");
}

#[test]
fn the_hint_of_a_cut_copy_is_a_live_region_at_the_foot_of_the_rows() {
    let t = all_of_half_a_million();
    let copied = copied_rows(&t);
    let event = copy_event(&t, &copied, String::new());
    let shown = notices(&rows_of(t.clone().with_view(event.view)));
    assert_eq!(shown, vec![("50,000 of 500,000 rows copied".to_string(), true)], "the hint is said by a screen reader as it appears");
    assert!(notices(&rows_of(t)).is_empty(), "no hint before a copy was cut");
}

#[test]
fn a_copy_that_was_whole_leaves_no_hint_and_a_later_copy_forgets_an_earlier_cut() {
    let mut t = small();
    t.view = click_select(&t, &t.view, 2, false, false);
    t.view = click_select(&t, &t.view, 5, true, false);
    let whole = copy_event(&t, &copied_rows(&t), String::new());
    assert_eq!((whole.index, whole.total), (4, 4), "four rows copied of four selected");
    assert_eq!((whole.view.copied_rows, whole.view.copied_of), (0, 0), "nothing was cut: no hint");

    let mut cut = t.clone().with_copy_rows(2);
    let first = copy_event(&cut, &copied_rows(&cut), String::new());
    assert_eq!((first.index, first.total), (2, 4));
    assert_eq!((first.view.copied_rows, first.view.copied_of), (2, 4));
    cut.view = first.view;
    cut.set_copy_rows(0);
    let second = copy_event(&cut, &copied_rows(&cut), String::new());
    assert_eq!((second.view.copied_rows, second.view.copied_of), (0, 0), "a whole copy takes the hint of the cut one away");
}

#[test]
fn the_hint_goes_with_the_next_action_of_the_view() {
    let mut view = DataTableView::create();
    view.copied_rows = 50_000;
    view.copied_of = 500_000;
    view.forget_cut_copy();
    assert_eq!((view.copied_rows, view.copied_of), (0, 0));
}

#[test]
fn set_copy_rows_is_the_limit_and_zero_is_the_default() {
    let mut t = small();
    t.view = click_select(&t, &t.view, 0, false, false);
    t.view = click_select(&t, &t.view, 29, true, false);
    assert_eq!(copied_rows(&t).copied(), 30, "30 rows are under the default limit");
    let small_limit = t.clone().with_copy_rows(10);
    let copied = copied_rows(&small_limit);
    assert_eq!((copied.copied(), copied.selected), (10, 30), "a limit of 10 copies the first 10 rows shown of the 30 selected");
    assert_eq!(copied.rows[10][4], "C0009", "the rows copied are the first ones in the order they show");
    assert_eq!(copy_limit(&t.clone().with_copy_rows(0)), 50_000, "0 is the default");
    assert_eq!(copy_limit(&t.with_copy_rows(1)), 1, "the least is one row");
}

#[test]
fn a_limit_over_a_million_rows_is_capped_and_said_once() {
    let _guard = azul_core::diagnostics::test_lock().lock().expect("the diagnostics lock");
    azul_core::diagnostics::clear();
    let t = small().with_copy_rows(5_000_000);
    assert_eq!(copy_limit(&t), 1_000_000, "the table copies at most a million rows");
    assert!(
        azul_core::diagnostics::any_contains("a copy of 5000000 rows is more than the limit of 1000000"),
        "{:?}",
        azul_core::diagnostics::recorded()
    );
    azul_core::diagnostics::clear();
    let _ = small().with_copy_rows(1_000_000);
    assert!(!azul_core::diagnostics::any_contains("more than the limit"), "a million is allowed and silent");
}

#[test]
fn the_cursors_row_is_copied_when_nothing_is_selected() {
    let mut t = small();
    t.view = click_select(&t, &t.view, 3, false, false);
    t.view.selection.clear();
    let copied = copied_rows(&t);
    assert_eq!((copied.copied(), copied.selected), (1, 1), "the cursor's row, of one");
    let event = copy_event(&t, &copied, String::new());
    assert_eq!((event.index, event.total), (1, 1));
}

#[test]
fn the_hint_is_in_the_words_of_the_table() {
    assert_eq!(words::copy_cut(50_000, 500_000).said("en-US"), "50,000 of 500,000 rows copied");
    assert_eq!(words::copy_cut(1, 2).said("en-US"), "1 of 2 rows copied");
    assert_eq!(words::copy_cut(50_000, 500_000).said("de-DE"), "50.000 von 500.000 Zeilen kopiert");
}
