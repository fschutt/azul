//! A scripted `click` on a window that sits on a phone is a tap: the pointer is gone once the click is delivered.
//!
//! A finger that lifted leaves nothing under it (touch has no hover), and the shells end a real tap so (`android/mod.rs`,
//! `ios/mod.rs`: the pointer leaves after the click). The `click` op is a mouse click - move, press, release - and left the
//! pointer over the control it clicked, so a picture taken after it on a phone showed the tapped button in its hover face (WP-E1's
//! ledger E10). On a touch platform, and in a window with a simulated phone (`WindowFlags::display_preset`), the op ends with the
//! pointer out of the window; on a desktop it does not.

use super::{run_e2e_test, E2eTest, E2eTestResult};

fn run(name: &str, steps: Vec<serde_json::Value>) -> E2eTestResult {
    let test: E2eTest = serde_json::from_value(serde_json::json!({
        "name": name,
        "config": { "continue_on_failure": true },
        "setup": { "window_width": 400, "window_height": 300, "dpi": 96 },
        "steps": steps,
    }))
    .expect("the scenario literal is a valid E2eTest");
    run_e2e_test(&test)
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

/// A blue box with a green hover face, mounted and landed; `before_the_click` runs between the mount and the click.
fn box_clicked(before_the_click: Vec<serde_json::Value>) -> Vec<serde_json::Value> {
    let mut steps = vec![
        serde_json::json!({
            "op": "mount",
            "html": ["<div id=\"box\"></div>"],
            "css": ["html, body { margin: 0; }",
                    "#box { width: 200px; height: 100px; background-color: #0000ff; }",
                    "#box:hover { background-color: #00ff00; }"],
        }),
        serde_json::json!({ "op": "wait_frame" }),
        serde_json::json!({ "op": "wait", "ms": 100 }),
    ];
    steps.extend(before_the_click);
    steps.extend([
        serde_json::json!({ "op": "click", "selector": "#box" }),
        serde_json::json!({ "op": "wait_frame" }),
        serde_json::json!({ "op": "wait_frame" }),
        serde_json::json!({ "op": "wait", "ms": 200 }),
        serde_json::json!({ "op": "get_node_css_properties", "selector": "#box" }),
    ]);
    steps
}

fn answer_contains(fragment: &str) -> serde_json::Value {
    serde_json::json!({ "op": "assert_response", "contains": fragment })
}

fn answer_lacks(fragment: &str) -> serde_json::Value {
    serde_json::json!({ "op": "assert_response", "not_contains": fragment })
}

/// The control: a click on a desktop window is a mouse click, and the pointer stays over the box (its hover face is the
/// face a mouse shows). Without this the test below would pass for any page that never hovers.
#[test]
fn a_click_on_a_desktop_window_leaves_the_pointer_over_the_node() {
    let mut steps = box_clicked(Vec::new());
    steps.push(answer_contains("background-color: #00ff00ff"));
    let result = run("click_on_a_desktop", steps);
    assert!(result.status == "pass" && result.steps_failed == 0, "failed:\n{}", failures(&result));
}

/// On a window that sits on a Pixel 8 the click is a tap: the box is not hovered afterwards.
///
/// Mutation: `click_is_a_tap` answering false (the pointer stays over the node, the hover face is the green one).
#[test]
fn a_click_on_a_window_on_a_phone_is_a_tap_that_leaves_nothing_hovered() {
    let mut steps = box_clicked(vec![
        serde_json::json!({ "op": "set_display_preset", "preset": "pixel8" }),
        serde_json::json!({ "op": "wait_frame" }),
    ]);
    steps.push(answer_contains("background-color: #0000ffff"));
    steps.push(answer_lacks("background-color: #00ff00ff"));
    let result = run("click_on_a_phone", steps);
    assert!(result.status == "pass" && result.steps_failed == 0, "failed:\n{}", failures(&result));
}

/// The handler of a click puts the window on a simulated Pixel 8, as AzWidgets' phone buttons do.
extern "C" fn put_on_a_pixel(_data: azul_core::refany::RefAny, mut info: crate::callbacks::CallbackInfo) -> azul_core::callbacks::Update {
    let mut state = info.get_current_window_state().clone();
    state.flags.display_preset = azul_core::display_features::DisplayPreset::Pixel8;
    info.modify_window_state(state);
    azul_core::callbacks::Update::DoNothing
}

/// A tap that ends with the pointer out of the window queues one state more after the release, built before the click's handler
/// ran. What the handler changed in the window (a display preset, the system bars) must survive it: the AzWidgets page
/// stayed `"preset":"off"` after a tap on its "Pixel 8" button on a phone, because the last state of the sequence carried the
/// flags the window had before.
#[test]
fn what_the_handler_of_a_tap_sets_on_the_window_survives_the_last_state_of_the_tap() {
    use azul_core::{
        dom::{Dom, EventFilter, HoverEventFilter},
        refany::RefAny,
        styled_dom::StyledDom,
    };

    let mut dom = Dom::create_body().with_child(
        Dom::create_div()
            .with_id("phone-button".into())
            .with_css("width: 200px; height: 100px; background-color: #0000ff;")
            .with_callback(EventFilter::Hover(HoverEventFilter::Click), RefAny::new(()), put_on_a_pixel as usize),
    );
    let (css, _) = azul_css::parser2::new_from_str("* { margin: 0; padding: 0; }");
    let test: super::E2eTest = serde_json::from_value(serde_json::json!({
        "name": "a_tap_keeps_what_its_handler_set",
        "config": { "continue_on_failure": true },
        "setup": { "window_width": 400, "window_height": 300, "dpi": 96 },
        "steps": [
            { "op": "wait_frame" },
            // the window sits on another phone to begin with, so that the click is a tap
            { "op": "set_display_preset", "preset": "iphone_island" },
            { "op": "wait_frame" },
            { "op": "get_display_features" },
            answer_contains("\"preset\":\"iphone_island\""),
            { "op": "click", "selector": "#phone-button" },
            { "op": "wait_frame" },
            { "op": "wait_frame" },
            { "op": "get_display_features" },
            answer_contains("\"preset\":\"pixel8\""),
        ],
    }))
    .expect("the scenario literal is a valid E2eTest");
    let result = super::runner::run_e2e_test_with_dom(&test, Some(StyledDom::create(&mut dom, css)));
    assert!(result.status == "pass" && result.steps_failed == 0, "failed:\n{}", failures(&result));
}
