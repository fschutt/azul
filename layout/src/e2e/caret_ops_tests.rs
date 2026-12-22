//! Where the caret stands after typing, and where Home, End and the arrows take it from there: the
//! end of a typed text and a line without a character are places no cluster of the layout names.

use super::run_e2e_test_keeping_runner;
use crate::e2e::E2eTest;

/// Type and press into an empty editable: a `'` in front of a text, `;` in front of an input method's
/// text, else the name of a key: with `+` in front pressed with Shift, with `^` with the key of the
/// shortcuts, with `~` with the key that makes a step a word.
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
        if let Some(text) = entry.strip_prefix('\'') {
            steps.push(serde_json::json!({ "op": "text_input", "text": text }));
        } else if let Some(text) = entry.strip_prefix(';') {
            steps.push(serde_json::json!({ "op": "ime_composition_update", "text": text }));
        } else {
            let key = entry.trim_start_matches(['+', '^', '~']);
            let held = &entry[..entry.len() - key.len()];
            let word = held.contains('~');
            let mac = azul_core::window::mac_shortcut_conventions();
            let modifiers = serde_json::json!({
                "shift": held.contains('+'),
                "primary": held.contains('^') || (word && !mac),
                "alt": word && mac,
            });
            for op in ["key_down", "wait_frame", "key_up"] {
                steps.push(if op == "wait_frame" {
                    serde_json::json!({ "op": op })
                } else {
                    serde_json::json!({ "op": op, "key": key, "modifiers": modifiers.clone() })
                });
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

/// The text the field holds after `sequence`, begun in the app's `text`.
fn leaves(text: &str, sequence: &[&str]) -> String {
    text_of(&played(&steps_in(text, sequence, serde_json::json!([]))))
}

/// A line break ends a word: the line above stays.
#[test]
fn deleting_a_word_stops_at_the_start_of_its_line() {
    assert_eq!(leaves("", &["'Dear", "Return", "'Jon", "~Backspace"]), "Dear\n");
    assert_eq!(leaves("", &["'Dear", "Return", "'Jon", "Up", "Home", "~Delete"]), "\nJon");
}

/// The end of a line and the start of the next one are two places, and so is a line without a character
/// between them.
#[test]
fn the_arrows_stop_on_both_sides_of_a_line_break() {
    let two = ["'Dear", "Return", "Return", "'ab", "Up", "Up", "End"];
    for (rights, byte) in [(0, 4), (1, 5), (2, 6), (3, 7)] {
        let sequence: Vec<&str> = two.iter().copied().chain(vec!["Right"; rights]).collect();
        stands_at(&sequence, byte);
    }
    let back = ["'Dear", "Return", "Return", "'ab", "Home"];
    for (lefts, byte) in [(0, 6), (1, 5), (2, 4), (3, 3)] {
        let sequence: Vec<&str> = back.iter().copied().chain(vec!["Left"; lefts]).collect();
        stands_at(&sequence, byte);
    }
}

/// An arrow without Shift goes to the end of the selection it points to, not one place on from it.
#[test]
fn an_arrow_leaves_a_selection_at_its_end() {
    stands_at(&["'abc", "+Home", "Left"], 0);
    stands_at(&["'abc", "+Home", "Right"], 3);
    stands_at(&["'abc", "Home", "+End", "Right"], 3);
    stands_at(&["'abc", "Home", "+End", "Left"], 0);
    // Out and back is no selection: the caret is painted again.
    stands_at(&["'abc", "+Home", "+End"], 3);
}

/// An Enter in an empty field makes two lines, and the caret is on the second.
#[test]
fn enter_in_an_empty_field_opens_a_line() {
    stands_at(&["Return"], 1);
    stands_at(&["Return", "Return"], 2);
    assert_eq!(leaves("", &["Return", "'x"]), "\nx");
    assert_eq!(leaves("", &["Return", "Return", "'x"]), "\n\nx");
    assert_eq!(leaves("", &["Return", "Return", "Up", "'x"]), "\nx\n");
}

/// A field that holds only a line break takes what is typed, wherever the arrows were.
#[test]
fn typing_beside_a_lone_line_break_lands() {
    for sequence in [&["'x"][..], &["Down", "'x"], &["Right", "'x"], &["End", "'x"]] {
        let text = leaves("<br/>", sequence);
        assert_eq!(text.trim(), "x", "{sequence:?}: {text:?}");
    }
}

/// Typed, deleted and typed again on the line behind an app's last break.
#[test]
fn the_last_line_keeps_taking_text_after_it_was_emptied() {
    assert_eq!(leaves("Dear\n", &["Up", "End", "Right", "'x", "Backspace", "'y"]), "Dear\ny");
    assert_eq!(leaves("", &["'Dear", "Return", "'x", "Backspace", "'y"]), "Dear\ny");
}

/// Copied lines keep the break between them.
#[test]
fn a_copy_over_two_lines_has_their_break() {
    let runner = played(&steps(
        &["'Dear", "Return", "'ab", "+Up", "+Home"],
        serde_json::json!([]),
    ));
    let copied = runner
        .layout_window
        .get_selected_content_for_clipboard(&azul_core::dom::DomId::ROOT_ID)
        .expect("a selection");
    assert_eq!(copied.plain_text.as_str(), "Dear\nab");
}

/// Redo puts the caret behind what it brings back, also behind an Enter.
#[test]
fn typing_goes_on_behind_what_a_redo_brings_back() {
    let sequence = ["'Dear", "Return", "Backspace", "^z", "^+z", "'s"];
    assert_eq!(leaves("", &sequence), "Dears");
}

/// The lowest place a glyph is painted at.
fn lowest_glyph(runner: &super::Runner) -> f32 {
    use crate::solver3::display_list::DisplayListItem;
    runner.layout_window.layout_results[&azul_core::dom::DomId::ROOT_ID]
        .display_list
        .items
        .iter()
        .filter_map(|item| match item {
            DisplayListItem::Text { glyphs, .. } => {
                glyphs.iter().map(|g| g.point.y).max_by(f32::total_cmp)
            }
            _ => None,
        })
        .fold(0.0, f32::max)
}

/// What an input method shows before it commits stands on the caret's line, also when that is the empty
/// line behind an Enter.
#[test]
fn an_input_methods_text_is_painted_on_the_empty_line_the_caret_is_on() {
    let none = serde_json::json!([]);
    let first = lowest_glyph(&played(&steps(&["'Dear"], none.clone())));
    let typed = lowest_glyph(&played(&steps(&["'Dear", "Return", "'x"], none.clone())));
    let composed = lowest_glyph(&played(&steps(&["'Dear", "Return", ";x"], none)));
    assert!(typed > first + 5.0, "premise: the second line is below the first, {first} and {typed}");
    assert!((composed - typed).abs() < 0.5, "composed at {composed}, typed at {typed}");
}

/// The middle of the painted caret, in the window.
fn caret_middle(runner: &super::Runner) -> (f32, f32) {
    use crate::solver3::display_list::DisplayListItem;
    runner.layout_window.layout_results[&azul_core::dom::DomId::ROOT_ID]
        .display_list
        .items
        .iter()
        .find_map(|item| match item {
            DisplayListItem::CursorRect { bounds, .. } => {
                let rect = bounds.0;
                Some((rect.origin.x, rect.origin.y + rect.size.height / 2.0))
            }
            _ => None,
        })
        .expect("a painted caret")
}

/// A click on a line without a character is meant for that line: it went to the text next to it.
#[test]
fn a_click_on_a_line_without_a_character_puts_the_caret_there() {
    let none = serde_json::json!([]);
    let typed = ["'one", "Return", "Return", "'two", "Return"];
    for (keys, byte) in [(&["Up", "Up"][..], 4), (&["Up"], 8), (&[], 9)] {
        let there: Vec<&str> = typed.iter().chain(keys).copied().collect();
        let (x, y) = caret_middle(&played(&steps(&there, none.clone())));
        // From another line, and beside the text.
        let click = serde_json::json!([
            { "op": "click", "x": x + 60.0, "y": y },
            { "op": "wait_frame" },
            { "op": "assert_caret" },
            { "op": "text_input", "text": "x" },
            { "op": "wait_frame" }
        ]);
        let away: Vec<&str> = typed.iter().chain(&["Up", "Up", "Up", "Home"]).copied().collect();
        let text = text_of(&played(&steps(&away, click)));
        let mut expected = String::from("one\n\ntwo\n");
        expected.insert(byte, 'x');
        assert_eq!(text, expected, "a click at {y}");
    }
}

/// The end of a text is behind its last Enter, and its start in front of a first line without a character.
#[test]
fn select_all_and_the_ends_of_a_text_hold_its_empty_first_and_last_line() {
    assert_eq!(leaves("", &["'Dear", "Return", "^a", "Backspace"]), "");
    assert_eq!(leaves("", &["Return", "Return", "^a", "Backspace"]), "");
    assert_eq!(leaves("", &["Return", "'Dear", "^a", "'x"]), "x");
    assert_eq!(leaves("a\n\n", &["^a", "'x"]), "x");
    if !azul_core::window::mac_shortcut_conventions() {
        stands_at(&["'Dear", "Return", "Up", "^End"], 5);
        stands_at(&["Return", "'Dear", "^Home"], 0);
        stands_at(&["'Dear", "^Home"], 0);
    }
}

/// A field that gets the focus from Tab or from the app has its caret behind the last Enter of its text.
#[test]
fn a_field_with_the_focus_has_its_caret_on_its_empty_last_line() {
    assert_eq!(leaves("Dear\n", &["'x"]), "Dear\nx");
    assert_eq!(leaves("Dear", &["'x"]), "Dearx");
}

/// The caret on a first line without a character is painted, and on the ones behind it at their height.
#[test]
fn the_caret_is_painted_on_an_empty_first_line() {
    use crate::solver3::display_list::DisplayListItem;
    let top = |keys: &[&str]| {
        let sequence: Vec<&str> = ["'Dear", "Home", "Return", "Return"].iter().chain(keys).copied().collect();
        let runner = played(&steps(&sequence, serde_json::json!([{ "op": "assert_caret" }])));
        runner.layout_window.layout_results[&azul_core::dom::DomId::ROOT_ID]
            .display_list
            .items
            .iter()
            .find_map(|item| match item {
                DisplayListItem::CursorRect { bounds, .. } => Some(bounds.0.origin.y),
                _ => None,
            })
            .unwrap_or_else(|| panic!("no caret is painted after {sequence:?}"))
    };
    let lines = [top(&["Up", "Up"]), top(&["Up"]), top(&[])];
    assert!(lines[1] - lines[0] > 10.0, "one line apart: {lines:?}");
    assert!((lines[2] - lines[1] - (lines[1] - lines[0])).abs() < 1.0, "evenly: {lines:?}");
    stands_at(&["'Dear", "Home", "Return", "Up"], 0);
    stands_at(&["'Dear", "Home", "Return", "Return", "Up"], 1);
}

/// An Enter in front of a bold word, and the last plain letter in front of it taken away: the caret stands in
/// a run without a character, beside the word, and is painted there.
#[test]
fn the_caret_is_painted_in_an_empty_run_in_front_of_a_bold_word() {
    for (sequence, byte) in [
        (&["Home", "Right", "Right", "Return"][..], 3),
        (&["Home", "Right", "Right", "Return", "'x", "Backspace"], 3),
        (&["Home", "Right", "Delete", "Backspace"], 0),
    ] {
        let _ = played(&steps_in(
            "ab<b>word</b>",
            sequence,
            serde_json::json!([{ "op": "assert_caret", "byte": byte }]),
        ));
    }
    assert_eq!(leaves("ab<b>word</b>", &["Home", "Right", "Right", "Return", "'x"]), "ab\nxword");
}

/// An emptied list item keeps its marker out of the text: the key that deletes a word there takes nothing of it.
#[test]
fn an_emptied_list_item_takes_text_behind_its_marker() {
    let text = leaves("<ul><li>ab</li></ul>", &["~Backspace", "~Backspace", "'x"]);
    assert_eq!(text.trim(), "x", "{text:?}");
}
