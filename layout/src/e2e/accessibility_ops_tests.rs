//! The system's accessibility settings over the debug server and in scenario files:
//! `get_system_accessibility` / `set_system_accessibility`, driven end to end through the REAL op
//! dispatch (`process_debug_event` + the scenario runner) on a headless window.
//!
//! The same file of a scenario runs on a desktop, an emulator and a phone, so a text size, a bold
//! text or a reduced motion is a step like any other: nothing needs a real phone to be switched.
//! The headless window mounts its own DOM, so the sizes below are the engine's own: a line
//! height in px, a box in em and a box in px, and what the text size does to each.

use super::{run_e2e_test, E2eTest, E2eTestResult};

/// Run `steps` as one headless scenario on a 600x400 window.
fn run(name: &str, continue_on_failure: bool, steps: serde_json::Value) -> E2eTestResult {
    let test: E2eTest = serde_json::from_value(serde_json::json!({
        "name": name,
        "config": { "continue_on_failure": continue_on_failure },
        "setup": { "window_width": 600, "window_height": 400, "dpi": 96 },
        "steps": steps,
    }))
    .expect("the scenario literal is a valid E2eTest");
    run_e2e_test(&test)
}

/// Every failing step, one line each.
fn failures(result: &E2eTestResult) -> String {
    result
        .steps
        .iter()
        .filter(|s| s.status != "pass")
        .map(|s| {
            format!(
                "  step {} `{}`: {}",
                s.step_index,
                s.op,
                s.error.clone().unwrap_or_default()
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn assert_passes(result: &E2eTestResult) {
    assert!(
        result.status == "pass" && result.steps_failed == 0,
        "scenario '{}' failed:\n{}",
        result.name,
        failures(result)
    );
}

/// Three boxes: one whose height is a line height in px (text), one sized in em, one in px.
fn mounted() -> Vec<serde_json::Value> {
    vec![
        serde_json::json!({
            "op": "mount",
            "html": [
                "<div id=\"line\">text</div>",
                "<div id=\"em\">x</div>",
                "<div id=\"px\">x</div>",
            ],
            "css": [
                "body { margin: 0; }",
                "#line { margin: 0; font-size: 10px; line-height: 24px; }",
                "#em { margin: 0; font-size: 10px; width: 10em; height: 5em; }",
                "#px { margin: 0; width: 100px; height: 20px; }",
            ],
        }),
        serde_json::json!({ "op": "wait_frame" }),
    ]
}

fn contains(fragment: &str) -> serde_json::Value {
    serde_json::json!({ "op": "assert_response", "contains": fragment })
}

/// The height of `#line` (a line box: the engine rounds the half-leading with the font's ascent and
/// descent, up to a pixel or two at the largest sizes: 49 for 48 at twice the size, 98 for 96 at four
/// times). What the tests ask is that the text scale reaches the line height - 24 stays 24 only without it.
fn line_box(expected: f64) -> serde_json::Value {
    layout("#line", "height", expected, 2.5)
}

fn layout(selector: &str, property: &str, expected: f64, tolerance: f64) -> serde_json::Value {
    serde_json::json!({
        "op": "assert_layout", "selector": selector, "property": property,
        "expected": expected, "tolerance": tolerance
    })
}

#[test]
fn a_window_nobody_set_up_reports_nothing_known_and_lays_out_at_the_default_size() {
    let mut steps = mounted();
    steps.extend([
        serde_json::json!({ "op": "get_system_accessibility" }),
        contains("\"effective_text_scale\":1.0"),
        contains("\"bold_text\":\"unknown\""),
        contains("\"contrast\":\"unknown\""),
        contains("\"text_scale\":null"),
        layout("#line", "height", 24.0, 0.01),
        layout("#em", "width", 100.0, 0.01),
        layout("#em", "height", 50.0, 0.01),
        layout("#px", "width", 100.0, 0.01),
        layout("#px", "height", 20.0, 0.01),
    ]);
    assert_passes(&run("a11y_nothing_set", false, serde_json::Value::Array(steps)));
}

/// The text size scales what is text (a line height in px, an em) and not what is sized in px;
/// a reset puts the system's answer back.
#[test]
fn set_system_accessibility_scales_text_and_not_boxes_in_px_and_reset_undoes_it() {
    let mut steps = mounted();
    steps.extend([
        serde_json::json!({ "op": "set_system_accessibility", "text_scale": 2.0 }),
        serde_json::json!({ "op": "wait_frame" }),
        serde_json::json!({ "op": "get_system_accessibility" }),
        contains("\"effective_text_scale\":2.0"),
        contains("\"text_scale\":2.0"),
        // a line height in px is a length of text: it grows with it
        line_box(48.0),
        // an em follows the font size
        layout("#em", "width", 200.0, 0.01),
        layout("#em", "height", 100.0, 0.01),
        // a box in px does not
        layout("#px", "width", 100.0, 0.01),
        layout("#px", "height", 20.0, 0.01),
        // the largest iOS size, by its short name
        serde_json::json!({ "op": "set_system_accessibility", "text_scale": "ax5" }),
        serde_json::json!({ "op": "wait_frame" }),
        serde_json::json!({ "op": "get_system_accessibility" }),
        contains("\"text_size_category\":\"accessibility-extra-extra-extra-large\""),
        line_box(24.0 * 53.0 / 17.0),
        layout("#em", "width", 100.0 * 53.0 / 17.0, 0.05),
        layout("#px", "height", 20.0, 0.01),
        // smaller than the default is a scale too
        serde_json::json!({ "op": "set_system_accessibility", "text_scale": "extra-small" }),
        serde_json::json!({ "op": "wait_frame" }),
        line_box(24.0 * 14.0 / 17.0),
        // the other options do not move the text
        serde_json::json!({ "op": "set_system_accessibility", "text_scale": 1.3, "bold_text": true,
                            "contrast": "more", "reduced_motion": "on" }),
        serde_json::json!({ "op": "wait_frame" }),
        serde_json::json!({ "op": "get_system_accessibility" }),
        contains("\"bold_text\":\"on\""),
        contains("\"contrast\":\"more\""),
        contains("\"reduced_motion\":\"on\""),
        line_box(24.0 * 1.3),
        // an option the second step did not name keeps what the first said
        serde_json::json!({ "op": "set_system_accessibility", "bold_text": false }),
        serde_json::json!({ "op": "wait_frame" }),
        serde_json::json!({ "op": "get_system_accessibility" }),
        contains("\"bold_text\":\"off\""),
        contains("\"contrast\":\"more\""),
        line_box(24.0 * 1.3),
        // reset: what the platform said (nothing, on a headless window)
        serde_json::json!({ "op": "set_system_accessibility", "reset": true }),
        serde_json::json!({ "op": "wait_frame" }),
        serde_json::json!({ "op": "get_system_accessibility" }),
        contains("\"effective_text_scale\":1.0"),
        contains("\"contrast\":\"unknown\""),
        layout("#line", "height", 24.0, 0.01),
        layout("#em", "width", 100.0, 0.01),
    ]);
    assert_passes(&run("a11y_text_scale_round_trip", false, serde_json::Value::Array(steps)));
}

#[test]
fn a_scale_past_the_range_is_capped_not_refused() {
    let mut steps = mounted();
    steps.extend([
        serde_json::json!({ "op": "set_system_accessibility", "text_scale": 99.0 }),
        serde_json::json!({ "op": "wait_frame" }),
        serde_json::json!({ "op": "get_system_accessibility" }),
        contains("\"effective_text_scale\":4.0"),
        line_box(96.0),
    ]);
    assert_passes(&run("a11y_text_scale_capped", false, serde_json::Value::Array(steps)));
}

#[test]
fn set_system_accessibility_refuses_what_is_no_option_and_changes_nothing() {
    let mut steps = mounted();
    steps.extend([
        serde_json::json!({ "op": "set_system_accessibility", "sparkles": true }),
        serde_json::json!({ "op": "set_system_accessibility", "bold_text": "perhaps" }),
        serde_json::json!({ "op": "set_system_accessibility", "text_scale": "huge" }),
        serde_json::json!({ "op": "set_system_accessibility", "contrast": [1] }),
        serde_json::json!({ "op": "wait_frame" }),
        serde_json::json!({ "op": "get_system_accessibility" }),
        contains("\"effective_text_scale\":1.0"),
        contains("\"bold_text\":\"unknown\""),
        layout("#line", "height", 24.0, 0.01),
    ]);
    let result = run("a11y_refusals", true, serde_json::Value::Array(steps));
    let refused: Vec<_> = result
        .steps
        .iter()
        .filter(|s| s.op == "set_system_accessibility")
        .collect();
    assert_eq!(refused.len(), 4);
    for step in &refused {
        assert_eq!(step.status, "fail", "refused: {step:#?}");
    }
    let first = refused[0].error.clone().unwrap_or_default();
    assert!(
        first.contains("sparkles") && first.contains("text_scale") && first.contains("bold_text"),
        "the refusal names the key and the options there are, got {first:?}"
    );
    let rest: Vec<_> = result
        .steps
        .iter()
        .filter(|s| s.op != "set_system_accessibility" && s.status != "pass")
        .collect();
    assert!(rest.is_empty(), "nothing changed:\n{}", failures(&result));
}

/// "Reduce motion" switches off every declared animation: the transition the old tree declares for
/// a change of width does not run, the node is at its end state at once. The first half is the
/// control (the same two mounts DO start a transition without the setting).
#[test]
fn reduced_motion_makes_a_declared_transition_instant() {
    let mount = |width: u32, animated: bool| {
        serde_json::json!({
            "op": "mount",
            "html": ["<div id=\"root\"><div id=\"side\">side</div></div>"],
            "css": [
                "html, body { margin: 0; padding: 0; width: 100%; height: 100%; }",
                "#root { width: 100%; height: 100%; display: flex; flex-direction: row; }",
                format!(
                    "#side {{ width: {width}px; height: 100%; background: #2255aa; {} }}",
                    if animated { "animation: all 1s linear;" } else { "" }
                ),
            ],
        })
    };
    let width_is = |width: &str| {
        serde_json::json!({ "op": "assert_response", "type": "node_layout",
                            "contains": format!("\"width\":{width}") })
    };
    let steps = serde_json::json!([
        // the control: mount 1 declares the animation, mount 2 changes the width
        mount(200, true),
        { "op": "wait_frame" },
        mount(40, false),
        { "op": "wait_frame" },
        { "op": "get_animations" },
        { "op": "assert_response", "type": "animations", "contains": "\"transitions\":1" },
        { "op": "get_node_layout", "selector": "#side" },
        width_is("200.0"),
        { "op": "tick_animations", "dt_micros": 16666, "steps": 90 },
        { "op": "wait_frame" },
        { "op": "get_node_layout", "selector": "#side" },
        width_is("40.0"),
        // the same two mounts under the user's "Reduce motion"
        { "op": "set_system_accessibility", "reduced_motion": "on" },
        { "op": "wait_frame" },
        mount(200, true),
        { "op": "wait_frame" },
        mount(40, false),
        { "op": "wait_frame" },
        { "op": "get_animations" },
        { "op": "assert_response", "type": "animations", "contains": "\"transitions\":0" },
        { "op": "get_node_layout", "selector": "#side" },
        width_is("40.0"),
    ]);
    assert_passes(&run("a11y_reduced_motion_is_instant", false, steps));
}

// ---- get_node_accessibility: what assistive technology is told of ONE node ----------------------

use azul_core::{dom::DomId, id::NodeId};

use super::full::node_accessibility_entry;

/// A tree dump (the shape of `get_accessibility_tree`) of the root DOM that publishes `entries`
/// (node id, role, name).
fn tree_of(entries: &[(usize, &str, &str)]) -> serde_json::Value {
    serde_json::json!({
        "root": 1,
        "focus": 1,
        "node_count": entries.len(),
        "nodes": entries
            .iter()
            .map(|(node, role, name)| serde_json::json!({
                "id": node + 100, "dom_id": 0, "node_id": node, "role": role, "name": name,
                "description": null, "value": null,
            }))
            .collect::<Vec<_>>(),
    })
}

#[test]
fn a_node_the_tree_publishes_answers_its_own_entry() {
    let tree = tree_of(&[(3, "Button", "Save"), (5, "Button", "Close")]);
    let answer = node_accessibility_entry(&tree, DomId::ROOT_ID, NodeId::new(3), &|_| None);
    assert_eq!(answer["found"], true);
    assert_eq!(answer["ancestor"], false, "the node itself, not one above it");
    assert_eq!(answer["asked"], 3);
    assert_eq!(answer["node_id"], 3);
    assert_eq!(answer["role"], "Button");
    assert_eq!(answer["name"], "Save");
}

#[test]
fn a_text_node_answers_the_entry_of_the_control_it_is_part_of() {
    // node 4 is the text of the button 3, which is in the body 1: the tree publishes the button
    let tree = tree_of(&[(1, "GenericContainer", ""), (3, "Button", "Save")]);
    let parent = |node: NodeId| match node.index() {
        4 => Some(NodeId::new(3)),
        3 => Some(NodeId::new(1)),
        _ => None,
    };
    let answer = node_accessibility_entry(&tree, DomId::ROOT_ID, NodeId::new(4), &parent);
    assert_eq!(answer["found"], true);
    assert_eq!(answer["ancestor"], true, "the answer is the control's, and says so");
    assert_eq!(answer["asked"], 4);
    assert_eq!(answer["node_id"], 3, "the id of the node the entry is of");
    assert_eq!(answer["name"], "Save");
}

#[test]
fn a_node_with_nothing_published_above_it_is_not_found() {
    let tree = tree_of(&[(3, "Button", "Save")]);
    let parent = |node: NodeId| match node.index() {
        9 => Some(NodeId::new(8)),
        8 => Some(NodeId::new(2)),
        _ => None,
    };
    let answer = node_accessibility_entry(&tree, DomId::ROOT_ID, NodeId::new(9), &parent);
    assert_eq!(answer, serde_json::json!({ "found": false, "asked": 9 }));
}

#[test]
fn an_entry_of_another_dom_is_not_the_node_asked_for() {
    // the same node id in the DOM 1 (a view) is another node
    let mut tree = tree_of(&[(3, "Button", "Save")]);
    tree["nodes"][0]["dom_id"] = serde_json::json!(1);
    let answer = node_accessibility_entry(&tree, DomId::ROOT_ID, NodeId::new(3), &|_| None);
    assert_eq!(answer["found"], false);
}

#[test]
fn a_hierarchy_that_loops_ends_the_walk() {
    let tree = tree_of(&[(3, "Button", "Save")]);
    let looping = |node: NodeId| Some(NodeId::new(if node.index() == 6 { 7 } else { 6 }));
    let answer = node_accessibility_entry(&tree, DomId::ROOT_ID, NodeId::new(6), &looping);
    assert_eq!(answer["found"], false, "no entry up a loop, and the walk comes back");
}

/// The op over the real dispatch: a button named by its text, a button named by `aria-label`, and
/// the text of the first, which answers with its button.
#[test]
fn get_node_accessibility_answers_the_role_and_the_effective_name_of_one_control() {
    let result = run(
        "node_accessibility",
        false,
        serde_json::json!([
            {
                "op": "mount",
                "html": [
                    "<button id=\"save\">Save</button>",
                    "<button id=\"close\" aria-label=\"Close dialog\">x</button>",
                ],
            },
            { "op": "wait_frame" },
            { "op": "get_node_accessibility", "selector": "#save" },
            { "op": "assert_response", "path": "found", "equals": true },
            { "op": "assert_response", "path": "name", "equals": "Save" },
            { "op": "assert_response", "path": "role", "contains": "Button" },
            { "op": "get_node_accessibility", "selector": "#close" },
            { "op": "assert_response", "path": "name", "equals": "Close dialog" },
            { "op": "get_node_accessibility", "text": "Save" },
            { "op": "assert_response", "path": "name", "equals": "Save" },
        ]),
    );
    assert_passes(&result);
}

#[test]
fn get_node_accessibility_refuses_a_target_that_matches_nothing() {
    let result = run(
        "node_accessibility_refusal",
        true,
        serde_json::json!([
            { "op": "mount", "html": ["<button id=\"save\">Save</button>"] },
            { "op": "wait_frame" },
            { "op": "get_node_accessibility", "selector": "#nothing" },
            { "op": "get_node_accessibility", "text": "no such words" },
            { "op": "get_node_accessibility" },
        ]),
    );
    let asked: Vec<_> = result
        .steps
        .iter()
        .filter(|s| s.op == "get_node_accessibility")
        .collect();
    assert_eq!(asked.len(), 3);
    for step in &asked {
        assert_eq!(step.status, "fail", "refused: {step:#?}");
        let why = step.error.clone().unwrap_or_default();
        assert!(why.contains("no node matches"), "the refusal names the target, got {why:?}");
    }
}
