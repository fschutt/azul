//! The data table: its sort / filter model, the rows in view, the keys,
//! the pointer, editing, the order job's halves, the looks.

use std::sync::{Arc, Mutex};

use azul_core::{
    a11y::{AccessibilityRole, AccessibilityState},
    callbacks::Update,
    dom::{Dom, DomId, DomNodeId, NodeId, NodeType},
    refany::RefAny,
    styled_dom::{NodeHierarchyItemId, StyledDom},
    window::VirtualKeyCode as K,
};
use azul_css::AzString;

use super::fixtures::{self, small};
use super::*;
use crate::{
    callbacks::CallbackInfo,
    widgets::{
        roving::test_support as rv,
        themes::{theme_blocks::checks, theme_checks, UiTheme},
    },
};

type Log = Arc<Mutex<Vec<DataTableEvent>>>;

extern "C" fn record(mut data: RefAny, _: CallbackInfo, event: DataTableEvent) -> Update {
    if let Some(log) = data.downcast_ref::<Log>() {
        log.lock().expect("log").push(event);
    }
    Update::RefreshDom
}

fn logged(log: &Log) -> DataTable {
    small().with_on_event(RefAny::new(log.clone()), record as DataTableOnEventCallbackType)
}

fn events(log: &Log) -> Vec<DataTableEvent> {
    log.lock().expect("log").clone()
}

fn id(n: NodeId) -> DomNodeId {
    DomNodeId {
        dom: DomId::ROOT_ID,
        node: NodeHierarchyItemId::from_crate_internal(Some(n)),
    }
}

fn nodes_with(styled: &StyledDom, class: &str) -> Vec<NodeId> {
    styled
        .node_data
        .as_ref()
        .iter()
        .enumerate()
        .filter(|(_, nd)| {
            nd.get_ids_and_classes()
                .as_ref()
                .iter()
                .any(|c| matches!(c, IdOrClass::Class(s) if s.as_str() == class))
        })
        .map(|(i, _)| NodeId::new(i))
        .collect()
}

/// What the table's VirtualView renders for `t` (the header, the filter row, the rows in view, the
/// overlays): the rows' DOM, at the hint viewport.
fn rows_of(t: DataTable) -> Dom {
    content_dom(resolve(t))
}

/// The shared data of the table node of `t`, as its handlers and its VirtualView hold it.
fn shared_of_table(t: DataTable) -> RefAny {
    let geo = geometry(&t);
    RefAny::new(TableShared {
        table: t,
        geo,
        theme: azul_core::app_theme::current_theme(),
    })
}

/// Runs the table's VirtualView (`render_rows`) over `shared` in a box of `w` x `h` px, as the layout
/// does when the room around the table is that large.
fn render_ret(shared: &RefAny, w: f32, h: f32) -> azul_core::callbacks::VirtualViewReturn {
    let fonts = rust_fontconfig::FcFontCache::default();
    let images = azul_core::resources::ImageCache::default();
    let size = azul_core::geom::LogicalSize::new(w, h);
    let info = azul_core::callbacks::VirtualViewCallbackInfo::new(
        azul_core::callbacks::VirtualViewCallbackReason::InitialRender,
        &fonts,
        &images,
        azul_core::window::DarkLightMode::Light,
        azul_core::window::WindowFrame::Normal,
        azul_core::callbacks::HidpiAdjustedBounds {
            logical_size: size,
            hidpi_factor: azul_core::resources::DpiScaleFactor::new(1.0),
        },
        azul_core::geom::LogicalRect::new(azul_core::geom::LogicalPosition::zero(), size),
        azul_core::geom::LogicalRect::new(azul_core::geom::LogicalPosition::zero(), size),
        azul_core::geom::LogicalPosition::zero(),
    );
    render_rows(shared.clone(), info)
}

/// The rows' DOM `render_ret` returned.
fn render_in(shared: &RefAny, w: f32, h: f32) -> Dom {
    match render_ret(shared, w, h).dom {
        azul_core::dom::OptionDom::Some(dom) => dom,
        azul_core::dom::OptionDom::None => panic!("a table renders its rows"),
    }
}

fn texts(node: &Dom, out: &mut Vec<String>) {
    texts_under(node, None, out);
}

/// The texts of `node` as a window in English says them: a text that is a key of the table's words is said with the places its
/// parent declares (the rule of the DOM pass).
fn texts_under(node: &Dom, parent_args: Option<&azul_core::dom::FluentArgKVVec>, out: &mut Vec<String>) {
    if let NodeType::Text(s) = node.root.get_node_type() {
        if !s.as_ref().as_str().is_empty() {
            out.push(words::spoken(s.as_ref(), node.root.fluent_args.as_deref().or(parent_args), "en-US"));
        }
    }
    for c in node.children.as_ref() {
        texts_under(c, node.root.fluent_args.as_deref(), out);
    }
}

/// The plan of `view` over the fixture's columns, its keys read for every
/// row, the order computed - what the job does, in one go.
fn ordered(view: &DataTableView, rows: u32) -> Vec<u32> {
    let table = small().with_row_count(rows).with_view(view.clone());
    let plan = plan_of(&table.view, table.columns.as_slice());
    let mut keys = Vec::new();
    read_keys(&table.data_source, &plan, &mut keys, 0, rows);
    compute_order(rows, &plan, &keys)
}

fn name(row: u32) -> String {
    fold(fixtures::NAMES[(row % 7) as usize])
}

// ---- the sort / filter model ----

#[test]
fn a_header_click_sorts_ascending_then_descending_then_not_at_all() {
    use DataTableSortDirection::{Ascending, Descending};
    let mut v = DataTableView::create();
    let s0 = v.query_serial;
    v.click_sort(1, false);
    assert_eq!(v.sort.as_slice(), &[DataTableSortKey::create(1, Ascending)]);
    assert!(v.is_sorting(), "a new sort waits for its order");
    assert_ne!(v.query_serial, s0);
    v.click_sort(1, false);
    assert_eq!(v.sort.as_slice(), &[DataTableSortKey::create(1, Descending)]);
    v.click_sort(1, false);
    assert!(v.sort.is_empty(), "the third click unsorts");
    assert!(!v.is_sorting(), "no query left: every row in the app's order at once");
    assert!(!v.ordered);

    // Shift adds a key; a plain click makes one column the only key again.
    v.click_sort(3, false);
    v.click_sort(0, true);
    assert_eq!(
        v.sort.as_slice(),
        &[DataTableSortKey::create(3, Ascending), DataTableSortKey::create(0, Ascending)]
    );
    v.click_sort(0, true);
    assert_eq!(v.sort.as_slice()[1].direction, Descending, "Shift+click flips an added key");
    v.click_sort(0, true);
    assert_eq!(v.sort.as_slice(), &[DataTableSortKey::create(3, Ascending)], "and then takes it out");
    v.click_sort(3, true);
    v.click_sort(0, true);
    v.click_sort(3, false);
    assert_eq!(
        v.sort.as_slice(),
        &[DataTableSortKey::create(3, Ascending)],
        "a plain click on the primary key of two flips it and drops the rest"
    );
}

#[test]
fn a_typed_filter_reads_as_contains_equals_or_a_range() {
    let text = |s: &str| DataTableFilter::parse(0, DataTableSortKind::Text, AzString::from(s));
    let number = |s: &str| DataTableFilter::parse(1, DataTableSortKind::Number, AzString::from(s));

    let f = text("Ber");
    assert_eq!(f.op, DataTableFilterOp::Contains);
    assert_eq!(f.needle(), "ber");
    let f = text("=Paris");
    assert_eq!(f.op, DataTableFilterOp::Equals);
    assert_eq!(f.needle(), "paris");

    let f = number("12.5");
    assert_eq!(f.op, DataTableFilterOp::Equals);
    assert!(f.admits(12.5) && f.admits(12.54) && !f.admits(12.55) && !f.admits(12.4));
    let f = number("1,250");
    assert!(f.admits(1250.0) && f.admits(1250.4) && !f.admits(1251.0), "thousands separators read");
    let f = number("10..20");
    assert_eq!(f.op, DataTableFilterOp::Range);
    assert!(f.admits(10.0) && f.admits(20.0) && !f.admits(20.01) && !f.admits(9.99));
    let f = number(">5");
    assert!(!f.admits(5.0) && f.admits(5.01));
    let f = number(">=5");
    assert!(f.admits(5.0) && !f.admits(4.99));
    let f = number("<=-1");
    assert!(f.admits(-1.0) && !f.admits(0.0));
    let f = number("..3");
    assert!(f.admits(-1e9) && f.admits(3.0) && !f.admits(3.1));
    assert!(!f.admits(f64::NAN), "a blank never passes a range");
    let f = number("abc");
    assert_eq!(f.op, DataTableFilterOp::Contains, "not a number: the shown text must contain it");
    assert!(f.reads_text(DataTableSortKind::Number));
}

/// A German types `>2,50` and means two and a half; the comma was dropped and the filter read 250.
#[test]
fn a_number_filter_reads_the_decimal_mark_of_the_language() {
    let number = |s: &str, mark: char| {
        DataTableFilter::parse_with_mark(1, DataTableSortKind::Number, AzString::from(s), mark)
    };
    let f = number(">2,50", ',');
    assert!(f.admits(2.51) && !f.admits(2.5) && f.admits(3.0));
    let f = number("1.250,5", ',');
    assert!(f.admits(1250.5) && !f.admits(1250.6));
    let f = number(">=1.250", ',');
    assert!(f.admits(1250.0) && !f.admits(1249.0), "a point before three digits groups");
    let f = number(">=1.250.000", ',');
    assert!(f.admits(1.25e6) && !f.admits(1.2e6));
    // the habit of the other language, where it can only mean one thing
    let f = number("<2.50", ',');
    assert!(f.admits(2.4) && !f.admits(2.6));
    let f = number("<2,5", '.');
    assert!(f.admits(2.4) && !f.admits(2.6));
    let f = number(">1\u{2019}250.5", '.');
    assert!(f.admits(1251.0) && !f.admits(1250.0), "Swiss thousands");

    let mut view = DataTableView::create();
    view.set_filter(1, DataTableSortKind::Number, AzString::from(">2,50"));
    view.set_filter(3, DataTableSortKind::Text, AzString::from("2,50"));
    view.read_number_filters_with(small().columns.as_slice(), ',');
    let f = &view.filters.as_slice()[0];
    assert!(f.admits(3.0) && !f.admits(2.0));
    assert_eq!(view.filter_text(1).as_str(), ">2,50", "the text stays as typed");
    assert_eq!(view.filters.len(), 2);
}

