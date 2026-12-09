//! The hint chip of a flipping tab panel through the real dispatcher: a finger that pulls the panel up on the first tab shows
//! the chip of the next tab, one that pulls it down on the last tab shows the chip of the previous one, and each chip is ONE
//! row - the arrow, then the tab's name, side by side in a rounded label that is centered in the panel's width and sits in the
//! half of the panel the pull comes from. (The chip's words used to be the English "Next: " and "Previous: ", and its label a
//! `div` that held nothing but a text: the label is two paragraphs now, and no word of a language is in it.)

use azul_core::{dom::Dom, refany::RefAny, styled_dom::StyledDom};
use azul_css::{AzString, StringVec};

use super::{runner::run_e2e_test_with_dom, E2eTest, E2eTestResult};
use crate::widgets::tabs::{TabContent, TabHeader, TabHeaderState, TabOnClickCallbackType};

const WIDTH: f64 = 400.0;

extern "C" fn on_click(
    _data: RefAny,
    _info: crate::callbacks::CallbackInfo,
    _state: TabHeaderState,
) -> azul_core::callbacks::Update {
    azul_core::callbacks::Update::DoNothing
}

/// A window with a panel of three tabs, `active` the shown one, that flips on a vertical swipe: its content does not scroll.
fn page(active: usize) -> StyledDom {
    let labels = StringVec::from_vec(["Home", "Insert", "View"].iter().map(|s| AzString::from(*s)).collect());
    let bar = TabHeader::create(labels)
        .with_active_tab(active)
        .with_on_click(RefAny::new(0usize), on_click as TabOnClickCallbackType);
    let content = Dom::create_div().with_css("height: 300px;");
    let mut dom = Dom::create_body().with_child(TabContent::new(content).with_flip_of(&bar).dom());
    // The arrow of the chip is an icon, and an icon has a glyph and a size once it is resolved. A shell resolves the icons of
    // the document with the provider of its window before the cascade; this document is styled here, so the same step is here.
    azul_core::icon::resolve_icons_in_dom(&mut dom, &material_icons(), &azul_css::system::SystemStyle::default());
    let (css, _) = azul_css::parser2::new_from_str("* { margin: 0; padding: 0; }");
    StyledDom::create(&mut dom, css)
}

/// The provider of the default resolver with the Material Icons font azul embeds, as the shells set it.
fn material_icons() -> azul_core::icon::SharedIconProvider {
    let mut provider = crate::icon::create_default_icon_provider();
    assert!(
        crate::icon::register_embedded_material_icons(&mut provider, material_icons::FONT),
        "the embedded Material Icons font parses"
    );
    azul_core::icon::SharedIconProvider::from_handle(provider)
}

fn frame() -> serde_json::Value {
    serde_json::json!({ "op": "wait_frame" })
}

fn at(op: &str, y: f32) -> serde_json::Value {
    serde_json::json!({ "op": op, "id": 0, "x": 200.0, "y": y })
}

/// The selectors whose boxes the pull is asked for, in the order of the answers: the content group, the chip's label, its
/// arrow, its name, and the row of the chip (`chip`).
fn selectors(chip: &str) -> [&str; 5] {
    [
        ".__azul-native-tabs-content",
        ".__azul-tabs-flip-label",
        ".__azul-tabs-flip-arrow",
        ".__azul-tabs-flip-name",
        chip,
    ]
}

/// The step of the first `get_node_layout` of [`pull`].
const FIRST: usize = 8;

/// A finger down at `from`, moved to `through` (past the slop of 8 px, no hint yet) and on to `to` (a pull of 27 px past the slop
/// for 35 px of travel: the hint shows from 8.4), a frame after each, then the boxes of [`selectors`] while the finger is down.
fn pull(active: usize, from: f32, through: f32, to: f32, chip: &str) -> E2eTestResult {
    let mut steps = vec![
        frame(),
        at("touch_start", from),
        frame(),
        at("touch_move", through),
        frame(),
        at("touch_move", to),
        frame(),
        frame(),
    ];
    for selector in selectors(chip) {
        steps.push(serde_json::json!({ "op": "get_node_layout", "selector": selector }));
    }
    let test: E2eTest = serde_json::from_value(serde_json::json!({
        "name": "tab_flip_chip",
        "config": { "continue_on_failure": true },
        "setup": { "window_width": 400, "window_height": 500, "dpi": 96 },
        "steps": steps,
    }))
    .expect("the scenario literal is a valid E2eTest");
    run_e2e_test_with_dom(&test, Some(page(active)))
}

