//! `assert_layout` against the window, the parent, the font size and other nodes: the values it reads (`{"em": n}`, `{"of": "window" | "parent",
//! ...}`), the constraints it refuses (a bound that is dropped would assert nothing while the step reports green), the places of a node beside
//! another (`below`, `above`, `left_of`, `right_of`), the middle of a node in a container (`within`, `center_x`, `center_y`) together with
//! them, and the steps through the real dispatcher on a laid-out page.

use azul_core::{dom::Dom, styled_dom::StyledDom};
use serde_json::json;

use super::{
    layout_assert::{Ask, Around, Bounds},
    runner::run_e2e_test_with_dom,
    AssertionResult, E2eTest, E2eTestResult,
};

/// A node 180 x 40 at (10, 20) in a parent of 300 x 200, in a window of 390 x 844, drawn at a font size of 16.
fn around() -> Around {
    Around {
        subject: Bounds { x: 10.0, y: 20.0, width: 180.0, height: 40.0 },
        parent: Some(Bounds { x: 0.0, y: 0.0, width: 300.0, height: 200.0 }),
        window: Bounds { x: 0.0, y: 0.0, width: 390.0, height: 844.0 },
        font_px: 16.0,
        within: None,
    }
}

/// A container of 100 x 60 at (10, 10): the node of [`around`] starts 0 px from its left and 10 px from its top, and is wider than it.
fn in_container() -> Around {
    Around { within: Some(Bounds { x: 10.0, y: 10.0, width: 100.0, height: 60.0 }), ..around() }
}

fn judge(params: serde_json::Value, around: &Around, others: &[Bounds]) -> AssertionResult {
    Ask::read(&params).expect("the step is a valid ask").judge("#node", around, others)
}

fn failed_with(result: &AssertionResult, needle: &str) {
    assert!(!result.passed, "expected a failure naming {needle:?}, it passed: {}", result.message);
    let all = format!("{} | expected {:?} | actual {:?}", result.message, result.expected, result.actual);
    assert!(all.contains(needle), "expected {needle:?} in: {all}");
}

fn passed_with(result: &AssertionResult, needle: &str) {
    assert!(result.passed, "expected a pass, got: {} | {:?} | {:?}", result.message, result.expected, result.actual);
    assert!(result.message.contains(needle), "expected {needle:?} in: {}", result.message);
}

#[test]
fn a_plain_number_is_asserted_as_it_always_was() {
    let around = around();
    let held = judge(json!({ "property": "width", "expected": 180 }), &around, &[]);
    assert!(held.passed);
    assert_eq!(held.message, "assert_layout: '#node' width = 180.0 (expected 180.0 ± 0.5)");

    let off = judge(json!({ "property": "width", "expected": 181, "tolerance": 0.5 }), &around, &[]);
    assert_eq!(off.message, "assert_layout: '#node' width mismatch");
    assert_eq!(off.expected.as_deref(), Some("181.0 (± 0.5)"));
    assert_eq!(off.actual.as_deref(), Some("180.0"));

    let within = judge(json!({ "property": "x", "expected": 12, "tolerance": 2 }), &around, &[]);
    assert!(within.passed, "{}", within.message);
}

#[test]
fn the_far_edges_are_properties_of_their_own() {
    let around = around();
    passed_with(&judge(json!({ "property": "right", "expected": 190 }), &around, &[]), "right = 190.0");
    passed_with(&judge(json!({ "property": "bottom", "expected": 60 }), &around, &[]), "bottom = 60.0");
    failed_with(&judge(json!({ "property": "right", "expected": 180 }), &around, &[]), "right mismatch");
}

#[test]
fn a_value_is_a_share_of_the_window_or_of_the_parent() {
    let around = around();
    // Half of the window is 195: the node's 180 is under it, and the answer says where the number came from.
    let half = judge(json!({ "property": "width", "max": { "of": "window", "property": "width", "scale": 0.5 } }), &around, &[]);
    passed_with(&half, "at most 195.0");
    passed_with(&half, "0.5 x the window's width (390.0)");

    let quarter = judge(json!({ "property": "width", "max": { "of": "window", "property": "width", "scale": 0.25 } }), &around, &[]);
    failed_with(&quarter, "width is over its 'max'");
    failed_with(&quarter, "at most 97.5");
    failed_with(&quarter, "0.25 x the window's width (390.0)");
    failed_with(&quarter, "180.0");

    // The scale is 1 without one; the parent's far edge is where the node must stay inside.
    let inside = judge(json!({ "property": "right", "max": { "of": "parent", "property": "right" } }), &around, &[]);
    passed_with(&inside, "the parent's right (300.0)");
    let at_least = judge(json!({ "property": "height", "min": { "of": "window", "property": "height", "scale": 0.1 } }), &around, &[]);
    failed_with(&at_least, "height is under its 'min'");
    failed_with(&at_least, "at least 84.4");

    // The window's origin is 0.
    passed_with(&judge(json!({ "property": "x", "min": { "of": "window", "property": "x" } }), &around, &[]), "at least 0.0");
}

