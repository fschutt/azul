//! The size of a flex item that has a `flex-basis` besides its `width` and `height`, through the layout of a headless window.
//!
//! The basis stands in for the item's MAIN size: its width in a row, its height in a column. The bridge to taffy once cleared the
//! `width` of every item with a basis, so an item of a column (`width: 36px; flex-basis: 0px; flex-grow: 1`) was laid out as wide as
//! the column (18 px), and the column's `overflow-x: hidden` cut off what stood out of it: the rail's hit slop, a press beside the
//! 16 px face that did nothing. It clears it for the items of a row only, as it did (`taffy_bridge::main_axis_is_the_width`).
//!
//! OPEN: a plain block item of a row with BOTH `width: 200px` and `flex-basis: 50px` is 200 wide in this engine (the CSS width wins
//! over the basis for a leaf box), where CSS says 50: the follow-up that asks whether the shim can go altogether starts there.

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

// ---- DIAGNOSTIC (temporary, never lands): a row item with a width AND a flex-basis, by what the item is ----

/// The size of `.item` in a row of 300 x 100 holding it, by what the item is.
fn diag_row_item(item_css: &str, text: &str) -> String {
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
    let styled = StyledDom::create(&mut dom, css);
    let test: E2eTest = serde_json::from_value(serde_json::json!({
        "name": "diag_row_item",
        "config": { "continue_on_failure": true },
        "setup": { "window_width": 300, "window_height": 300, "dpi": 96 },
        "steps": [ { "op": "wait_frame" }, { "op": "get_node_layout", "selector": ".item" } ],
    }))
    .expect("the scenario literal is a valid E2eTest");
    let result = run_e2e_test_with_dom(&test, Some(styled));
    let response = result.steps.get(1).and_then(|s| s.response.as_ref()).map(ToString::to_string).unwrap_or_default();
    response.find("\"size\"").map_or(response.clone(), |i| response[i..].chars().take(60).collect::<String>())
}

#[test]
fn diag_row_items_with_a_width_and_a_basis() {
    let long = "Withdrawalwithdrawalwithdrawalwithdrawal";
    let cases: [(&str, &str, &str); 10] = [
        ("A leaf: width 200, basis 50", "width: 200px; height: 40px; flex-basis: 50px; flex-grow: 0; flex-shrink: 0;", ""),
        ("B flex container: width 200, basis 50", "display: flex; width: 200px; height: 40px; flex-basis: 50px; flex-grow: 0; flex-shrink: 0;", ""),
        ("C leaf: basis 50 only", "height: 40px; flex-basis: 50px; flex-grow: 0; flex-shrink: 0;", ""),
        ("D leaf: width 200 only", "width: 200px; height: 40px; flex-grow: 0; flex-shrink: 0;", ""),
        ("E leaf with text: width 200, basis 50, shrink 1", "width: 200px; height: 40px; flex-basis: 50px; flex-grow: 0; flex-shrink: 1;", "Withdrawal"),
        ("F leaf: width 200, basis 50, min-width 0", "width: 200px; height: 40px; flex-basis: 50px; flex-grow: 0; flex-shrink: 0; min-width: 0px;", ""),
        ("G leaf: width 200, basis 50, overflow hidden", "width: 200px; height: 40px; flex-basis: 50px; flex-grow: 0; flex-shrink: 0; overflow: hidden;", ""),
        ("H leaf: width 200, basis 0, grow 1", "width: 200px; height: 40px; flex-basis: 0px; flex-grow: 1; flex-shrink: 1;", ""),
        ("I leaf with an unbreakable text wider than its width: width 100, basis 50, shrink 1", "width: 100px; height: 40px; flex-basis: 50px; flex-grow: 0; flex-shrink: 1;", long),
        ("J the same text, no width: basis 50, shrink 1", "height: 40px; flex-basis: 50px; flex-grow: 0; flex-shrink: 1;", long),
    ];
    let off = std::env::var_os("AZ_NO_BASIS_SHIM").is_some();
    let mut out = format!("DIAG shim off: {off}\n");
    for (name, css, text) in cases {
        out.push_str(&format!("DIAG {name}: {}\n", diag_row_item(css, text)));
    }
    eprintln!("{out}");
}

// ---- DIAGNOSTIC 2 (temporary, never lands): the Raw HTML card of the AzWidgets page at 411 dp: a wrapping row of two column wrappers ----

