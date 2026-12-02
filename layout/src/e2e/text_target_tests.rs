//! The `text` target of an op: the first node whose text EQUALS it, else the first whose text CONTAINS it; with the envelope key
//! `text_exact` only an equal text counts.
//!
//! The page has three tabs whose texts contain each other, REVIEW before VIEW before VIEW ALL, as AzWriter's tab strip has REVIEW before
//! VIEW: a click on `VIEW` used to land on the first node that contains it, the REVIEW tab. The ops are asked through `get_node_layout`,
//! which answers the id of the node the target names.
//!
//! A child of `runner`: the tests run the real dispatcher on a headless window.

use azul_core::{dom::Dom, styled_dom::StyledDom};

use super::run_e2e_test_keeping_runner;
use crate::e2e::{E2eTest, E2eTestResult};

/// body(0) > review(1) > "REVIEW"(2), view(3) > "VIEW"(4), view all(5) > "VIEW ALL"(6).
fn page() -> StyledDom {
    let tab = |text: &str| {
        Dom::create_div()
            .with_css("display: block; width: 200px; height: 30px; margin: 0;")
            .with_child(Dom::create_text_do_not_use_without_block_level_wrapper(text))
    };
    StyledDom::create_from_dom(
        Dom::create_body()
            .with_css("margin: 0; padding: 0;")
            .with_child(tab("REVIEW"))
            .with_child(tab("VIEW"))
            .with_child(tab("VIEW ALL")),
    )
}

fn run(steps: serde_json::Value) -> E2eTestResult {
    let mut scenario = serde_json::json!({
        "name": "text_target",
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

/// `VIEW` names the tab "VIEW" and not the tab "REVIEW" that comes first and contains it; `VIEW ALL` is no better a match for it either.
///
/// Mutation: the first node whose text contains the target (the state before): node 2, the REVIEW tab.
#[test]
fn a_text_that_equals_a_node_beats_a_node_that_only_contains_it() {
    let result = run(serde_json::json!([
        { "op": "wait_frame" },
        { "op": "get_node_layout", "text": "VIEW" },
        node_is(4),
        { "op": "get_node_layout", "text": "  VIEW " },
        node_is(4),
    ]));
    assert!(result.status == "pass" && result.steps_failed == 0, "scenario failed:\n{}", failures(&result));
}

/// A text that no node equals still finds the first that contains it, as it always did.
#[test]
fn a_text_that_no_node_equals_still_finds_the_first_node_that_contains_it() {
    let result = run(serde_json::json!([
        { "op": "wait_frame" },
        { "op": "get_node_layout", "text": "EVIEW" },
        node_is(2),
        { "op": "get_node_layout", "text": "IEW AL" },
        node_is(6),
    ]));
    assert!(result.status == "pass" && result.steps_failed == 0, "scenario failed:\n{}", failures(&result));
}

/// `text_exact` is the envelope key of the op, a sibling of `op` like `dom_id`: an equal text counts, and a text that is only contained
/// in one is no match.
#[test]
fn with_text_exact_only_an_equal_text_counts() {
    let result = run(serde_json::json!([
        { "op": "wait_frame" },
        { "op": "get_node_layout", "text": "VIEW", "text_exact": true },
        node_is(4),
        { "op": "get_node_layout", "text": "VIEW ALL", "text_exact": true },
        node_is(6),
        { "op": "get_node_layout", "text": "EVIEW", "text_exact": true },
        { "op": "get_node_layout", "text": "EVIEW", "text_exact": false },
        node_is(2),
    ]));
    let failed: Vec<_> = result.steps.iter().filter(|s| s.status != "pass").collect();
    assert_eq!(failed.len(), 1, "only the exact target 'EVIEW' fails:\n{}", failures(&result));
    assert_eq!(failed[0].step_index, 5, "{}", failures(&result));
    assert!(failed[0].error.clone().unwrap_or_default().contains("No node found"), "{}", failures(&result));
}
