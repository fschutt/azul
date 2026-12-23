//! A batch of animation steps (`tick_animations`, a frame that took long) whose last step ends what an
//! earlier one only moved: the display list shows the end, not the step before it.

use azul_core::dom::DomId;
use azul_css::props::basic::color::ColorU;

use super::run_e2e_test_keeping_runner;
use crate::{e2e::E2eTest, solver3::display_list::DisplayListItem};

const BLUE: ColorU = ColorU { r: 0, g: 0, b: 255, a: 255 };

/// The page before and after a click, as an app builds it: the button changes its look, the panel comes.
fn list_after(before: &str, after: &str, steps: u32) -> Vec<DisplayListItem> {
    let css = [
        "* { margin: 0px; padding: 0px; }",
        "@keyframes up { from { transform: translateY(120px); opacity: 0; } to { transform: translateY(0px); opacity: 1; } }",
        "#button { width: 80px; height: 20px; animation: background 120ms ease-out; }",
        ".red { background: #ff0000; } .blue { background: #0000ff; }",
        ".paper { background: linear-gradient(to bottom, #ffffff, #eeeeee); }",
        "#panel { width: 100px; height: 40px; background: #00ff00; -azul-animation-in: up 200ms ease-out; }",
    ];
    let test: E2eTest = serde_json::from_value(serde_json::json!({
        "name": "animation_batch",
        "config": { "continue_on_failure": true },
        "setup": { "window_width": 300, "window_height": 200, "dpi": 96 },
        "steps": [
            { "op": "mount", "html": [before], "css": css },
            { "op": "wait_frame" },
            { "op": "mount", "html": [after], "css": css },
            { "op": "wait_frame" },
            { "op": "tick_animations", "dt_micros": 16_000, "steps": steps },
            { "op": "wait_frame" }
        ],
    }))
    .expect("a scenario");
    let (result, runner) = run_e2e_test_keeping_runner(&test, None);
    let wrong: Vec<String> = result.steps.iter().filter_map(|s| s.error.clone()).collect();
    assert_eq!(result.status, "pass", "{wrong:?}");
    assert!(runner.layout_window.css_transitions.is_empty(), "the fade is over");
    assert!(runner.layout_window.live_tracks.is_empty(), "the slide is over");
    runner.layout_window.layout_results[&DomId::ROOT_ID].display_list.items.clone()
}

fn is_moved(items: &[DisplayListItem]) -> bool {
    items.iter().any(|item| matches!(item, DisplayListItem::PushReferenceFrame { .. }))
}

fn paints(items: &[DisplayListItem], wanted: ColorU) -> bool {
    items.iter().any(|item| matches!(item, DisplayListItem::Rect { color, .. } if *color == wanted))
}

/// A panel slides in while a button fades, both ends in one batch: the panel stands in its place. It was
/// painted 120 px too low until something else built the list.
/// Mutation: a "patched" flag that wins over the keys the slide released keeps the panel's frame.
#[test]
fn a_panel_that_slid_in_beside_a_fade_stands_in_its_place() {
    let (before, after) = (
        "<div id=\"button\" class=\"red\"></div>",
        "<div id=\"button\" class=\"blue\"></div><div id=\"panel\"></div>",
    );
    for steps in [19, 60] {
        let items = list_after(before, after, steps);
        assert!(!is_moved(&items), "{steps} steps: the slide is over: {items:?}");
        assert!(paints(&items, BLUE), "{steps} steps: the button has its new colour");
    }
}

/// A face that cannot be patched layer by layer (a gradient that becomes a colour) beside a slide.
#[test]
fn a_gradient_that_becomes_a_colour_is_that_colour_at_the_end() {
    let items = list_after(
        "<div id=\"button\" class=\"paper\"></div>",
        "<div id=\"button\" class=\"blue\"></div><div id=\"panel\"></div>",
        60,
    );
    assert!(paints(&items, BLUE), "{items:?}");
    assert!(!items.iter().any(|item| matches!(item, DisplayListItem::LinearGradient { .. })), "{items:?}");
}
