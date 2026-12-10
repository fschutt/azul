//! The DOM-mutation ops and `mouse_move` name their target by CSS `selector`,
//! driven end to end through the REAL op dispatch (`process_debug_event` + the
//! scenario runner) on a headless window.
//!
//! A numeric `node_id` counts EVERY node of the mounted document - `<html>` is
//! 0, `<body>` is 1, and each newline or indent between two tags is a
//! whitespace text node with an id of its own - so a scenario written by hand
//! (or by a model) lands on the wrong node as soon as its markup is indented
//! (44 of the 50 scenarios of the first `gen-e2e` batch addressed `<html>`,
//! `<body>` or a whitespace run instead of the box their line was about). A
//! selector names the node the scenario means, and the op refuses LOUDLY when
//! it names none or several: an op that quietly took the first match, or did
//! nothing, would let a scenario go green on a node nobody meant.
//!
//! `node_id` keeps working (the scenarios under `e2e/` use it); exactly one of
//! the two is given.

use super::{run_e2e_test, targeting, E2eTest, E2eTestResult, Targeting};

/// The document every test mounts. It starts with `<body>` and has no
/// whitespace between tags, so the node ids are countable:
///
/// | id | node |
/// |----|------|
/// | 0 | `<html>` |
/// | 1 | `<body>` |
/// | 2 | `#root` |
/// | 3 / 4 | `#label` / its text `hello` |
/// | 5 | `#a.box` |
/// | 6 | `#b.box` |
/// | 7 | `#pic` (an `<img>`) |
/// | 8 | `#mixed` (`one<b>x</b>two`: two text children) |
/// | 9 / 10 / 11 / 12 | `one` / `<b>` / `x` / `two` |
/// | 13 | `#hidden` (`display:none`, no box) |
const DOM: &str = "<body><div id=\"root\"><p id=\"label\">hello</p><div id=\"a\" \
                   class=\"box\"></div><div id=\"b\" class=\"box\"></div><img id=\"pic\" \
                   /><p id=\"mixed\">one<b>x</b>two</p><div id=\"hidden\"></div></div></body>";

fn css() -> Vec<&'static str> {
    vec![
        "html, body { margin: 0; padding: 0; }",
        "#root { display: flex; flex-direction: row; }",
        ".box { width: 60px; height: 40px; background: #0000ff; }",
        "#a:hover { background: #ff0000; }",
        "#pic { width: 20px; height: 20px; }",
        "#hidden { display: none; }",
    ]
}

/// Run `steps` as one headless scenario on a 400x300 window.
fn run(name: &str, continue_on_failure: bool, steps: Vec<serde_json::Value>) -> E2eTestResult {
    let test: E2eTest = serde_json::from_value(serde_json::json!({
        "name": name,
        "config": { "continue_on_failure": continue_on_failure },
        "setup": { "window_width": 400, "window_height": 300, "dpi": 96 },
        "steps": steps,
    }))
    .expect("the scenario literal is a valid E2eTest");
    run_e2e_test(&test)
}

/// Every red step, one line each - what a failing run prints.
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

/// The mount, and a frame so the document exists for the steps after it.
fn mounted() -> Vec<serde_json::Value> {
    vec![
        serde_json::json!({ "op": "mount", "html": [DOM], "css": css() }),
        serde_json::json!({ "op": "wait_frame" }),
        serde_json::json!({ "op": "assert_exists", "selector": "#root" }),
    ]
}

/// `base` with the fields of `extra` added.
fn with(mut base: serde_json::Value, extra: &serde_json::Value) -> serde_json::Value {
    let fields = base.as_object_mut().expect("a step is an object");
    for (k, v) in extra.as_object().expect("the target is an object") {
        fields.insert(k.clone(), v.clone());
    }
    base
}

/// The five DOM-mutation ops that take `node_id` / `selector`, each with the
/// payload it needs, aimed at `target` (`{"selector": ..}` or `{"node_id": ..}`).
fn mutation_ops(target: &serde_json::Value) -> Vec<serde_json::Value> {
    [
        serde_json::json!({ "op": "set_node_css_override", "property": "width", "value": "100px" }),
        serde_json::json!({ "op": "set_node_classes", "classes": ["x"] }),
        serde_json::json!({ "op": "set_node_text", "text": "t" }),
        serde_json::json!({ "op": "set_node_image", "width": 4, "height": 4, "color": "#ff0000" }),
        serde_json::json!({ "op": "delete_node" }),
    ]
    .iter()
    .map(|op| with(op.clone(), target))
    .collect()
}

