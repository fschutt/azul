//! Where the caret stands after typing, and where Home, End and the arrows take it from there: the
//! end of a typed text and a line without a character are places no cluster of the layout names.

use super::run_e2e_test_keeping_runner;
use crate::e2e::E2eTest;

/// Type and press into an empty editable: a `'` in front of a text, `+` in front of a key pressed
/// with Shift, else the name of a key.
fn steps(sequence: &[&str], checks: serde_json::Value) -> E2eTest {
    steps_in("", sequence, checks)
}

/// The same in an editable the app set `text` in, from the end of its first line.
fn steps_in(text: &str, sequence: &[&str], checks: serde_json::Value) -> E2eTest {
    let mut steps = vec![
        serde_json::json!({ "op": "mount",
            "html": [format!("<div id=\"field\" contenteditable=\"true\">{text}</div>")],
            "css": ["#field { width: 300px; height: 200px; font-size: 16px; white-space: pre-wrap; }"] }),
        serde_json::json!({ "op": "wait_frame" }),
        serde_json::json!({ "op": "focus_node", "selector": "#field" }),
        serde_json::json!({ "op": "wait_frame" }),
    ];
    for entry in sequence {
        match entry.strip_prefix('\'') {
            Some(text) => steps.push(serde_json::json!({ "op": "text_input", "text": text })),
            None => {
                let shift = entry.starts_with('+');
                let key = entry.trim_start_matches('+');
                for op in ["key_down", "wait_frame", "key_up"] {
                    steps.push(if op == "wait_frame" {
                        serde_json::json!({ "op": op })
                    } else {
                        serde_json::json!({ "op": op, "key": key, "modifiers": { "shift": shift } })
                    });
                }
            }
        }
        steps.push(serde_json::json!({ "op": "wait_frame" }));
    }
    steps.extend(checks.as_array().expect("steps").iter().cloned());
    serde_json::from_value(serde_json::json!({
        "name": sequence.join(" "),
        "config": { "continue_on_failure": true },
        "setup": { "window_width": 400, "window_height": 300, "dpi": 96 },
        "steps": steps,
    }))
    .expect("a scenario")
}

fn stands_at(sequence: &[&str], byte: usize) {
    let test = steps(sequence, serde_json::json!([{ "op": "assert_caret", "byte": byte }]));
    let (result, _runner) = run_e2e_test_keeping_runner(&test, None);
    let wrong: Vec<String> = result.steps.iter().filter_map(|s| s.error.clone()).collect();
    assert_eq!(result.status, "pass", "{sequence:?}: {wrong:?}");
}

#[test]
fn home_and_end_work_right_after_typing() {
    stands_at(&["'abc"], 3);
    stands_at(&["'abc", "Home"], 0);
    stands_at(&["'abc", "End"], 3);
    stands_at(&["'abc", "Home", "End"], 3);
    stands_at(&["'Dear", "Return", "'ab", "Home"], 5);
}

#[test]
fn up_and_down_work_right_after_typing() {
    stands_at(&["'ab", "Return", "'Dear", "Up"], 2);
    stands_at(&["'Dear", "Return", "'Dear", "Up", "Home"], 0);
    stands_at(&["'Dear", "Return", "'ab", "Up", "Down", "End"], 7);
}

#[test]
fn a_line_without_a_character_is_a_line_the_arrows_stop_at() {
    stands_at(&["'Dear", "Return"], 5);
    stands_at(&["'Dear", "Return", "Up"], 0);
    stands_at(&["'Dear", "Return", "Up", "Down"], 5);
    stands_at(&["'Dear", "Return", "Left"], 4);
    stands_at(&["'Dear", "Return", "Left", "Right"], 5);
    stands_at(&["'Dear", "Return", "Home"], 5);
    stands_at(&["'Dear", "Return", "Return", "'ab", "Up"], 5);
    // Up and Down keep the column they started in; Home and End make the byte sure.
    stands_at(&["'Dear", "Return", "Return", "'ab", "Up", "Up", "Home"], 0);
    stands_at(&["'Dear", "Return", "Return", "'ab", "Up", "Down", "End"], 8);
}

/// Typing at the end of a line that is not the last one: the caret stood at no cluster of the layout
/// and was not painted.
#[test]
fn the_caret_is_there_after_typing_at_the_end_of_any_line() {
    stands_at(&["'Dear", "Return", "'ab", "Up", "End", "'x"], 5);
    stands_at(&["'Dear", "Return", "'ab", "Up", "End", "Backspace"], 3);
    stands_at(&["'Dear", "Return", "'ab", "Home", "Backspace", "'x"], 5);
}

/// The step also names what Backspace removes.
#[test]
fn backspace_on_an_empty_line_removes_the_line_and_nothing_else() {
    stands_at(&["'Dear", "Return", "Backspace"], 4);
    stands_at(&["'Dear", "Return", "Backspace", "'s"], 5);
    stands_at(&["'Dear", "Return", "Return", "Backspace"], 5);
    stands_at(&["'Dear", "Return", "Return", "Backspace", "Backspace", "'s"], 5);
}

/// A painted caret that is not where the text has it, and a wrong place, fail by name.
#[test]
fn assert_caret_says_what_is_wrong() {
    let nothing = steps(&[], serde_json::json!([{ "op": "assert_caret", "byte": 7 }]));
    let (result, _runner) = run_e2e_test_keeping_runner(&nothing, None);
    let error = result.steps.last().and_then(|s| s.error.clone()).unwrap_or_default();
    assert!(error.contains("byte 7") && error.contains("byte 0"), "{error}");
    let moved = steps(
        &["'ab"],
        serde_json::json!([
            { "op": "assert_caret" },
            { "op": "assert_caret", "moved": "same" },
            { "op": "assert_caret", "moved": "right" }
        ]),
    );
    let (result, _runner) = run_e2e_test_keeping_runner(&moved, None);
    let failed = result.steps.iter().filter(|s| s.status != "pass").count();
    assert_eq!(failed, 1, "only the last one: {:?}", result.steps.last());
}

