//! PROBE (not for landing): what the accessibility tree says of a TextInput widget after typing and after the focus left it.

use azul_core::{dom::Dom, styled_dom::StyledDom};

use super::{runner::run_e2e_test_with_dom, E2eTest};
use crate::widgets::text_input::TextInput;

fn page() -> StyledDom {
    let one = TextInput::create().with_text("One".into()).dom().with_id("one".into());
    let two = TextInput::create().with_text("Two".into()).dom().with_id("two".into());
    let mut dom = Dom::create_body().with_child(one).with_child(two);
    let (css, _) = azul_css::parser2::new_from_str("* { margin: 0; padding: 0; } body { font-size: 16px; width: 400px; }");
    StyledDom::create(&mut dom, css)
}

#[test]
fn probe4_text_input_a11y_value() {
    let steps = serde_json::json!([
        { "op": "wait_frame" },
        { "op": "get_node_accessibility", "selector": "#one" },
        { "op": "click", "selector": "#one" },
        { "op": "wait_frame" },
        { "op": "get_selection_state" },
        { "op": "text_input", "text": "X" },
        { "op": "wait_frame" },
        { "op": "assert_text", "selector": "#one", "expected": "__PROBE__" },
        { "op": "get_node_accessibility", "selector": "#one" },
        { "op": "click", "selector": "#two" },
        { "op": "wait_frame" },
        { "op": "assert_text", "selector": "#one", "expected": "__PROBE__" },
        { "op": "get_node_accessibility", "selector": "#one" },
        { "op": "get_node_accessibility", "selector": "#two" },
        { "op": "set_node_text", "node_id": 6, "text": "Changed" },
        { "op": "wait_frame" },
        { "op": "assert_text", "selector": "#two", "expected": "__PROBE__" },
        { "op": "get_node_accessibility", "selector": "#two" },
        { "op": "get_node_accessibility", "node_id": 6 },
        { "op": "wait_frame" },
        { "op": "get_node_accessibility", "selector": "#two" },
        { "op": "get_accessibility_tree" },
    ]);
    let test: E2eTest = serde_json::from_value(serde_json::json!({
        "name": "probe4",
        "config": { "continue_on_failure": true },
        "setup": { "window_width": 400, "window_height": 200, "dpi": 96 },
        "steps": steps,
    }))
    .unwrap();
    let result = run_e2e_test_with_dom(&test, Some(page()));
    for s in &result.steps {
        let r = s.response.as_ref().map(|r| format!("{r:?}")).unwrap_or_default();
        let r: String = r.chars().take(900).collect();
        eprintln!("PROBE4 step {} {} {} {} | {}", s.step_index, s.op, s.status, s.error.clone().unwrap_or_default(), r);
    }
}
