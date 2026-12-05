//! A toolbar button formats the text of an editor: the format toggled at the caret shows in `get_typing_formats`.
//!
//! A press on a button moves the focus to it, and a field that loses its focus ends its editing session, so a format toggled
//! afterwards has no caret to carry it. A browser behaves the same, and a rich-text toolbar keeps the editor focused with the
//! idiom of the web: the button stops the default action of its mouse press. Driven through the real dispatcher on a headless
//! window.

use azul_core::{
    callbacks::Update,
    dom::{AttributeType, Dom, DomId, DomNodeId, NodeId},
    events::{EventFilter, HoverEventFilter, TextFormat},
    refany::RefAny,
    styled_dom::{NodeHierarchyItemId, StyledDom},
};

use super::{runner::run_e2e_test_with_dom, E2eTest, E2eTestResult};
use crate::callbacks::CallbackInfo;

/// body 0 > editor 1 > p 2 > text 3, then the button 4.
const EDITOR: usize = 1;

/// The press of the button does not take the focus from the editor.
extern "C" fn keep_the_focus(_data: RefAny, mut info: CallbackInfo) -> Update {
    info.prevent_default();
    Update::DoNothing
}

/// The release of the press on the button formats the editor.
extern "C" fn make_bold(_data: RefAny, mut info: CallbackInfo) -> Update {
    let editor = DomNodeId {
        dom: DomId::ROOT_ID,
        node: NodeHierarchyItemId::from_crate_internal(Some(NodeId::new(EDITOR))),
    };
    info.toggle_text_format(editor, TextFormat::Bold);
    Update::DoNothing
}

fn page(keeps_the_focus: bool) -> StyledDom {
    let mut button = Dom::create_div().with_id("bold".into()).with_css("width: 80px; height: 30px; background: #cccccc;").with_callback(
        EventFilter::Hover(HoverEventFilter::LeftMouseUp),
        RefAny::new(()),
        make_bold as usize,
    );
    if keeps_the_focus {
        button = button.with_callback(
            EventFilter::Hover(HoverEventFilter::MouseDown),
            RefAny::new(()),
            keep_the_focus as usize,
        );
    }
    let editor = Dom::create_div()
        .with_id("editor".into())
        .with_attribute(AttributeType::ContentEditable(true))
        .with_attribute(AttributeType::TabIndex(0))
        .with_css("width: 300px; height: 40px;")
        .with_child(Dom::create_p().with_child(Dom::create_text_do_not_use_without_block_level_wrapper("Hello")));
    let mut dom = Dom::create_body().with_child(editor).with_child(button);
    let (css, _) = azul_css::parser2::new_from_str(
        "* { margin: 0; padding: 0; } body { width: 400px; height: 300px; font-family: 'Azul Mock Mono'; font-size: 16px; }",
    );
    StyledDom::create(&mut dom, css)
}

fn run(keeps_the_focus: bool, then: serde_json::Value) -> E2eTestResult {
    let test: E2eTest = serde_json::from_value(serde_json::json!({
        "name": "toolbar_format",
        "config": { "continue_on_failure": true },
        "setup": { "window_width": 400, "window_height": 300, "dpi": 96 },
        "steps": [
            { "op": "wait_frame" },
            { "op": "wait", "ms": 100 },
            { "op": "click", "selector": "#editor" },
            { "op": "wait_frame" },
            { "op": "click", "selector": "#bold" },
            { "op": "wait_frame" },
            then,
        ],
    }))
    .expect("the scenario literal is a valid E2eTest");
    run_e2e_test_with_dom(&test, Some(page(keeps_the_focus)))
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

/// The button stops the default of its press: the editor keeps its focus and its session, and the toggle shows.
#[test]
fn a_button_that_stops_its_press_formats_the_editor_at_its_caret() {
    let result = run(
        true,
        serde_json::json!({ "op": "assert_text", "selector": "#editor", "expected": "Hello" }),
    );
    assert!(result.status == "pass" && result.steps_failed == 0, "{}", failures(&result));
    let formats = run(
        true,
        serde_json::json!({ "op": "get_typing_formats", "node": "#editor" }),
    );
    assert!(formats.steps.last().is_some_and(|s| {
        s.response.as_ref().is_some_and(|r| r.to_string().contains("bold: true"))
    }), "the toggle is not at the caret:\n{}", failures(&formats));
}

/// A button that does not stop its press takes the focus: the session ends and the toggle has no caret to carry it.
#[test]
fn a_button_that_takes_the_focus_ends_the_session_the_toggle_needed() {
    let formats = run(
        false,
        serde_json::json!({ "op": "get_typing_formats", "node": "#editor" }),
    );
    assert!(formats.steps.last().is_some_and(|s| {
        s.response.as_ref().is_some_and(|r| r.to_string().contains("null"))
    }), "the editor kept a caret after a press elsewhere:\n{}", failures(&formats));
}