#[test]
fn a_date_filter_names_a_year_a_month_or_a_day() {
    assert_eq!(days_from_civil(1970, 1, 1), 0);
    assert_eq!(days_from_civil(2024, 1, 1), fixtures::NEW_YEAR_2024);
    assert_eq!(days_from_civil(2000, 3, 1), 11_017);
    let date = |s: &str| DataTableFilter::parse(2, DataTableSortKind::Date, AzString::from(s));
    let d = |y: i64, m: u32, day: u32| days_from_civil(y, m, day) as f64;

    let f = date("2024-03-05");
    assert_eq!(f.op, DataTableFilterOp::Equals);
    assert!(f.admits(d(2024, 3, 5)) && f.admits(d(2024, 3, 5) + 0.75), "any time that day");
    assert!(!f.admits(d(2024, 3, 6)) && !f.admits(d(2024, 3, 4)));
    let f = date("2024-02");
    assert!(f.admits(d(2024, 2, 29)) && !f.admits(d(2024, 3, 1)), "a month is every day in it");
    let f = date("2024");
    assert!(f.admits(d(2024, 12, 31)) && !f.admits(d(2025, 1, 1)) && !f.admits(d(2023, 12, 31)));
    let f = date("2024-01..2024-03");
    assert!(f.admits(d(2024, 1, 1)) && f.admits(d(2024, 3, 31)) && !f.admits(d(2024, 4, 1)));
    let f = date(">2024-06");
    assert!(!f.admits(d(2024, 6, 30)) && f.admits(d(2024, 7, 1)), "after the whole month");
    let f = date("<2024-06");
    assert!(f.admits(d(2024, 5, 31)) && !f.admits(d(2024, 6, 1)));
    let f = date("2023-02-29");
    assert_eq!(f.op, DataTableFilterOp::Contains, "not a real date: a text filter");
}

#[test]
fn a_filter_set_twice_is_one_filter_and_an_empty_one_is_none() {
    let mut v = DataTableView::create();
    v.set_filter(3, DataTableSortKind::Text, AzString::from("ber"));
    v.set_filter(3, DataTableSortKind::Text, AzString::from("par"));
    assert_eq!(v.filters.len(), 1);
    assert_eq!(v.filter_text(3).as_str(), "par");
    let serial = v.query_serial;
    v.set_filter(3, DataTableSortKind::Text, AzString::from("par"));
    assert_eq!(v.query_serial, serial, "the same filter again is no new query");
    v.set_filter(3, DataTableSortKind::Text, AzString::from("  "));
    assert!(v.filters.is_empty());
    assert!(!v.is_sorting(), "no filter and no sort: nothing to wait for");
}

#[test]
fn the_keys_are_read_only_for_the_columns_the_query_needs() {
    let mut v = DataTableView::create();
    v.click_sort(1, false);
    v.set_filter(3, DataTableSortKind::Text, AzString::from("ber"));
    v.set_filter(1, DataTableSortKind::Number, AzString::from("abc"));
    let table = small().with_view(v);
    let plan = plan_of(&table.view, table.columns.as_slice());
    assert_eq!(
        plan.columns,
        vec![
            PlanColumn { column: 1, texts: true, values: true },
            PlanColumn { column: 3, texts: true, values: false },
        ],
        "Amount sorts by value and its filter reads text; City is filtered by text; nothing else is read"
    );
    let mut keys = Vec::new();
    read_keys(&table.data_source, &plan, &mut keys, 0, 10);
    read_keys(&table.data_source, &plan, &mut keys, 10, 25);
    assert_eq!(keys.len(), 2);
    assert_eq!(keys[0].values.len(), 25, "two slices read 25 rows");
    assert!(keys[0].values[5].is_nan(), "row 5's amount is blank");
    assert_eq!(keys[1].texts[1], "paris");
    assert!(keys[1].values.is_empty(), "City's values are never asked for");

    let mut bad = DataTableView::create();
    bad.click_sort(99, false);
    let plan = plan_of(&bad, small().columns.as_slice());
    assert!(plan.is_empty(), "a key on a column that does not exist is left out");
}

#[test]
fn the_order_keeps_the_rows_that_pass_every_filter_sorted_by_every_key_stably() {
    let rows = 60;
    let mut v = DataTableView::create();
    v.click_sort(0, false); // Name, ascending, case folded
    v.set_filter(3, DataTableSortKind::Text, AzString::from("=paris"));
    let order = ordered(&v, rows);
    let expected: Vec<u32> = {
        let mut r: Vec<u32> = (0..rows).filter(|r| r % 3 == 1).collect();
        // Stable: equal names keep the app's order; the blank name last.
        r.sort_by(|a, b| {
            let (na, nb) = (name(*a), name(*b));
            match (na.is_empty(), nb.is_empty()) {
                (true, false) => core::cmp::Ordering::Greater,
                (false, true) => core::cmp::Ordering::Less,
                _ => na.cmp(&nb),
            }
        });
        r
    };
    assert_eq!(order, expected);
    assert!(order.iter().all(|r| r % 3 == 1), "only Paris");
    let firsts: Vec<String> = order.iter().take(3).map(|r| name(*r)).collect();
    assert_eq!(firsts, ["alpha", "alpha", "alpha"], "alpha and Alpha fold together");
    assert!(name(*order.last().expect("rows")).is_empty(), "the blank name sorts last");

    // A second key orders the rows the first leaves equal.
    let mut v2 = DataTableView::create();
    v2.click_sort(0, false);
    v2.click_sort(1, true);
    v2.click_sort(1, true); // Amount descending
    let order = ordered(&v2, rows);
    for pair in order.windows(2) {
        let (a, b) = (pair[0], pair[1]);
        if name(a) == name(b) {
            let (x, y) = (fixtures::amount(a), fixtures::amount(b));
            assert!(
                y.is_nan() || (!x.is_nan() && x >= y),
                "rows {a} and {b}: equal names, then the amounts descending (blanks last)"
            );
        }
    }
}

#[test]
fn blanks_sort_last_in_either_direction() {
    let rows = 40;
    for clicks in [1, 2] {
        let mut v = DataTableView::create();
        for _ in 0..clicks {
            v.click_sort(1, false);
        }
        let order = ordered(&v, rows);
        assert_eq!(order.len(), rows as usize);
        let blanks: Vec<u32> = (0..rows).filter(|r| fixtures::amount(*r).is_nan()).collect();
        let tail = &order[order.len() - blanks.len()..];
        assert_eq!(tail, &blanks[..], "the blank amounts, in the app's order, at the end");
        let values: Vec<f64> = order[..order.len() - blanks.len()]
            .iter()
            .map(|r| fixtures::amount(*r))
            .collect();
        let sorted = values.windows(2).all(|w| if clicks == 1 { w[0] <= w[1] } else { w[0] >= w[1] });
        assert!(sorted, "{clicks} click(s): {values:?}");
    }
}

#[test]
fn a_new_query_waits_for_its_order_and_an_older_order_is_dropped() {
    let mut v = DataTableView::create();
    v.click_sort(1, false);
    let first = v.query_serial;
    v.click_sort(1, false);
    let second = v.query_serial;
    let stale = v.clone().with_order(first, vec![3, 2, 1]);
    assert!(stale.is_sorting() && !stale.ordered, "an order for an older query is dropped");
    let fresh = v.with_order(second, vec![3, 2, 1]);
    assert!(!fresh.is_sorting() && fresh.ordered);
    assert_eq!(fresh.shown_count(1000), 3);
    assert_eq!(fresh.row_at(0, 1000).into_option(), Some(3));
    assert_eq!(fresh.position_of(1, 1000).into_option(), Some(2));
    assert_eq!(fresh.position_of(7, 1000).into_option(), None, "filtered out");
}

#[test]
fn the_selection_keeps_only_the_rows_a_filter_still_shows() {
    let mut v = DataTableView::create();
    v.selection.select_keys(U64Vec::from_vec(vec![1, 4, 7]));
    v.set_filter(3, DataTableSortKind::Text, AzString::from("paris"));
    let serial = v.query_serial;
    let v = v.with_order(serial, vec![1, 4, 10]);
    assert_eq!(v.selection.keys.as_slice(), &[1, 4]);
}

/// The brief's yardstick: half a million rows, sorted by a number column and filtered by a text column, in one pass of the job's
/// thread half. It counts the work and does not time it, so a loaded runner cannot fail it: the filter looks at each row once, and
/// the sort of the rows that stay makes at most twice `n log2 n` comparisons (the room is the sort's own constant; a quadratic sort
/// would need some 10^10).
#[test]
fn half_a_million_rows_are_filtered_in_one_pass_and_sorted_in_n_log_n_comparisons() {
    let rows: u32 = 500_000;
    let mut v = DataTableView::create();
    v.click_sort(1, false);
    v.click_sort(1, false); // descending
    v.set_filter(3, DataTableSortKind::Text, AzString::from("rom"));
    let table = small().with_row_count(rows).with_view(v);
    let plan = plan_of(&table.view, table.columns.as_slice());
    assert_eq!(plan.filters.len(), 1, "one filter");
    // The keys as the job's slices would have read them (no callback here:
    // the thread half sorts plain keys).
    let keys = vec![
        ColumnKeys {
            texts: Vec::new(),
            values: (0..rows).map(fixtures::amount).collect(),
        },
        ColumnKeys {
            texts: (0..rows).map(|r| fold(fixtures::CITIES[(r % 3) as usize])).collect(),
            values: Vec::new(),
        },
    ];
    let (mut filter_checks, mut comparisons) = (0_u64, 0_u64);
    let order = order_rows(rows, &plan, &keys, || filter_checks += 1, || comparisons += 1);
    assert_eq!(order.len(), (0..rows).filter(|r| r % 3 == 2).count(), "only Rome");
    let values: Vec<f64> = order.iter().map(|r| fixtures::amount(*r)).filter(|x| !x.is_nan()).collect();
    assert!(values.windows(2).all(|w| w[0] >= w[1]), "descending");

    assert_eq!(filter_checks, u64::from(rows), "the one filter looks at each row once: one pass");
    let kept = u64::try_from(order.len()).expect("fewer rows than a u64 counts");
    let ceil_log2 = u64::from(u64::BITS - (kept - 1).leading_zeros());
    assert!(comparisons >= kept - 1, "a sort looks at every row it orders: {comparisons} comparisons for {kept} rows");
    assert!(
        comparisons <= 2 * kept * ceil_log2,
        "{comparisons} comparisons for {kept} rows: more than twice n log2 n ({})",
        2 * kept * ceil_log2
    );
    // The same call without hooks is what the job runs.
    assert_eq!(compute_order(rows, &plan, &keys), order);
}

// ---- the window of rows, the looks, the accessibility tree ----