/// Run `ops` after the mount with `continue_on_failure`, and give back each
/// op's refusal (the error of its step), in order. Panics when one passed.
fn refusals(name: &str, ops: Vec<serde_json::Value>) -> Vec<String> {
    let first = mounted().len();
    let mut steps = mounted();
    steps.extend(ops.iter().cloned());
    let result = run(name, true, steps);
    ops.iter()
        .enumerate()
        .map(|(i, op)| {
            let step = result
                .steps
                .iter()
                .find(|s| s.step_index == first + i)
                .unwrap_or_else(|| {
                    panic!(
                        "step {} ({op}) never ran:\n{}",
                        first + i,
                        failures(&result)
                    )
                });
            assert_eq!(
                step.status,
                "fail",
                "{op} must be REFUSED, but it passed:\n{}",
                failures(&result)
            );
            step.error.clone().unwrap_or_default()
        })
        .collect()
}

fn props(selector: &str) -> serde_json::Value {
    serde_json::json!({ "op": "get_node_css_properties", "selector": selector })
}

fn response_contains(fragment: &str) -> serde_json::Value {
    serde_json::json!({ "op": "assert_response", "contains": fragment })
}

fn response_lacks(fragment: &str) -> serde_json::Value {
    serde_json::json!({ "op": "assert_response", "not_contains": fragment })
}

// ---------------------------------------------------------------------------
// The selector names the node
// ---------------------------------------------------------------------------

#[test]
fn set_node_css_override_by_selector_changes_that_node_and_no_other() {
    let mut steps = mounted();
    steps.extend([
        serde_json::json!({
            "op": "set_node_css_override", "selector": "#a", "property": "width", "value": "100px"
        }),
        serde_json::json!({ "op": "wait_frame" }),
        props("#a"),
        response_contains("width: 100px"),
        props("#b"),
        response_lacks("width: 100px"),
    ]);
    assert_passes(&run("css_override_by_selector", false, steps));
}

#[test]
fn the_node_id_form_still_names_the_same_node() {
    // Node 5 is `#a` (see `DOM`). Both forms of every op reach it.
    let mut steps = mounted();
    steps.extend([
        serde_json::json!({
            "op": "set_node_css_override", "node_id": 5, "property": "width", "value": "100px"
        }),
        serde_json::json!({ "op": "wait_frame" }),
        props("#a"),
        response_contains("width: 100px"),
        serde_json::json!({ "op": "set_node_classes", "node_id": 5, "classes": ["hot"] }),
        serde_json::json!({ "op": "wait_frame" }),
        serde_json::json!({ "op": "assert_exists", "selector": "#a.hot" }),
        serde_json::json!({ "op": "set_node_text", "node_id": 4, "text": "bye" }),
        serde_json::json!({ "op": "wait_frame" }),
        serde_json::json!({ "op": "assert_text", "selector": "#label", "expected": "bye" }),
        serde_json::json!({ "op": "set_node_image", "node_id": 7, "width": 4, "height": 4,
                           "color": "#00ff00" }),
        serde_json::json!({ "op": "insert_node", "parent_id": 2, "node_type": "div",
                            "classes": ["new"] }),
        serde_json::json!({ "op": "wait_frame" }),
        serde_json::json!({ "op": "assert_node_count", "selector": ".new", "expected": 1 }),
        serde_json::json!({ "op": "delete_node", "node_id": 6 }),
        serde_json::json!({ "op": "wait_frame" }),
        serde_json::json!({ "op": "assert_not_exists", "selector": "#b" }),
    ]);
    assert_passes(&run("mutation_by_node_id", false, steps));
}

#[test]
fn set_node_classes_by_selector_keeps_the_id_and_replaces_the_classes() {
    let mut steps = mounted();
    steps.extend([
        serde_json::json!({ "op": "set_node_classes", "selector": "#a", "classes": ["hot"] }),
        serde_json::json!({ "op": "wait_frame" }),
        serde_json::json!({ "op": "assert_exists", "selector": "#a.hot" }),
        serde_json::json!({ "op": "assert_not_exists", "selector": "#a.box" }),
        serde_json::json!({ "op": "assert_node_count", "selector": ".box", "expected": 1 }),
    ]);
    assert_passes(&run("classes_by_selector", false, steps));
}

#[test]
fn set_node_text_by_selector_retexts_the_text_node_of_the_element() {
    // `#label` is a `<p>`: the selector names the element, the op writes its text node.
    let mut steps = mounted();
    steps.extend([
        serde_json::json!({ "op": "set_node_text", "selector": "#label", "text": "bye" }),
        serde_json::json!({ "op": "wait_frame" }),
        serde_json::json!({ "op": "assert_text", "selector": "#label", "expected": "bye" }),
    ]);
    assert_passes(&run("text_by_selector", false, steps));
}

