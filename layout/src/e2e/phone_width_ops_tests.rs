//! Widgets in the column of a card on a phone: no node of a widget crosses the right edge of the column it stands in.
//!
//! The Android audit of the AzWidgets page (Pixel 6, 411 dp, 2026-12-02) found a pagination of ten pages 460 dp wide in a column of
//! 327 dp, and five dialogs 400 dp wide in columns of 156 dp: the bar did not wrap, the dialog body's `min-width: 360px` did not give
//! way. The cards' two-column rows that stand in the same audit are the example's own CSS (`examples/azul-widgets`). The settings
//! dialog's panes (categories and sections) stand over each other in such a window: beside each other the sections kept 70 dp.

use azul_core::{dom::Dom, styled_dom::StyledDom};
use azul_css::{AzString, StringVec};

use super::{runner::run_e2e_test_with_dom, E2eTest, E2eTestResult};
use crate::widgets::{
    pagination::Pagination,
    segmented::Segmented,
    shells::{
        settings_dialog::{settings_dialog_fixtures, SETTING_RESTART_CLASS, SETTING_ROW_CLASS},
        settings_layout::{CATEGORIES_CLASS, SECTIONS_CLASS},
    },
    standard_dialogs::{FindReplaceDialog, MessageBox, MessageBoxKind},
    themes::UiTheme,
};

/// Where the column of a card stands on the page of a phone: 24 dp of page and 18 dp of card from the window's left edge.
const COLUMN_LEFT: f32 = 42.0;
/// The width of that column in a 411 dp window.
const PHONE_COLUMN: f32 = 327.0;

/// A window `window` dp wide with `widget` in a column `column` dp wide at `COLUMN_LEFT`.
fn page(window: f32, column: f32, widget: Dom) -> StyledDom {
    let column = Dom::create_div()
        .with_class(AzString::from("column"))
        .with_css(&format!("margin-left: {COLUMN_LEFT}px; width: {column}px; display: flex; flex-direction: column;"))
        .with_child(widget);
    let mut dom = Dom::create_body().with_child(column);
    let (css, _) = azul_css::parser2::new_from_str(&format!(
        "* {{ margin: 0; padding: 0; }} body {{ width: {window}px; height: 914px; }}"
    ));
    StyledDom::create(&mut dom, css)
}

/// One node with a box: its id, its classes and its rect in the page.
struct Node {
    id: u64,
    classes: Vec<String>,
    left: f64,
    top: f64,
    right: f64,
    width: f64,
    height: f64,
}

impl Node {
    fn has(&self, class: &str) -> bool {
        self.classes.iter().any(|c| c == class)
    }
}

/// The first `key` in `value`, at any depth.
fn find<'a>(value: &'a serde_json::Value, key: &str) -> Option<&'a serde_json::Value> {
    match value {
        serde_json::Value::Object(map) => map.get(key).or_else(|| map.values().find_map(|v| find(v, key))),
        serde_json::Value::Array(items) => items.iter().find_map(|v| find(v, key)),
        _ => None,
    }
}

/// Lay `widget` out in a `window` dp window and read the rect of every node.
fn lay_out(name: &str, window: u16, column: f32, widget: Dom) -> (E2eTestResult, Vec<Node>) {
    let test: E2eTest = serde_json::from_value(serde_json::json!({
        "name": name,
        "config": { "continue_on_failure": true },
        "setup": { "window_width": window, "window_height": 914, "dpi": 96 },
        "steps": [ { "op": "wait_frame" }, { "op": "get_all_nodes_layout" } ],
    }))
    .expect("the scenario literal is a valid E2eTest");
    let result = run_e2e_test_with_dom(&test, Some(page(f32::from(window), column, widget)));
    let response = result.steps.get(1).and_then(|s| s.response.as_ref()).expect("the all-nodes step has a response");
    let nodes = find(response, "nodes").and_then(serde_json::Value::as_array).expect("the response lists the nodes");
    let nodes: Vec<Node> = nodes
        .iter()
        .filter_map(|n| {
            let rect = n.get("rect").filter(|r| !r.is_null())?;
            let number = |key: &str| rect.get(key).and_then(serde_json::Value::as_f64);
            let classes: Vec<String> = n
                .get("classes")
                .and_then(serde_json::Value::as_array)
                .map(|list| list.iter().filter_map(|c| c.as_str().map(str::to_owned)).collect())
                .unwrap_or_default();
            let id = n.get("node_id").and_then(serde_json::Value::as_u64)?;
            Some(Node {
                id,
                classes,
                left: number("x")?,
                top: number("y")?,
                right: number("x")? + number("width")?,
                width: number("width")?,
                height: number("height")?,
            })
        })
        .collect();
    (result, nodes)
}

fn assert_ran(result: &E2eTestResult) {
    assert!(result.status == "pass" && result.steps_failed == 0, "scenario '{}' did not run: {:?}", result.name, result.steps.iter().map(|s| s.error.clone()).collect::<Vec<_>>());
}

