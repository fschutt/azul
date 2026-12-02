//! The language the system reports, over the debug server and in scenario files:
//! `get_system_language` / `set_system_language`, driven end to end through the REAL op dispatch
//! (`process_debug_event` + the scenario runner) on a headless window.
//!
//! The same file of a scenario runs on a desktop, an emulator and a phone, so "the person changed the
//! phone's language" is a step like any other. What the window DOES with a new language (the laid-out
//! text translated in place, `layout()` run again where it read the locale) is the engine's, tested
//! with a real layout callback and Fluent resources in `dll/tests/localization_headless.rs`; this host
//! mounts a document and has no `layout()`, so what is asked here is what the op reports and what it
//! refuses.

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

fn mounted() -> Vec<serde_json::Value> {
    vec![
        serde_json::json!({
            "op": "mount",
            "html": ["<div id=\"line\">text</div>"],
            "css": ["body { margin: 0; } #line { margin: 0; font-size: 10px; line-height: 24px; }"],
        }),
        serde_json::json!({ "op": "wait_frame" }),
    ]
}

fn contains(fragment: &str) -> serde_json::Value {
    serde_json::json!({ "op": "assert_response", "contains": fragment })
}

/// A window nobody set up reports the default style's language, and the app chose none.
#[test]
fn a_window_nobody_set_up_reports_english_and_no_choice_of_the_app() {
    let mut steps = mounted();
    steps.extend([
        serde_json::json!({ "op": "get_system_language" }),
        contains("\"system\":\"en-US\""),
        contains("\"active\":\"en-US\""),
        contains("\"app_choice\":null"),
    ]);
    assert_passes(&run("language_nothing_set", false, serde_json::Value::Array(steps)));
}

/// The op changes what the window reports as the system's language and as its own (no choice of the
/// app outranks it), in the canonical form of a tag whatever the way it was written; the op without a
/// `locale` and an empty one put the platform's language back.
#[test]
fn set_system_language_changes_the_language_and_an_empty_one_puts_it_back() {
    let mut steps = mounted();
    steps.extend([
        serde_json::json!({ "op": "set_system_language", "locale": "de-DE" }),
        serde_json::json!({ "op": "wait_frame" }),
        serde_json::json!({ "op": "get_system_language" }),
        contains("\"system\":\"de-DE\""),
        contains("\"active\":\"de-DE\""),
        // a POSIX name, a lower case region: read as the platforms read them
        serde_json::json!({ "op": "set_system_language", "locale": "fr_ca.UTF-8" }),
        serde_json::json!({ "op": "wait_frame" }),
        serde_json::json!({ "op": "get_system_language" }),
        contains("\"system\":\"fr-CA\""),
        contains("\"active\":\"fr-CA\""),
        // the same language again, in another writing: nothing changes
        serde_json::json!({ "op": "set_system_language", "locale": "FR-ca" }),
        serde_json::json!({ "op": "wait_frame" }),
        serde_json::json!({ "op": "get_system_language" }),
        contains("\"system\":\"fr-CA\""),
        // the op without a locale: what the platform reports
        serde_json::json!({ "op": "set_system_language" }),
        serde_json::json!({ "op": "wait_frame" }),
        serde_json::json!({ "op": "get_system_language" }),
        contains("\"system\":\"en-US\""),
        contains("\"active\":\"en-US\""),
        // and once more with an empty one, after another language
        serde_json::json!({ "op": "set_system_language", "locale": "ja-JP" }),
        serde_json::json!({ "op": "wait_frame" }),
        serde_json::json!({ "op": "set_system_language", "locale": "" }),
        serde_json::json!({ "op": "wait_frame" }),
        serde_json::json!({ "op": "get_system_language" }),
        contains("\"system\":\"en-US\""),
    ]);
    assert_passes(&run("language_override_and_reset", false, serde_json::Value::Array(steps)));
}

/// A string that names no language is refused with the way to write one, and nothing changes; the
/// scenario goes on (`continue_on_failure`), and the language is the one it was.
#[test]
fn set_system_language_refuses_what_names_no_language_and_changes_nothing() {
    let mut steps = mounted();
    steps.extend([
        serde_json::json!({ "op": "set_system_language", "locale": "de-DE" }),
        serde_json::json!({ "op": "wait_frame" }),
        serde_json::json!({ "op": "set_system_language", "locale": "und" }),
        serde_json::json!({ "op": "set_system_language", "locale": "C" }),
        serde_json::json!({ "op": "set_system_language", "locale": "12345" }),
        serde_json::json!({ "op": "set_system_language", "locale": "not a language" }),
        serde_json::json!({ "op": "wait_frame" }),
        serde_json::json!({ "op": "get_system_language" }),
        contains("\"system\":\"de-DE\""),
    ]);
    let result = run("language_refusals", true, serde_json::Value::Array(steps));
    let refused: Vec<_> = result
        .steps
        .iter()
        .filter(|s| s.op == "set_system_language" && s.status != "pass")
        .collect();
    assert_eq!(refused.len(), 4, "the four strings that are no language:\n{}", failures(&result));
    let first = refused[0].error.clone().unwrap_or_default();
    assert!(
        first.contains("und") && first.contains("BCP 47") && first.contains("de-DE"),
        "the refusal names the string and the way to write a language, got {first:?}"
    );
    let rest: Vec<_> = result
        .steps
        .iter()
        .filter(|s| s.op != "set_system_language" && s.status != "pass")
        .collect();
    assert!(rest.is_empty(), "nothing else failed (the language stayed German):\n{}", failures(&result));
}