#[test]
fn a_value_in_em_follows_the_font_size_of_the_node() {
    let around = around();
    // 2.5em of 16 is 40: the node is 40 high.
    passed_with(&judge(json!({ "property": "height", "expected": { "em": 2.5 } }), &around, &[]), "2.5em at a font size of 16.0");
    passed_with(&judge(json!({ "property": "height", "min": { "em": 2.5 } }), &around, &[]), "at least 40.0");
    let taller = judge(json!({ "property": "height", "min": { "em": 3 } }), &around, &[]);
    failed_with(&taller, "height is under its 'min'");
    failed_with(&taller, "3em at a font size of 16.0");
    failed_with(&taller, "at least 48.0");

    // The same node at a bigger text size has the bigger em.
    let mut zoomed = around;
    zoomed.font_px = 32.0;
    failed_with(&judge(json!({ "property": "height", "expected": { "em": 2.5 } }), &zoomed, &[]), "80.0");
}

#[test]
fn a_node_without_a_parent_has_nothing_to_measure_against() {
    let mut orphan = around();
    orphan.parent = None;
    let result = judge(json!({ "property": "width", "max": { "of": "parent", "property": "width" } }), &orphan, &[]);
    failed_with(&result, "'#node' max: the node has no parent");
    // The window is there for every node.
    passed_with(&judge(json!({ "property": "width", "max": { "of": "window", "property": "width" } }), &orphan, &[]), "at most 390.0");
}

#[test]
fn every_constraint_given_must_hold() {
    let around = around();
    let both = json!({
        "property": "width",
        "min": 100,
        "max": { "of": "window", "property": "width", "scale": 0.5 },
    });
    passed_with(&judge(both, &around, &[]), "at least 100.0");
    // The second constraint fails; the first holding does not save the step.
    let one_fails = json!({ "property": "width", "min": 100, "max": 150 });
    failed_with(&judge(one_fails, &around, &[]), "width is over its 'max'");
    // A property and a relation in one step.
    let other = Bounds { x: 0.0, y: 0.0, width: 100.0, height: 20.0 };
    let both = json!({ "property": "width", "expected": 180, "below": "#header" });
    let held = judge(both, &around, &[other]);
    passed_with(&held, "width = 180.0");
    passed_with(&held, "is below '#header'");
}

#[test]
fn a_node_lies_below_above_left_of_or_right_of_another() {
    // The node is (10, 20) 180 x 40: it spans x 10..190 and y 20..60.
    let around = around();
    let above_it = Bounds { x: 0.0, y: 0.0, width: 100.0, height: 20.0 }; // ends at y 20
    let overlapping = Bounds { x: 0.0, y: 0.0, width: 100.0, height: 30.0 }; // ends at y 30
    passed_with(&judge(json!({ "below": "#a" }), &around, &[above_it]), "is below '#a' (y 20.0, the bottom of '#a' 20.0)");
    let under = judge(json!({ "below": "#a" }), &around, &[overlapping]);
    failed_with(&under, "'#node' is not below '#a'");
    failed_with(&under, "y >= 30.0 (the bottom of '#a', tolerance 0.5)");
    failed_with(&under, "y = 20.0");
    // The tolerance is slack: 10 px of it make the overlap no overlap.
    passed_with(&judge(json!({ "below": "#a", "tolerance": 10 }), &around, &[overlapping]), "is below '#a'");

    let under_it = Bounds { x: 0.0, y: 60.0, width: 100.0, height: 20.0 }; // starts at y 60
    passed_with(&judge(json!({ "above": "#b" }), &around, &[under_it]), "is above '#b' (bottom 60.0, the y of '#b' 60.0)");
    let near = Bounds { x: 0.0, y: 50.0, width: 100.0, height: 20.0 };
    failed_with(&judge(json!({ "above": "#b" }), &around, &[near]), "bottom <= 50.0");

    let right_of_it = Bounds { x: 190.0, y: 0.0, width: 50.0, height: 50.0 }; // starts at x 190
    passed_with(&judge(json!({ "left_of": "#c" }), &around, &[right_of_it]), "is left of '#c' (right 190.0, the x of '#c' 190.0)");
    let in_the_way = Bounds { x: 150.0, y: 0.0, width: 50.0, height: 50.0 };
    failed_with(&judge(json!({ "left_of": "#c" }), &around, &[in_the_way]), "right <= 150.0");

    let left_of_it = Bounds { x: 0.0, y: 0.0, width: 10.0, height: 50.0 }; // ends at x 10
    passed_with(&judge(json!({ "right_of": "#d" }), &around, &[left_of_it]), "is right of '#d' (x 10.0, the right of '#d' 10.0)");
    let wide = Bounds { x: 0.0, y: 0.0, width: 40.0, height: 50.0 };
    failed_with(&judge(json!({ "right_of": "#d" }), &around, &[wide]), "x >= 40.0");

    // Several relations: each against its own node, in the order the step lists them (below, above, left_of, right_of).
    let held = judge(json!({ "below": "#a", "right_of": "#d" }), &around, &[above_it, left_of_it]);
    passed_with(&held, "is below '#a'");
    passed_with(&held, "is right of '#d'");
}

