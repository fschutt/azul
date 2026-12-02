//! The size of a flex item that has a `flex-basis` besides its `width` and `height`, through the layout of a headless window.
//!
//! The basis stands in for the item's MAIN size: its width in a row, its height in a column. The bridge to taffy once cleared the
//! `width` of every item with a basis, so an item of a column (`width: 36px; flex-basis: 0px; flex-grow: 1`) was laid out as wide as
//! the column (18 px), and the column's `overflow-x: hidden` cut off what stood out of it: the rail's hit slop, a press beside the
//! 16 px face that did nothing. The bridge clears no width now (taffy takes the basis over the size by itself).
//!
//! OPEN (SIDEBAR ledger S27): an EMPTY block item of a row with BOTH `width: 200px` and `flex-basis: 50px` is 200 wide in this
//! engine, where Chrome (and the spec: the automatic minimum is min(content, specified size), 0 for an empty box) says 50. The
//! width-clearing workaround the bridge once had was not the cause: the minimum of such a box is its own width (see the note at
//! `content_width > 0.0` in `taffy_bridge::compute_non_flex_layout`). The two `#[ignore]`d tests below carry Chrome's numbers; the
//! fix is for after the website release (it changes the minimum of every empty box with its own width in every flex row).

use azul_core::{dom::Dom, styled_dom::StyledDom};
use azul_css::AzString;

use super::{runner::run_e2e_test_with_dom, E2eTest, E2eTestResult};

/// A 300 x 300 page: `container` (`.box`) with one child (`.item`).
fn page(container_css: &str, item_css: &str) -> StyledDom {
    let item = Dom::create_div().with_class(AzString::from("item")).with_css(item_css);
    let container = Dom::create_div().with_class(AzString::from("box")).with_css(container_css).with_child(item);
    let mut dom = Dom::create_body().with_child(container);
    let (css, _) = azul_css::parser2::new_from_str("* { margin: 0; padding: 0; } body { width: 300px; height: 300px; }");
    StyledDom::create(&mut dom, css)
}

fn size_is(property: &str, px: f64) -> serde_json::Value {
    serde_json::json!({ "op": "assert_layout", "selector": ".item", "property": property, "expected": px, "tolerance": 1.0 })
}

/// Lay `container_css` and `item_css` out and assert the item's `width` and `height`.
fn laid_out(name: &str, container_css: &str, item_css: &str, width: f64, height: f64) -> E2eTestResult {
    let test: E2eTest = serde_json::from_value(serde_json::json!({
        "name": name,
        "config": { "continue_on_failure": true },
        "setup": { "window_width": 300, "window_height": 300, "dpi": 96 },
        "steps": [
            { "op": "wait_frame" },
            size_is("width", width),
            size_is("height", height),
        ],
    }))
    .expect("the scenario literal is a valid E2eTest");
    run_e2e_test_with_dom(&test, Some(page(container_css, item_css)))
}

fn assert_passes(result: &E2eTestResult) {
    let failed: Vec<String> = result
        .steps
        .iter()
        .filter(|s| s.status != "pass")
        .map(|s| format!("step {} `{}`: {}", s.step_index, s.op, s.error.clone().unwrap_or_default()))
        .collect();
    assert!(result.status == "pass" && result.steps_failed == 0, "scenario '{}' failed:\n{}", result.name, failed.join("\n"));
}

#[test]
fn an_item_of_a_column_keeps_its_width_beside_a_basis() {
    // the rail's navigation group: 36 px wide in an 18 px column, a basis of 0 and grow 1 for its height
    let result = laid_out(
        "column_basis_keeps_width",
        "display: flex; flex-direction: column; width: 18px; height: 200px; overflow: visible;",
        "width: 36px; flex-grow: 1; flex-shrink: 1; flex-basis: 0px; min-height: 0px; overflow-y: auto; overflow-x: hidden;",
        36.0,
        200.0,
    );
    assert_passes(&result);
}