fn geo_of(t: &DataTable) -> Geometry {
    geometry(t)
}

fn indices(bands: &[crate::widgets::cell_grid::Band]) -> Vec<u32> {
    bands.iter().map(|b| b.index).collect()
}

/// The fixture: 400 x 300 px, a 30 px header, a 26 px filter row, 26 px
/// rows, five columns 490 px wide - both scroll bars.
#[test]
fn only_the_rows_and_columns_in_view_are_built() {
    let t = small();
    let geo = geo_of(&t);
    assert_eq!(geo.body_top, 56.0);
    assert_eq!(geo.body_width, 388.0, "the vertical bar takes 12 px");
    assert_eq!(geo.body_bottom, 288.0, "the horizontal bar takes 12 px");
    assert_eq!(indices(&geo.rows), (0..9).collect::<Vec<_>>(), "8 whole rows and one cut");
    assert_eq!(geo.page_rows, 8);
    assert_eq!(indices(&geo.columns), vec![0, 1, 2, 3], "City is cut at the edge");
    assert_eq!(geo.max_top, 1000 - 8);
    assert_eq!(geo.max_left, 1, "from Amount on, the rest fits");
    assert!(geo.vbar.is_some() && geo.hbar.is_some());

    let styled = StyledDom::create_from_dom(rows_of(small().with_theme(UiTheme::Flat)));
    assert_eq!(nodes_with(&styled, CELL_CLASS_NAME).len(), 9 * 4, "only the window is in the DOM");
    assert_eq!(nodes_with(&styled, HEADER_CLASS_NAME).len(), 4);
    assert_eq!(nodes_with(&styled, FILTER_CLASS_NAME).len(), 4);

    // Half a million rows build the same window.
    let big = small().with_row_count(500_000);
    let styled = StyledDom::create_from_dom(rows_of(big.with_theme(UiTheme::Flat)));
    assert_eq!(nodes_with(&styled, CELL_CLASS_NAME).len(), 9 * 4);
}

#[test]
fn a_scrolled_table_shows_its_rows_from_top_and_never_past_the_last_page() {
    let mut v = DataTableView::create();
    v.top = 500;
    let dom = rows_of(small().with_view(v.clone()).with_theme(UiTheme::Flat));
    // Child 0 the header row, 1 the filter row, 2 the first row in view.
    let first = &dom.children.as_ref()[2];
    let info = first.root.get_accessibility_info().expect("a row role");
    assert_eq!(info.role, AccessibilityRole::Row);
    assert_eq!(info.row_index.into_option(), Some(501), "its place in the WHOLE table");

    v.top = 999_999;
    let geo = geo_of(&small().with_view(v));
    assert_eq!(geo.top, 992, "the last page, not past it");
    assert_eq!(geo.rows.first().map(|b| b.index), Some(992));
}

// ---- the system's text size ----

/// The window of a user who chose `scale` as the text size: what the engine lays the table's text out under.
fn under_text_scale(styled: &mut StyledDom, scale: f32) {
    let mut preferences = azul_css::accessibility::AccessibilityPreferences::default();
    preferences.set_text_scale(scale);
    styled.set_dynamic_selector_context(azul_css::dynamic_selector::DynamicSelectorContext {
        preferences,
        ..azul_css::dynamic_selector::DynamicSelectorContext::default()
    });
}

/// The engine makes the TEXT bigger with the system's text size, never a box written in px, so the table's
/// own boxes that hold text follow the factor the app passes: a row, the header and the filter row are as high
/// as one line of the text needs (the heights set are their least), the columns are as many times as wide. The
/// window of rows built is the one that still fits, and the last row can still be reached.
#[test]
fn the_rows_the_header_and_the_columns_follow_the_system_text_size() {
    let plain = geo_of(&small());
    assert_eq!(
        (plain.header_height, plain.filter_height, plain.rows[0].size),
        (30.0, 26.0, 26.0),
        "the sizes as they were set, at 1.0"
    );
    let big = geo_of(&small().with_text_scale(2.0));
    // 13 px text at twice the size is 26 px, its line 36.4, with 4 px of air: 41 whole px
    assert_eq!(big.rows[0].size, 41.0);
    assert_eq!(big.header_height, 41.0, "the header too: its 30 px were its least");
    assert_eq!(big.filter_height, 41.0);
    assert_eq!(big.body_top, 82.0);
    assert_eq!(big.columns[0].size, 2.0 * plain.columns[0].size, "a column's width is for text too");
    assert!(big.page_rows < plain.page_rows, "{} rows fit, not {}", big.page_rows, plain.page_rows);
    assert_eq!(big.page_rows, 5, "(288 - 82) / 41");
    assert_eq!(big.max_top, 1000 - big.page_rows);

    let mut v = DataTableView::create();
    v.top = 999_999;
    let last = geo_of(&small().with_text_scale(2.0).with_view(v));
    assert_eq!(last.rows.last().map(|b| b.index), Some(999), "the last row can still be reached");

    // the setting 1.0 is no setting
    assert_eq!(geo_of(&small().with_text_scale(1.0)), plain);
    // what the engine does not take as a text scale is capped, or no scale: the table never crashes on it
    assert_eq!(geo_of(&small().with_text_scale(f32::NAN)), plain, "not a number: no scale");
    assert_eq!(
        geo_of(&small().with_text_scale(1e9)).columns[0].size,
        120.0 * azul_css::accessibility::MAX_TEXT_SCALE,
        "beyond the range: the largest scale"
    );
}

/// A row set taller than its text stays as set (a phone's 48 px touch row is 48 px at the largest sizes the
/// text still fits in), a row set shorter than its text grows.
#[test]
fn a_row_taller_than_its_text_stays_as_set() {
    for scale in [1.0_f32, 1.3, 2.0] {
        let geo = geo_of(&small().with_row_height(48.0).with_text_scale(scale));
        assert_eq!(geo.rows[0].size, 48.0, "at {scale}");
        assert_eq!(geo.filter_height, 48.0, "at {scale}");
    }
    let tiny = geo_of(&small().with_row_height(10.0));
    assert_eq!(tiny.rows[0].size, 23.0, "a 10 px row cannot hold 13 px text: one line and its air");
    let mut headless = small().with_text_scale(2.0);
    headless.header_height = 0.0;
    assert_eq!(geo_of(&headless).header_height, 0.0, "a header of height 0 is no header, at any size");
}

/// The row and the header hold their line of text at every text size: laid out as the engine lays the table
/// out (the font size it resolves for a cell under the user's setting), the line - at most 1.3 times the
/// font - and 2 px above and below fit the box the geometry gives.
#[test]
fn a_row_and_the_header_hold_their_line_of_text_at_every_text_size() {
    for scale in [1.0_f32, 1.3, 2.0, 3.0] {
        let table = small().with_theme(UiTheme::Flat).with_text_scale(scale);
        let geo = geo_of(&table);
        // the rows' DOM inherits the font size of the table node that hosts its VirtualView
        let host = Dom::create_div()
            .with_css_props(CssPropertyWithConditionsVec::from_vec(alloc::vec![simple(
                CssProperty::const_font_size(StyleFontSize::px(table.font_size))
            )]))
            .with_child(rows_of(table));
        let mut styled = StyledDom::create_from_dom(host);
        under_text_scale(&mut styled, scale);
        for class in [CELL_CLASS_NAME, HEADER_CLASS_NAME] {
            let node = nodes_with(&styled, class)[0];
            let state = styled.get_styled_node_state(&node);
            let font = crate::solver3::getters::get_element_font_size(&styled, node, &state);
            assert!(
                (font - 13.0 * scale).abs() < 0.01,
                "{class} at {scale}: the engine lays the text out in {font} px"
            );
            let line = 1.3 * font + 4.0;
            let boxed = if class == CELL_CLASS_NAME { geo.rows[0].size } else { geo.header_height };
            assert!(boxed >= line, "{class} at {scale}: a {boxed} px box for a line of {line} px");
        }
    }
}

/// The pointer reads the same boxes the table was drawn with: at twice the text size the header ends at 41 px,
/// the filter row at 82, the first row starts there, and a column's edge is where its doubled width ends.
#[test]
fn the_pointer_hits_the_boxes_of_the_text_size_the_table_was_drawn_in() {
    let geo = geo_of(&small().with_text_scale(2.0));
    assert_eq!(hit_test(&geo, 50.0, 35.0), Hit::Header(0), "the header is 41 px high now");
    assert_eq!(hit_test(&geo, 238.5, 10.0), Hit::HeaderEdge(0), "the first column ends at 240");
    assert_eq!(hit_test(&geo, 300.0, 60.0), Hit::Filter(1), "the filter row is 41 - 82");
    assert_eq!(hit_test(&geo, 100.0, 82.0 + 41.0 * 2.0 + 3.0), Hit::Cell(2, 0));
}

/// The shared data a render left: the geometry the handlers hit-test against.
fn geometry_left_by_render(shared: &RefAny) -> Geometry {
    let mut probe = shared.clone();
    let guard = probe.downcast_ref::<TableShared>().expect("the shared data");
    guard.geo.clone()
}

#[test]
fn the_table_node_is_one_tab_stop_hosting_the_virtual_view_its_rows_are_rendered_into() {
    // The rows are the DOM of a VirtualView inside the table node, so the layout - not the app - decides
    // the box they are built for.
    let node = small().with_theme(UiTheme::Flat).dom();
    assert_eq!(node.root.get_tab_index(), Some(azul_core::dom::TabIndex::Auto), "one focus stop");
    let kids = node.children.as_ref();
    assert_eq!(kids.len(), 1, "the table node holds its rows' VirtualView and nothing else");
    assert!(kids[0].root.is_virtual_view_node(), "the node's child is a VirtualView");
}

/// The room the chrome around the table leaves is the layout's: at twice the text size the ribbon and the
/// status line take more and the box is shorter - and the app passed the same hint (400 x 300) both times.
/// The rows built are the ones that fit the box, and the last page ends inside it.
#[test]
fn the_rows_rendered_are_the_ones_that_fit_the_box_the_layout_gives_not_the_apps_hint() {
    // 56 px of header and filter row; the horizontal bar takes 12 px.
    for (height, whole) in [(300.0_f32, 8_u32), (200.0, 5), (120.0, 2)] {
        let mut hinted = small();
        hinted.view.top = 999_999;
        let shared = shared_of_table(hinted);
        let rows = render_in(&shared, 400.0, height);
        assert!(
            rows.root
                .get_ids_and_classes()
                .as_ref()
                .iter()
                .any(|c| matches!(c, IdOrClass::Class(name) if name.as_str() == ROWS_CLASS_NAME)),
            "the rows' root"
        );
        let geo = geometry_left_by_render(&shared);
        assert_eq!(geo.page_rows, whole, "{height} px: whole rows that fit");
        let last = *geo.rows.last().expect("rows are in view");
        assert_eq!(last.index, 999, "{height} px: the last row of the table is reachable");
        assert!(
            last.end() <= geo.body_bottom,
            "{height} px: the last row ends at {} inside the box, which ends at {}",
            last.end(),
            geo.body_bottom
        );
    }
}

