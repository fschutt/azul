//! `ASSERTIONS` is what a test writer is told an assertion takes. Each
//! evaluator names the keys it accepts when it refuses an unknown one, so a
//! scenario that hands every assertion a made-up key reads those lists back,
//! and each must be exactly its row.

use std::collections::BTreeSet;

use serde_json::{json, Value};

use super::{run_e2e_test, E2eTest, ASSERTIONS};

const BOGUS: &str = "zz_not_a_param";

/// Assertions the step loop evaluates itself; they read only their own keys
/// and say nothing about the others.
const STEP_LOOP: &[&str] = &["assert_response", "assert_idle_frames"];

fn row_params(params: &str) -> BTreeSet<String> {
    params
        .split(',')
        .map(|p| p.trim().trim_end_matches('?').to_string())
        .filter(|p| !p.is_empty())
        .collect()
}

/// The `(known: a, b, c)` list in a refusal.
fn known_list(error: &str) -> Option<BTreeSet<String>> {
    let after = &error[error.find("(known: ")? + "(known: ".len()..];
    let list = &after[..after.find(')')?];
    Some(list.split(',').map(|k| k.trim().to_string()).filter(|k| !k.is_empty()).collect())
}

#[test]
fn assertion_table_matches_what_each_evaluator_accepts() {
    let rows: Vec<_> =
        ASSERTIONS.iter().filter(|(name, _, _)| !STEP_LOOP.contains(name)).collect();
    let mut steps: Vec<Value> = vec![json!({ "op": "mount", "html": ["<div id=\"a\">x</div>"] })];
    for (name, _, _) in &rows {
        steps.push(json!({ "op": name, BOGUS: 1 }));
    }
    let test: E2eTest = serde_json::from_value(json!({
        "name": "assertion_table",
        "config": { "continue_on_failure": true },
        "setup": { "window_width": 200, "window_height": 100, "dpi": 96 },
        "steps": steps,
    }))
    .expect("the scenario literal is a valid E2eTest");
    let result = run_e2e_test(&test);

    let mut wrong = Vec::new();
    for (i, (name, params, _)) in rows.iter().enumerate() {
        let error = result
            .steps
            .iter()
            .find(|s| s.step_index == i + 1)
            .and_then(|s| s.error.clone())
            .unwrap_or_default();
        if !error.contains(BOGUS) {
            wrong.push(format!("{name}: a made-up key was not refused: {error:?}"));
            continue;
        }
        let Some(known) = known_list(&error) else {
            wrong.push(format!("{name}: the refusal lists no keys: {error}"));
            continue;
        };
        let mut want = row_params(params);
        // the resource counters are listed as counters; `vs` is read beside them
        if *name == "assert_resource_counts" {
            want.remove("vs");
        }
        if known != want {
            wrong.push(format!(
                "{name}: the table says {want:?}, the evaluator accepts {known:?}"
            ));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn every_assertion_the_runner_dispatches_has_a_row() {
    let src = include_str!("full.rs");
    let mut missing = Vec::new();
    for line in src.lines() {
        let t = line.trim();
        let Some(rest) = t.strip_prefix("\"assert_") else { continue };
        if !t.contains("=>") {
            continue;
        }
        let name = format!("assert_{}", rest.split('"').next().unwrap_or_default());
        if !ASSERTIONS.iter().any(|(n, _, _)| *n == name) && !missing.contains(&name) {
            missing.push(name);
        }
    }
    assert!(missing.is_empty(), "assertions with no row in ASSERTIONS: {missing:?}");
}
