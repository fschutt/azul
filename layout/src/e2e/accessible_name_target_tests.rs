//! A node named by its ACCESSIBLE NAME: `accessible_name` (and `index` when several carry it), envelope keys of an op like `dom_id`, and the
//! same pair on `assert_exists` / `assert_not_exists`: the name the accessibility tree gives the node, what a screen reader announces, exactly.
//!
//! Icon-only pills and ribbon buttons have no text and a class that changes with every restyling; they have the name a person who cannot
//! see them is told. The ops are asked through `get_node_layout`, which answers the id of the node the target names.
//!
//! A child of `runner`: the tests run the real dispatcher on a headless window.

use azul_core::{dom::Dom, styled_dom::StyledDom};

use super::run_e2e_test_keeping_runner;
use crate::e2e::{E2eTest, E2eTestResult};

/// body(0) > a(1) "New page", b(2) "Page info", c(3) "New page": two nodes carry the same name.
fn page() -> StyledDom {
    let named = |name: &str| {
        Dom::create_div()
            .with_css("display: block; width: 200px; height: 30px; margin: 0;")
            .with_accessibility_name(name)
    };
    StyledDom::create_from_dom(
        Dom::create_body()
            .with_css("margin: 0; padding: 0;")
            .with_child(named("New page"))
            .with_child(named("Page info"))
            .with_child(named("New page")),
    )
}

fn run(steps: serde_json::Value) -> E2eTestResult {
    let mut scenario = serde_json::json!({
        "name": "accessible_name_target",
        "config": { "continue_on_failure": true },
        "setup": { "window_width": 400, "window_height": 300, "dpi": 96 },
    });
    scenario["steps"] = steps;
    let test: E2eTest = serde_json::from_value(scenario).expect("the scenario literal is a valid E2eTest");
    run_e2e_test_keeping_runner(&test, Some(page())).0
}

fn node_is(id: usize) -> serde_json::Value {
    serde_json::json!({ "op": "assert_response", "contains": format!("\"node_id\":{id}") })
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

/// A press by name lands on the node: `click` and `double_click` looked for a selector and a text only, and a
/// scenario that waited for "Page info" was told a moment later that there is no such node.
#[test]
fn a_click_finds_its_node_by_the_accessible_name() {
    let result = run(serde_json::json!([
        { "op": "click", "accessible_name": "Page info" },
        { "op": "double_click", "accessible_name": "New page", "index": 1 },
    ]));
    assert_eq!(failures(&result), "");
    let result = run(serde_json::json!([{ "op": "click", "accessible_name": "Nothing like it" }]));
    assert_ne!(failures(&result), "", "a name nobody carries is a miss");
}

/// The first node of a name, the `index`-th when several carry it, in document order.
#[test]
fn an_accessible_name_names_the_node_and_an_index_the_nth_of_that_name() {
    let result = run(serde_json::json!([
        { "op": "wait_frame" },
        { "op": "get_node_layout", "accessible_name": "Page info" },
        node_is(2),
        { "op": "get_node_layout", "accessible_name": "New page" },
        node_is(1),
        { "op": "get_node_layout", "accessible_name": "New page", "index": 1 },
        node_is(3),
    ]));
    assert!(result.status == "pass" && result.steps_failed == 0, "scenario failed:\n{}", failures(&result));
}

/// The name is the whole name: a part of it names nothing, and a name nobody has is a miss, never a node of a similar one.
#[test]
fn an_accessible_name_is_matched_exactly_and_a_miss_is_a_miss() {
    let result = run(serde_json::json!([
        { "op": "wait_frame" },
        { "op": "get_node_layout", "accessible_name": "New" },
        { "op": "get_node_layout", "accessible_name": "New page", "index": 2 },
        { "op": "get_node_layout", "accessible_name": "Nothing like it" },
    ]));
    let failed: Vec<_> = result.steps.iter().filter(|s| s.status != "pass").collect();
    assert_eq!(failed.len(), 3, "all three targets are misses:\n{}", failures(&result));
    assert!(failed.iter().all(|s| s.error.clone().unwrap_or_default().contains("No node found")), "{}", failures(&result));
}

/// `assert_exists` and `assert_not_exists` take the name too, and an `index` says how many carry it.
#[test]
fn the_existence_assertions_take_an_accessible_name() {
    let result = run(serde_json::json!([
        { "op": "wait_frame" },
        { "op": "assert_exists", "accessible_name": "Page info" },
        { "op": "assert_exists", "accessible_name": "New page", "index": 1 },
        { "op": "assert_exists", "accessible_name": "New page", "index": 2 },
        { "op": "assert_not_exists", "accessible_name": "Nothing like it" },
        { "op": "assert_not_exists", "accessible_name": "Page info" },
    ]));
    let failed: Vec<_> = result.steps.iter().filter(|s| s.status != "pass").collect();
    assert_eq!(failed.len(), 2, "only the third and the fifth assertion fail:\n{}", failures(&result));
    assert_eq!((failed[0].step_index, failed[1].step_index), (3, 5), "{}", failures(&result));
}