#[test]
fn an_item_of_a_reversed_column_keeps_its_width_beside_a_basis() {
    let result = laid_out(
        "column_reverse_basis_keeps_width",
        "display: flex; flex-direction: column-reverse; width: 18px; height: 200px;",
        "width: 36px; flex-grow: 1; flex-basis: 0px;",
        36.0,
        200.0,
    );
    assert_passes(&result);
}

#[test]
fn an_item_of_a_column_takes_the_basis_over_its_height() {
    let result = laid_out(
        "column_basis_over_height",
        "display: flex; flex-direction: column; width: 100px; height: 200px;",
        "width: 40px; height: 120px; flex-basis: 60px; flex-grow: 0; flex-shrink: 0;",
        40.0,
        60.0,
    );
    assert_passes(&result);
}

#[test]
#[ignore = "flex automatic minimum of an empty box with its own width: SIDEBAR ledger S27, after the website release"]
fn an_empty_item_of_a_row_takes_the_basis_over_its_width() {
    // Chrome: min-width: auto is min(content 0, width 200) = 0, so the basis of 50 stands
    let result = laid_out(
        "row_basis_over_width",
        "display: flex; flex-direction: row; width: 300px; height: 100px;",
        "width: 200px; height: 40px; flex-basis: 50px; flex-grow: 0; flex-shrink: 0;",
        50.0,
        40.0,
    );
    assert_passes(&result);
}

#[test]
#[ignore = "flex automatic minimum of an empty box with its own width: SIDEBAR ledger S27, after the website release"]
fn an_empty_item_of_a_reversed_row_takes_the_basis_over_its_width() {
    let result = laid_out(
        "row_reverse_basis_over_width",
        "display: flex; flex-direction: row-reverse; width: 300px; height: 100px;",
        "width: 200px; height: 40px; flex-basis: 50px; flex-grow: 0; flex-shrink: 0;",
        50.0,
        40.0,
    );
    assert_passes(&result);
}

/// The first `key` in `value`, at any depth.
fn find<'a>(value: &'a serde_json::Value, key: &str) -> Option<&'a serde_json::Value> {
    match value {
        serde_json::Value::Object(map) => map.get(key).or_else(|| map.values().find_map(|v| find(v, key))),
        serde_json::Value::Array(items) => items.iter().find_map(|v| find(v, key)),
        _ => None,
    }
}

/// The width `.item` is laid out at in a row of 300 x 100 holding it, whatever it is (a box with `text` in it, or an empty one).
fn the_items_width(name: &str, item_css: &str, text: &str) -> f64 {
    let mut item = Dom::create_div().with_class(AzString::from("item")).with_css(item_css);
    if !text.is_empty() {
        item = item.with_child(Dom::create_span_with_text(text));
    }
    let container = Dom::create_div()
        .with_class(AzString::from("box"))
        .with_css("display: flex; flex-direction: row; width: 300px; height: 100px;")
        .with_child(item);
    let mut dom = Dom::create_body().with_child(container);
    let (css, _) = azul_css::parser2::new_from_str("* { margin: 0; padding: 0; } body { width: 300px; height: 300px; }");
    let test: E2eTest = serde_json::from_value(serde_json::json!({
        "name": name,
        "config": { "continue_on_failure": true },
        "setup": { "window_width": 300, "window_height": 300, "dpi": 96 },
        "steps": [ { "op": "wait_frame" }, { "op": "get_node_layout", "selector": ".item" } ],
    }))
    .expect("the scenario literal is a valid E2eTest");
    let result = run_e2e_test_with_dom(&test, Some(StyledDom::create(&mut dom, css)));
    assert!(result.status == "pass", "scenario '{name}' did not run: {:?}", result.steps.iter().map(|s| s.error.clone()).collect::<Vec<_>>());
    let response = result.steps.get(1).and_then(|s| s.response.as_ref()).expect("the layout step has a response");
    find(response, "size").and_then(|s| s.get("width")).and_then(serde_json::Value::as_f64).expect("the node has a width")
}

