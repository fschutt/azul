//! A callback selects all the text of a field (`CallbackInfo::select_all_text`), through the real dispatcher on a headless
//! window: a field that selects its text when it takes the focus is typed over, as an address bar is. The shortcut does the
//! same when a scenario presses it (Ctrl, or Cmd on a Mac, with A): the headless runner applies it with the body the shells use.

use azul_core::{
    callbacks::Update,
    dom::{Dom, EventFilter, FocusEventFilter},
    refany::RefAny,
    styled_dom::StyledDom,
};

use super::{run_e2e_test, runner::run_e2e_test_with_dom, E2eTest, E2eTestResult};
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

/// The select-all shortcut of a scenario: `a` with the platform's primary modifier.
fn select_all_shortcut() -> Vec<serde_json::Value> {
    let primary = serde_json::json!({ "primary": true });
    vec![
        serde_json::json!({ "op": "key_down", "key": "a", "modifiers": primary.clone() }),
        serde_json::json!({ "op": "key_up", "key": "a", "modifiers": primary }),
    ]
}

/// Click into `#two`, press the shortcut, type `x`: the typed text replaces all of "Two" and `#one` is not touched. Before the
/// runner applied the shortcut the caret stayed a caret and the text went in behind "Two".
#[test]
fn the_select_all_shortcut_of_a_scenario_selects_the_whole_text_of_a_field() {
    let mut steps = vec![
        serde_json::json!({ "op": "wait_frame" }),
        serde_json::json!({ "op": "click", "selector": "#two" }),
        serde_json::json!({ "op": "wait_frame" }),
    ];
    steps.extend(select_all_shortcut());
    steps.extend([
        serde_json::json!({ "op": "wait_frame" }),
        serde_json::json!({ "op": "text_input", "text": "x" }),
        serde_json::json!({ "op": "wait_frame" }),
        serde_json::json!({ "op": "assert_text", "selector": "#two", "expected": "x" }),
        serde_json::json!({ "op": "assert_text", "selector": "#one", "expected": "One" }),
    ]);
    let result = run(serde_json::Value::Array(steps));
    assert!(
        result.status == "pass" && result.steps_failed == 0,
        "the shortcut did not select the whole text:\n{}",
        failures(&result)
    );
}

/// A contenteditable block: after a click the selection is a caret, after the shortcut it is one range over the whole text.
#[test]
fn the_select_all_shortcut_turns_the_caret_of_an_editable_block_into_one_range_over_its_text() {
    let mut steps = vec![
        serde_json::json!({
            "op": "mount",
            "html": ["<div id=\"ed\" contenteditable=\"true\">Hello World</div>"],
            "css": ["#ed { width: 300px; height: 40px; font-size: 16px; }"],
        }),
        serde_json::json!({ "op": "wait_frame" }),
        serde_json::json!({ "op": "click", "selector": "#ed" }),
        serde_json::json!({ "op": "wait_frame" }),
        serde_json::json!({ "op": "get_node_selection_ranges", "target": "#ed" }),
        serde_json::json!({ "op": "assert_response", "path": "result", "len": 0 }),
    ];
    steps.extend(select_all_shortcut());
    steps.extend([
        serde_json::json!({ "op": "wait_frame" }),
        serde_json::json!({ "op": "get_node_selection_ranges", "target": "#ed" }),
        serde_json::json!({ "op": "assert_response", "path": "result", "len": 1 }),
        serde_json::json!({ "op": "assert_response", "path": "result[0].start.offset", "equals": 0 }),
        serde_json::json!({ "op": "assert_response", "path": "result[0].end.offset", "equals": 11 }),
    ]);
    let test: E2eTest = serde_json::from_value(serde_json::json!({
        "name": "select_all_shortcut_editable_block",
        "config": { "continue_on_failure": true },
        "setup": { "window_width": 400, "window_height": 200, "dpi": 96 },
        "steps": steps,
    }))
    .expect("the scenario literal is a valid E2eTest");
    let result = run_e2e_test(&test);
    assert!(
        result.status == "pass" && result.steps_failed == 0,
        "the caret was not turned into a range:\n{}",
        failures(&result)
    );
}

/// The menu/select-all corpus scenario of an editable paragraph promises a focused field; run the fixture itself so it cannot
/// silently lose the contenteditable flag. The static paragraph of the corpus (scenario 18900) records that Ctrl+A over
/// static text selects no text while no node has the focus.
#[test]
fn the_menu_select_all_scenario_selects_its_editable_paragraph() {
    let test: E2eTest = serde_json::from_str(include_str!(
        "../../../e2e/long-press-menu-select-all-copy-of-an-editable-paragraph.json"
    ))
    .expect("the menu/select-all fixture is valid");
    let result = run_e2e_test(&test);
    assert!(
        result.status == "pass" && result.steps_failed == 0,
        "the paragraph was not focused and selected:\n{}",
        failures(&result)
    );
}