#[test]
fn set_node_text_by_selector_refuses_an_element_that_has_no_single_text_node() {
    let errors = refusals(
        "text_by_selector_refused",
        vec![
            // A container of elements: nothing to retext.
            serde_json::json!({ "op": "set_node_text", "selector": "#a", "text": "x" }),
            // `one<b>x</b>two`: two text children, which one is meant?
            serde_json::json!({ "op": "set_node_text", "selector": "#mixed", "text": "x" }),
        ],
    );
    assert!(
        errors[0].contains("set_node_text") && errors[0].contains("no text node"),
        "{}",
        errors[0]
    );
    assert!(
        errors[1].contains("2 text nodes")
            && errors[1].contains("node 9")
            && errors[1].contains("node 12"),
        "{}",
        errors[1]
    );
}

#[test]
fn set_node_image_by_selector_swaps_the_image_and_refuses_a_div() {
    let mut steps = mounted();
    steps.extend([
        serde_json::json!({ "op": "set_node_image", "selector": "#pic", "width": 8, "height": 8,
                            "color": "#ff0000" }),
        serde_json::json!({ "op": "wait_frame" }),
    ]);
    assert_passes(&run("image_by_selector", false, steps));

    let errors = refusals(
        "image_by_selector_refused",
        vec![
            serde_json::json!({ "op": "set_node_image", "selector": "#a", "width": 8,
                                 "height": 8, "color": "#ff0000" }),
        ],
    );
    assert!(
        errors[0].contains("not a NodeType::Image node"),
        "{}",
        errors[0]
    );
}

#[test]
fn delete_node_by_selector_removes_that_node() {
    let mut steps = mounted();
    steps.extend([
        serde_json::json!({ "op": "delete_node", "selector": "#b" }),
        serde_json::json!({ "op": "wait_frame" }),
        serde_json::json!({ "op": "assert_not_exists", "selector": "#b" }),
        serde_json::json!({ "op": "assert_exists", "selector": "#a" }),
        serde_json::json!({ "op": "assert_node_count", "selector": ".box", "expected": 1 }),
    ]);
    assert_passes(&run("delete_by_selector", false, steps));
}

#[test]
fn what_hung_below_a_deleted_node_is_no_longer_in_the_document() {
    // `delete_node` unlinks the node and leaves its children pointing at it: a
    // selector must not find them - they are not on screen and not in the tree.
    let steps = vec![
        serde_json::json!({ "op": "mount", "html": [
            "<body><div id=\"list\"><p class=\"row\">one</p><p class=\"row\">two</p></div>\
             <p class=\"row\" id=\"keep\">three</p></body>"
        ] }),
        serde_json::json!({ "op": "wait_frame" }),
        // three nodes carry the class `row`; two of them hang below `#list`
        serde_json::json!({ "op": "delete_node", "selector": "#list" }),
        serde_json::json!({ "op": "wait_frame" }),
        // only #keep is left in the document, so ".row" names exactly one node again
        // (counting the dead children it would be "several", and the op would refuse)
        serde_json::json!({ "op": "set_node_css_override", "selector": ".row",
                            "property": "width", "value": "77px" }),
        serde_json::json!({ "op": "wait_frame" }),
        props("#keep"),
        response_contains("width: 77px"),
    ];
    assert_passes(&run("selector_ignores_deleted_subtrees", false, steps));
}

#[test]
fn the_counting_assertions_ignore_what_hung_below_a_deleted_node() {
    // `assert_node_count`, `assert_exists` and `assert_not_exists` name the nodes of the DOCUMENT, as
    // every op with a selector does: the children `delete_node` leaves pointing at the tombstone keep
    // their ids and classes in the flat node list, but they are not on screen and not in the tree.
    // (The corpus' `use_after_delete_*` family counted a deleted video as still there.)
    let steps = vec![
        serde_json::json!({ "op": "mount", "html": [
            "<body><div id=\"list\"><p class=\"row\" id=\"first\">one</p><p class=\"row\">two</p></div>\
             <p class=\"row\" id=\"keep\">three</p></body>"
        ] }),
        serde_json::json!({ "op": "wait_frame" }),
        serde_json::json!({ "op": "assert_node_count", "selector": ".row", "expected": 3 }),
        serde_json::json!({ "op": "delete_node", "selector": "#list" }),
        serde_json::json!({ "op": "wait_frame" }),
        serde_json::json!({ "op": "assert_node_count", "selector": ".row", "expected": 1 }),
        serde_json::json!({ "op": "assert_node_count", "selector": "#first", "expected": 0 }),
        serde_json::json!({ "op": "assert_not_exists", "selector": "#first" }),
        serde_json::json!({ "op": "assert_exists", "selector": "#keep" }),
    ];
    assert_passes(&run("counts_ignore_deleted_subtrees", false, steps));
}