/// A box the layout has not measured yet (no size) renders the table at the app's hint instead of nothing.
#[test]
fn a_box_with_no_size_renders_the_hint() {
    for (w, h) in [(0.0_f32, 0.0_f32), (f32::NAN, f32::NAN), (-5.0, -1.0)] {
        let shared = shared_of_table(small());
        let ret = render_ret(&shared, w, h);
        let geo = geometry_left_by_render(&shared);
        assert_eq!(geo.page_rows, 8, "the hint's 8 whole rows for a box of {w} x {h}");
        // the view reports the box it built for: a container with no height of its own gives the
        // view that size on the next pass, never nothing
        assert_eq!(
            (ret.materialized.size.width, ret.materialized.size.height),
            (400.0, 300.0),
            "the hint is the report of a box of {w} x {h}"
        );
    }
}

#[test]
fn the_table_is_one_focus_stop_with_the_grid_role_and_its_cells_carry_their_place() {
    let node = small().with_theme(UiTheme::Flat).dom();
    let info = node.root.get_accessibility_info().expect("a role");
    assert_eq!(info.role, AccessibilityRole::Grid);
    assert_eq!(info.accessibility_name.as_ref().map(|n| n.as_str()), Some("Orders"));
    assert_eq!(node.root.get_tab_index(), Some(azul_core::dom::TabIndex::Auto));
    // the cells are the VirtualView's: the rows' DOM
    let dom = rows_of(small().with_theme(UiTheme::Flat));
    let header = &dom.children.as_ref()[0].children.as_ref()[1];
    let h = header.root.get_accessibility_info().expect("a header role");
    assert_eq!(h.role, AccessibilityRole::ColumnHeader);
    assert_eq!(h.accessibility_name.as_ref().map(|n| n.as_str()), Some("Amount"));
    let filter = &dom.children.as_ref()[1].children.as_ref()[3];
    let f = filter.root.get_accessibility_info().expect("a filter role");
    let said = |n: &AzString| words::spoken(n, filter.root.fluent_args.as_deref(), "en-US");
    assert_eq!(f.accessibility_name.as_ref().map(said).as_deref(), Some("Filter City"));
    // Row 4 (child 2 + 4): its Amount cell, named by the column, its text
    // as its value.
    let cell = &dom.children.as_ref()[6].children.as_ref()[1];
    let c = cell.root.get_accessibility_info().expect("a cell role");
    assert_eq!(c.role, AccessibilityRole::GridCell);
    assert_eq!(c.accessibility_name.as_ref().map(|n| n.as_str()), Some("Amount"));
    assert_eq!(
        c.accessibility_value.as_ref().map(|v| v.as_str().to_string()),
        Some(format!("{:.2}", fixtures::amount(4)))
    );
    assert_eq!(c.row_index.into_option(), Some(5));
    assert_eq!(c.column_index.into_option(), Some(2));
}

/// The grid says it takes several rows (the bridge hands that to the screen reader), and every row of the app says whether it is
/// selected (`aria-selected` true or false), not the silence of a row that cannot be selected.
#[test]
fn the_grid_says_it_takes_several_rows_and_every_row_says_whether_it_is_selected() {
    let grid = small().with_theme(UiTheme::Flat).dom();
    let g = grid.root.get_accessibility_info().expect("a role");
    assert!(g.states.as_ref().contains(&AccessibilityState::Multiselectable));

    let mut view = DataTableView::create();
    view.selection.select_keys(U64Vec::from_vec(vec![1]));
    let dom = rows_of(small().with_view(view).with_theme(UiTheme::Flat));
    // the header row and the filter row, then the rows from position 0
    let states = |position: usize| {
        dom.children.as_ref()[2 + position]
            .root
            .get_accessibility_info()
            .expect("a row")
            .states
            .as_ref()
            .to_vec()
    };
    assert_eq!(states(0), vec![AccessibilityState::Unselected], "a row that is not selected says so");
    assert_eq!(states(1), vec![AccessibilityState::Selected], "the selected row");
    assert_eq!(states(2), vec![AccessibilityState::Unselected]);

    // past the end of a stale order there is no row to select
    let mut stale = DataTableView::create();
    stale.ordered = true;
    stale.order = U32Vec::from_vec(vec![0, 5000]);
    let dom = rows_of(small().with_view(stale).with_theme(UiTheme::Flat));
    let gone = dom.children.as_ref()[2 + 1].root.get_accessibility_info().expect("a row");
    assert!(gone.states.as_ref().is_empty(), "a position with no row is not selectable");
}

#[test]
fn a_header_click_sorts_a_small_table_at_once_and_the_header_says_so() {
    let t = small();
    let geo = geo_of(&t);
    let e = press(&t, &geo, Hit::Header(1), false, false, (0.0, 0.0)).expect("a sortable header");
    assert_eq!(e.kind, DataTableEventKind::Sort);
    assert_eq!(e.index, 1);
    assert!(e.view.is_sorting(), "the press asks; the handler brings the order");
    let plan = plan_of(&e.view, t.columns.as_slice());
    let view = order_now(&t, e.view, &plan);
    assert!(!view.is_sorting() && view.ordered);
    assert_eq!(view.shown_count(1000), 1000);
    let first = view.row_at(0, 1000).into_option().expect("a row");
    assert_eq!(fixtures::amount(first), 0.0, "the smallest amount first");

    let dom = rows_of(small().with_view(view).with_theme(UiTheme::Flat));
    let header = &dom.children.as_ref()[0].children.as_ref()[1];
    let h = header.root.get_accessibility_info().expect("a header role");
    assert_eq!(h.states.as_ref(), &[AccessibilityState::SortedAscending], "aria-sort");
    let mut seen = Vec::new();
    texts(header, &mut seen);
    // The title is the text; the arrow is an icon of the icon font, not a character: no face an
    // app bundles draws a triangle, and a character no face draws waits for the system fonts.
    assert_eq!(seen, vec!["Amount".to_string()]);
    assert!(
        header.children.as_ref().iter().any(
            |c| matches!(c.root.get_node_type(), NodeType::Icon(i) if i.as_str() == "arrow_drop_up")
        ),
        "an ascending column shows the triangle that points up"
    );
    let other = &dom.children.as_ref()[0].children.as_ref()[0];
    assert!(other.root.get_accessibility_info().expect("a role").states.as_ref().is_empty());
}

#[test]
fn a_big_table_sorts_off_the_ui_thread_and_says_so_meanwhile() {
    let log: Log = Arc::new(Mutex::new(Vec::new()));
    // A filter being typed on 100,000 rows: Backspace changes it.
    let mut v = DataTableView::create();
    v.set_filter(3, DataTableSortKind::Text, AzString::from("par"));
    let v = start_filter_edit(&v, 3).view;
    let big = logged(&log).with_row_count(100_000).with_view(v);
    let styled = StyledDom::create_from_dom(big.with_theme(UiTheme::Flat).dom());
    let table = nodes_with(&styled, TABLE_CLASS_NAME)[0];
    let (_, changes) = rv::press(&styled, id(table), K::Back, &[]).expect("the table hears keys");
    let events = events(&log);
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].kind, DataTableEventKind::Filter);
    assert_eq!(events[0].view.filter_text(3).as_str(), "pa");
    assert!(events[0].view.is_sorting(), "100,000 rows: the order comes later");
    assert!(
        changes.iter().any(|c| matches!(c, crate::callbacks::CallbackChange::AddTimer { .. })),
        "the job's timer reads the keys in slices"
    );
    let sorting = small()
        .with_row_count(100_000)
        .with_view(events[0].view.clone())
        .with_theme(UiTheme::Flat);
    let mut seen = Vec::new();
    texts(&rows_of(sorting.clone()), &mut seen);
    assert!(seen.iter().any(|t| t == "Sorting 100,000 rows..."), "{seen:?}");
    let node = sorting.dom();
    let info = node.root.get_accessibility_info().expect("a role");
    assert!(info.states.as_ref().contains(&AccessibilityState::Busy));
}

#[test]
fn a_typed_filter_on_a_small_table_shows_its_rows_at_once() {
    let log: Log = Arc::new(Mutex::new(Vec::new()));
    let mut v = DataTableView::create();
    v.set_filter(3, DataTableSortKind::Text, AzString::from("par"));
    let v = start_filter_edit(&v, 3).view;
    let styled = StyledDom::create_from_dom(logged(&log).with_view(v).with_theme(UiTheme::Flat).dom());
    let table = nodes_with(&styled, TABLE_CLASS_NAME)[0];
    let (update, changes) = rv::press(&styled, id(table), K::Back, &[]).expect("the table hears keys");
    assert_eq!(update, Update::RefreshDom);
    assert!(rv::prevented(&changes));
    let events = events(&log);
    let view = &events[0].view;
    assert!(!view.is_sorting(), "1,000 rows are filtered in the handler");
    assert_eq!(view.shown_count(1000), 333, "Paris: every third row");
    assert!((0..333).all(|p| view.row_at(p, 1000).into_option().is_some_and(|r| r % 3 == 1)));
    assert_eq!(view.edit, DataTableEditTarget::Filter, "the filter is still being typed");
}

#[test]
fn keys_on_the_table_node_reach_the_app_with_the_next_view() {
    let log: Log = Arc::new(Mutex::new(Vec::new()));
    let styled = StyledDom::create_from_dom(logged(&log).with_theme(UiTheme::Flat).dom());
    let table = nodes_with(&styled, TABLE_CLASS_NAME)[0];
    let (update, changes) = rv::press(&styled, id(table), K::Down, &[]).expect("the table hears keys");
    assert_eq!(update, Update::RefreshDom, "the app's answer is forwarded");
    assert!(rv::prevented(&changes), "the arrow is the table's");
    let events = events(&log);
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].kind, DataTableEventKind::Select);
    assert_eq!(events[0].view.cursor_row().into_option(), Some(0), "the first row");
    let (_, changes) = rv::press(&styled, id(table), K::Q, &[]).expect("the handler runs");
    assert!(!rv::prevented(&changes), "a letter is typed text, not a key the table takes");
}

/// The window's keyboard state with the keys in `held` down.
fn keyboard_with(held: &[K]) -> azul_core::window::KeyboardState {
    azul_core::window::KeyboardState {
        pressed_virtual_keycodes: held.to_vec().into(),
        ..azul_core::window::KeyboardState::default()
    }
}

