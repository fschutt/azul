//! The input-method ops (`ime_composition_update` / `_commit` / `_cancel`)
//! driven through the real dispatcher on a headless window: a composition
//! shows its preedit without putting it in the text, a commit inserts the
//! committed text into the focused field, and a cancel inserts nothing.

use azul_core::{dom::Dom, styled_dom::StyledDom};

use super::{runner::run_e2e_test_with_dom, E2eTest, E2eTestResult};
use crate::widgets::text_input::TextInput;

/// One empty text field, `#ed`, which Tab focuses.
fn page() -> StyledDom {
    let field = TextInput::create().dom().with_id("ed".into());
    let mut dom = Dom::create_body().with_child(field);
    let (css, _) = azul_css::parser2::new_from_str(
        "* { margin: 0; padding: 0; } body { font-size: 16px; width: 400px; }",
    );
    StyledDom::create(&mut dom, css)
}

fn run(steps: serde_json::Value) -> E2eTestResult {
    let mut all = vec![
        serde_json::json!({ "op": "wait_frame" }),
        serde_json::json!({ "op": "key_down", "key": "Tab" }),
        serde_json::json!({ "op": "key_up", "key": "Tab" }),
        serde_json::json!({ "op": "wait_frame" }),
    ];
    all.extend(steps.as_array().cloned().unwrap_or_default());
    let test: E2eTest = serde_json::from_value(serde_json::json!({
        "name": "ime_composition",
        "config": { "continue_on_failure": true },
        "setup": { "window_width": 400, "window_height": 200, "dpi": 96 },
        "steps": all,
    }))
    .expect("the scenario literal is a valid E2eTest");
    run_e2e_test_with_dom(&test, Some(page()))
}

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

fn assert_passes(result: &E2eTestResult, what: &str) {
    assert!(
        result.status == "pass" && result.steps_failed == 0,
        "{what}:\n{}",
        failures(result)
    );
}

/// Two preedit steps (the first opens the composition, the second replaces
/// it), then a commit: the field holds exactly the committed text.
#[test]
fn a_committed_composition_inserts_its_text_into_the_focused_field() {
    let result = run(serde_json::json!([
        { "op": "ime_composition_update", "text": "ni" },
        { "op": "wait_frame" },
        { "op": "ime_composition_update", "text": "nihon", "cursor_begin": 0, "cursor_end": 5 },
        { "op": "wait_frame" },
        { "op": "is_composing" },
        { "op": "assert_response", "path": "result", "equals": true },
        { "op": "get_composition_text" },
        { "op": "assert_response", "path": "result", "equals": "nihon" },
        { "op": "ime_composition_commit", "text": "日本" },
        { "op": "wait_frame" },
        { "op": "is_composing" },
        { "op": "assert_response", "path": "result", "equals": false },
        { "op": "assert_text", "selector": "#ed", "expected": "日本" },
    ]));
    assert_passes(&result, "the committed text did not land in the field");
}

/// The preedit is shown, never written: while composing, the field's text is
/// still what it was before the composition.
#[test]
fn a_preedit_is_not_part_of_the_fields_text() {
    let result = run(serde_json::json!([
        { "op": "text_input", "text": "a" },
        { "op": "wait_frame" },
        { "op": "ime_composition_update", "text": "kana" },
        { "op": "wait_frame" },
        { "op": "assert_text", "selector": "#ed", "expected": "a" },
        { "op": "ime_composition_commit", "text": "b" },
        { "op": "wait_frame" },
        { "op": "assert_text", "selector": "#ed", "expected": "ab" },
    ]));
    assert_passes(&result, "the preedit leaked into the text, or the commit was lost");
}

/// A cancelled composition leaves nothing behind: no preedit, no text.
#[test]
fn a_cancelled_composition_inserts_nothing() {
    let result = run(serde_json::json!([
        { "op": "text_input", "text": "a" },
        { "op": "wait_frame" },
        { "op": "ime_composition_update", "text": "kana" },
        { "op": "wait_frame" },
        { "op": "ime_composition_cancel" },
        { "op": "wait_frame" },
        { "op": "is_composing" },
        { "op": "assert_response", "path": "result", "equals": false },
        { "op": "get_composition_text" },
        { "op": "assert_response", "path": "result", "type": "null" },
        { "op": "assert_text", "selector": "#ed", "expected": "a" },
        // A second cancel, with nothing open, changes nothing either.
        { "op": "ime_composition_cancel" },
        { "op": "wait_frame" },
        { "op": "assert_text", "selector": "#ed", "expected": "a" },
    ]));
    assert_passes(&result, "a cancelled composition changed the field");
}

/// Offsets an IME should never send (past the preedit, inside a multi-byte
/// character, negative, past i32) are passed to the engine as they are; the
/// harness itself must not fall over on them, and the commit still lands.
#[test]
fn hostile_preedit_offsets_reach_the_engine_and_the_commit_still_lands() {
    let result = run(serde_json::json!([
        { "op": "ime_composition_update", "text": "é漢", "cursor_begin": 1, "cursor_end": 4 },
        { "op": "ime_composition_update", "text": "é漢", "cursor_begin": 9999, "cursor_end": 9999 },
        { "op": "ime_composition_update", "text": "é漢", "cursor_begin": -5, "cursor_end": 3 },
        { "op": "ime_composition_update", "text": "é漢",
          "cursor_begin": 9_000_000_000_i64, "cursor_end": -9_000_000_000_i64 },
        { "op": "wait_frame" },
        { "op": "get_composition_cursor" },
        { "op": "ime_composition_commit", "text": "x" },
        { "op": "wait_frame" },
        { "op": "assert_text", "selector": "#ed", "expected": "x" },
    ]));
    assert_passes(&result, "a hostile preedit offset broke the composition");
}

/// The op is a parsed JSON step like any other: the optional offsets may be
/// left out, a commit without `text` is refused when the step is read.
#[test]
fn the_ops_parse_with_and_without_their_optional_fields() {
    use super::full::{parse_debug_event, DebugEvent};

    let update = parse_debug_event(serde_json::json!({ "op": "ime_composition_update", "text": "a" }));
    assert!(
        matches!(
            update,
            Ok(DebugEvent::ImeCompositionUpdate { cursor_begin: None, cursor_end: None, .. })
        ),
        "{update:?}"
    );
    assert!(matches!(
        parse_debug_event(serde_json::json!({ "op": "ime_composition_cancel" })),
        Ok(DebugEvent::ImeCompositionCancel)
    ));
    assert!(parse_debug_event(serde_json::json!({ "op": "ime_composition_commit" })).is_err());
}