#[test]
fn deleting_the_first_child_keeps_the_siblings_after_it_in_the_tree() {
    // The flat hierarchy derives a parent's first child as `id + 1`, so the parent's walk starts at the tombstone of a deleted first
    // child; with its `next_sibling` cleared every later sibling fell out of the tree (laid out nowhere, painted never). The tombstone
    // stays in the chain as a `display: none` placeholder: `#b` moves up to where `#a` was, `#c` follows it.
    let steps = vec![
        serde_json::json!({ "op": "mount", "html": [
            "<body><div id=\"a\"></div><div id=\"b\"></div><div id=\"c\"></div></body>"
        ], "css": ["html, body { margin: 0; padding: 0; }", "div { width: 100px; height: 40px; }"] }),
        serde_json::json!({ "op": "wait_frame" }),
        serde_json::json!({ "op": "delete_node", "selector": "#a" }),
        serde_json::json!({ "op": "wait_frame" }),
        serde_json::json!({ "op": "get_node_rect", "node_id": "#b" }),
        serde_json::json!({ "op": "assert_response", "path": "result.y", "at_least": -0.5, "at_most": 0.5 }),
        serde_json::json!({ "op": "assert_response", "path": "result.height", "at_least": 39.5, "at_most": 40.5 }),
        serde_json::json!({ "op": "get_node_rect", "node_id": "#c" }),
        serde_json::json!({ "op": "assert_response", "path": "result.y", "at_least": 39.5, "at_most": 40.5 }),
    ];
    assert_passes(&run("delete_first_child_keeps_siblings", false, steps));
}

#[test]
fn a_child_inserted_after_the_only_child_was_deleted_is_laid_out() {
    // The flat hierarchy derives a parent's first child as `id + 1`. The only child of `#panel` was deleted, and the tombstone
    // stayed at `id + 1` with no sibling: the node inserted under `#panel` next sat at the end of the arrays, behind a parent whose
    // walk ended at the tombstone, and had no box (`get_node_rect` answered null, `mouse_move` said "no box").
    let steps = vec![
        serde_json::json!({ "op": "mount", "html": [
            "<body><div id=\"root\"><div id=\"tabs\"></div><div id=\"panel\"><div id=\"pane-a\" class=\"pane\"></div></div></div></body>"
        ], "css": ["html, body { margin: 0; padding: 0; }", "#root { width: 400px; height: 300px; }",
                   "#tabs { width: 400px; height: 40px; }", "#panel { width: 400px; height: 260px; }",
                   ".pane { width: 400px; height: 260px; }"] }),
        serde_json::json!({ "op": "wait_frame" }),
        serde_json::json!({ "op": "delete_node", "selector": "#pane-a" }),
        serde_json::json!({ "op": "wait_frame" }),
        serde_json::json!({ "op": "insert_node", "parent_selector": "#panel", "node_type": "div",
                            "id": "pane-b", "classes": ["pane"] }),
        serde_json::json!({ "op": "wait_frame" }),
        serde_json::json!({ "op": "get_node_rect", "node_id": "#pane-b" }),
        serde_json::json!({ "op": "assert_response", "path": "result.y", "at_least": 39.5, "at_most": 40.5 }),
        serde_json::json!({ "op": "assert_response", "path": "result.width", "at_least": 399.5, "at_most": 400.5 }),
        serde_json::json!({ "op": "assert_response", "path": "result.height", "at_least": 259.5, "at_most": 260.5 }),
        serde_json::json!({ "op": "assert_not_exists", "selector": "#pane-a" }),
        serde_json::json!({ "op": "assert_node_count", "selector": "#panel > .pane", "expected": 1 }),
    ];
    assert_passes(&run("insert_after_the_only_child_was_deleted", false, steps));
}

