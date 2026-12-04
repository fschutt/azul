//! A `VirtualView` that is hidden is not gone: a list in a tab that is not shown keeps its scroll offset and its
//! mounted nodes, and the tab shows it as it was. The window drops what the hidden view keeps only to draw
//! (its GPU values, its scrollbar fades, its textures), so no manager holds state for a DOM nobody lays out.
//!
//! Driven through the real dispatcher on a headless window: the view hides with `display: none` as a tab does, and
//! its page counts the `AfterMount` callbacks of its nodes.

use core::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

use azul_core::{
    callbacks::{Update, VirtualViewCallback, VirtualViewCallbackInfo, VirtualViewReturn},
    dom::{Dom, OptionDom},
    events::{ComponentEventFilter, EventFilter},
    geom::{LogicalPosition, LogicalRect, LogicalSize},
    refany::RefAny,
    styled_dom::StyledDom,
};

use super::{runner::run_e2e_test_with_dom, E2eTest, E2eTestResult};
use crate::callbacks::CallbackInfo;

/// What the page of the view and its nodes count together: how often a node of the view mounted.
struct Mounts(Arc<AtomicUsize>);

extern "C" fn counted_mount(mut data: RefAny, _info: CallbackInfo) -> Update {
    if let Some(mounts) = data.downcast_ref::<Mounts>() {
        mounts.0.fetch_add(1, Ordering::SeqCst);
    }
    Update::DoNothing
}

/// A page of 800 px under a view of 200 px: its first row hears its mount.
extern "C" fn tall_page(mut data: RefAny, _info: VirtualViewCallbackInfo) -> VirtualViewReturn {
    let counter = data
        .downcast_ref::<Mounts>()
        .map(|mounts| Arc::clone(&mounts.0))
        .expect("the view's data");
    let first = Dom::create_div()
        .with_css("width: 300px; height: 40px; background: #336699;")
        .with_callback(
            EventFilter::Component(ComponentEventFilter::AfterMount),
            RefAny::new(Mounts(counter)),
            counted_mount as usize,
        );
    let mut page = Dom::create_body().with_css("margin: 0; padding: 0; width: 300px;").with_child(first);
    for _ in 1..20 {
        page = page.with_child(Dom::create_div().with_css("width: 300px; height: 40px; background: #99ccff;"));
    }
    let window = LogicalRect::new(LogicalPosition::zero(), LogicalSize::new(300.0, 800.0));
    VirtualViewReturn {
        dom: OptionDom::Some(page),
        materialized: window,
        virtual_rect: window,
    }
}

fn window_dom(mounts: &Arc<AtomicUsize>) -> StyledDom {
    let mut dom = Dom::create_body().with_child(
        Dom::create_virtual_view(
            RefAny::new(Mounts(Arc::clone(mounts))),
            VirtualViewCallback::create(tall_page),
        )
        .with_id("list".into())
        .with_css("width: 300px; height: 200px; overflow: auto;"),
    );
    let (css, _) = azul_css::parser2::new_from_str(
        "* { margin: 0; padding: 0; } body { width: 400px; height: 300px; }",
    );
    StyledDom::create(&mut dom, css)
}

fn failures(result: &E2eTestResult) -> String {
    result
        .steps
        .iter()
        .filter(|s| s.status != "pass")
        .map(|s| format!("  step {} `{}`: {}", s.step_index, s.op, s.error.clone().unwrap_or_default()))
        .collect::<Vec<_>>()
        .join("\n")
}