#[test]
fn a_step_that_asks_nothing_it_can_check_is_refused() {
    let refused = |params: serde_json::Value, why: &str| {
        let error = Ask::read(&params).expect_err(&format!("{params} must be refused"));
        assert!(error.contains(why), "{params}: expected {why:?} in {error}");
    };
    refused(json!({}), "nothing to assert");
    refused(json!({ "tolerance": 1 }), "nothing to assert");
    refused(json!({ "property": "width" }), "needs an 'expected', a 'min' or a 'max'");
    refused(json!({ "expected": 5 }), "need a 'property'");
    refused(json!({ "max": 5 }), "need a 'property'");
    refused(json!({ "property": "depth", "expected": 1 }), "unknown property 'depth' (use x, y, width, height, right, bottom, center_x, center_y)");
    refused(json!({ "property": 3, "expected": 1 }), "'property' must be a text");

    refused(json!({ "property": "width", "expected": "10" }), "'expected' must be a number");
    refused(json!({ "property": "width", "max": true }), "'max' must be a number");
    refused(json!({ "property": "width", "max": { "em": "big" } }), "\"em\" must be a number");
    refused(json!({ "property": "width", "max": { "em": 2, "of": "window" } }), "has no field 'of' (known: em)");
    refused(json!({ "property": "width", "max": { "of": "window", "property": "width", "scalee": 2 } }), "has no field 'scalee'");
    refused(json!({ "property": "width", "max": { "of": "screen", "property": "width" } }), "needs \"of\": \"window\" or \"parent\"");
    refused(json!({ "property": "width", "max": { "property": "width" } }), "needs \"of\"");
    refused(json!({ "property": "width", "max": { "of": "window" } }), "needs a \"property\"");
    refused(json!({ "property": "width", "max": { "of": "window", "property": "depth" } }), "unknown property 'depth'");
    refused(json!({ "property": "width", "max": { "of": "window", "property": "width", "scale": "half" } }), "\"scale\" must be a number");
    refused(json!({ "property": "width", "max": {} }), "needs \"of\"");

    refused(json!({ "below": "" }), "'below' must be the selector of another node");
    refused(json!({ "left_of": 3 }), "'left_of' must be the selector of another node");
    refused(json!({ "property": "width", "expected": 1, "tolerance": -1 }), "'tolerance' must be a number of px, 0 or more");
    refused(json!({ "property": "width", "expected": 1, "tolerance": "1" }), "'tolerance' must be a number of px, 0 or more");
}

#[test]
fn the_step_of_the_old_form_is_read_the_same() {
    let ask = Ask::read(&json!({ "property": "y", "expected": 472.0, "tolerance": 1.5 })).expect("a plain step");
    assert!(ask.relations().is_empty());
    let around = around();
    assert!(!ask.judge("#sheet", &around, &[]).passed, "y is 20, not 472");
}