#[test]
fn deleting_a_node_clears_the_ids_of_everything_that_hung_below_it_at_once() {
    // The tombstone is the node AND its subtree, and the next step reads the state after the change: node 3 is `#first`, a child of
    // the deleted `#list`, and answers no `id` any more (`null`) - without a `wait_frame` in between.
    let steps = vec![
        serde_json::json!({ "op": "mount", "html": [
            "<body><div id=\"list\"><p class=\"row\" id=\"first\">one</p><p class=\"row\">two</p></div>\
             <p class=\"row\" id=\"keep\">three</p></body>"
        ] }),
        serde_json::json!({ "op": "wait_frame" }),
        serde_json::json!({ "op": "delete_node", "selector": "#list" }),
        serde_json::json!({ "op": "get_node_attribute", "node_id": 3, "attr_name": "id" }),
        serde_json::json!({ "op": "assert_response", "path": "result", "type": "null" }),
    ];
    assert_passes(&run("delete_clears_the_subtree", false, steps));
}

#[test]
fn a_focus_the_app_sets_restyles_both_ends() {
    // `focus_node` goes through the `SetFocusTarget` change an app's `set_focus` pushes. The DLL's arm restyles the node that takes the
    // focus (`:focus` begins) and the one that loses it (`:focus` ends); the runner's arm moved the focus and left both painted as
    // before, so every callback that moves the focus was a dead control in a scenario.
    let steps = vec![
        serde_json::json!({ "op": "mount", "html": [
            "<body><div id=\"a\" tabindex=\"0\" class=\"f\"></div><div id=\"b\" tabindex=\"0\" class=\"f\"></div></body>"
        ], "css": ["html, body { margin: 0; padding: 0; }", ".f { width: 100px; height: 40px; background: #dddddd; }",
                   ".f:focus { background: #ff0000; }"] }),
        serde_json::json!({ "op": "wait_frame" }),
        serde_json::json!({ "op": "snapshot_frame", "as": "none_focused" }),
        serde_json::json!({ "op": "focus_node", "selector": "#a" }),
        serde_json::json!({ "op": "wait_frame" }),
        serde_json::json!({ "op": "assert_changed", "vs": "none_focused", "min_damage_rects": 1 }),
        serde_json::json!({ "op": "snapshot_frame", "as": "a_focused" }),
        serde_json::json!({ "op": "focus_node", "selector": "#b" }),
        serde_json::json!({ "op": "wait_frame" }),
        serde_json::json!({ "op": "assert_changed", "vs": "a_focused", "min_damage_rects": 1 }),
    ];
    assert_passes(&run("focus_restyles_both_ends", false, steps));
}

#[test]
fn an_op_that_changes_something_and_answers_keeps_its_answer() {
    // `delete_node` answers (the node, `success`) AND leaves a change for the shell, so the runner yields after it: the answer was
    // dropped on the way ("the previous step returned NO response data"), and so was the refusal of any such op.
    let mut steps = mounted();
    steps.extend([
        serde_json::json!({ "op": "delete_node", "selector": "#b" }),
        serde_json::json!({ "op": "assert_response", "type": "object" }),
    ]);
    assert_passes(&run("answer_of_a_yielding_op", false, steps));
}

#[test]
fn insert_node_by_parent_selector_appends_under_that_parent() {
    let mut steps = mounted();
    steps.extend([
        serde_json::json!({ "op": "insert_node", "parent_selector": "#root", "node_type": "div",
                            "classes": ["new"], "id": "n" }),
        serde_json::json!({ "op": "wait_frame" }),
        serde_json::json!({ "op": "assert_exists", "selector": "#n" }),
        serde_json::json!({ "op": "assert_node_count", "selector": "#root > .new", "expected": 1 }),
    ]);
    assert_passes(&run("insert_by_parent_selector", false, steps));
}

#[test]
fn a_run_of_inserts_is_laid_out_once_and_all_of_it_is_there() {
    // E153: every insert of `repeat` was its own frame, so N inserts were N layouts of a tree that grew by one each
    // time (1000 inserts took 15.8 s). The inserts of a run share the frame of the last one.
    let mut steps = mounted();
    steps.extend([
        serde_json::json!({ "op": "reset_frame_counters" }),
        serde_json::json!({ "op": "insert_node", "parent_selector": "#root", "node_type": "div",
                            "classes": ["new"], "repeat": 40 }),
        serde_json::json!({ "op": "wait_frame" }),
        serde_json::json!({ "op": "assert_node_count", "selector": "#root > .new", "expected": 40 }),
        serde_json::json!({ "op": "assert_work_bounded", "min_layout_passes": 1, "max_layout_passes": 2 }),
    ]);
    assert_passes(&run("a_run_of_inserts_is_laid_out_once", false, steps));
}

