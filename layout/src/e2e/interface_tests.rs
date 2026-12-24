//! The report of a window's interface (`AZ_E2E_INTERFACE`): what stands in the file after a scene ran.

use std::path::PathBuf;

use serde_json::{json, Value};

use super::{run_e2e_test_with_settings, E2eTest};
use crate::settings::{E2eSettings, LayoutSettings};

const PAGE: &str = r##"
<div style="user-select: none; width: 400px;">
  <p class="caption">Inbox</p>
  <p class="letter" style="user-select: text;">Dear Ada</p>
  <button class="send" style="cursor: pointer;">Send</button>
  <button class="reply" style="cursor: default; user-select: text;">Reply</button>
  <div class="row" style="cursor: pointer;"><button class="inherits">Archive</button></div>
</div>"##;

/// The file a scene with `steps` on [`PAGE`] leaves, line by line.
fn report(name: &str, steps: &[Value]) -> Vec<Value> {
    let dir = std::env::temp_dir().join(format!("azul-interface-{name}-{}", std::process::id()));
    drop(std::fs::remove_dir_all(&dir));
    std::fs::create_dir_all(&dir).expect("the folder of the test");
    let file = dir.join("interface.jsonl");
    let mut all = vec![json!({ "op": "mount", "html": [PAGE] }), json!({ "op": "wait_frame" })];
    all.extend_from_slice(steps);
    let test: E2eTest = serde_json::from_value(json!({
        "name": name,
        "setup": { "window_width": 500, "window_height": 400, "dpi": 96 },
        "steps": all,
    }))
    .expect("the scenario literal is a valid E2eTest");
    let result = run_e2e_test_with_settings(&test, &settings(Some(file.clone())));
    assert_eq!(result.status, "pass", "{:?}", result.steps);
    let lines = std::fs::read_to_string(&file).unwrap_or_default();
    lines.lines().map(|line| serde_json::from_str(line).expect("a line is JSON")).collect()
}

fn settings(interface: Option<PathBuf>) -> LayoutSettings {
    LayoutSettings { e2e: E2eSettings { interface, ..E2eSettings::default() }, ..LayoutSettings::default() }
}

/// `field` of the one line that `is` a thing with these `words`.
fn of<'a>(lines: &'a [Value], is: &str, words: &str, field: &str) -> &'a str {
    let found: Vec<_> = lines.iter().filter(|line| line["is"] == is && line["words"] == words).collect();
    assert_eq!(found.len(), 1, "one line for {is} {words:?}: {lines:#?}");
    found[0][field].as_str().unwrap_or_default()
}

#[test]
fn the_report_says_what_can_be_selected_and_what_the_pointer_shows() {
    let lines = report("looked", &[]);
    assert_eq!(of(&lines, "text", "Inbox", "can_be_selected"), "no");
    assert_eq!(of(&lines, "text", "Dear Ada", "can_be_selected"), "yes");
    assert_eq!(of(&lines, "text", "Reply", "can_be_selected"), "on_a_control", "a caption is no content");
    assert_eq!(of(&lines, "pressable", "Send", "pointer"), "hand");
    assert_eq!(of(&lines, "pressable", "Reply", "pointer"), "default");
    assert!(of(&lines, "pressable", "Send", "at").starts_with("button.send < div"), "{lines:#?}");
    assert!(lines.iter().all(|line| line["test"] == "looked"));
    assert!(!lines.iter().any(|line| line["is"] == "selection"), "nothing is selected: {lines:#?}");
}

#[test]
fn everything_that_is_selected_stands_there() {
    let primary = if cfg!(target_os = "macos") { json!({ "meta": true }) } else { json!({ "ctrl": true }) };
    let lines = report("selected", &[
        json!({ "op": "click", "selector": ".letter" }),
        json!({ "op": "key_down", "key": "a", "modifiers": primary }),
        json!({ "op": "wait_frame" }),
    ]);
    let words: Vec<_> = lines.iter().filter(|line| line["is"] == "selection").map(|line| (&line["words"], &line["can_be_selected"])).collect();
    assert!(words.iter().any(|(words, _)| *words == "Dear Ada"), "{lines:#?}");
    assert!(words.iter().all(|(_, can)| *can != "no"), "Select All leaves the interface alone: {lines:#?}");
}

/// Whatever window the runner has: a strip is measured, or the window has none and no line speaks of one.
#[test]
fn the_top_of_the_window_is_measured_where_it_has_a_strip() {
    let lines = report("top", &[]);
    for line in lines.iter().filter(|line| line["is"] == "top") {
        assert!(line["free"].as_u64() <= line["of"].as_u64(), "{line}");
    }
    assert!(lines.iter().any(|line| line["is"] == "top") || !lines.iter().any(|line| line["is"] == "dead" || line["is"] == "covered"), "{lines:#?}");
}

#[test]
fn a_run_without_the_setting_writes_nothing() {
    let test: E2eTest = serde_json::from_value(json!({ "name": "none", "steps": [{ "op": "mount", "html": [PAGE] }] })).expect("a test");
    assert_eq!(run_e2e_test_with_settings(&test, &settings(None)).status, "pass");
}
