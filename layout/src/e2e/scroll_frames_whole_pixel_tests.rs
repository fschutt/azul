//! The picture a window shows after a scroll is the picture a fresh paint gives.
//!
//! A scroll step moves the pixels of a frame by whole device pixels. The CPU renderer keeps
//! the offset a frame was last painted at and holds it when a step is under half a pixel. The
//! text it paints later, in a strip or in a damage rect, was placed at that held offset, which
//! was a fraction of a pixel off the offset of the scroll manager. Text without hinting (the
//! default on macOS) puts its baseline in a quarter of a pixel, so the held text stood one
//! quarter off the text of a fresh paint. With hinting the baseline is a whole pixel and
//! hid it.
//!
//! These tests run scenarios through the real dispatcher on a headless window, with and
//! without hinting, and hold the incremental picture to a fresh one with `assert_damage_sound`.

use super::{run_e2e_test_with_settings, E2eTest, E2eTestResult};
use crate::settings::{LayoutSettings, TextSettings};

/// The settings of a window whose text is hinted or not, as the platform default says.
fn settings(hinting: bool) -> LayoutSettings {
    LayoutSettings {
        text: TextSettings {
            hinting,
            ..TextSettings::default()
        },
        ..LayoutSettings::default()
    }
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

fn assert_passes(test: &E2eTest, hinting: bool) {
    let result = run_e2e_test_with_settings(test, &settings(hinting));
    assert!(
        result.status == "pass" && result.steps_failed == 0,
        "scenario '{}' failed (text hinting {hinting}):\n{}",
        result.name,
        failures(&result)
    );
}

/// A list of 40 rows, 30 px high, in a scroller of 300 x 200 px at (8, 8).
fn list_html() -> Vec<String> {
    let mut html = vec!["<div id=\"frame\">".to_string(), "  <div id=\"list\">".to_string()];
    for n in 0..40 {
        html.push(format!("    <div class=\"row r{}\">Row {n}</div>", n % 2));
    }
    html.push("  </div>".to_string());
    html.push("</div>".to_string());
    html
}

/// The scenario: scroll to 59.6, then 0.4 more. The second step is under half a pixel, so the
/// frame holds the offset it was painted at. Then the list fades, and the damage repaints its
/// text.
fn held_scroll_scenario(scroll_steps: &[f64]) -> E2eTest {
    let mut steps = vec![
        serde_json::json!({
            "op": "mount",
            "collapse_whitespace": true,
            "html": list_html(),
            "css": [
                "#frame { width: 400px; height: 300px; background: white; }",
                "#list { width: 300px; height: 200px; overflow: auto; opacity: 1.0; background: #eeeeee; }",
                ".row { height: 30px; font-family: \"Azul Mock Mono\"; font-size: 14px; color: black; }",
                ".r0 { background: #88aaff; }",
                ".r1 { background: #ffaa88; }",
            ],
        }),
        serde_json::json!({ "op": "wait_frame" }),
    ];
    for delta in scroll_steps {
        steps.push(serde_json::json!({
            "op": "scroll", "x": 100, "y": 100, "delta_x": 0, "delta_y": delta
        }));
        steps.push(serde_json::json!({ "op": "wait_frame" }));
    }
    // The premise: the steps add up to the offset the picture is compared at.
    steps.push(serde_json::json!({
        "op": "assert_scroll",
        "selector": "#list",
        "y": scroll_steps.iter().sum::<f64>(),
        "tolerance": 0.01
    }));
    steps.extend([
        serde_json::json!({ "op": "reset_frame_counters" }),
        serde_json::json!({ "op": "snapshot_frame", "as": "before" }),
        serde_json::json!({
            "op": "set_node_css_override",
            "selector": "#list",
            "property": "opacity",
            "value": "0.4"
        }),
        serde_json::json!({ "op": "wait_frame" }),
        serde_json::json!({ "op": "wait", "ms": 100 }),
        serde_json::json!({
            "op": "assert_damage_sound", "vs": "before", "pixel_identity": true
        }),
    ]);
    serde_json::from_value(serde_json::json!({
        "name": "a_scroll_held_under_half_a_pixel_paints_the_text_of_a_fresh_paint",
        "config": { "continue_on_failure": true },
        "setup": { "window_width": 400, "window_height": 300, "dpi": 96 },
        "steps": steps,
    }))
    .expect("the scenario literal is a valid E2eTest")
}

/// 59.6 and then 0.4 more: the second step is held.
#[test]
fn text_repainted_after_a_held_scroll_step_is_the_text_of_a_fresh_paint() {
    for hinting in [false, true] {
        assert_passes(&held_scroll_scenario(&[59.6, 0.4]), hinting);
    }
}

/// A whole scroll step, as the reference: no step is held, and the picture was right before.
#[test]
fn text_repainted_after_a_whole_scroll_step_is_the_text_of_a_fresh_paint() {
    for hinting in [false, true] {
        assert_passes(&held_scroll_scenario(&[60.0]), hinting);
    }
}

/// The two scenarios of the corpus that failed on macOS, where text has no hinting: a wheel
/// glide ends with a step under half a pixel.
#[test]
fn the_wheel_scenarios_that_failed_without_hinting_pass_without_it() {
    let scenarios = [
        include_str!(
            "../../../e2e/01871-css-paint-only-container-rows-custom-scrollbar-fades-out-opacity-driven.json"
        ),
        include_str!(
            "../../../e2e/03878-scroll-momentum-css-transform-scrollmanager-rendered-content-agree-stale.json"
        ),
    ];
    for text in scenarios {
        let test: E2eTest = serde_json::from_str(text).expect("a scenario of the corpus");
        for hinting in [false, true] {
            assert_passes(&test, hinting);
        }
    }
}