#[test]
fn a_run_of_inserts_with_a_frame_each_is_laid_out_per_insert() {
    // `frame_each` is the scenario asking for a frame after every copy: the run is then not one.
    let mut steps = mounted();
    steps.extend([
        serde_json::json!({ "op": "reset_frame_counters" }),
        serde_json::json!({ "op": "insert_node", "parent_selector": "#root", "node_type": "div",
                            "classes": ["new"], "repeat": 5, "frame_each": true }),
        serde_json::json!({ "op": "assert_node_count", "selector": "#root > .new", "expected": 5 }),
        serde_json::json!({ "op": "assert_work_bounded", "min_layout_passes": 5 }),
    ]);
    assert_passes(&run("a_run_of_inserts_with_a_frame_each", false, steps));
}

#[test]
fn a_relayout_left_undrawn_for_a_run_of_inserts_is_drawn_when_the_next_insert_is_refused() {
    // The frame of an insert that another insert follows is that insert's to draw. The one that follows is
    // refused and asks for nothing: the frame the first is owed is drawn all the same.
    let mut steps = mounted();
    steps.extend([
        serde_json::json!({ "op": "reset_frame_counters" }),
        serde_json::json!({ "op": "insert_node", "parent_selector": "#root", "node_type": "div",
                            "classes": ["new"] }),
        serde_json::json!({ "op": "insert_node", "parent_selector": "#nope", "node_type": "div",
                            "may_refuse": true }),
        serde_json::json!({ "op": "wait_frame" }),
        serde_json::json!({ "op": "assert_work_bounded", "min_layout_passes": 1 }),
    ]);
    assert_passes(&run("a_relayout_owed_before_a_refused_insert", false, steps));
}

#[test]
fn the_frame_of_a_step_that_is_not_an_insert_is_not_left_to_the_insert_after_it() {
    // Only inserts share a frame. The delete is framed on its own, so what it repaints is seen as what it
    // repaints: two layout passes, the delete's and the insert's.
    let mut steps = mounted();
    steps.extend([
        serde_json::json!({ "op": "reset_frame_counters" }),
        serde_json::json!({ "op": "delete_node", "selector": "#b" }),
        serde_json::json!({ "op": "insert_node", "parent_selector": "#root", "node_type": "div",
                            "classes": ["new"] }),
        serde_json::json!({ "op": "wait_frame" }),
        serde_json::json!({ "op": "assert_work_bounded", "min_layout_passes": 2 }),
    ]);
    assert_passes(&run("the_frame_of_a_delete_before_an_insert", false, steps));
}

#[test]
fn mouse_move_by_selector_moves_to_the_centre_of_the_box() {
    // `#a:hover` is red. The pointer is over `#a` only after it moved to the
    // middle of `#a`'s box, and off it after it moved to `#b`.
    let mut steps = mounted();
    steps.extend([
        props("#a"),
        response_contains("background-color: #0000ffff"),
        serde_json::json!({ "op": "mouse_move", "selector": "#a" }),
        serde_json::json!({ "op": "wait_frame" }),
        props("#a"),
        response_contains("background-color: #ff0000ff"),
        serde_json::json!({ "op": "mouse_move", "selector": "#b" }),
        serde_json::json!({ "op": "wait_frame" }),
        props("#a"),
        response_contains("background-color: #0000ffff"),
    ]);
    assert_passes(&run("mouse_move_by_selector", false, steps));
}

// ---------------------------------------------------------------------------
// Refusals, loud and by name
// ---------------------------------------------------------------------------

#[test]
fn a_selector_that_matches_nothing_is_refused_by_name() {
    let mut ops = mutation_ops(&serde_json::json!({ "selector": "#nope" }));
    ops.push(
        serde_json::json!({ "op": "insert_node", "parent_selector": "#nope",
                                 "node_type": "div" }),
    );
    ops.push(serde_json::json!({ "op": "mouse_move", "selector": "#nope" }));
    let labels: Vec<String> = ops
        .iter()
        .map(|op| op["op"].as_str().unwrap_or_default().to_string())
        .collect();
    for (label, error) in labels.iter().zip(refusals("selector_matches_nothing", ops)) {
        assert!(
            error.contains(label.as_str()) && error.contains("no node matches '#nope'"),
            "{label}: {error}"
        );
    }
}

#[test]
fn a_selector_that_matches_several_nodes_is_refused_and_says_which() {
    let mut ops = mutation_ops(&serde_json::json!({ "selector": ".box" }));
    ops.push(
        serde_json::json!({ "op": "insert_node", "parent_selector": ".box",
                                 "node_type": "div" }),
    );
    ops.push(serde_json::json!({ "op": "mouse_move", "selector": ".box" }));
    let labels: Vec<String> = ops
        .iter()
        .map(|op| op["op"].as_str().unwrap_or_default().to_string())
        .collect();
    for (label, error) in labels.iter().zip(refusals("selector_matches_several", ops)) {
        assert!(
            error.contains(label.as_str())
                && error.contains("'.box' matches 2 nodes")
                && error.contains("node 5")
                && error.contains("node 6"),
            "{label}: {error}"
        );
    }
}

