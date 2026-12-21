//! `assert_caret` passes for a caret that stands where the text has it, and fails by name otherwise.

use super::run_e2e_test_keeping_runner;
use crate::e2e::E2eTest;

/// The answer to `check` (an `assert_caret`) in a field where `text` was typed and `keys` pressed:
/// `None` when it passed.
fn answer(text: &str, keys: &[&str], check: serde_json::Value) -> Option<String> {
    let mut steps = vec![
        serde_json::json!({ "op": "mount",
            "html": ["<div id=\"field\" contenteditable=\"true\"></div>"],
            "css": ["#field { width: 300px; height: 40px; font-size: 16px; }"] }),
        serde_json::json!({ "op": "wait_frame" }),
        serde_json::json!({ "op": "focus_node", "selector": "#field" }),
        serde_json::json!({ "op": "wait_frame" }),
        serde_json::json!({ "op": "text_input", "text": text }),
        serde_json::json!({ "op": "wait_frame" }),
    ];
    for key in keys {
        steps.push(serde_json::json!({ "op": "key_down", "key": key }));
        steps.push(serde_json::json!({ "op": "wait_frame" }));
        steps.push(serde_json::json!({ "op": "key_up", "key": key }));
        steps.push(serde_json::json!({ "op": "wait_frame" }));
    }
    steps.push(check);
    let test: E2eTest = serde_json::from_value(serde_json::json!({
        "name": "assert_caret",
        "setup": { "window_width": 400, "window_height": 300, "dpi": 96 },
        "steps": steps,
    }))
    .expect("a scenario");
    let (result, _runner) = run_e2e_test_keeping_runner(&test, None);
    let last = result.steps.last().expect("the check ran");
    assert_eq!(last.op, "assert_caret", "the steps before it passed: {:?}", last.error);
    last.error.clone()
}

#[test]
fn at_end_holds_behind_the_last_character_and_nowhere_else() {
    let at_end = serde_json::json!({ "op": "assert_caret", "at_end": true });
    // (a combining mark: the accent is a character of no width, or a glyph of its own)
    for text in ["abc", "\u{e4}\u{df}\u{e9}", "e\u{301}", "a b"] {
        assert_eq!(answer(text, &[], at_end.clone()), None, "behind {text:?}");
    }
    let one_behind = answer("abc", &["Left"], at_end).expect("one character behind the end is not the end");
    assert!(one_behind.contains("last character"), "{one_behind}");
}

#[test]
fn a_wrong_byte_and_a_malformed_one_fail() {
    assert_eq!(answer("abc", &[], serde_json::json!({ "op": "assert_caret", "byte": 3 })), None);
    let wrong = answer("abc", &[], serde_json::json!({ "op": "assert_caret", "byte": 2 }));
    assert!(wrong.is_some_and(|e| e.contains("byte 2") && e.contains("byte 3")));
    for byte in [serde_json::json!("3"), serde_json::json!(-1), serde_json::json!(2.5)] {
        let refused = answer("abc", &[], serde_json::json!({ "op": "assert_caret", "byte": byte.clone() }));
        assert!(refused.is_some_and(|e| e.contains("whole number")), "{byte}");
    }
}

#[test]
fn moved_needs_a_check_before_it() {
    let first = answer("abc", &[], serde_json::json!({ "op": "assert_caret", "moved": "right" }));
    assert!(first.is_some_and(|e| e.contains("before it")));
}