/// The right edge of the farthest node IN the column: the body and the root above it span the window.
fn farthest(nodes: &[Node]) -> f64 {
    let column = nodes.iter().find(|n| n.has("column")).expect("the column is laid out").id;
    nodes.iter().filter(|n| n.id > column).map(|n| n.right).fold(0.0, f64::max)
}

/// The node `farthest` measures, for a message that says which one it is.
fn farthest_node(nodes: &[Node]) -> String {
    let column = nodes.iter().find(|n| n.has("column")).expect("the column is laid out").id;
    nodes
        .iter()
        .filter(|n| n.id > column)
        .max_by(|a, b| a.right.total_cmp(&b.right))
        .map_or_else(String::new, |n| format!("node {} {:?}: x {}..{}, {} x {}", n.id, n.classes, n.left, n.right, n.width, n.height))
}

#[test]
fn a_pagination_of_ten_pages_wraps_in_the_column_of_a_phone() {
    let edge = f64::from(COLUMN_LEFT + PHONE_COLUMN);
    for theme in [UiTheme::Flat, UiTheme::Flora] {
        let (result, narrow) = lay_out("pagination_phone", 411, PHONE_COLUMN, Pagination::create(1, 10).with_theme(theme).dom());
        assert_ran(&result);
        let bar = narrow.iter().find(|n| n.has("__azul-native-pagination")).expect("the bar is laid out");
        let (result, wide) = lay_out("pagination_desktop", 1000, 900.0, Pagination::create(1, 10).with_theme(theme).dom());
        assert_ran(&result);
        let one_line = wide.iter().find(|n| n.has("__azul-native-pagination")).expect("the bar is laid out");
        assert!(one_line.width > f64::from(PHONE_COLUMN) + 20.0, "{theme:?}: premise: on one line the bar is wider than the phone's column: {}", one_line.width);
        assert!(bar.width <= f64::from(PHONE_COLUMN) + 0.5, "{theme:?}: the bar is no wider than its column: {}", bar.width);
        assert!(farthest(&narrow) <= edge + 0.5, "{theme:?}: no button crosses the column's edge ({edge}): {}", farthest(&narrow));
        assert!(bar.height > one_line.height * 1.5, "{theme:?}: the buttons wrap onto a second line: {} against {}", bar.height, one_line.height);
    }
}

fn message_box(theme: UiTheme) -> Dom {
    MessageBox::create(
        MessageBoxKind::Warning,
        AzString::from("Replace the existing file?"),
        AzString::from("A file named Report.docx already exists in this folder."),
    )
    .with_theme(theme)
    .dom()
}

#[test]
fn a_dialog_takes_the_width_of_its_column_in_a_window_of_a_phone() {
    let edge = f64::from(COLUMN_LEFT + PHONE_COLUMN);
    for theme in [UiTheme::Flat, UiTheme::Flora] {
        let (result, nodes) = lay_out("dialog_phone", 411, PHONE_COLUMN, message_box(theme));
        assert_ran(&result);
        assert!(farthest(&nodes) <= edge + 0.5, "{theme:?}: no node of the dialog crosses its column's edge ({edge}): {}", farthest(&nodes));
    }
}

#[test]
fn a_dialog_keeps_its_minimum_width_in_a_window_wider_than_a_phone() {
    // the minimum is the theme's (360 px and 20 px of padding on each side): only a narrow window drops it
    for theme in [UiTheme::Flat, UiTheme::Flora] {
        let (result, nodes) = lay_out("dialog_tablet", 600, PHONE_COLUMN, message_box(theme));
        assert_ran(&result);
        let body_edge = f64::from(COLUMN_LEFT) + 400.0;
        assert!(farthest(&nodes) >= body_edge - 0.5, "{theme:?}: the body is 400 dp wide at 600 dp: {} against {body_edge}", farthest(&nodes));
    }
}

fn find_replace(theme: UiTheme) -> Dom {
    FindReplaceDialog::create(AzString::from("azul"))
        .with_replace(AzString::from("Azul"))
        .with_status(AzString::from("3 of 12"))
        .with_theme(theme)
        .dom()
}

#[test]
fn the_buttons_of_a_dialog_wrap_instead_of_crossing_the_edge_of_a_phone() {
    // find next, find previous, replace, replace all: more than 327 dp of buttons
    let edge = f64::from(COLUMN_LEFT + PHONE_COLUMN);
    for theme in [UiTheme::Flat, UiTheme::Flora] {
        let (result, nodes) = lay_out("find_replace_phone", 411, PHONE_COLUMN, find_replace(theme));
        assert_ran(&result);
        assert!(farthest(&nodes) <= edge + 0.5, "{theme:?}: no button of the dialog crosses its column's edge ({edge}): {}", farthest(&nodes));
    }
}

fn mode_control(theme: UiTheme) -> Dom {
    Segmented::create(StringVec::from_vec(vec![AzString::from("System"), AzString::from("Light"), AzString::from("Dark")]))
        .with_theme(theme)
        .dom()
}