#[test]
fn a_target_is_a_selector_or_a_node_id_never_both_never_neither() {
    let both = serde_json::json!({ "selector": "#a", "node_id": 5 });
    let mut ops = mutation_ops(&both);
    ops.push(
        serde_json::json!({ "op": "insert_node", "parent_selector": "#root",
                                 "parent_id": 2, "node_type": "div" }),
    );
    ops.push(serde_json::json!({ "op": "mouse_move", "selector": "#a", "x": 1.0, "y": 2.0 }));
    let n = ops.len();
    let both_errors = refusals("target_both", ops);
    assert_eq!(both_errors.len(), n);
    for error in &both_errors[..5] {
        assert!(
            error.contains("exactly one of `selector` / `node_id`"),
            "{error}"
        );
    }
    assert!(
        both_errors[5].contains("exactly one of `parent_selector` / `parent_id`"),
        "{}",
        both_errors[5]
    );
    assert!(
        both_errors[6].contains("`selector` or `x` + `y`"),
        "{}",
        both_errors[6]
    );

    let neither = serde_json::json!({});
    let mut ops = mutation_ops(&neither);
    ops.push(serde_json::json!({ "op": "insert_node", "node_type": "div" }));
    ops.push(serde_json::json!({ "op": "mouse_move" }));
    ops.push(serde_json::json!({ "op": "mouse_move", "x": 1.0 }));
    let neither_errors = refusals("target_neither", ops);
    for error in &neither_errors[..5] {
        assert!(error.contains("needs a `selector`"), "{error}");
    }
    assert!(
        neither_errors[5].contains("needs a `parent_selector`"),
        "{}",
        neither_errors[5]
    );
    assert!(
        neither_errors[6].contains("`x` + `y`"),
        "{}",
        neither_errors[6]
    );
    assert!(
        neither_errors[7].contains("`x` + `y`"),
        "{}",
        neither_errors[7]
    );
}

#[test]
fn a_selector_the_engine_cannot_parse_is_not_reported_as_a_miss() {
    let errors = refusals(
        "selector_unparsable",
        vec![
            serde_json::json!({ "op": "set_node_css_override", "selector": "div:nosuchpseudo",
                                "property": "width", "value": "1px" }),
            serde_json::json!({ "op": "mouse_move", "selector": "" }),
        ],
    );
    assert!(
        errors[0].contains("not a valid CSS selector"),
        "{}",
        errors[0]
    );
    assert!(!errors[0].contains("no node matches"), "{}", errors[0]);
    assert!(
        errors[1].contains("not a valid CSS selector"),
        "{}",
        errors[1]
    );
}

#[test]
fn mouse_move_by_selector_refuses_a_node_without_a_box() {
    let errors = refusals(
        "mouse_move_boxless",
        vec![serde_json::json!({ "op": "mouse_move", "selector": "#hidden" })],
    );
    assert!(
        errors[0].contains("mouse_move") && errors[0].contains("no box"),
        "{}",
        errors[0]
    );
}

#[test]
fn a_selector_before_any_document_exists_says_to_mount_and_wait() {
    // Nothing mounted: there is no document to address, and the refusal says what to do.
    let steps = vec![serde_json::json!({ "op": "set_node_css_override", "selector": "#a", "property": "width",
                                         "value": "1px" })];
    let result = run("selector_before_any_mount", true, steps);
    let step = result
        .steps
        .iter()
        .find(|s| s.step_index == 0)
        .expect("step 0 ran");
    assert_eq!(step.status, "fail", "{}", failures(&result));
    let error = step.error.clone().unwrap_or_default();
    assert!(error.contains("wait_frame"), "{error}");
}

#[test]
fn the_step_right_after_a_mount_sees_the_document() {
    // A step is a callback of its own, and what the callback before it queued reaches the window before it runs, as in a shell: the
    // `mount` is applied before the next step reads the document. (The runner used to apply it only at the next frame, and the step
    // right after a `mount` found no document.)
    let steps = vec![
        serde_json::json!({ "op": "mount", "html": [DOM], "css": css() }),
        serde_json::json!({ "op": "set_node_css_override", "selector": "#a", "property": "width",
                            "value": "1px" }),
        serde_json::json!({ "op": "wait_frame" }),
    ];
    assert_passes(&run("selector_right_after_mount", false, steps));
}