#[test]
fn the_chord_of_space_is_the_control_key_on_every_platform_and_the_other_chords_follow_the_host() {
    // A Mac: Cmd is the primary key, and Cmd+Space is Spotlight. Only the Control key makes the Space chord.
    assert!(!key_chord_ctrl(&keyboard_with(&[K::LWin, K::Space]), K::Space, true), "Cmd+Space is Spotlight");
    assert!(key_chord_ctrl(&keyboard_with(&[K::LControl, K::Space]), K::Space, true), "Control+Space");
    assert!(key_chord_ctrl(&keyboard_with(&[K::RControl, K::Space]), K::Space, true), "the right Control key too");
    // Every other chord is the host's primary key's: Cmd on a Mac ...
    assert!(key_chord_ctrl(&keyboard_with(&[K::LWin, K::C]), K::C, true));
    assert!(!key_chord_ctrl(&keyboard_with(&[K::LControl, K::C]), K::C, true), "Control+C is no copy on a Mac");
    // ... Ctrl elsewhere, where Space is the same Control key.
    assert!(key_chord_ctrl(&keyboard_with(&[K::LControl, K::C]), K::C, false));
    assert!(!key_chord_ctrl(&keyboard_with(&[K::LWin, K::C]), K::C, false));
    assert!(key_chord_ctrl(&keyboard_with(&[K::LControl, K::Space]), K::Space, false));
    assert!(!key_chord_ctrl(&keyboard_with(&[K::LWin, K::Space]), K::Space, false), "Win+Space is the input switch");
    assert!(!key_chord_ctrl(&keyboard_with(&[K::Space]), K::Space, false));
}

/// Space pressed on the table node with `held` down: the events the app heard, and whether the table took the key.
fn space_on_the_table(boxes: bool, held: &[K]) -> (Vec<DataTableEvent>, bool) {
    let log: Log = Arc::new(Mutex::new(Vec::new()));
    let mut t = logged(&log).with_row_checkboxes(boxes);
    // The cursor alone on the first row (Ctrl+Down keeps the selection): nothing is selected yet.
    t.view = table_key(&t, &geo_of(&t), K::Down, false, true).expect("the cursor lands on the first row").view;
    assert!(t.view.selection.is_empty());
    let styled = StyledDom::create_from_dom(t.with_theme(UiTheme::Flat).dom());
    let table = nodes_with(&styled, TABLE_CLASS_NAME)[0];
    let (_, changes) = rv::press(&styled, id(table), K::Space, held).expect("the table hears keys");
    (events(&log), rv::prevented(&changes))
}

#[test]
fn space_with_the_control_key_toggles_the_row_and_with_cmd_or_win_it_does_nothing() {
    for boxes in [false, true] {
        for control in [K::LControl, K::RControl] {
            let (heard, taken) = space_on_the_table(boxes, &[control]);
            assert_eq!(heard.len(), 1, "Control+Space toggles the cursor's row (boxes: {boxes})");
            assert_eq!(heard[0].kind, DataTableEventKind::Select);
            assert_eq!(heard[0].view.selection.keys.as_slice(), &[0]);
            assert!(taken);
        }
        // Cmd on a Mac, the Win key elsewhere: the system's chord. The table hears nothing and leaves the key alone,
        // whether or not it has boxes (a box takes a plain Space) and whether or not Control is held with it.
        for held in [&[K::LWin][..], &[K::RWin], &[K::LControl, K::LWin]] {
            let (heard, taken) = space_on_the_table(boxes, held);
            assert!(heard.is_empty(), "{held:?} + Space toggles nothing (boxes: {boxes})");
            assert!(!taken, "{held:?} + Space is not the table's key (boxes: {boxes})");
        }
    }
    // A plain Space is the key of a box, and a typed character in a table without boxes.
    let (heard, taken) = space_on_the_table(true, &[]);
    assert_eq!(heard.len(), 1, "Space ticks the row of the cursor in a table with boxes");
    assert!(taken);
    let (heard, taken) = space_on_the_table(false, &[]);
    assert!(heard.is_empty() && !taken, "Space is typed text in a table without boxes");
}

#[test]
fn the_arrows_pages_and_home_end_move_the_cursor_and_shift_extends_the_selection() {
    let mut t = small();
    let key = |t: &DataTable, k: K, shift: bool, ctrl: bool| {
        let geo = geo_of(t);
        table_key(t, &geo, k, shift, ctrl).expect("a key the table takes").view
    };
    t.view = key(&t, K::Down, false, false);
    t.view = key(&t, K::Down, false, false);
    assert_eq!(t.view.cursor_row().into_option(), Some(1));
    t.view = key(&t, K::Down, true, false);
    t.view = key(&t, K::Down, true, false);
    assert_eq!(t.view.selection.keys.as_slice(), &[1, 2, 3], "Shift extends from the anchor");
    t.view = key(&t, K::Down, false, true);
    assert_eq!(t.view.cursor_row().into_option(), Some(4), "Ctrl moves the cursor alone");
    assert_eq!(t.view.selection.keys.as_slice(), &[1, 2, 3]);
    t.view = key(&t, K::PageDown, false, false);
    assert_eq!(t.view.cursor_row().into_option(), Some(12), "a page is 8 rows");
    t.view = key(&t, K::End, false, true);
    assert_eq!(t.view.cursor_row().into_option(), Some(999), "Ctrl+End: the last row");
    assert_eq!(t.view.top, 992, "scrolled to show it");
    t.view = key(&t, K::Home, false, true);
    assert_eq!(t.view.cursor_row().into_option(), Some(0));
    assert_eq!(t.view.top, 0);
    t.view = key(&t, K::End, false, false);
    assert_eq!(t.view.active_column, 4, "End: the last column");
    assert_eq!(t.view.left_column, 1, "scrolled right to show it");
    t.view = key(&t, K::Left, false, false);
    assert_eq!(t.view.active_column, 3);
    t.view = key(&t, K::A, false, true);
    assert_eq!(t.view.selection.len(), 1000, "Ctrl+A: every row shown");
}

#[test]
fn the_keys_walk_the_rows_in_the_order_they_show() {
    let mut t = small();
    let mut v = DataTableView::create();
    v.click_sort(1, false);
    v.click_sort(1, false); // Amount descending
    let plan = plan_of(&v, t.columns.as_slice());
    t.view = order_now(&t, v, &plan);
    let geo = geo_of(&t);
    let top = t.view.row_at(0, 1000).into_option().expect("a row");
    let second = t.view.row_at(1, 1000).into_option().expect("a row");
    t.view = table_key(&t, &geo, K::Down, false, false).expect("down").view;
    assert_eq!(t.view.cursor_row().into_option(), Some(top), "Down starts at the first row SHOWN");
    t.view = table_key(&t, &geo, K::Down, true, false).expect("shift down").view;
    let mut want = [u64::from(top), u64::from(second)];
    want.sort_unstable();
    assert_eq!(t.view.selection.keys.as_slice(), &want[..], "Shift takes the rows between, as shown");
}

#[test]
fn a_click_selects_a_row_shift_extends_and_ctrl_toggles() {
    let t = small();
    let v = click_select(&t, &t.view, 2, false, false);
    assert_eq!(v.selection.keys.as_slice(), &[2]);
    let v = click_select(&t, &v, 5, true, false);
    assert_eq!(v.selection.keys.as_slice(), &[2, 3, 4, 5]);
    let v = click_select(&t, &v, 3, false, true);
    assert_eq!(v.selection.keys.as_slice(), &[2, 4, 5]);
}

#[test]
fn f2_edits_the_cursor_cell_and_enter_keeps_the_edit_through_on_edit() {
    // F2 on an editable cell opens it with its text.
    let mut t = small();
    let geo = geo_of(&t);
    t.view = table_key(&t, &geo, K::Down, false, false).expect("down").view;
    t.view.active_column = 1;
    let e = table_key(&t, &geo, K::F2, false, false).expect("F2 edits");
    assert_eq!(e.kind, DataTableEventKind::EditStart);
    assert_eq!(e.view.edit, DataTableEditTarget::Cell);
    assert_eq!(e.view.edit_text.as_str(), format!("{:.2}", fixtures::amount(0)));
    assert_eq!(e.cell, DataTableCellRef::create(0, 1));
    // F2 on a read-only column does nothing; Enter opens the row.
    t.view.active_column = 0;
    assert!(table_key(&t, &geo, K::F2, false, false).is_none());
    let e = table_key(&t, &geo, K::Return, false, false).expect("Enter activates");
    assert_eq!(e.kind, DataTableEventKind::Activate);
    assert_eq!(e.cell, DataTableCellRef::create(0, 0));
}

extern "C" fn refuse_negative(_: RefAny, _: CallbackInfo, edit: DataTableEdit) -> DataTableEditResult {
    if edit.text.as_str().starts_with('-') {
        DataTableEditResult::create_refused(AzString::from("An amount is never negative."))
    } else {
        DataTableEditResult::create_accepted()
    }
}

#[test]
fn the_app_validates_an_edit_and_a_refused_one_stays_open() {
    let editing = |text: &str| {
        let e = start_cell_edit(&DataTableView::create(), 3, 1, text);
        e.view
    };
    for (text, kept) in [("-5", false), ("12.50", true)] {
        let log: Log = Arc::new(Mutex::new(Vec::new()));
        let t = logged(&log)
            .with_on_edit(RefAny::new(()), refuse_negative as DataTableOnEditCallbackType)
            .with_view(editing(text));
        let styled = StyledDom::create_from_dom(t.with_theme(UiTheme::Flat).dom());
        let table = nodes_with(&styled, TABLE_CLASS_NAME)[0];
        rv::press(&styled, id(table), K::Return, &[]).expect("the table hears keys");
        let events = events(&log);
        assert_eq!(events.len(), 1);
        if kept {
            assert_eq!(events[0].kind, DataTableEventKind::EditCommit);
            assert_eq!(events[0].text.as_str(), "12.50");
            assert_eq!(events[0].cell, DataTableCellRef::create(3, 1));
            assert!(!events[0].view.is_editing());
        } else {
            assert_eq!(events[0].kind, DataTableEventKind::EditRefused);
            assert_eq!(events[0].text.as_str(), "An amount is never negative.");
            assert!(events[0].view.is_editing(), "the edit stays open to be fixed");
        }
    }
}

