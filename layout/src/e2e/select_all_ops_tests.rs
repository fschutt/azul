//! A callback selects all the text of a field (`CallbackInfo::select_all_text`), through the real dispatcher on a headless
//! window: a field that selects its text when it takes the focus is typed over, as an address bar is.

use azul_core::{
    callbacks::Update,
    dom::{Dom, EventFilter, FocusEventFilter},
    refany::RefAny,
    styled_dom::StyledDom,
};

use super::{runner::run_e2e_test_with_dom, E2eTest, E2eTestResult};
use crate::{callbacks::CallbackInfo, widgets::text_input::TextInput};

/// The field took the focus: all of its text is selected.
extern "C" fn select_on_focus(_data: RefAny, mut info: CallbackInfo) -> Update {
    let field = info.get_hit_node();
    info.select_all_text(field);
    Update::DoNothing
}

/// Two fields: `#one` ("One") selects its text when it takes the focus, `#two` ("Two") does nothing.
fn page() -> StyledDom {
    let one = TextInput::create()
        .with_text("One".into())
        .dom()
        .with_id("one".into())
        .with_callback(
            EventFilter::Focus(FocusEventFilter::FocusReceived),
            RefAny::new(()),
            select_on_focus as usize,
        );
    let two = TextInput::create().with_text("Two".into()).dom().with_id("two".into());
    let mut dom = Dom::create_body().with_child(one).with_child(two);
    let (css, _) = azul_css::parser2::new_from_str("* { margin: 0; padding: 0; } body { font-size: 16px; width: 400px; }");
    StyledDom::create(&mut dom, css)
}

fn run(steps: serde_json::Value) -> E2eTestResult {
    let test: E2eTest = serde_json::from_value(serde_json::json!({
        "name": "select_all_on_focus",
        "config": { "continue_on_failure": true },
        "setup": { "window_width": 400, "window_height": 200, "dpi": 96 },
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

/// Tab puts the focus on `#one`, its callback selects all, and the typed `x` replaces "One"; `#two` is not touched.
#[test]
fn typing_over_a_field_that_selected_its_text_on_focus_replaces_all_of_it() {
    let result = run(serde_json::json!([
        { "op": "wait_frame" },
        { "op": "key_down", "key": "Tab" },
        { "op": "key_up", "key": "Tab" },
        { "op": "wait_frame" },
        { "op": "text_input", "text": "x" },
        { "op": "wait_frame" },
        { "op": "assert_text", "selector": "#one", "expected": "x" },
        { "op": "assert_text", "selector": "#two", "expected": "Two" },
    ]));
    assert!(
        result.status == "pass" && result.steps_failed == 0,
        "the field's text was not all selected:\n{}",
        failures(&result)
    );
}