#[test]
fn the_middle_of_a_node_is_a_property_and_in_a_container_it_counts_from_the_containers_middle() {
    // The node spans x 10..190, y 20..60: its middle is (100, 40). The container spans x 10..110, y 10..70: its middle is (60, 40).
    let alone = around();
    passed_with(&judge(json!({ "property": "center_x", "expected": 100 }), &alone, &[]), "center_x = 100.0");
    passed_with(&judge(json!({ "property": "center_y", "expected": 40 }), &alone, &[]), "center_y = 40.0");
    let boxed = in_container();
    let held = judge(json!({ "within": ".pill", "property": "center_x", "expected": 40 }), &boxed, &[]);
    passed_with(&held, "'#node' within '.pill' center_x = 40.0 (expected 40.0 ± 0.5)");
    passed_with(&judge(json!({ "within": ".pill", "property": "center_y", "expected": 0 }), &boxed, &[]), "center_y = 0.0");
    let off = judge(json!({ "within": ".pill", "property": "center_x", "expected": 0 }), &boxed, &[]);
    assert_eq!(off.message, "assert_layout: '#node' within '.pill' center_x mismatch");
    assert_eq!(off.actual.as_deref(), Some("40.0"));
}

#[test]
fn in_a_container_the_places_count_from_its_corner_and_the_sizes_stay_the_nodes() {
    let boxed = in_container();
    // x 10 - 10, y 20 - 10, right 190 - 10, bottom 60 - 10
    for (property, expected) in [("x", 0.0), ("y", 10.0), ("right", 180.0), ("bottom", 50.0), ("width", 180.0), ("height", 40.0)] {
        let held = judge(json!({ "within": ".pill", "property": property, "expected": expected }), &boxed, &[]);
        assert!(held.passed, "{property} in the container: {}", held.message);
    }
    // the same step without the container reads the window's numbers
    passed_with(&judge(json!({ "property": "x", "expected": 10 }), &around(), &[]), "x = 10.0");
}

#[test]
fn a_container_is_a_selector_or_nothing_and_it_can_be_combined_with_the_new_bounds() {
    assert_eq!(Ask::read(&json!({ "property": "x", "expected": 0, "within": ".pill" })).expect("a step").container(), Some(".pill"));
    // an empty selector names no container, as it never did
    assert_eq!(Ask::read(&json!({ "property": "x", "expected": 0, "within": "" })).expect("a step").container(), None);
    assert_eq!(Ask::read(&json!({ "property": "x", "expected": 0, "within": null })).expect("a step").container(), None);
    let error = Ask::read(&json!({ "property": "x", "expected": 0, "within": 5 })).expect_err("a number is no selector");
    assert!(error.contains("'within' must be the selector of a container"), "{error}");
    // the node's right edge in the container is at most the container's width: 180 against 100
    let boxed = in_container();
    let over = judge(json!({ "within": ".pill", "property": "right", "max": 100 }), &boxed, &[]);
    failed_with(&over, "'#node' within '.pill' right is over its 'max'");
    // the window's and the parent's own numbers do not move with the container
    passed_with(&judge(json!({ "within": ".pill", "property": "width", "max": { "of": "window", "property": "width", "scale": 0.5 } }), &boxed, &[]), "at most 195.0");
}

// ---- through the dispatcher, on a laid-out page ----

/// A page of 300 x 300: `#list` (100 x 80, text of 20 px) over `#preview` (200 x 120), and a row of 40 high with `#left` (100 wide) and
/// `#right` (150 wide). `#grow` is 4em high at a font size of 20 px.
fn page() -> StyledDom {
    let block = |id: &str, css: &str| Dom::create_div().with_id(id.into()).with_css(css);
    let row = Dom::create_div()
        .with_id("row".into())
        .with_css("display: flex; flex-direction: row; width: 300px; height: 40px; margin: 0;")
        .with_child(block("left", "display: block; width: 100px; height: 40px; margin: 0;"))
        .with_child(block("right", "display: block; width: 150px; height: 40px; margin: 0;"));
    StyledDom::create_from_dom(
        Dom::create_body()
            .with_css("margin: 0; padding: 0; width: 300px; height: 300px;")
            .with_child(block("list", "display: block; width: 100px; height: 80px; margin: 0; font-size: 20px;"))
            .with_child(block("preview", "display: block; width: 200px; height: 120px; margin: 0;"))
            .with_child(row)
            .with_child(block("grow", "display: block; width: 50px; height: 4em; margin: 0; font-size: 20px;")),
    )
}

