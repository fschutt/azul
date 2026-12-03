//! The icon grid at the user's text size (E85, `AzDrive`'s sizes picture at 2.0): the engine makes every font size as large as the text
//! size says - a glyph's too - and never a box written in px, so the glyph's box of `icon_size` px was half the glyph at twice the
//! size, and the glyph covered the name under it. A glyph's box is the glyph's own em square, so that it grows with it and the name
//! stays under it; a picture is not text, its box stays the app's px. The cell is the app's: these cells are large enough for the
//! largest box.

use azul_core::{
    dom::Dom,
    refany::RefAny,
    resources::{ImageRef, RawImageFormat},
    styled_dom::StyledDom,
};
use azul_css::AzString;

use super::{runner::run_e2e_test_with_dom, E2eTest, E2eTestResult};
use crate::widgets::{
    icon_grid::{IconGrid, IconGridDataSourceCallbackType, IconGridItem, LABEL_CLASS, THUMB_CLASS},
    themes::UiTheme,
};

/// An item with a glyph.
extern "C" fn glyphs(_: RefAny, index: usize) -> IconGridItem {
    IconGridItem::create(AzString::from(format!("File {index}")), AzString::from("image"))
}

/// An item with a picture (its thumbnail has arrived).
extern "C" fn pictures(_: RefAny, index: usize) -> IconGridItem {
    IconGridItem::create(AzString::from(format!("File {index}")), AzString::from("image"))
        .with_image(ImageRef::null_image(2, 2, RawImageFormat::RGBA8, Vec::new()))
}

/// Four 240 x 240 px cells in a 600 x 400 grid, the icons 48 px: the grid of `items`.
fn page(items: IconGridDataSourceCallbackType) -> StyledDom {
    let grid = IconGrid::create(4, 600.0, 400.0)
        .with_cell_size(240.0, 240.0, 48.0)
        .with_data_source(RefAny::new(()), items)
        .with_theme(UiTheme::Flora)
        .dom();
    let mut dom = Dom::create_body().with_child(grid);
    let (css, _) = azul_css::parser2::new_from_str("* { margin: 0; padding: 0; }");
    StyledDom::create(&mut dom, css)
}

fn run(name: &str, dom: StyledDom, steps: serde_json::Value) -> E2eTestResult {
    let test: E2eTest = serde_json::from_value(serde_json::json!({
        "name": name,
        "config": { "continue_on_failure": true },
        "setup": { "window_width": 700, "window_height": 500, "dpi": 96 },
        "steps": steps,
    }))
    .expect("the scenario literal is a valid E2eTest");
    run_e2e_test_with_dom(&test, Some(dom))
}

fn assert_passes(result: &E2eTestResult) {
    let failed: Vec<String> = result
        .steps
        .iter()
        .filter(|step| step.status != "pass")
        .map(|step| format!("  step {} `{}`: {}", step.step_index, step.op, step.error.clone().unwrap_or_default()))
        .collect();
    assert!(result.status == "pass" && failed.is_empty(), "scenario '{}' failed:\n{}", result.name, failed.join("\n"));
}

/// The first item's thumbnail box and its name, laid out at the text size `scale`: `(x, y, width, height)` of each.
fn at(scale: f64, items: IconGridDataSourceCallbackType) -> ([f64; 4], [f64; 4]) {
    let steps = serde_json::json!([
        { "op": "wait_frame" },
        { "op": "set_system_accessibility", "text_scale": scale },
        { "op": "wait_frame" },
        { "op": "wait_frame" },
        { "op": "get_node_layout", "selector": format!(".{THUMB_CLASS}") },
        { "op": "get_node_layout", "selector": format!(".{LABEL_CLASS}") },
    ]);
    let result = run("icon_grid_at_text_scale", page(items), steps);
    assert_passes(&result);
    let rect = |step: usize| {
        let answer = result.steps[step].response.as_ref().unwrap_or_else(|| panic!("step {step} has no answer"));
        let rect = &answer["value"]["rect"];
        ["x", "y", "width", "height"].map(|key| rect[key].as_f64().unwrap_or_else(|| panic!("step {step}: no `{key}` in {answer}")))
    };
    (rect(4), rect(5))
}

/// A glyph's box is the glyph's square at every text size, and the name stands under the box (not under half of it).
#[test]
fn a_glyphs_box_grows_with_the_text_size_and_the_name_stays_under_it() {
    for scale in [1.0, 1.5, 2.0, 3.0] {
        let (thumb, label) = at(scale, glyphs as IconGridDataSourceCallbackType);
        let side = 48.0 * scale;
        assert!((thumb[2] - side).abs() < 0.6, "text size {scale}: the box is {side} px wide: {thumb:?}");
        assert!((thumb[3] - side).abs() < 0.6, "text size {scale}: the box is {side} px high: {thumb:?}");
        assert!(label[1] >= thumb[1] + thumb[3] - 0.5, "text size {scale}: the name starts under the box: name {label:?}, box {thumb:?}");
    }
}

/// A picture is not text: its box is the app's 48 px at every text size, and the name stands under it.
#[test]
fn a_pictures_box_keeps_its_px_at_every_text_size() {
    for scale in [1.0, 2.0, 3.0] {
        let (thumb, label) = at(scale, pictures as IconGridDataSourceCallbackType);
        assert!((thumb[2] - 48.0).abs() < 0.6 && (thumb[3] - 48.0).abs() < 0.6, "text size {scale}: the box is 48 px square: {thumb:?}");
        assert!(label[1] >= thumb[1] + thumb[3] - 0.5, "text size {scale}: the name starts under the box: name {label:?}, box {thumb:?}");
    }
}