#[test]
fn a_segmented_bar_wraps_where_its_segments_are_wider_than_the_room() {
    // 140 dp: the room of a toolbar at the largest accessibility text size, in miniature
    for theme in [UiTheme::Flat, UiTheme::Flora] {
        let (result, narrow) = lay_out("segmented_narrow", 411, 140.0, mode_control(theme));
        assert_ran(&result);
        let bar = narrow.iter().find(|n| n.has("__azul-native-segmented")).expect("the bar is laid out");
        let (result, wide) = lay_out("segmented_wide", 1000, 900.0, mode_control(theme));
        assert_ran(&result);
        let one_line = wide.iter().find(|n| n.has("__azul-native-segmented")).expect("the bar is laid out");
        assert!(one_line.width > 150.0, "{theme:?}: premise: the three segments need more than the narrow column: {}", one_line.width);
        assert!(bar.width <= 140.5, "{theme:?}: the bar is no wider than its column: {}", bar.width);
        assert!(farthest(&narrow) <= f64::from(COLUMN_LEFT) + 140.5, "{theme:?}: no segment crosses the column's edge: {}", farthest(&narrow));
        assert!(bar.height > one_line.height * 1.5, "{theme:?}: the segments wrap onto a second line: {} against {}", bar.height, one_line.height);
    }
}

fn settings_dialog(theme: UiTheme) -> Dom {
    settings_dialog_fixtures::dialog().with_theme(theme).dom()
}

#[test]
fn the_settings_dialogs_panes_stand_over_each_other_in_a_window_of_a_phones_width() {
    // beside the categories (200 px) a dialog of 327 dp kept about 70 dp for its sections: a setting's label stood one word to a line
    let edge = f64::from(COLUMN_LEFT + PHONE_COLUMN);
    for theme in [UiTheme::Flat, UiTheme::Flora] {
        let (result, phone) = lay_out("settings_phone", 411, PHONE_COLUMN, settings_dialog(theme));
        assert_ran(&result);
        let rail = phone.iter().find(|n| n.has(CATEGORIES_CLASS)).expect("the categories are laid out");
        let sections = phone.iter().find(|n| n.has(SECTIONS_CLASS)).expect("the sections are laid out");
        assert!(
            sections.top >= rail.top + rail.height - 0.5,
            "{theme:?}: the sections stand under the categories: sections at {}, categories {}..{}",
            sections.top,
            rail.top,
            rail.top + rail.height
        );
        assert!(sections.width >= f64::from(PHONE_COLUMN) * 0.9, "{theme:?}: the sections take the width of the dialog: {}", sections.width);
        assert!(rail.width >= f64::from(PHONE_COLUMN) * 0.9, "{theme:?}: so do the categories: {}", rail.width);
        assert!(
            farthest(&phone) <= edge + 0.5,
            "{theme:?}: nothing of the dialog crosses its column's edge ({edge}): {}, {}",
            farthest(&phone),
            farthest_node(&phone)
        );
    }
}

#[test]
fn the_settings_dialogs_panes_stand_side_by_side_in_a_window_wider_than_a_phone() {
    for theme in [UiTheme::Flat, UiTheme::Flora] {
        let (result, wide) = lay_out("settings_desktop", 900, 700.0, settings_dialog(theme));
        assert_ran(&result);
        let rail = wide.iter().find(|n| n.has(CATEGORIES_CLASS)).expect("the categories are laid out");
        let sections = wide.iter().find(|n| n.has(SECTIONS_CLASS)).expect("the sections are laid out");
        assert!(sections.left >= rail.right - 0.5, "{theme:?}: the sections stand beside the categories: {} against {}", sections.left, rail.right);
        assert!((sections.top - rail.top).abs() < 1.0, "{theme:?}: on one row: {} against {}", sections.top, rail.top);
        assert!(rail.width > 150.0 && rail.width < 260.0, "{theme:?}: the categories keep the theme's 200 px: {}", rail.width);
    }
}

#[test]
fn a_settings_label_is_not_squeezed_by_the_restart_badge_in_a_window_of_a_phone() {
    // the 'Language' row of the fixture needs a restart: its label column is two fifths of the row (about 114 dp on a phone), the label
    // and the badge do not fit on one line there, so the badge stands under the label (before: the label was `L`, under the badge)
    for theme in [UiTheme::Flat, UiTheme::Flora] {
        let (result, phone) = lay_out("settings_badge_phone", 411, PHONE_COLUMN, settings_dialog(theme));
        assert_ran(&result);
        let badge = phone.iter().find(|n| n.has(SETTING_RESTART_CLASS)).expect("the fixture has a setting that needs a restart");
        let row = phone
            .iter()
            .filter(|n| n.has(SETTING_ROW_CLASS) && n.top <= badge.top && badge.top <= n.top + n.height)
            .max_by(|a, b| a.top.total_cmp(&b.top))
            .expect("the badge stands in a setting's row");
        assert!(
            badge.top - row.top > 20.0,
            "{theme:?}: the badge wraps under the label (row at {}, badge at {})",
            row.top,
            badge.top
        );
    }
}