fn run(steps: serde_json::Value) -> E2eTestResult {
    let test: E2eTest = serde_json::from_value(json!({
        "name": "assert_layout_relative",
        "config": { "continue_on_failure": true },
        "setup": { "window_width": 300, "window_height": 300, "dpi": 96 },
        "steps": steps,
    }))
    .expect("the scenario literal is a valid E2eTest");
    run_e2e_test_with_dom(&test, Some(page()))
}

fn failures(result: &E2eTestResult) -> String {
    result
        .steps
        .iter()
        .filter(|s| s.status != "pass")
        .map(|s| format!("  step {} `{}`: {}", s.step_index, s.op, s.error.clone().unwrap_or_default()))
        .collect::<Vec<_>>()
        .join("\n")
}

fn red_steps(result: &E2eTestResult) -> Vec<usize> {
    result.steps.iter().filter(|s| s.status != "pass").map(|s| s.step_index).collect()
}

#[test]
fn the_relative_forms_judge_a_laid_out_page() {
    let result = run(json!([
        { "op": "wait_frame" },
        /* 1 */ { "op": "assert_layout", "selector": "#list", "property": "width", "expected": 100 },
        /* 2 */ { "op": "assert_layout", "selector": "#list", "property": "width", "max": { "of": "window", "property": "width", "scale": 0.5 } },
        /* 3 */ { "op": "assert_layout", "selector": "#list", "property": "width", "max": { "of": "window", "property": "width", "scale": 0.25 } },
        /* 4 */ { "op": "assert_layout", "selector": "#preview", "property": "width", "max": { "of": "parent", "property": "width" } },
        /* 5 */ { "op": "assert_layout", "selector": "#preview", "property": "width", "max": { "of": "parent", "property": "width", "scale": 0.5 } },
        /* 6 */ { "op": "assert_layout", "selector": "#list", "property": "height", "expected": { "em": 4 } },
        /* 7 */ { "op": "assert_layout", "selector": "#list", "property": "height", "min": { "em": 5 } },
        /* 8 */ { "op": "assert_layout", "selector": "#preview", "below": "#list" },
        /* 9 */ { "op": "assert_layout", "selector": "#list", "below": "#preview" },
        /* 10 */ { "op": "assert_layout", "selector": "#list", "above": "#preview" },
        /* 11 */ { "op": "assert_layout", "selector": "#left", "left_of": "#right" },
        /* 12 */ { "op": "assert_layout", "selector": "#right", "right_of": "#left" },
        /* 13 */ { "op": "assert_layout", "selector": "#right", "left_of": "#left" },
        /* 14 */ { "op": "assert_layout", "selector": "#right", "property": "right", "max": { "of": "window", "property": "width" } },
        /* 15 */ { "op": "assert_layout", "selector": "#preview", "property": "bottom", "expected": 200 },
        /* 16 */ { "op": "assert_layout", "selector": "#left", "below": "#nothing" },
        /* 17 */ { "op": "assert_layout", "selector": "#list", "property": "width" },
        /* 18 */ { "op": "assert_layout", "selector": "#list", "property": "width", "expected": 100, "max": 90 },
        /* 19 */ { "op": "assert_layout", "selector": "#preview", "property": "y", "expected": { "of": "parent", "property": "y" }, "tolerance": 1000 },
    ]));
    // Red: the quarter of the window, half of the parent, the five em, the list below the preview, the right edge to the left of the left, the
    // node that is not there, the property with nothing to compare, and the second bound of the step that has two.
    assert_eq!(red_steps(&result), vec![3, 5, 7, 9, 13, 16, 17, 18], "{}", failures(&result));
    let error = |step: usize| result.steps[step].error.clone().unwrap_or_default();
    assert!(error(3).contains("width is over its 'max'") && error(3).contains("0.25 x the window's width (300.0)"), "{}", error(3));
    assert!(error(5).contains("0.5 x the parent's width (300.0)"), "{}", error(5));
    assert!(error(7).contains("5em at a font size of 20.0"), "{}", error(7));
    assert!(error(9).contains("'#list' is not below '#preview'"), "{}", error(9));
    assert!(error(16).contains("no node matches the selector of the other node '#nothing'"), "{}", error(16));
    assert!(error(17).contains("needs an 'expected', a 'min' or a 'max'"), "{}", error(17));
    assert!(error(18).contains("width is over its 'max'"), "{}", error(18));
}

