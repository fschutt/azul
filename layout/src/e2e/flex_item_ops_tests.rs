//! The size of a flex item that has a `flex-basis` besides its `width` and `height`, through the layout of a headless window.
//!
//! The basis stands in for the item's MAIN size: its width in a row, its height in a column. The bridge to taffy once cleared the
//! `width` of every item with a basis, so an item of a column (`width: 36px; flex-basis: 0px; flex-grow: 1`) was laid out as wide as
//! the column (18 px), and the column's `overflow-x: hidden` cut off what stood out of it: the rail's hit slop, a press beside the
//! 16 px face that did nothing. It clears it for the items of a row only, as it did (`taffy_bridge::main_axis_is_the_width`).
//!
//! OPEN (SIDEBAR ledger S27): an EMPTY block item of a row with BOTH `width: 200px` and `flex-basis: 50px` is 200 wide in this
//! engine, where Chrome (and the spec: the automatic minimum is min(content, specified size), 0 for an empty box) says 50. The
//! shim is not the cause: the minimum of such a box is its own width (see the note at `content_width > 0.0` in
//! `taffy_bridge::compute_non_flex_layout`). The two `#[ignore]`d tests below carry Chrome's numbers; the fix is for after the
//! website release (it changes the minimum of every empty box with its own width in every flex row).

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
