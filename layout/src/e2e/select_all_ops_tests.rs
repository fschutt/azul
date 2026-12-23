//! A callback selects all the text of a field (`CallbackInfo::select_all_text`), through the real dispatcher on a headless
//! window: a field that selects its text when it takes the focus is typed over, as an address bar is. The shortcut does the
//! same when a scenario presses it (Ctrl, or Cmd on a Mac, with A): the headless runner applies it with the body the shells use.

use azul_core::{
    callbacks::Update,
    dom::{Dom, EventFilter, FocusEventFilter},
    events::WindowEventFilter,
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

/// A page of static text and nothing a focus could land on: the selectable paragraph `#para`, the chrome `#chrome` that sets
/// `user-select: none`.
fn static_text_mount() -> serde_json::Value {
    serde_json::json!({
        "op": "mount",
        "collapse_whitespace": true,
        "html": [
            "<div id=\"root\">",
            "<p id=\"para\">Hello azul paragraph text to select</p>",
            "<p id=\"chrome\">Chrome</p>",
            "</div>"
        ],
        "css": [
            "html, body { margin: 0; padding: 0; }",
            "#root { width: 400px; height: 300px; background: white; font-family: \"Azul Mock Mono\"; font-size: 16px; }",
            "#chrome { user-select: none; }"
        ],
    })
}

/// Click into the paragraph (it takes no focus), press the shortcut.
fn click_into_the_paragraph_and_select_all() -> Vec<serde_json::Value> {
    let mut steps = vec![
        serde_json::json!({ "op": "wait_frame" }),
        serde_json::json!({ "op": "click", "selector": "#para" }),
        serde_json::json!({ "op": "wait_frame" }),
    ];
    steps.extend(select_all_shortcut());
    steps.push(serde_json::json!({ "op": "wait_frame" }));
    steps
}

/// Ctrl+A over static text while no node has the focus selects the selectable text of the document: the paragraph, not the chrome
/// that sets `user-select: none`. The shortcut was the engine's only in an editing focus or over a range.
#[test]
fn the_select_all_shortcut_selects_the_selectable_static_text_while_no_node_has_the_focus() {
    let mut steps = vec![static_text_mount()];
    steps.extend(click_into_the_paragraph_and_select_all());
    steps.extend([
        serde_json::json!({ "op": "has_selection" }),
        serde_json::json!({ "op": "assert_response", "path": "result", "equals": true }),
        serde_json::json!({ "op": "get_node_selection_ranges", "target": "#para" }),
        serde_json::json!({ "op": "assert_response", "path": "result", "len": 1 }),
        serde_json::json!({ "op": "assert_response", "path": "result[0].start.offset", "equals": 0 }),
        serde_json::json!({ "op": "assert_response", "path": "result[0].end.offset", "equals": 35 }),
        serde_json::json!({ "op": "get_node_selection_ranges", "target": "#chrome" }),
        serde_json::json!({ "op": "assert_response", "path": "result", "len": 0 }),
        serde_json::json!({ "op": "assert_manager_invariants" }),
    ]);
    let test: E2eTest = serde_json::from_value(serde_json::json!({
        "name": "select_all_static_text_without_focus",
        "config": { "continue_on_failure": true },
        "setup": { "window_width": 400, "window_height": 300, "dpi": 96 },
        "steps": steps,
    }))
    .expect("the scenario literal is a valid E2eTest");
    let result = run_e2e_test(&test);
    assert!(
        result.status == "pass" && result.steps_failed == 0,
        "the shortcut did not select the static text:\n{}",
        failures(&result)
    );
}

/// Without a session over text, and over text that is not selectable, the shortcut selects nothing: the engine claims it only
/// where it has text to select.
#[test]
fn the_select_all_shortcut_claims_nothing_where_there_is_no_selectable_text() {
    let mut steps = vec![
        static_text_mount(),
        serde_json::json!({ "op": "wait_frame" }),
        serde_json::json!({ "op": "click", "selector": "#chrome" }),
        serde_json::json!({ "op": "wait_frame" }),
    ];
    steps.extend(select_all_shortcut());
    steps.extend([
        serde_json::json!({ "op": "wait_frame" }),
        serde_json::json!({ "op": "has_selection" }),
        serde_json::json!({ "op": "assert_response", "path": "result", "equals": false }),
        serde_json::json!({ "op": "get_node_selection_ranges", "target": "#para" }),
        serde_json::json!({ "op": "assert_response", "path": "result", "len": 0 }),
    ]);
    let test: E2eTest = serde_json::from_value(serde_json::json!({
        "name": "select_all_claims_nothing_over_chrome",
        "config": { "continue_on_failure": true },
        "setup": { "window_width": 400, "window_height": 300, "dpi": 96 },
        "steps": steps,
    }))
    .expect("the scenario literal is a valid E2eTest");
    let result = run_e2e_test(&test);
    assert!(
        result.status == "pass" && result.steps_failed == 0,
        "the shortcut selected text it must not:\n{}",
        failures(&result)
    );
}

/// An app that handles the key says so with `prevent_default`, and the text stays as it was; an app that only watches the key
/// leaves the shortcut to the engine.
extern "C" fn consume_the_key(_data: RefAny, mut info: CallbackInfo) -> Update {
    info.prevent_default();
    Update::DoNothing
}

extern "C" fn watch_the_key(_data: RefAny, _info: CallbackInfo) -> Update {
    Update::DoNothing
}

/// body > div#para holding a line of text, with the key handler of a window.
fn page_with_a_key_handler(handler: usize) -> StyledDom {
    let mut dom = Dom::create_body()
        .with_callback(EventFilter::Window(WindowEventFilter::VirtualKeyDown), RefAny::new(()), handler)
        .with_child(
            Dom::create_div()
                .with_id("para".into())
                .with_child(Dom::create_text_do_not_use_without_block_level_wrapper("Hello azul paragraph")),
        );
    let (css, _) = azul_css::parser2::new_from_str(
        "* { margin: 0; padding: 0; } body { width: 400px; height: 300px; font-size: 16px; } #para { width: 300px; height: 30px; }",
    );
    StyledDom::create(&mut dom, css)
}

fn has_selection_after_the_shortcut(handler: usize) -> bool {
    let mut steps = click_into_the_paragraph_and_select_all();
    steps.extend([
        serde_json::json!({ "op": "has_selection" }),
        serde_json::json!({ "op": "assert_response", "path": "result", "type": "bool" }),
    ]);
    let test: E2eTest = serde_json::from_value(serde_json::json!({
        "name": "select_all_with_a_key_handler",
        "config": { "continue_on_failure": true },
        "setup": { "window_width": 400, "window_height": 300, "dpi": 96 },
        "steps": steps,
    }))
    .expect("the scenario literal is a valid E2eTest");
    let result = run_e2e_test_with_dom(&test, Some(page_with_a_key_handler(handler)));
    let answer = result
        .steps
        .iter()
        .rev()
        .find(|s| s.op == "has_selection")
        .and_then(|s| s.response.clone())
        .expect("the step answered");
    answer
        .pointer("/value/result")
        .or_else(|| answer.get("result"))
        .or_else(|| answer.get("value"))
        .and_then(serde_json::Value::as_bool)
        .expect("a bool")
}

#[test]
fn an_app_that_consumes_the_key_keeps_the_text_unselected_and_one_that_watches_it_does_not() {
    assert!(
        !has_selection_after_the_shortcut(consume_the_key as usize),
        "the handler called prevent_default: the shortcut is the app's"
    );
    assert!(
        has_selection_after_the_shortcut(watch_the_key as usize),
        "the handler only watched the key: the engine selects the text"
    );
}

/// A document of two selectable paragraphs: the shortcut selects across both of them. A caret in
/// one of them is not a selection, the text of both is: `has_selection` and `has_any_selection`
/// answer for the selection across blocks, not only for the ranges of the editing session.
#[test]
fn the_select_all_shortcut_over_two_paragraphs_is_a_selection_the_queries_report() {
    let mut steps = vec![
        serde_json::json!({
            "op": "mount",
            "collapse_whitespace": true,
            "html": [
                "<div id=\"root\">",
                "<p id=\"first\">First paragraph of text</p>",
                "<p id=\"second\">Second paragraph of text</p>",
                "</div>"
            ],
            "css": [
                "html, body { margin: 0; padding: 0; }",
                "#root { width: 400px; height: 300px; background: white; font-family: \"Azul Mock Mono\"; font-size: 16px; }"
            ],
        }),
        serde_json::json!({ "op": "wait_frame" }),
        serde_json::json!({ "op": "click", "selector": "#second" }),
        serde_json::json!({ "op": "wait_frame" }),
        serde_json::json!({ "op": "has_selection" }),
        serde_json::json!({ "op": "assert_response", "path": "result", "equals": false }),
        serde_json::json!({ "op": "has_any_selection" }),
        serde_json::json!({ "op": "assert_response", "path": "result", "equals": false }),
    ];
    steps.extend(select_all_shortcut());
    steps.extend([
        serde_json::json!({ "op": "wait_frame" }),
        serde_json::json!({ "op": "has_selection" }),
        serde_json::json!({ "op": "assert_response", "path": "result", "equals": true }),
        serde_json::json!({ "op": "has_any_selection" }),
        serde_json::json!({ "op": "assert_response", "path": "result", "equals": true }),
        serde_json::json!({ "op": "get_node_selection_ranges", "target": "#first" }),
        serde_json::json!({ "op": "assert_response", "path": "result", "len": 1 }),
        serde_json::json!({ "op": "get_node_selection_ranges", "target": "#second" }),
        serde_json::json!({ "op": "assert_response", "path": "result", "len": 1 }),
    ]);
    let test: E2eTest = serde_json::from_value(serde_json::json!({
        "name": "select_all_over_two_paragraphs_is_a_selection",
        "config": { "continue_on_failure": true },
        "setup": { "window_width": 400, "window_height": 300, "dpi": 96 },
        "steps": steps,
    }))
    .expect("the scenario literal is a valid E2eTest");
    let result = run_e2e_test(&test);
    assert!(
        result.status == "pass" && result.steps_failed == 0,
        "the selection across two paragraphs is not reported:\n{}",
        failures(&result)
    );
}

/// Two filled fields, `#one` ("One") and `#two` ("Two"), and an area with several lines, `#notes` ("Notes"). None of them
/// does anything when it takes the focus.
fn form() -> StyledDom {
    use crate::widgets::text_area::TextArea;
    let mut dom = Dom::create_body()
        .with_child(TextInput::create().with_text("One".into()).dom().with_id("one".into()))
        .with_child(TextInput::create().with_text("Two".into()).dom().with_id("two".into()))
        .with_child(TextArea::create().with_text("Notes".into()).dom().with_id("notes".into()));
    let (css, _) = azul_css::parser2::new_from_str("* { margin: 0; padding: 0; } body { font-size: 16px; width: 400px; }");
    StyledDom::create(&mut dom, css)
}

/// Runs `steps` on [`form`] and holds its three texts against `texts`.
fn assert_the_form_reads(steps: Vec<serde_json::Value>, texts: [&str; 3]) {
    let mut all = vec![serde_json::json!({ "op": "wait_frame" })];
    all.extend(steps);
    for (selector, expected) in ["#one", "#two", "#notes"].into_iter().zip(texts) {
        all.push(serde_json::json!({ "op": "assert_text", "selector": selector, "expected": expected }));
    }
    let test: E2eTest = serde_json::from_value(serde_json::json!({
        "name": "tab_type_tab_type",
        "config": { "continue_on_failure": true },
        "setup": { "window_width": 400, "window_height": 300, "dpi": 96 },
        "steps": all,
    }))
    .expect("the scenario literal is a valid E2eTest");
    let result = run_e2e_test_with_dom(&test, Some(form()));
    assert!(result.status == "pass" && result.steps_failed == 0, "{texts:?}:\n{}", failures(&result));
}

/// The key with its modifiers, pressed and let go, and the frame after it.
fn pressed(key: &str, modifiers: serde_json::Value) -> Vec<serde_json::Value> {
    vec![
        serde_json::json!({ "op": "key_down", "key": key, "modifiers": modifiers.clone() }),
        serde_json::json!({ "op": "key_up", "key": key, "modifiers": modifiers }),
        serde_json::json!({ "op": "wait_frame" }),
    ]
}

fn typed(text: &str) -> Vec<serde_json::Value> {
    vec![serde_json::json!({ "op": "text_input", "text": text }), serde_json::json!({ "op": "wait_frame" })]
}

/// Data entry is Tab, type, Tab, type: each field of one line takes the focus with its value selected, and what is typed
/// replaces it. The area with several lines takes a caret behind its text.
#[test]
fn tab_into_a_filled_field_selects_its_value() {
    let tab = || pressed("Tab", serde_json::json!({}));
    let steps = [tab(), typed("x"), tab(), typed("y"), tab(), typed("z")].concat();
    assert_the_form_reads(steps, ["x", "y", "Notesz"]);
}

/// Shift+Tab goes back into a field that was written in: its value is selected, not only its caret put back.
#[test]
fn shift_tab_back_into_a_field_selects_its_value() {
    let tab = || pressed("Tab", serde_json::json!({}));
    let back = pressed("Tab", serde_json::json!({ "shift": true }));
    let steps = [tab(), typed("ab"), tab(), back, typed("c")].concat();
    assert_the_form_reads(steps, ["c", "Two", "Notes"]);
}

/// A press into a field puts a caret there and selects nothing, also after the keyboard has walked.
#[test]
fn a_press_into_a_filled_field_selects_nothing() {
    let press = vec![
        serde_json::json!({ "op": "click", "selector": "#two" }),
        serde_json::json!({ "op": "wait_frame" }),
    ];
    let steps = [pressed("Tab", serde_json::json!({})), press, typed("x")].concat();
    assert_the_form_reads(steps, ["One", "Twox", "Notes"]);
}