#[test]
fn an_em_follows_the_text_size_the_system_gives() {
    // 4em at a font size of 20 px is 80 px high; at a text size of 1.5 the font is 30 px and the box 120: the em is the one of that moment.
    let result = run(json!([
        { "op": "wait_frame" },
        /* 1 */ { "op": "assert_layout", "selector": "#grow", "property": "height", "expected": { "em": 4 } },
        /* 2 */ { "op": "assert_layout", "selector": "#grow", "property": "height", "expected": 80 },
        { "op": "set_system_accessibility", "text_scale": 1.5 },
        { "op": "wait_frame" },
        { "op": "wait_frame" },
        /* 6 */ { "op": "assert_layout", "selector": "#grow", "property": "height", "expected": { "em": 4 } },
        /* 7 */ { "op": "assert_layout", "selector": "#grow", "property": "height", "expected": 120 },
        /* 8 */ { "op": "assert_layout", "selector": "#grow", "property": "height", "expected": 80 },
    ]));
    assert_eq!(red_steps(&result), vec![8], "only the 80 px of the old size fails once the text is 1.5 times bigger:\n{}", failures(&result));
}

/// A page of 300 x 300: a pill of 100 x 60 at (30, 20) that centres its icon of 20 x 10, and a box the same size that leaves its mark in the
/// corner.
fn pill_page() -> StyledDom {
    let block = |id: &str, css: &str| Dom::create_div().with_id(id.into()).with_css(css);
    let pill = block("pill", "display: flex; align-items: center; justify-content: center; width: 100px; height: 60px; margin: 20px 0 0 30px;")
        .with_child(block("icon", "width: 20px; height: 10px;"));
    let corner = block("corner", "width: 100px; height: 60px; margin: 20px 0 0 30px;").with_child(block("mark", "width: 20px; height: 10px;"));
    StyledDom::create_from_dom(
        Dom::create_body().with_css("margin: 0; padding: 0; width: 300px; height: 300px;").with_child(pill).with_child(corner),
    )
}

#[test]
fn within_and_the_middle_hold_on_a_laid_out_page_together_with_the_other_bounds() {
    let test: E2eTest = serde_json::from_value(json!({
        "name": "assert_layout_within",
        "config": { "continue_on_failure": true },
        "setup": { "window_width": 300, "window_height": 300, "dpi": 96 },
        "steps": [
            { "op": "wait_frame" },
            /* 1 */ { "op": "assert_layout", "selector": "#icon", "within": "#pill", "property": "center_x", "expected": 0 },
            /* 2 */ { "op": "assert_layout", "selector": "#icon", "within": "#pill", "property": "center_y", "expected": 0 },
            /* 3 */ { "op": "assert_layout", "selector": "#mark", "within": "#corner", "property": "center_x", "expected": -40 },
            /* 4 */ { "op": "assert_layout", "selector": "#mark", "within": "#corner", "property": "right", "expected": 20 },
            /* 5 */ { "op": "assert_layout", "selector": "#mark", "within": "#corner", "property": "bottom", "expected": 10 },
            /* 6 */ { "op": "assert_layout", "selector": "#icon", "within": "#pill", "property": "right", "max": { "of": "parent", "property": "width" } },
            /* 7 */ { "op": "assert_layout", "selector": "#mark", "within": "#corner", "property": "center_x", "expected": 0 },
            /* 8 */ { "op": "assert_layout", "selector": "#icon", "within": "#nowhere", "property": "center_x", "expected": 0 },
            /* 9 */ { "op": "assert_layout", "selector": "#corner", "below": "#pill" },
            /* 10 */ { "op": "assert_layout", "selector": "#icon", "within": 7, "property": "x", "expected": 0 },
        ],
    }))
    .expect("the scenario literal is a valid E2eTest");
    let result = run_e2e_test_with_dom(&test, Some(pill_page()));
    // Red: the mark is not centred, the container that is not there, and a container that is no selector.
    assert_eq!(red_steps(&result), vec![7, 8, 10], "{}", failures(&result));
    let error = |step: usize| result.steps[step].error.clone().unwrap_or_default();
    assert!(error(7).contains("'#mark' within '#corner' center_x mismatch"), "{}", error(7));
    assert!(error(8).contains("no node matches the 'within' selector '#nowhere'"), "{}", error(8));
    assert!(error(10).contains("'within' must be the selector of a container"), "{}", error(10));
}