fn diag_card(c1_css: &str, row_css: &str) -> String {
    let caption = |text: &str| {
        Dom::create_span_with_text(text)
            .with_css("font-size: 11px; font-weight: bold; letter-spacing: 0.12em; text-transform: uppercase; margin-bottom: 6px;")
    };
    let wrapper = "display: flex; flex-direction: column; margin-bottom: 16px;";
    let control = |h: u32, w: u32| Dom::create_div().with_css(&format!("height: {h}px; width: {w}px;"));
    let captioned = |label: &str, c: Dom| Dom::create_div().with_css(wrapper).with_child(caption(label)).with_child(c);
    let items = vec![
        captioned("type=text", control(48, 251)),
        captioned("type=email", control(48, 251)),
        captioned("type=range, min 0, max 10, value 7", control(20, 120)),
        captioned("type=color", control(16, 20)),
        captioned("type=date", control(27, 140)),
        captioned("type=checkbox, checked", control(21, 120)),
        captioned("type=radio, one name", control(92, 120)),
        captioned("favourite food \u{b7} <select> with two <optgroup>s", control(56, 200)),
        captioned("type=submit and type=reset", control(48, 160)),
    ];
    let c1 = Dom::create_div().with_class(AzString::from("c1")).with_css(c1_css).with_children(azul_core::dom::DomVec::from_vec(items));
    let w1 = Dom::create_div().with_class(AzString::from("w1")).with_css(wrapper).with_child(caption("Built in Rust (Dom::create_input)")).with_child(c1);
    let xml_items = vec![
        captioned("type=month", control(30, 327)),
        captioned("type=week", control(30, 327)),
        captioned("type=time", control(60, 327)),
        captioned("type=datetime-local", control(90, 327)),
    ];
    let c2 = Dom::create_div()
        .with_css("display: flex; flex-direction: column; flex-grow: 1; flex-basis: 0px; min-width: 0px;")
        .with_children(azul_core::dom::DomVec::from_vec(xml_items));
    let w2 = Dom::create_div().with_class(AzString::from("w2")).with_css(wrapper).with_child(caption("Parsed from XML (Dom::create_from_parsed_xml)")).with_child(c2);
    let row = Dom::create_div().with_class(AzString::from("row")).with_css(row_css).with_child(w1).with_child(w2);
    let column = Dom::create_div().with_css("margin-left: 42px; width: 327px; display: flex; flex-direction: column;").with_child(row);
    let mut dom = Dom::create_body().with_child(column);
    let (css, _) = azul_css::parser2::new_from_str("* { margin: 0; padding: 0; } body { width: 411px; height: 914px; }");
    let styled = StyledDom::create(&mut dom, css);
    let test: E2eTest = serde_json::from_value(serde_json::json!({
        "name": "diag_card",
        "config": { "continue_on_failure": true },
        "setup": { "window_width": 411, "window_height": 914, "dpi": 96 },
        "steps": [
            { "op": "wait_frame" },
            { "op": "get_node_layout", "selector": ".row" },
            { "op": "get_node_layout", "selector": ".w1" },
            { "op": "get_node_layout", "selector": ".c1" },
            { "op": "get_node_layout", "selector": ".w2" },
        ],
    }))
    .expect("the scenario literal is a valid E2eTest");
    let result = run_e2e_test_with_dom(&test, Some(styled));
    let mut out = String::new();
    for (i, what) in [(1, "row"), (2, "w1"), (3, "c1"), (4, "w2")] {
        let response = result.steps.get(i).and_then(|s| s.response.as_ref()).map(ToString::to_string).unwrap_or_default();
        let size = response.find("\"size\"").map_or(response.clone(), |at| response[at..].chars().take(60).collect::<String>());
        out.push_str(&format!("DIAG2   {what}: {size}\n"));
    }
    out
}

#[test]
fn diag_raw_card_band() {
    let row = "display: flex; flex-direction: row; flex-wrap: wrap; gap: 32px;";
    let c1 = "display: flex; flex-direction: column; flex-grow: 1; flex-shrink: 1; flex-basis: 260px; min-width: 0px;";
    let mut out = String::from("DIAG2 the children sum to 556 + 9 x 16 = 700; a band is c1 above 700\n");
    out.push_str(&format!("DIAG2 V0 as in the page (basis 260, grow 1):\n{}", diag_card(c1, row)));
    out.push_str(&format!("DIAG2 V1 no basis (grow 1):\n{}", diag_card("display: flex; flex-direction: column; flex-grow: 1; flex-shrink: 1; min-width: 0px;", row)));
    out.push_str(&format!("DIAG2 V2 basis 260, no grow:\n{}", diag_card("display: flex; flex-direction: column; flex-grow: 0; flex-shrink: 1; flex-basis: 260px; min-width: 0px;", row)));
    out.push_str(&format!("DIAG2 V3 plain column (no flex properties):\n{}", diag_card("display: flex; flex-direction: column;", row)));
    out.push_str(&format!("DIAG2 V4 as in the page, the row with align-items: flex-start:\n{}", diag_card(c1, "display: flex; flex-direction: row; flex-wrap: wrap; gap: 32px; align-items: flex-start;")));
    eprintln!("{out}");
}