#[test]
fn escape_cancels_an_edit_and_the_caret_keys_edit_the_line() {
    let t = small().with_view(start_cell_edit(&DataTableView::create(), 3, 1, "12.5").view);
    let e = cell_edit_key(&t, K::Back, false).expect("a caret key").expect("an edit");
    assert_eq!(e.view.edit_text.as_str(), "12.");
    let e = cell_edit_key(&t, K::Home, false).expect("a caret key").expect("an edit");
    assert_eq!(e.view.edit_cursor, 0);
    let e = cell_edit_key(&t, K::Escape, false).expect("Escape").expect("a cancel");
    assert_eq!(e.kind, DataTableEventKind::EditCancel);
    assert!(!e.view.is_editing());
    assert_eq!(cell_edit_key(&t, K::Tab, true), Some(Err(-1)), "Shift+Tab keeps it and moves left");
    assert_eq!(line_edit("abc", 1, K::Delete), Some((String::from("ac"), 1)));
    assert_eq!(line_edit("abc", 3, K::Right), Some((String::from("abc"), 3)));
    assert_eq!(line_edit("abc", 0, K::Back), Some((String::from("abc"), 0)));
    assert_eq!(line_edit("abc", 1, K::Q), None);
}

#[test]
fn an_edit_shows_its_text_and_caret_over_the_cell() {
    let t = small().with_view(start_cell_edit(&DataTableView::create(), 2, 1, "7.25").view);
    let styled = StyledDom::create_from_dom(rows_of(t.with_theme(UiTheme::Flat)));
    assert_eq!(nodes_with(&styled, EDITOR_CLASS_NAME).len(), 1);
    assert_eq!(nodes_with(&styled, CARET_CLASS_NAME).len(), 1);
    assert_eq!(nodes_with(&styled, CURSOR_CLASS_NAME).len(), 0, "the editor stands for the cursor");
}

#[test]
fn a_point_hits_a_header_its_edge_a_filter_a_cell_or_a_scroll_bar() {
    let geo = geo_of(&small());
    assert_eq!(hit_test(&geo, 50.0, 10.0), Hit::Header(0));
    assert_eq!(hit_test(&geo, 118.5, 10.0), Hit::HeaderEdge(0));
    assert_eq!(hit_test(&geo, 121.0, 10.0), Hit::HeaderEdge(0), "the grip reaches into the next column");
    assert_eq!(hit_test(&geo, 150.0, 40.0), Hit::Filter(1));
    assert_eq!(hit_test(&geo, 150.0, 56.0 + 26.0 * 2.0 + 3.0), Hit::Cell(2, 1));
    assert_eq!(hit_test(&geo, 393.0, 60.0), Hit::RowsThumb, "the thumb sits at the top");
    assert_eq!(hit_test(&geo, 393.0, 280.0), Hit::RowsTrack(true));
    assert_eq!(hit_test(&geo, 395.0, 295.0), Hit::Nothing, "the corner between the bars");
}

#[test]
fn the_wheel_and_the_track_scroll_whole_rows_and_a_thumb_drag_reaches_the_end() {
    let t = small();
    let geo = geo_of(&t);
    let v = scroll_by(&t, &geo, 3, 0);
    assert_eq!(v.top, 3);
    let v = scroll_by(&t, &geo, -10, 5);
    assert_eq!((v.top, v.left_column), (0, 1), "kept in range");
    let e = press(&t, &geo, Hit::RowsTrack(true), false, false, (0.0, 0.0)).expect("a page");
    assert_eq!(e.view.top, 8);

    let grab = press(&t, &geo, Hit::RowsThumb, false, false, (393.0, 60.0)).expect("a drag");
    assert_eq!(grab.view.drag.kind, DataTableDragKind::ScrollRows);
    let dragging = small().with_view(grab.view);
    let e = drag_move(&dragging, &geo, None, (393.0, 400.0)).expect("a scroll");
    assert_eq!(e.view.top, geo.max_top, "dragged past the end: the last page");
    let end = drag_end(&small().with_view(e.view)).expect("a release");
    assert_eq!(end.view.drag.kind, DataTableDragKind::None);
}

#[test]
fn a_resize_drag_previews_the_width_and_the_release_keeps_it_in_the_view() {
    let t = small();
    let geo = geo_of(&t);
    let grab = press(&t, &geo, Hit::HeaderEdge(0), false, false, (120.0, 10.0)).expect("a grip");
    let t = small().with_view(grab.view);
    let e = drag_move(&t, &geo, None, (170.0, 10.0)).expect("a wider column");
    assert_eq!(e.view.drag.size, 170.0);
    let preview = small().with_view(e.view.clone());
    assert_eq!(geo_of(&preview).columns[0].size, 170.0, "drawn at the dragged width");
    let end = drag_end(&preview).expect("a release");
    assert_eq!(end.kind, DataTableEventKind::ResizeColumn);
    assert_eq!((end.index, end.size), (0, 170.0));
    assert_eq!(geo_of(&small().with_view(end.view)).columns[0].size, 170.0, "kept");
    let narrow = drag_move(&t, &geo, None, (0.0, 10.0)).expect("narrower");
    assert_eq!(narrow.view.drag.size, MIN_COLUMN_PX);
}

#[test]
fn a_double_click_edits_an_editable_cell_and_opens_any_other_row() {
    let t = small();
    let e = double_click(&t, Hit::Cell(4, 2)).expect("an edit");
    assert_eq!(e.kind, DataTableEventKind::EditStart);
    assert_eq!((e.view.edit_row, e.view.edit_column), (4, 2));
    let e = double_click(&t, Hit::Cell(4, 0)).expect("an activation");
    assert_eq!(e.kind, DataTableEventKind::Activate);
    assert!(double_click(&small().with_read_only(true), Hit::Cell(4, 2))
        .is_some_and(|e| e.kind == DataTableEventKind::Activate), "a read-only table never edits");
}

#[test]
fn copy_puts_the_titles_and_the_selected_rows_in_their_shown_order() {
    let mut t = small();
    t.view = click_select(&t, &t.view, 2, false, false);
    t.view = click_select(&t, &t.view, 3, true, false);
    let copied = copied_rows(&t);
    assert_eq!((copied.copied(), copied.selected), (2, 2));
    let rows = copied.rows;
    assert_eq!(rows.len(), 3, "the titles and two rows");
    assert_eq!(rows[0], vec!["Name", "Amount", "Date", "City", "Code"]);
    assert_eq!(rows[1][4], "C0002");
    assert_eq!(rows[2][4], "C0003");
    assert!(copied_rows(&small()).rows.is_empty(), "nothing selected, no cursor: nothing");
}

#[test]
fn a_filter_that_leaves_nothing_says_so() {
    let mut v = DataTableView::create();
    v.set_filter(3, DataTableSortKind::Text, AzString::from("=nowhere"));
    let plan = plan_of(&v, small().columns.as_slice());
    let v = order_now(&small(), v, &plan);
    assert_eq!(v.shown_count(1000), 0);
    let dom = rows_of(small().with_view(v).with_theme(UiTheme::Flat));
    let mut seen = Vec::new();
    texts(&dom, &mut seen);
    assert!(seen.iter().any(|t| t == "No rows match the filters"), "{seen:?}");
    assert!(geo_of(&small()).vbar.is_some());
}

// ---- rows that change: the order follows them ----

/// The app's rows in the tests of a table whose rows change: one amount
/// each, in column 1 ("Amount", a Number column); column 0 names the row.
struct Amounts(Vec<f64>);

extern "C" fn amount_cells(mut data: RefAny, at: DataTableCellRef) -> DataTableCell {
    let Some(rows) = data.downcast_ref::<Amounts>() else {
        return DataTableCell::empty();
    };
    match (at.column, rows.0.get(at.row as usize)) {
        (0, Some(_)) => DataTableCell::create_text(AzString::from(format!("R{}", at.row))),
        (1, Some(v)) => DataTableCell::create(AzString::from(format!("{v:.2}")), *v),
        _ => DataTableCell::empty(),
    }
}

/// A table over `amounts` (every row of it in view) showing `view`.
fn amounts_table(amounts: &[f64], view: DataTableView) -> DataTable {
    let columns = DataTableColumnVec::from_vec(vec![
        DataTableColumn::create(AzString::from_const_str("Row"), 80.0, DataTableSortKind::Text),
        DataTableColumn::create(AzString::from_const_str("Amount"), 90.0, DataTableSortKind::Number),
    ]);
    DataTable::create(columns, u32::try_from(amounts.len()).expect("a few rows"))
        .with_viewport(400.0, 300.0)
        .with_data_source(
            RefAny::new(Amounts(amounts.to_vec())),
            amount_cells as DataTableDataSourceCallbackType,
        )
        .with_view(view)
}

/// The app's rows the table shows as it is built, top to bottom.
fn shown_rows(t: DataTable) -> Vec<u32> {
    resolve(t).rows.iter().filter_map(|r| r.row).collect()
}

/// The order `view`'s query makes of `amounts`, as the handlers make it.
fn ordered_over(amounts: &[f64], view: DataTableView) -> DataTableView {
    let t = amounts_table(amounts, view);
    let plan = plan_of(&t.view, t.columns.as_slice());
    order_now(&t, t.view.clone(), &plan)
}

/// A view sorted by the amount (column 1), `direction`.
fn by_amount(direction: DataTableSortDirection) -> DataTableView {
    let mut v = DataTableView::create();
    v.set_sort(DataTableSortKeyVec::from_vec(vec![DataTableSortKey::create(1, direction)]));
    v
}

/// A refresh brings two rows and changes a value: the app says its rows
/// changed (`invalidate_order`) and the table's next build shows every row
/// in the order the view's sort makes of the NEW rows - not the old order,
/// which knew four rows and left the new ones out.
#[test]
fn rows_that_change_are_shown_in_the_order_the_views_sort_makes_of_them() {
    let first = [5.0, 1.0, 7.0, 3.0];
    let refreshed = [5.0, 9.0, 7.0, 3.0, 8.0, 0.5];
    let sorted = ordered_over(&first, by_amount(DataTableSortDirection::Descending));
    assert_eq!(sorted.order.as_slice(), &[2, 0, 3, 1], "7, 5, 3, 1");

    let mut view = sorted;
    view.invalidate_order();
    assert!(view.is_sorting(), "the order was made of other rows");
    assert_eq!(
        shown_rows(amounts_table(&refreshed, view)),
        vec![1, 4, 2, 0, 3, 5],
        "9, 8, 7, 5, 3, 0.5: every row, by the sort the view keeps"
    );

    let mut up = ordered_over(&first, by_amount(DataTableSortDirection::Ascending));
    up.invalidate_order();
    assert_eq!(
        shown_rows(amounts_table(&refreshed, up)),
        vec![5, 3, 0, 2, 4, 1],
        "0.5, 3, 5, 7, 8, 9: ascending stays ascending"
    );
}

