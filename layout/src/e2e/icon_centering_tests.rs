//! An icon in a box stands in the middle of the box, through the layout of a headless window.
//!
//! The icon pill of a phone's ribbon is a `div` (flex, centred, a line as high as the pill less its rule) that holds a `<p>` that holds the
//! icon. The `<p>` was a block that took the pill's line height. The icon stood inline on the baseline of that line: 6 px above the pill's
//! middle at 24 px in a 48 px pill (AzNotes on the Pixel 8, 2026-12-05; the owner's AzSheets picture). The page of this test is that pill,
//! with a letter for the icon (the font of the glyph decides how much of its box the ink fills, not where the box stands).

use azul_core::{dom::Dom, styled_dom::StyledDom};
use azul_css::AzString;

use super::{runner::run_e2e_test_with_dom, E2eTest, E2eTestResult};
use crate::widgets::{
    button::ButtonType,
    tabs::{icon_pill_body_of, icon_pill_glyph_css, touch_icon_pill, ICON_PILL_CLASS, ICON_PILL_GLYPH_CLASS},
    themes::UiTheme,
};

/// A 200 x 100 page with one icon pill of `side` px, built as the ribbon builds it.
fn page(side: f32) -> StyledDom {
    let glyph = Dom::create_span_with_text("A")
        .with_class(AzString::from_const_str(ICON_PILL_GLYPH_CLASS))
        .with_css(&icon_pill_glyph_css());
    let pill = Dom::create_div()
        .with_class(AzString::from_const_str(ICON_PILL_CLASS))
        .with_css_props(touch_icon_pill(UiTheme::Flat, ButtonType::Default, side))
        .with_child(icon_pill_body_of(glyph));
    let mut dom = Dom::create_body().with_child(pill);
    let (css, _) = azul_css::parser2::new_from_str("* { margin: 0; padding: 0; } body { width: 200px; height: 100px; }");
    StyledDom::create(&mut dom, css)
}

fn find<'a>(value: &'a serde_json::Value, key: &str) -> Option<&'a serde_json::Value> {
    match value {
        serde_json::Value::Object(map) => map.get(key).or_else(|| map.values().find_map(|v| find(v, key))),
        serde_json::Value::Array(items) => items.iter().find_map(|v| find(v, key)),
        _ => None,
    }
}

/// A laid-out box: `(x, y, width, height)`.
type Rect = (f64, f64, f64, f64);

/// The laid-out box of the node of the `get_node_layout` step `step`.
fn laid_out_rect(result: &E2eTestResult, step: usize) -> Rect {
    let response = result.steps.get(step).and_then(|s| s.response.as_ref()).expect("the step has a response");
    let rect = find(response, "rect").unwrap_or_else(|| panic!("the response of step {step} has no rect: {response}"));
    let number = |key: &str| rect.get(key).and_then(serde_json::Value::as_f64).unwrap_or_else(|| panic!("no {key} in {rect}"));
    (number("x"), number("y"), number("width"), number("height"))
}

/// The pill's box and the icon's, from a window that lays `side` px pill out.
fn boxes(side: f32) -> (Rect, Rect) {
    let test: E2eTest = serde_json::from_value(serde_json::json!({
        "name": "icon_in_pill",
        "config": { "continue_on_failure": true },
        "setup": { "window_width": 200, "window_height": 100, "dpi": 96 },
        "steps": [
            { "op": "wait_frame" },
            { "op": "get_node_layout", "selector": ".__azul-native-tabs-icon-pill" },
            { "op": "get_node_layout", "selector": ".__azul-native-tabs-icon-pill-glyph" },
        ],
    }))
    .expect("the scenario literal is a valid E2eTest");
    let result = run_e2e_test_with_dom(&test, Some(page(side)));
    (laid_out_rect(&result, 1), laid_out_rect(&result, 2))
}

#[test]
fn an_icon_in_a_pill_stands_in_the_middle_of_the_pill() {
    for side in [40.0_f32, 48.0] {
        let (pill, icon) = boxes(side);
        assert!((pill.3 - f64::from(side)).abs() < 1.0, "the pill is {side} high: {pill:?}");
        let (pill_x, pill_y) = (pill.0 + pill.2 / 2.0, pill.1 + pill.3 / 2.0);
        let (icon_x, icon_y) = (icon.0 + icon.2 / 2.0, icon.1 + icon.3 / 2.0);
        assert!((icon_x - pill_x).abs() < 1.0, "side {side}: the icon's centre {icon_x} against the pill's {pill_x}");
        assert!((icon_y - pill_y).abs() < 1.0, "side {side}: the icon's centre {icon_y} against the pill's {pill_y}");
    }
}