#[test]
fn an_item_of_a_row_with_text_is_as_wide_as_its_text_where_its_width_is_more_than_its_basis() {
    // Chrome: the automatic minimum is min(content, width) = the word's min-content (a little under 100 px), and it is more than the
    // basis (50): the item is as wide as its word, not 200. The bridge cleared the width of such an item before taffy saw it, so the
    // box's own width did not reach `own_definite_width` and the stored width (200) answered the minimum query.
    let width = the_items_width(
        "row_text_basis_below_width",
        "width: 200px; height: 40px; flex-basis: 50px; flex-grow: 0; flex-shrink: 1;",
        "Withdrawal",
    );
    assert!((50.0..150.0).contains(&width), "as wide as the word, between the basis (50) and the width (200): {width}");
}

#[test]
fn an_item_of_a_row_keeps_its_width_where_there_is_no_basis_and_its_basis_where_there_is_no_width() {
    let width_only = the_items_width("row_width_only", "width: 200px; height: 40px; flex-grow: 0; flex-shrink: 0;", "");
    assert!((width_only - 200.0).abs() < 1.0, "a width alone: {width_only}");
    let basis_only = the_items_width("row_basis_only", "height: 40px; flex-basis: 50px; flex-grow: 0; flex-shrink: 0;", "");
    assert!((basis_only - 50.0).abs() < 1.0, "a basis alone: {basis_only}");
    let overflow_hidden = the_items_width(
        "row_basis_over_width_overflow_hidden",
        "width: 200px; height: 40px; flex-basis: 50px; flex-grow: 0; flex-shrink: 0; overflow: hidden;",
        "",
    );
    assert!((overflow_hidden - 50.0).abs() < 1.0, "a basis over a width where the minimum is 0 (overflow: hidden): {overflow_hidden}");
}

#[test]
#[ignore = "taffy sizes an auto-height column by the flex BASES of its items where the height available to it is definite: SIDEBAR ledger S30, after the release"]
fn an_auto_height_column_in_a_wrapping_row_is_as_tall_as_its_items_not_as_their_flex_bases() {
    // The Raw HTML card of the AzWidgets page at 411 dp: a column wrapper (`.w`) in a wrapping row holds a column that has
    // `flex-grow: 1; flex-basis: 260px` (a basis that is a HEIGHT there). Chrome: an auto height is the sum of the items'
    // hypothetical sizes, max(basis 260, content 600) = 600. taffy's container size for a definite available height sums
    // `flex_basis.maybe_max(style min)` (flexbox.rs `determine_container_main_size`), 260 here, and the row's `align-content:
    // stretch` then spreads the difference to the real height over its lines: the page's wrapper was 139 dp taller than its controls.
    let control = || Dom::create_div().with_css("height: 200px; width: 100px;");
    let inner = Dom::create_div()
        .with_css("display: flex; flex-direction: column; flex-grow: 1; flex-basis: 260px;")
        .with_child(control())
        .with_child(control())
        .with_child(control());
    let wrapper = Dom::create_div()
        .with_class(AzString::from("w"))
        .with_css("display: flex; flex-direction: column;")
        .with_child(inner);
    let row = Dom::create_div()
        .with_css("display: flex; flex-direction: row; flex-wrap: wrap; gap: 32px; align-items: flex-start; width: 327px;")
        .with_child(wrapper);
    let mut dom = Dom::create_body().with_child(row);
    let (css, _) = azul_css::parser2::new_from_str("* { margin: 0; padding: 0; } body { width: 411px; height: 914px; }");
    let test: E2eTest = serde_json::from_value(serde_json::json!({
        "name": "column_wrapper_height",
        "config": { "continue_on_failure": true },
        "setup": { "window_width": 411, "window_height": 914, "dpi": 96 },
        "steps": [ { "op": "wait_frame" }, { "op": "get_node_layout", "selector": ".w" } ],
    }))
    .expect("the scenario literal is a valid E2eTest");
    let result = run_e2e_test_with_dom(&test, Some(StyledDom::create(&mut dom, css)));
    let response = result.steps.get(1).and_then(|s| s.response.as_ref()).expect("the layout step has a response");
    let height = find(response, "size").and_then(|s| s.get("height")).and_then(serde_json::Value::as_f64).expect("the node has a height");
    assert!((height - 600.0).abs() < 1.0, "the column is as tall as its three items (600), not as their basis (260): {height}");
}