/// A filter is a query too: the rows that pass it are found again among
/// the new rows.
#[test]
fn a_filter_is_applied_again_to_rows_that_change() {
    let mut v = DataTableView::create();
    v.set_filter(1, DataTableSortKind::Number, AzString::from(">4"));
    let mut view = ordered_over(&[5.0, 1.0, 7.0, 3.0], v);
    assert_eq!(view.order.as_slice(), &[0, 2]);
    view.invalidate_order();
    assert_eq!(
        shown_rows(amounts_table(&[5.0, 9.0, 7.0, 3.0, 8.0, 0.5], view)),
        vec![0, 1, 2, 4],
        "the rows over 4, in the app's order"
    );
}

/// A refresh is not a new query: the scroll position, the selection and
/// the sort stay where the user left them, and the old order shows until
/// the new one is made. A view without a sort or a filter shows the app's
/// order, which is always current: nothing to wait for.
#[test]
fn invalidating_the_order_keeps_the_scroll_position_the_selection_and_the_sort() {
    let mut v = ordered_over(&[5.0, 1.0, 7.0, 3.0], by_amount(DataTableSortDirection::Descending));
    v.top = 2;
    v.selection.select_keys(U64Vec::from_vec(vec![0, 3]));
    let before = v.clone();
    v.invalidate_order();
    assert_eq!(v.top, before.top, "the scroll position stays");
    assert_eq!(v.selection, before.selection, "the selection stays");
    assert_eq!(v.sort, before.sort, "the sort stays");
    assert_eq!(v.order, before.order, "the old order shows until the new one is made");
    assert_ne!(v.query_serial, before.query_serial, "an order job for the old rows is dropped");

    let mut plain = DataTableView::create();
    plain.invalidate_order();
    assert!(!plain.is_sorting() && !plain.ordered, "the app's order: nothing to wait for");
}

/// The app sets a sort itself (a saved view, its own "Sort by amount"
/// button) without starting the query: a table of up to
/// `DATA_TABLE_SYNC_ROWS` rows shows that order at its next build, as a
/// header click would have - never "Sorting..." over the app's order.
#[test]
fn a_small_table_shows_a_sort_the_app_set_itself_at_its_next_build() {
    let view = by_amount(DataTableSortDirection::Descending);
    assert!(view.is_sorting(), "nothing ordered it yet");
    let resolved = resolve(small().with_view(view.clone()));
    assert!(!resolved.table.view.is_sorting(), "ordered at the build");
    let first = resolved.rows[0].row.expect("a row in view");
    assert_eq!(fixtures::amount(first), 25.0, "the biggest amount first");
    let dom = rows_of(small().with_view(view).with_theme(UiTheme::Flat));
    let mut seen = Vec::new();
    texts(&dom, &mut seen);
    assert!(!seen.iter().any(|t| t.starts_with("Sorting")), "{seen:?}");
}

/// An app's callback that starts the query of the table it carries.
extern "C" fn query_now(mut data: RefAny, mut info: CallbackInfo) -> Update {
    if let Some(t) = data.downcast_ref::<DataTable>() {
        t.start_query(&mut info);
    }
    Update::DoNothing
}

/// A table of more rows than a build orders: after the app's rows changed
/// it shows the old order and says it is sorting, and the app's
/// `start_query` (in any of its callbacks) starts the job that reads the
/// new rows' keys - before `invalidate_order` it had nothing to start.
#[test]
fn a_big_table_whose_rows_changed_is_ordered_again_through_start_query() {
    let rows: u32 = 100_000;
    let view = by_amount(DataTableSortDirection::Ascending);
    let serial = view.query_serial;
    let mut view = view.with_order(serial, (0..rows).collect());
    assert!(!view.is_sorting());
    view.invalidate_order();
    let big = small().with_row_count(rows).with_view(view);
    let mut seen = Vec::new();
    texts(&rows_of(big.clone().with_theme(UiTheme::Flat)), &mut seen);
    assert!(seen.iter().any(|t| t == "Sorting 100,000 rows..."), "{seen:?}");

    let caller = Dom::create_div().with_callback(
        EventFilter::Hover(HoverEventFilter::Click),
        RefAny::new(big),
        azul_core::callbacks::CoreCallback {
            cb: query_now as usize,
            ctx: azul_core::refany::OptionRefAny::None,
        },
    );
    let styled = StyledDom::create_from_dom(caller);
    let click = EventFilter::Hover(HoverEventFilter::Click);
    let (_, changes) = rv::fire(&styled, id(NodeId::new(0)), click).expect("the app's callback runs");
    assert!(
        changes.iter().any(|c| matches!(c, crate::callbacks::CallbackChange::AddTimer { .. })),
        "the order job's timer reads the new rows' keys"
    );
}

#[test]
fn a_table_without_a_theme_follows_the_app_theme_and_declares_its_structure_once() {
    checks::assert_follows_the_app_theme(
        "data_table",
        || small().dom(),
        |t: UiTheme| small().with_theme(t).dom(),
    );
    // the rows its VirtualView renders are built under the same app theme
    checks::assert_follows_the_app_theme(
        "data_table (rows)",
        || rows_of(small()),
        |t: UiTheme| rows_of(small().with_theme(t)),
    );
    for theme in checks::BOTH {
        let dom = checks::under(theme, || small().dom());
        theme_checks::assert_structure_is_shared(&format!("data_table built for {}", theme.name()), &dom, &[]);
        let rows = checks::under(theme, || rows_of(small()));
        theme_checks::assert_structure_is_shared(&format!("data_table rows built for {}", theme.name()), &rows, &[]);
    }
}

/// A flora table is flora's ledger, as flora's list view is: the column
/// titles are flora's capitals in the intro ink on the raised paper face,
/// every other row lies on flora.css's table stripe (`--fl-strip` by day;
/// the surface tone at night, where the strip token sits two steps off the
/// night paper), and a selected row is flora's selection - the soft wash in
/// the deep tone by day, the stone in the paper ink at night. The titles
/// were semibold mixed case on the strip, the stripes the faint surface
/// tone, and a selected row kept the plain ink.
#[test]
fn a_flora_table_heads_its_columns_in_capitals_and_stripes_and_selects_as_flora_does() {
    use azul_css::{
        dynamic_selector::{CssPropertyWithConditions, DynamicSelector, ModeCondition},
        props::{
            basic::color::ColorU,
            property::{CssProperty, CssPropertyType},
            style::text::StyleTextTransform,
        },
    };

    use crate::widgets::themes::flora;

    /// The last declaration of `ty` that holds at rest by day or at night.
    fn at_rest(props: &[CssPropertyWithConditions], ty: CssPropertyType, dark: bool) -> Option<CssProperty> {
        props
            .iter()
            .filter(|p| {
                p.property.get_type() == ty
                    && p.apply_if.as_ref().iter().all(|c| match c {
                        DynamicSelector::Mode(ModeCondition::Dark) => dark,
                        DynamicSelector::Mode(ModeCondition::Light) => !dark,
                        _ => false,
                    })
            })
            .map(|p| p.property.clone())
            .next_back()
    }
    fn ink(props: &[CssPropertyWithConditions], dark: bool) -> Option<ColorU> {
        match at_rest(props, CssPropertyType::TextColor, dark)? {
            CssProperty::TextColor(v) => v.get_property().map(|c| c.inner),
            _ => None,
        }
    }
    fn fill(props: &[CssPropertyWithConditions], dark: bool) -> Option<ColorU> {
        at_rest(props, CssPropertyType::BackgroundContent, dark).and_then(|p| theme_checks::bg_color(&p))
    }

    let dom = rows_of(small().with_theme(UiTheme::Flora));
    let header = theme_checks::find(&dom, HEADER_CLASS_NAME).expect("a column title");
    assert!(
        matches!(
            theme_checks::resolve(header, CssPropertyType::TextTransform, false, None),
            Some(CssProperty::TextTransform(v)) if v.get_property() == Some(&StyleTextTransform::Uppercase)
        ),
        "a column title is set in capitals"
    );
    assert_eq!(theme_checks::text_color(header, false), Some(flora::LIGHT_INTRO));
    assert_eq!(theme_checks::text_color(header, true), Some(flora::DARK_INTRO));
    assert_eq!(
        theme_checks::resolve(header, CssPropertyType::BackgroundContent, false, None)
            .map(|p| theme_checks::bg_layers(&p)),
        Some(vec![flora::RAISED_FACE_LIGHT]),
        "the raised paper face"
    );

    let look = flora::data_table_look();
    assert_eq!(fill(&look.row_alternate, false), Some(flora::LIGHT_STRIP), "the table stripe");
    assert_eq!(fill(&look.row_alternate, true), Some(flora::DARK_SUR));
    assert_eq!(ink(&look.row_selected, false), Some(flora::LIGHT_DEEP), "the selection's ink");
    assert_eq!(ink(&look.row_selected, true), Some(flora::DARK_ON_ACC));
}

// ---- icon cells, the context menu, rows dragged out ----

extern "C" fn file_cells(_: RefAny, at: DataTableCellRef) -> DataTableCell {
    match at.column {
        0 => DataTableCell::create_text(AzString::from(alloc::format!("File {}.pdf", at.row)))
            .with_icon(AzString::from("picture_as_pdf")),
        _ => DataTableCell::create_text(AzString::from("x")),
    }
}

/// A file list's Name column shows each file's type icon before its name.
#[test]
fn a_cell_with_an_icon_shows_the_glyph_before_its_text() {
    fn first_icon_cell(node: &Dom) -> Option<&Dom> {
        let kids = node.children.as_ref();
        if kids.len() >= 2
            && matches!(kids[0].root.get_node_type(), NodeType::Icon(i) if i.as_str() == "picture_as_pdf")
        {
            return Some(node);
        }
        kids.iter().find_map(first_icon_cell)
    }
    let t = small().with_data_source(RefAny::new(()), file_cells as DataTableDataSourceCallbackType);
    let dom = rows_of(t.with_theme(UiTheme::Flat));
    let cell = first_icon_cell(&dom).expect("a cell starting with its icon");
    let mut words = Vec::new();
    texts(&cell.children.as_ref()[1], &mut words);
    assert_eq!(words, vec![String::from("File 0.pdf")], "the text after the icon");
}

