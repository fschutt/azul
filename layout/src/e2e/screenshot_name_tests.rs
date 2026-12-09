//! `take_screenshot` with a `name`: the picture answers with it (and its file in the shot folder carries it), a name that is no safe file
//! stem is refused with the reason, and a screenshot without a name is what it always was.
//!
//! A child of `runner`: the tests run the real dispatcher on a headless window. The file name in the shot folder is tested next to the
//! folder's own tests (`shot_dir_tests`).

use azul_core::{dom::Dom, styled_dom::StyledDom};

use super::run_e2e_test_keeping_runner;
use crate::e2e::{E2eTest, E2eTestResult};

fn run(steps: serde_json::Value) -> E2eTestResult {
    let mut scenario = serde_json::json!({
        "name": "screenshot_name",
        "config": { "continue_on_failure": true },
        "setup": { "window_width": 200, "window_height": 100, "dpi": 96 },
    });
    scenario["steps"] = steps;
    let test: E2eTest = serde_json::from_value(scenario).expect("the scenario literal is a valid E2eTest");
    let page = StyledDom::create_from_dom(Dom::create_body().with_css("margin: 0; padding: 0;"));
    run_e2e_test_keeping_runner(&test, Some(page)).0
}

#[test]
fn a_named_screenshot_answers_with_its_name_and_an_unsafe_name_is_refused() {
    let result = run(serde_json::json!([
        { "op": "wait_frame" },
        { "op": "take_screenshot", "name": "settings-stacked" },
        { "op": "assert_response", "contains": "\"name\":\"settings-stacked\"" },
        { "op": "take_screenshot", "name": "../evil" },
        { "op": "take_screenshot" },
    ]));
    let failed: Vec<_> = result.steps.iter().filter(|s| s.status != "pass").collect();
    let report = format!("{:#?}", result.steps.iter().map(|s| (s.step_index, &s.op, &s.status, &s.error)).collect::<Vec<_>>());
    assert_eq!(failed.len(), 1, "only the unsafe name fails:\n{report}");
    assert_eq!(failed[0].step_index, 3, "{report}");
    assert!(failed[0].error.clone().unwrap_or_default().contains("take_screenshot: the name"), "the reason is given: {report}");
}