/// The runner of a finished scenario whose steps all passed.
fn played(test: &E2eTest) -> super::Runner {
    let (result, runner) = run_e2e_test_keeping_runner(test, None);
    let wrong: Vec<String> = result.steps.iter().filter_map(|s| s.error.clone()).collect();
    assert_eq!(result.status, "pass", "{}: {wrong:?}", test.name);
    runner
}

/// The text of the field, as an app reads it.
fn text_of(runner: &super::Runner) -> String {
    let window = &runner.layout_window;
    let node = window.focus_manager.get_focused_node().copied().expect("the field has the focus");
    let node_id = node.node.into_crate_internal().expect("a node");
    let content = window.get_text_before_textinput(node.dom, node_id);
    window.extract_text_from_inline_content(&content)
}

/// The width of the painted selection, all lines together.
fn highlighted(runner: &super::Runner) -> f32 {
    use crate::solver3::display_list::DisplayListItem;
    runner.layout_window.layout_results[&azul_core::dom::DomId::ROOT_ID]
        .display_list
        .items
        .iter()
        .map(|item| match item {
            DisplayListItem::SelectionRect { bounds, .. } => bounds.0.size.width,
            _ => 0.0,
        })
        .sum()
}

/// A text of the app that ends in a line break has no run behind it: what was typed there was dropped.
#[test]
fn typing_behind_the_last_line_break_of_an_apps_text_lands() {
    let none = serde_json::json!([]);
    for way in ["Right", "Down"] {
        let runner = played(&steps_in("Dear\n", &["Up", "End", way, "'x", "'y"], none.clone()));
        assert_eq!(text_of(&runner), "Dear\nxy", "by {way}");
    }
    let runner = played(&steps_in("Dear\n", &["Up", "End", "Right", "Backspace"], none));
    assert_eq!(text_of(&runner), "Dear", "Backspace there takes the break");
}

/// What the next key replaces is seen: Shift with Home, End and the arrows from where typing ends, and
/// onto a line without a character.
#[test]
fn a_selection_from_the_end_of_typing_is_painted() {
    let none = serde_json::json!([]);
    let word = highlighted(&played(&steps(&["'abc", "Left", "Right", "+Home"], none.clone())));
    assert!(word > 5.0, "premise: a selected word is painted, {word} px");
    for sequence in [
        &["'abc", "+Home"][..],
        &["'abc", "+Left", "+Left", "+Left"],
        &["'abc", "Return", "+Up"],
        &["'abc", "Return", "Up", "Home", "+Down"],
    ] {
        let wide = highlighted(&played(&steps(sequence, none.clone())));
        assert!(wide >= word - 0.5, "{sequence:?}: {wide} px painted, the word is {word} px");
    }
    let replaced = played(&steps(&["'abc", "+Home", "'x"], none));
    assert_eq!(text_of(&replaced), "x");
}

/// Hebrew: the end of the line is behind the last letter that is read, which stands on the left.
#[test]
fn home_and_end_follow_the_reading_order_of_right_to_left_text() {
    let text = "'\u{5E9}\u{5DC}\u{5D5}\u{5DD}";
    stands_at(&[text, "End"], 8);
    stands_at(&[text, "Home"], 0);
    stands_at(&[text, "Home", "End"], 8);
    let none = serde_json::json!([]);
    let kept = played(&steps(&[text, "+End", "'x"], none));
    assert_eq!(text_of(&kept).chars().count(), 5, "Shift+End at the end selects nothing");
}

/// Ctrl and an arrow from the end of a typed text go over the word.
#[test]
fn a_word_step_starts_at_the_end_of_typing() {
    let mut test = serde_json::to_value(steps(&["'one two"], serde_json::json!([]))).expect("json");
    let list = test["steps"].as_array_mut().expect("steps");
    let primary = serde_json::json!({ "primary": true });
    list.push(serde_json::json!({ "op": "key_down", "key": "Left", "modifiers": primary }));
    list.push(serde_json::json!({ "op": "wait_frame" }));
    if !azul_core::window::mac_shortcut_conventions() {
        list.push(serde_json::json!({ "op": "assert_caret", "byte": 4 }));
    }
    let _ = played(&serde_json::from_value(test).expect("a scenario"));
}

/// A key that moves the caret shows it for a whole period of the blink, also when it was pressed in the
/// dark half of it.
#[test]
fn a_key_that_moves_the_caret_shows_it() {
    let waits = |n: usize| {
        (0..n).flat_map(|_| {
            [serde_json::json!({ "op": "wait", "ms": 100 }), serde_json::json!({ "op": "wait_frame" })]
        })
    };
    let press = |key: &str| {
        [
            serde_json::json!({ "op": "key_down", "key": key }),
            serde_json::json!({ "op": "wait_frame" }),
            serde_json::json!({ "op": "key_up", "key": key }),
        ]
    };
    let shown = |steps: Vec<serde_json::Value>| {
        let runner = played(&self::steps(&["'abc"], serde_json::Value::Array(steps)));
        runner.layout_window.text_edit_manager.blink.is_visible
    };
    let dark: Vec<_> = waits(7).collect();
    assert!(!shown(dark.clone()), "premise: 700 ms after the typing the caret is dark");
    for key in ["Left", "Backspace"] {
        let steps: Vec<_> = dark.iter().cloned().chain(press(key)).chain(waits(3)).collect();
        assert!(shown(steps), "300 ms after {key}");
    }
}