/// A right click on a row not selected selects it alone and asks for a
/// menu; on a selected row the selection stays; on empty space it goes.
/// The Menu key asks for the cursor's cell.
#[test]
fn a_right_click_or_the_menu_key_asks_for_a_context_menu() {
    let t = small();
    let selected = click_select(&t, &t.view, 1, false, false);
    let t = t.with_view(selected.clone());
    let e = context_menu_at(&t, Hit::Cell(3, 2), (50.0, 120.0), (50.0, 120.0), false, false).expect("a menu");
    assert_eq!(e.kind, DataTableEventKind::ContextMenu);
    let row = t.view.row_at(3, t.row_count).into_option().expect("a row shown at 3");
    assert_eq!(e.cell, DataTableCellRef::create(row, 2));
    assert_eq!(e.view.selection.keys.as_slice(), &[u64::from(row)], "the row alone");
    assert_eq!((e.x, e.y), (50.0, 120.0));
    let kept = context_menu_at(&t, Hit::Cell(1, 0), (5.0, 5.0), (5.0, 5.0), false, false).expect("a menu");
    assert_eq!(kept.view.selection.keys.as_slice(), selected.selection.keys.as_slice(), "a selected row keeps it");
    let empty = context_menu_at(&t, Hit::Nothing, (5.0, 500.0), (5.0, 500.0), false, false).expect("a menu for the table");
    assert!(empty.view.selection.is_empty());
    assert_eq!(empty.cell.row, u32::MAX);
    let geo = geometry(&t);
    let key = table_key(&t, &geo, K::Apps, false, false).expect("the Menu key");
    assert_eq!(key.kind, DataTableEventKind::ContextMenu);
}

/// A finger has no right button: a touch held on a row asks for the same
/// menu the right click does (a phone's quick-action sheet), so the table
/// listens for the long press as it listens for the right button's release.
#[test]
fn a_long_press_asks_for_the_context_menu_as_a_right_click_does() {
    let callbacks = table_callbacks(&RefAny::new(()));
    let listens = |filter: HoverEventFilter| callbacks.iter().any(|c| c.event == EventFilter::Hover(filter));
    assert!(listens(HoverEventFilter::RightMouseUp), "the right button");
    assert!(listens(HoverEventFilter::LongPress), "the finger held on a row");
    // one handler each: the long press does not run twice for one touch
    let long = callbacks
        .iter()
        .filter(|c| c.event == EventFilter::Hover(HoverEventFilter::LongPress))
        .count();
    assert_eq!(long, 1);
}

/// A file list's rows drag out: a press on a selected row keeps the
/// selection until the release, a drag from a row carries the selected
/// rows and tells the app.
#[test]
fn rows_dragged_out_carry_the_selected_rows_and_tell_the_app() {
    let log: Log = Arc::new(Mutex::new(Vec::new()));
    let t = logged(&log).with_rows_draggable(true);
    let v = click_select(&t, &t.view, 1, false, false);
    let v = click_select(&t, &v, 2, false, true);
    let t = t.with_view(v);
    let geo = geometry(&t);
    let e = press(&t, &geo, Hit::Cell(2, 0), false, false, (0.0, 0.0)).expect("a press");
    assert_eq!(e.view.selection.len(), 2, "the selection stays for a drag out");
    assert_eq!(e.view.drag.kind, DataTableDragKind::Pending);
    let up = drag_end(&t.clone().with_view(e.view)).expect("the release");
    assert_eq!(up.view.selection.len(), 1, "a release without a drag: that row alone");

    // the rows as the table's VirtualView renders them: a row carries the table's state itself (the table node is no parent of a row)
    let shared = shared_of_table(t.with_theme(UiTheme::Flat));
    let styled = StyledDom::create_from_dom(render_in(&shared, 600.0, 400.0));
    let rows = nodes_with(&styled, ROW_CLASS_NAME);
    let source = rows
        .iter()
        .copied()
        .find(|n| {
            styled.node_data.as_ref()[n.index()]
                .get_callbacks()
                .as_ref()
                .iter()
                .any(|cb| cb.event == EventFilter::Hover(HoverEventFilter::DragStart))
        })
        .expect("a draggable row");
    let (_, changes) = rv::fire(&styled, id(source), EventFilter::Hover(HoverEventFilter::DragStart))
        .expect("a drag source");
    assert!(changes.iter().any(|c| matches!(
        c,
        crate::callbacks::CallbackChange::SetDragData { mime_type, .. }
            if mime_type.as_str() == DATA_TABLE_DRAG_MIME
    )));
    assert!(events(&log).iter().any(|e| e.kind == DataTableEventKind::DragStart));
}

/// A cell without a number holds NaN (`empty()`, `create_text`), the one value the derived `==`
/// calls unequal to itself: a blank cell was not equal to its own clone, and so not to another
/// blank cell. The C API's `AzDataTableCell_partialEq` is this `==`; the generated conformance
/// program found it (its derive round-trip: "a clone is not PartialEq-equal").
#[test]
fn a_blank_cell_equals_its_clone_and_every_other_blank_cell() {
    let blanks = [
        DataTableCell::empty(),
        DataTableCell::default(),
        DataTableCell::create_text(AzString::from("a text cell")),
        DataTableCell::create(AzString::from(""), f64::NAN),
        // A NaN of another sign and payload is the same blank: the order treats every NaN so.
        DataTableCell::create(AzString::from("a text cell"), f64::from_bits(0xFFF8_0000_0000_0001)),
    ];
    for blank in &blanks {
        assert!(blank.value.is_nan(), "{blank:?} has no number");
        assert_eq!(blank, &blank.clone(), "{blank:?} and its clone");
    }
    assert_eq!(DataTableCell::empty(), DataTableCell::empty());
    assert_eq!(blanks[2], blanks[4], "the same text, both without a number");
}

/// What the blank's equality leaves as it was: a cell is the text, the number and the icon.
#[test]
fn a_cell_differs_by_its_text_its_number_or_its_icon() {
    let cell = DataTableCell::create(AzString::from("1.00"), 1.0);
    assert_eq!(cell, cell.clone());
    assert_ne!(cell, DataTableCell::create(AzString::from("1.00"), 2.0), "the number");
    assert_ne!(cell, DataTableCell::create(AzString::from("1.0"), 1.0), "the text");
    assert_ne!(cell, cell.clone().with_icon(AzString::from("folder")), "the icon");
    assert_ne!(
        DataTableCell::empty().with_icon(AzString::from("folder")),
        DataTableCell::empty(),
        "the icon of a blank"
    );
    assert_ne!(cell, DataTableCell::create(AzString::from("1.00"), f64::NAN), "a number is no blank");
    assert_ne!(
        DataTableCell::empty(),
        DataTableCell::create(AzString::from(""), 0.0),
        "a blank is not a zero"
    );
    assert_eq!(
        DataTableCell::create(AzString::from("0"), 0.0),
        DataTableCell::create(AzString::from("0"), -0.0),
        "zero and negative zero are the same number, as `==` has it"
    );
}

// ---- a table inside a view that is rendered again (AzMonitor's live views) ----

/// How often the outer view built its table: the first build is at the top of the data, every later one at row 5.
struct OuterBuilds(Arc<std::sync::atomic::AtomicUsize>);

extern "C" fn outer_view(
    mut data: RefAny,
    _info: azul_core::callbacks::VirtualViewCallbackInfo,
) -> azul_core::callbacks::VirtualViewReturn {
    let build = data
        .downcast_ref::<OuterBuilds>()
        .map(|builds| builds.0.fetch_add(1, std::sync::atomic::Ordering::SeqCst))
        .expect("the view's data");
    let mut view = DataTableView::create();
    view.top = if build == 0 { 0 } else { 5 };
    let table = small().with_viewport(600.0, 300.0).with_view(view).with_theme(UiTheme::Flat);
    let rect = azul_core::geom::LogicalRect::new(
        azul_core::geom::LogicalPosition::zero(),
        azul_core::geom::LogicalSize::new(600.0, 300.0),
    );
    azul_core::callbacks::VirtualViewReturn::with_dom(Dom::create_div().with_child(table.dom()), rect, rect)
}

/// Every text of every document the window shows: the page's, the outer view's and the table's own.
fn texts_of_the_window(lw: &crate::window::LayoutWindow) -> Vec<String> {
    lw.layout_results
        .values()
        .flat_map(|result| result.styled_dom.node_data.as_ref().iter())
        .filter_map(|node| match node.get_node_type() {
            NodeType::Text(text) => Some(text.as_str().to_string()),
            _ => None,
        })
        .collect()
}

/// The table is a view inside the view the app re-renders on every reading (AzMonitor's process table lives in a live view): the rows the
/// outer view's new build asks for are the rows shown, not the rows of the build before.
#[test]
fn a_table_in_a_view_that_is_rendered_again_shows_the_rows_of_its_new_top() {
    use azul_core::{callbacks::VirtualViewCallback, geom::LogicalSize, resources::RendererResources};

    use crate::{callbacks::ExternalSystemCallbacks, window::LayoutWindow, window_state::FullWindowState};

    let builds = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let mut dom = Dom::create_body().with_css("margin: 0px;").with_child(
        Dom::create_virtual_view(
            RefAny::new(OuterBuilds(Arc::clone(&builds))),
            VirtualViewCallback::create(outer_view),
        )
        .with_css("position: absolute; left: 0px; top: 0px; width: 600px; height: 300px;"),
    );
    let styled = StyledDom::create(&mut dom, azul_css::css::Css::empty());
    let mut lw = LayoutWindow::new(rust_fontconfig::FcFontCache::default()).expect("a layout window");
    let mut ws = FullWindowState::default();
    ws.size.dimensions = LogicalSize::new(600.0, 300.0);
    lw.current_window_state = ws.clone();
    lw.layout_new_generation(
        styled,
        &ws,
        &RendererResources::default(),
        &ExternalSystemCallbacks::rust_internal(),
        &mut None,
    )
    .expect("the page lays out");
    let texts = texts_of_the_window(&lw);
    assert!(texts.iter().any(|t| t == "C0000"), "the first build starts at row 0: {texts:?}");

    // the frame's drain of a queued re-render of the outer view
    let (host, view) = *lw
        .virtual_view_manager
        .all_view_keys()
        .first()
        .expect("the page holds the outer view");
    let mut views = azul_core::FastBTreeSet::new();
    views.insert(view);
    let mut updates = std::collections::BTreeMap::new();
    updates.insert(host, views);
    lw.queue_virtual_view_updates(updates);
    let state = lw.current_window_state.clone();
    let updated = lw.process_pending_virtual_view_updates(
        &state,
        &RendererResources::default(),
        &ExternalSystemCallbacks::rust_internal(),
    );
    assert_eq!(updated.len(), 1, "the outer view was rendered again");
    assert!(builds.load(std::sync::atomic::Ordering::SeqCst) >= 2, "the outer view built its table again");

    let texts = texts_of_the_window(&lw);
    assert!(texts.iter().any(|t| t == "C0005"), "the new build starts at row 5: {texts:?}");
    assert!(
        !texts.iter().any(|t| t == "C0000"),
        "row 0 is out of view after the second build, in every document the window shows: {texts:?}"
    );
}