/// Scrolls the list, hides it for several frames, shows it again.
fn hide_and_show_a_scrolled_list() -> (E2eTestResult, usize) {
    let mounts = Arc::new(AtomicUsize::new(0));
    let test: E2eTest = serde_json::from_value(serde_json::json!({
        "name": "hidden_view",
        "config": { "continue_on_failure": true },
        "setup": { "window_width": 400, "window_height": 300, "dpi": 96 },
        "steps": [
            { "op": "wait_frame" },
            { "op": "wait", "ms": 100 },
            { "op": "scroll_node_by", "selector": "#list", "delta_x": 0, "delta_y": 120 },
            { "op": "wait_frame" },
            { "op": "wait_settled", "timeout_ms": 3000 },
            { "op": "assert_scroll", "selector": "#list", "y": 120, "tolerance": 1 },
            { "op": "set_node_css_override", "selector": "#list", "property": "display", "value": "none" },
            { "op": "wait_frame" },
            { "op": "wait_frame" },
            { "op": "wait_frame" },
            { "op": "wait", "ms": 100 },
            { "op": "assert_manager_invariants", "managers": ["gpu_state", "virtual_view"] },
            { "op": "set_node_css_override", "selector": "#list", "property": "display", "value": "block" },
            { "op": "wait_frame" },
            { "op": "wait", "ms": 100 },
            { "op": "wait_settled", "timeout_ms": 3000 },
            { "op": "assert_scroll", "selector": "#list", "y": 120, "tolerance": 1 },
            { "op": "assert_manager_invariants", "managers": ["gpu_state", "virtual_view"] },
        ],
    }))
    .expect("the scenario literal is a valid E2eTest");
    let result = run_e2e_test_with_dom(&test, Some(window_dom(&mounts)));
    (result, mounts.load(Ordering::SeqCst))
}

#[test]
fn a_list_hidden_and_shown_again_keeps_its_scroll_offset() {
    let (result, _) = hide_and_show_a_scrolled_list();
    assert!(
        result.status == "pass" && result.steps_failed == 0,
        "the list was not where it was left:\n{}",
        failures(&result)
    );
}

#[test]
fn a_list_hidden_and_shown_again_mounts_its_nodes_once() {
    let (_, mounts) = hide_and_show_a_scrolled_list();
    assert_eq!(mounts, 1, "the node mounted again when its list was shown");
}

/// A page with one virtual-view list in `#list` inside `#frame`, then `steps` after the first frame.
fn built_in_list_then(steps: &[serde_json::Value]) -> E2eTestResult {
    let mut all = vec![
        serde_json::json!({
            "op": "mount",
            "collapse_whitespace": true,
            "html": ["<div id=\"frame\"><div id=\"list\"></div></div>"],
            "css": [
                "#frame { width: 400px; height: 300px; background: white; }",
                "#list { display: block; width: 300px; height: 200px; overflow: auto; background: lightgray; }",
            ],
            "virtual_views": [{
                "selector": "#list",
                "rows": 500,
                "row_height": 24,
                "row_html": ["<div class=\"label\">Row {n}</div>"],
                "row_css": [".label { font-size: 14px; font-family: \"Azul Mock Mono\"; }"],
            }],
        }),
        serde_json::json!({ "op": "wait_frame" }),
        serde_json::json!({ "op": "wait", "ms": 100 }),
        serde_json::json!({ "op": "assert_manager_invariants", "managers": ["gpu_state"] }),
    ];
    all.extend(steps.iter().cloned());
    all.push(serde_json::json!({ "op": "wait_frame" }));
    all.push(serde_json::json!({ "op": "wait", "ms": 100 }));
    all.push(serde_json::json!({ "op": "assert_manager_invariants", "managers": ["gpu_state"], "min_checked": 1 }));
    let test: E2eTest = serde_json::from_value(serde_json::json!({
        "name": "hidden_built_in_list",
        "config": { "continue_on_failure": true },
        "setup": { "window_width": 400, "window_height": 300, "dpi": 96 },
        "steps": all,
    }))
    .expect("the scenario literal is a valid E2eTest");
    super::run_e2e_test(&test)
}

#[test]
fn hiding_the_host_of_a_virtual_view_lets_go_of_the_gpu_state_of_its_child_dom() {
    let result = built_in_list_then(&[serde_json::json!({
        "op": "set_node_css_override", "selector": "#list", "property": "display", "value": "none",
    })]);
    assert!(
        result.status == "pass" && result.steps_failed == 0,
        "the hidden view's child DOM left its GPU cache behind:\n{}",
        failures(&result)
    );
}

#[test]
fn deleting_the_host_of_a_virtual_view_lets_go_of_the_gpu_state_of_its_child_dom() {
    let result = built_in_list_then(&[serde_json::json!({ "op": "delete_node", "selector": "#list" })]);
    assert!(
        result.status == "pass" && result.steps_failed == 0,
        "the deleted view's child DOM left its GPU cache behind:\n{}",
        failures(&result)
    );
}
