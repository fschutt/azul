//! The user's text size and the boxes that hold text: a ribbon group's caption stays under the labels of its buttons (the item
//! area, the buttons, the caption row and the band grow with their text instead of being fixed boxes in px that the text
//! overflowed: QA's Android pictures at a font scale of 2.0 showed `CLIPBOARD` painted over `Paste` and `Copy`), and a tab pill
//! and the row it stands in grow with their text up to the chrome's cap of 1.3 (`--azul-text-scale-max`).

use azul_core::{dom::Dom, styled_dom::StyledDom};
use azul_css::{AzString, StringVec};

use super::{runner::run_e2e_test_with_dom, E2eTest, E2eTestResult};
use crate::widgets::{
    ribbon::{Ribbon, RibbonButton, RibbonGroup, RibbonItem, RibbonTab, RibbonTabVec},
    tabs::{TabHeader, TabLabels, TabStyle},
    themes::UiTheme,
};

fn run(name: &str, dom: StyledDom, steps: serde_json::Value) -> E2eTestResult {
    let test: E2eTest = serde_json::from_value(serde_json::json!({
        "name": name,
        "config": { "continue_on_failure": true },
        "setup": { "window_width": 900, "window_height": 500, "dpi": 96 },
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
    assert!(
        result.status == "pass" && failed.is_empty(),
        "scenario '{}' failed:\n{}",
        result.name,
        failed.join("\n")
    );
}

/// The steps that put the window at the text size `scale` and ask for the layout of each of `selectors`, in order: step
/// `FIRST + i` answers for `selectors[i]`.
fn at_text_scale(scale: f64, selectors: &[&str]) -> serde_json::Value {
    let mut steps = vec![
        serde_json::json!({ "op": "wait_frame" }),
        serde_json::json!({ "op": "set_system_accessibility", "text_scale": scale }),
        serde_json::json!({ "op": "wait_frame" }),
        serde_json::json!({ "op": "wait_frame" }),
    ];
    for selector in selectors {
        steps.push(serde_json::json!({ "op": "get_node_layout", "selector": selector }));
    }
    serde_json::Value::Array(steps)
}

/// The step of the first `get_node_layout` of [`at_text_scale`].
const FIRST: usize = 4;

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

fn bottom(r: [f64; 4]) -> f64 {
    r[1] + r[3]
}

/// A ribbon with one group of two large buttons, drawn as it is built (no room to scale it down).
fn ribbon() -> StyledDom {
    let group = RibbonGroup::new(AzString::from("Clipboard")).with_items(
        vec![
            // two words each: a label of two words is set on two lines in a block of its own (the class the test looks for)
            RibbonItem::LargeButton(RibbonButton::new(AzString::from("content_paste"), AzString::from("Paste text"))),
            RibbonItem::LargeButton(RibbonButton::new(AzString::from("content_copy"), AzString::from("Copy text"))),
        ]
        .into(),
    );
    let tab = RibbonTab::new(AzString::from("HOME")).with_group(group);
    let mut dom = Dom::create_body().with_child(
        Ribbon::new(RibbonTabVec::from_vec(vec![tab]))
            .with_theme(UiTheme::Flora)
            .with_tab_style(TabStyle::Pills)
            .with_available_width(2000.0)
            .dom_desktop(),
    );
    let (css, _) = azul_css::parser2::new_from_str("* { margin: 0; padding: 0; }");
    StyledDom::create(&mut dom, css)
}

/// At the default size, a larger one and the largest the text can take: the labels of the buttons stand inside the item area,
/// the caption row stands under the item area (so under the labels), and the band holds the group whole - and at the default
/// size the numbers are the ones the fixed boxes had (68, 18 and the band's 106).
#[test]
fn the_caption_of_a_ribbon_group_stays_under_the_labels_of_its_buttons_at_every_text_size() {
    let selectors = [
        ".__azul-native-ribbon-group-items",
        ".__azul-native-ribbon-large-label",
        ".__azul-native-ribbon-group-footer",
        ".__azul-native-ribbon-group-label",
        ".__azul-native-ribbon-content",
    ];
    for scale in [1.0, 1.3, 2.0] {
        let result = run("ribbon_at_text_scale", ribbon(), at_text_scale(scale, &selectors));
        assert_passes(&result);
        let [items, label, footer, caption, band] = [0, 1, 2, 3, 4].map(|i| rect(&result, FIRST + i));
        let tag = format!("text size {scale}");
        assert!(bottom(label) <= bottom(items) + 0.5, "{tag}: the label of a button stands inside the item area: {label:?} in {items:?}");
        assert!(footer[1] >= bottom(items) - 0.5, "{tag}: the caption row starts under the item area: {footer:?} under {items:?}");
        assert!(caption[1] >= bottom(label) - 0.5, "{tag}: the caption is under the labels: {caption:?} under {label:?}");
        assert!(bottom(footer) <= bottom(band) + 0.5, "{tag}: the band holds the group whole: {footer:?} in {band:?}");
        if (scale - 1.0).abs() < f64::EPSILON {
            assert!((items[3] - 68.0).abs() < 0.5, "{tag}: the item area is 68 px tall: {items:?}");
            assert!((footer[3] - 18.0).abs() < 0.5, "{tag}: the caption row is 18 px tall: {footer:?}");
            assert!((band[3] - 106.0).abs() < 0.5, "{tag}: the band is 106 px tall: {band:?}");
        }
    }
}

/// A row of three touch pills (the touch strip's own, 32 px pills in a 48 px row).
fn touch_pills() -> StyledDom {
    let labels = StringVec::from_vec(["Home", "Insert", "View"].iter().map(|s| AzString::from(*s)).collect());
    let mut dom = Dom::create_body().with_child(
        TabHeader::create(labels)
            .with_active_tab(0)
            .with_style(TabStyle::TouchPills)
            .with_theme(UiTheme::Flora)
            .dom(),
    );
    let (css, _) = azul_css::parser2::new_from_str("* { margin: 0; padding: 0; }");
    StyledDom::create(&mut dom, css)
}

/// The pill is 32 px tall and its row 48 at the default size; a larger text size makes the pill as tall as its text needs, up to
/// the cap of the chrome (a size beyond 1.3 gives the same pill as 1.3), and the row is never shorter than the pill.
#[test]
fn a_tab_pill_grows_with_its_text_up_to_the_chromes_cap_and_its_row_with_it() {
    let selectors = [".__azul-native-tabs-touch-pill", ".__azul-native-tabs-touch-strip"];
    let at = |scale: f64| {
        let result = run("touch_pills_at_text_scale", touch_pills(), at_text_scale(scale, &selectors));
        assert_passes(&result);
        [rect(&result, FIRST), rect(&result, FIRST + 1)]
    };
    let [pill_1, strip_1] = at(1.0);
    assert!((pill_1[3] - 32.0).abs() < 0.5, "the pill is 32 px tall at the default size: {pill_1:?}");
    assert!((strip_1[3] - 48.0).abs() < 0.5, "and its row 48: {strip_1:?}");
    let [pill_13, strip_13] = at(1.3);
    assert!(pill_13[3] > pill_1[3] + 4.0, "a larger text size makes a taller pill: {pill_13:?} against {pill_1:?}");
    assert!(strip_13[3] >= pill_13[3] - 0.5, "the row holds the pill: {strip_13:?} against {pill_13:?}");
    let [pill_2, strip_2] = at(2.0);
    assert!((pill_2[3] - pill_13[3]).abs() < 0.5, "beyond the cap the pill is the same: {pill_2:?} against {pill_13:?}");
    assert!(strip_2[3] >= pill_2[3] - 0.5, "the row holds the pill: {strip_2:?} against {pill_2:?}");
}

/// A row of three icon pills, the touch strip's own (a phone's tabs: one icon each).
fn icon_pills() -> StyledDom {
    let names = StringVec::from_vec(["Home", "Insert", "View"].iter().map(|s| AzString::from(*s)).collect());
    let icons = StringVec::from_vec(["home", "add", "visibility"].iter().map(|s| AzString::from(*s)).collect());
    let mut dom = Dom::create_body().with_child(
        TabHeader::create(names)
            .with_icons(icons)
            .with_labels(TabLabels::Icons)
            .with_active_tab(0)
            .with_style(TabStyle::TouchPills)
            .with_theme(UiTheme::Flora)
            .dom(),
    );
    let (css, _) = azul_css::parser2::new_from_str("* { margin: 0; padding: 0; }");
    StyledDom::create(&mut dom, css)
}

/// The same three tabs as a ribbon's phone row (AzMail's: touch pills with an icon each).
fn ribbon_icon_pills() -> StyledDom {
    let tabs: Vec<RibbonTab> = [("Home", "home"), ("Insert", "add"), ("View", "visibility")]
        .iter()
        .map(|(name, icon)| RibbonTab::new(AzString::from(*name)).with_icon(AzString::from(*icon)))
        .collect();
    let mut dom = Dom::create_body().with_child(
        Ribbon::new(RibbonTabVec::from_vec(tabs))
            .with_labels(TabLabels::Icons)
            .with_theme(UiTheme::Flora)
            .with_tab_style(TabStyle::TouchPills)
            .dom_desktop(),
    );
    let (css, _) = azul_css::parser2::new_from_str("* { margin: 0; padding: 0; }");
    StyledDom::create(&mut dom, css)
}

/// The icon of an icon pill stays inside the pill at every text size: the glyph grows with the text up to the chrome's cap of
/// 1.3, and the pill is a box of its own size (AzMail's pills at a text size of 2.0 had their icons cropped at the top of the
/// window: the glyphs took the whole scale, and the ribbon's row did not carry the cap).
#[test]
fn the_icon_of_an_icon_pill_stays_inside_its_pill_at_every_text_size() {
    let selectors = [".__azul-native-tabs-icon-pill", ".__azul-native-tabs-icon-pill-glyph"];
    for (name, dom) in [("tab header", icon_pills as fn() -> StyledDom), ("ribbon", ribbon_icon_pills)] {
        for scale in [1.0, 1.3, 2.0] {
            let result = run("icon_pills_at_text_scale", dom(), at_text_scale(scale, &selectors));
            assert_passes(&result);
            let [pill, glyph] = [rect(&result, FIRST), rect(&result, FIRST + 1)];
            let tag = format!("{name}, text size {scale}");
            assert!(glyph[2] > 0.0 && glyph[3] > 0.0, "{tag}: the icon has a box: {glyph:?}");
            assert!(glyph[1] >= pill[1] - 0.5, "{tag}: the icon starts inside the pill: {glyph:?} in {pill:?}");
            assert!(bottom(glyph) <= bottom(pill) + 0.5, "{tag}: the icon ends inside the pill: {glyph:?} in {pill:?}");
            assert!(glyph[0] >= pill[0] - 0.5, "{tag}: the icon starts inside the pill (x): {glyph:?} in {pill:?}");
            assert!(glyph[0] + glyph[2] <= pill[0] + pill[2] + 0.5, "{tag}: the icon ends inside the pill (x): {glyph:?} in {pill:?}");
        }
    }
}