// ---------------------------------------------------------------------------
// One rule for the target, read by the ops and by the gate (FIX-87b0f2b8c-1)
// ---------------------------------------------------------------------------

/// `focus_node` names its target like the DOM-mutation ops (it took the first match
/// of a selector, and a `node_id` beside a selector won): exactly one of the two,
/// and a selector names one node.
#[test]
fn focus_node_is_refused_with_both_neither_or_a_selector_that_names_several() {
    let errors = refusals(
        "focus_node_target",
        vec![
            serde_json::json!({ "op": "focus_node" }),
            serde_json::json!({ "op": "focus_node", "selector": "#a", "node_id": 5 }),
            serde_json::json!({ "op": "focus_node", "selector": ".box" }),
            serde_json::json!({ "op": "focus_node", "selector": "#nope" }),
        ],
    );
    assert!(errors[0].contains("needs a `selector`"), "{}", errors[0]);
    assert!(
        errors[1].contains("exactly one of `selector` / `node_id`"),
        "{}",
        errors[1]
    );
    assert!(
        errors[2].contains("'.box' matches 2 nodes")
            && errors[2].contains("node 5")
            && errors[2].contains("node 6"),
        "{}",
        errors[2]
    );
    assert!(
        errors[3].contains("no node matches '#nope'"),
        "{}",
        errors[3]
    );
}

/// The rule is judged by which of the params that name the target are given - the
/// one function the ops and the `gen-e2e` gate both call.
#[test]
fn the_targeting_rule_is_judged_by_which_params_are_given() {
    let check = |op: &str, given: &[&str]| targeting(op).check(op, &|p| given.contains(&p));

    // A selector or an id.
    assert!(check("delete_node", &["selector"]).is_ok());
    assert!(check("delete_node", &["node_id"]).is_ok());
    assert!(check("delete_node", &["selector", "node_id"])
        .expect_err("both")
        .contains("delete_node: give exactly one of `selector` / `node_id`, not both"));
    assert!(check("delete_node", &[]).expect_err("neither").contains(
        "delete_node: needs a `selector` (a CSS selector that matches exactly one node)"
    ));
    // The parent of an insert has a pair of its own; the other pair's names do not count.
    assert!(check("insert_node", &["parent_selector"]).is_ok());
    assert!(check("insert_node", &["parent_id"]).is_ok());
    assert!(check("insert_node", &["selector", "node_id"])
        .expect_err("not the parent pair")
        .contains("needs a `parent_selector`"));

    // A position or a selector.
    assert!(check("mouse_move", &["selector"]).is_ok());
    assert!(check("mouse_move", &["x", "y"]).is_ok());
    for given in [&["x"][..], &["y"], &[]] {
        assert!(
            check("mouse_move", given)
                .expect_err("a position is both coordinates")
                .contains("needs `x` + `y` (together), or a `selector`"),
            "{given:?}"
        );
    }
    for given in [
        &["selector", "x", "y"][..],
        &["selector", "x"],
        &["selector", "y"],
    ] {
        assert!(
            check("mouse_move", given)
                .expect_err("a position and a selector")
                .contains("give either a `selector` or `x` + `y`, not both"),
            "{given:?}"
        );
    }

    // No single rule: the op has several ways, or none.
    for op in ["click", "scroll_node_by", "assert_scroll", "no_such_op"] {
        assert_eq!(targeting(op), Targeting::Free, "{op}");
        assert!(check(op, &[]).is_ok() && check(op, &["selector", "node_id", "x"]).is_ok());
    }
}

/// Every op that resolves its target by a selector or an id has its row, and the
/// table has no row for an op nothing resolves that way (the ops read it:
/// `resolve_mutation_target` answers `internal error` for an op without one).
#[test]
fn the_ops_that_resolve_a_selector_or_an_id_are_the_rows_of_the_table() {
    let mut rows: Vec<&str> = super::OP_TARGETING
        .iter()
        .filter(|(_, rule)| matches!(rule, Targeting::SelectorOrId { .. }))
        .map(|(op, _)| *op)
        .collect();
    rows.sort_unstable();
    assert_eq!(
        rows,
        [
            "delete_node",
            "focus_node",
            "insert_node",
            "set_node_classes",
            "set_node_css_override",
            "set_node_image",
            "set_node_text",
        ]
    );
    assert_eq!(targeting("mouse_move"), Targeting::PlaceOrSelector);
}