fn assert_passes(result: &E2eTestResult) {
    let failed: Vec<String> = result
        .steps
        .iter()
        .filter(|step| step.status != "pass")
        .map(|step| format!("  step {} `{}`: {}", step.step_index, step.op, step.error.clone().unwrap_or_default()))
        .collect();
    assert!(
        result.status == "pass" && failed.is_empty(),
        "scenario '{}' failed:\n{}",
        result.name,
        failed.join("\n")
    );
}

/// The box (x, y, width, height) the layout answered at `step`.
fn rect(result: &E2eTestResult, step: usize) -> [f64; 4] {
    let answer = result.steps[step]
        .response
        .as_ref()
        .unwrap_or_else(|| panic!("step {step} has no answer: {:?}", result.steps[step]));
    let rect = &answer["value"]["rect"];
    ["x", "y", "width", "height"].map(|key| {
        rect[key]
            .as_f64()
            .unwrap_or_else(|| panic!("step {step}: the box has no `{key}`: {answer}"))
    })
}

fn right(r: [f64; 4]) -> f64 {
    r[0] + r[2]
}

fn bottom(r: [f64; 4]) -> f64 {
    r[1] + r[3]
}

/// The chip the pull shows is one row: the arrow, then the name, on one line inside a label that is narrower than the panel,
/// centered in it, and the row of the chip spans the panel's width (less its border: the row is placed against the panel's inner
/// edge). Every check is made and every box is printed, so one red run says all of it.
fn assert_one_row(result: &E2eTestResult) -> ([f64; 4], [f64; 4]) {
    let [content, label, arrow, name, row] = [0, 1, 2, 3, 4].map(|i| rect(result, FIRST + i));
    let mut problems: Vec<&str> = Vec::new();
    let mut check = |ok: bool, what: &'static str| {
        if !ok {
            problems.push(what);
        }
    };
    check(row[0] < 4.0 && row[2] > WIDTH - 8.0, "the chip's row spans the panel's width");
    check(label[2] > 0.0 && label[2] < WIDTH - 40.0, "the label is a pill, narrower than the panel");
    check(
        ((label[0] + label[2] / 2.0) - (row[0] + row[2] / 2.0)).abs() < 1.5,
        "the label is centered in the panel's width",
    );
    check(arrow[2] > 0.0 && name[2] > arrow[2], "the name is wider than its one-character arrow");
    check(
        arrow[0] >= label[0] - 0.5 && right(name) <= right(label) + 0.5,
        "the arrow and the name both stand in the label",
    );
    check(right(arrow) <= name[0] + 0.5, "the arrow stands before the name");
    check(
        (arrow[1] - name[1]).abs() < 4.0 && arrow[1] >= label[1] - 0.5 && bottom(arrow) <= bottom(label) + 0.5,
        "the arrow and the name share one line inside the label",
    );
    check(
        bottom(label) <= bottom(row) + 0.5 && label[1] >= row[1] - 0.5,
        "the label stands in its row",
    );
    assert!(
        problems.is_empty(),
        "the chip is not one row: {problems:?}\ncontent {content:?}\nrow {row:?}\nlabel {label:?}\narrow {arrow:?}\nname {name:?}"
    );
    (content, row)
}

/// A pull up on the first tab shows the chip of the NEXT tab at the bottom of the panel.
#[test]
fn a_pull_up_shows_the_chip_of_the_next_tab_as_one_row_in_the_lower_half() {
    let result = pull(0, 250.0, 240.0, 215.0, ".__azul-tabs-flip-next");
    assert_passes(&result);
    let (content, row) = assert_one_row(&result);
    assert!(
        row[1] > content[1] + content[3] / 2.0,
        "the chip of the next tab is in the lower half of the panel: {row:?} over {content:?}"
    );
}

/// A pull down on the last tab shows the chip of the PREVIOUS tab at the top of the panel.
#[test]
fn a_pull_down_shows_the_chip_of_the_previous_tab_as_one_row_in_the_upper_half() {
    let result = pull(2, 100.0, 110.0, 135.0, ".__azul-tabs-flip-previous");
    assert_passes(&result);
    let (content, row) = assert_one_row(&result);
    assert!(
        bottom(row) < content[1] + content[3] / 2.0,
        "the chip of the previous tab is in the upper half of the panel: {row:?} over {content:?}"
    );
}
