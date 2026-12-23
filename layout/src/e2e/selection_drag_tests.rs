//! Headless text-selection drag parity with the platform shells.

use azul_core::{
    dom::{Dom, DomId, DomNodeId, NodeId},
    geom::LogicalPosition,
    styled_dom::{NodeHierarchyItemId, StyledDom},
    task::DRAG_AUTOSCROLL_TIMER_ID,
    window::CursorPosition,
};

use super::{run_e2e_test_keeping_runner, CallbackChange, E2eTest, Runner};
use crate::drag_autoscroll::{autoscroll_anchor, extend_selection_on_tick};

fn mouse(runner: &mut Runner, x: f32, y: f32, left_down: bool) {
    let mut state = runner.window_state.clone();
    state.mouse_state.cursor_position = CursorPosition::InWindow(LogicalPosition::new(x, y));
    state.mouse_state.left_down = left_down;
    let _ = runner.apply_user_change(&CallbackChange::ModifyWindowState { state });
}

#[test]
fn the_runner_latches_the_text_press_point_and_clears_it_on_release() {
    let mut dom = Dom::create_body().with_child(
        Dom::create_p_with_text("Selectable text in a paragraph").with_css(
            "position: absolute; left: 0px; top: 0px; width: 300px; height: 40px; \
             font-family: 'Azul Mock Mono'; font-size: 16px; user-select: text;",
        ),
    );
    let (css, _) = azul_css::parser2::new_from_str("html, body { margin: 0; padding: 0; }");
    let mut runner = Runner::new(400.0, 300.0, 96, false);
    runner.layout(StyledDom::create(&mut dom, css), true);

    mouse(&mut runner, 30.0, 30.0, false);
    mouse(&mut runner, 30.0, 30.0, true);
    assert_eq!(
        runner.layout_window.text_selection_drag_anchor,
        Some(LogicalPosition::new(30.0, 30.0))
    );
    assert!(runner.layout_window.prev_left_down);

    mouse(&mut runner, 120.0, 30.0, true);
    assert_eq!(
        runner.layout_window.text_selection_drag_anchor,
        Some(LogicalPosition::new(30.0, 30.0)),
        "a move does not replace the press anchor"
    );
    assert!(
        runner.layout_window.timers.contains_key(&DRAG_AUTOSCROLL_TIMER_ID),
        "a live selection drag arms autoscroll"
    );

    mouse(&mut runner, 120.0, 30.0, false);
    assert_eq!(runner.layout_window.text_selection_drag_anchor, None);
    assert!(!runner.layout_window.prev_left_down);
    assert!(!runner.layout_window.timers.contains_key(&DRAG_AUTOSCROLL_TIMER_ID));
}

/// The timer of the autoscroll runs for every drag. While AzWriter's column border was dragged, its ticks drew the
/// caret of the document out to the pointer, and the text from the title to the table was selected.
#[test]
fn a_drag_that_selects_no_text_leaves_the_caret_where_it_is() {
    let mut dom = Dom::create_body().with_child(
        Dom::create_p_with_text("Selectable text in a paragraph").with_css(
            "position: absolute; left: 0px; top: 0px; width: 300px; height: 40px; \
             font-family: 'Azul Mock Mono'; font-size: 16px; user-select: text;",
        ),
    );
    let (css, _) = azul_css::parser2::new_from_str("html, body { margin: 0; padding: 0; }");
    let mut runner = Runner::new(400.0, 300.0, 96, false);
    runner.layout(StyledDom::create(&mut dom, css), true);
    // a click places the caret
    mouse(&mut runner, 10.0, 10.0, false);
    mouse(&mut runner, 10.0, 10.0, true);
    mouse(&mut runner, 10.0, 10.0, false);

    let pointer = CursorPosition::InWindow(LogicalPosition::new(150.0, 10.0));
    let tick = |runner: &mut Runner| extend_selection_on_tick(&mut runner.layout_window, &pointer, true);
    assert!(!tick(&mut runner), "the press of this drag selects no text: a slider, the border of a column");
    runner.layout_window.text_selection_drag_anchor = Some(LogicalPosition::new(10.0, 10.0));
    assert!(tick(&mut runner), "the drag of a selection goes on");
}

#[test]
fn the_selection_drag_autoscroll_scenario_runs_and_releases_its_timer() {
    let test: E2eTest = serde_json::from_str(include_str!(
        "../../../e2e/18692-compose-3-change-dpi-past-edge-autoscrolls-manager-key-points-dead.json"
    ))
    .expect("the selection-autoscroll fixture is valid");
    let (result, runner) = run_e2e_test_keeping_runner(&test, None);
    let failures: Vec<String> = result
        .steps
        .iter()
        .filter(|s| s.status != "pass")
        .map(|s| format!("step {} {}: {}", s.step_index, s.op, s.error.clone().unwrap_or_default()))
        .collect();
    assert!(
        result.status == "pass" && result.steps_failed == 0,
        "selection autoscroll failed:\n{}",
        failures.join("\n")
    );
    assert_eq!(runner.layout_window.text_selection_drag_anchor, None);
    assert!(!runner.layout_window.timers.contains_key(&DRAG_AUTOSCROLL_TIMER_ID));

    // Pre-release X8 proves that the selection's own scroller moved; the timer
    // and anchor checks above prove that release completed the lifecycle.
}

/// A page of static paragraphs in a scroller of 300 x 100 px.
fn static_text_runner() -> Runner {
    let mut scroller = Dom::create_div().with_css(
        "position: absolute; left: 0px; top: 0px; width: 300px; height: 100px; overflow: auto;",
    );
    for text in ["First paragraph", "Second paragraph", "Third paragraph", "Fourth paragraph"] {
        scroller = scroller.with_child(Dom::create_p_with_text(text).with_css(
            "margin: 0; height: 60px; font-family: 'Azul Mock Mono'; font-size: 16px; \
             user-select: text;",
        ));
    }
    let mut dom = Dom::create_body().with_child(scroller);
    let (css, _) = azul_css::parser2::new_from_str("html, body { margin: 0; padding: 0; }");
    let mut runner = Runner::new(400.0, 300.0, 96, false);
    runner.layout(StyledDom::create(&mut dom, css), true);
    runner
}

#[test]
fn a_selection_drag_over_static_text_scrolls_its_own_box_with_no_focus_and_no_hovered_node() {
    let mut runner = static_text_runner();
    mouse(&mut runner, 20.0, 20.0, false);
    mouse(&mut runner, 20.0, 20.0, true);
    mouse(&mut runner, 60.0, 60.0, true);
    let lw = &runner.layout_window;
    let session = lw
        .text_edit_manager
        .get_editing_block()
        .map(|block| block.container_dom_node())
        .expect("premise: the press on the text opened a session");
    assert!(lw.focus_manager.get_focused_node().is_none(), "premise: static text takes no focus");

    // The pointer is past the edge of the window: no focus and no hovered node.
    assert_eq!(autoscroll_anchor(lw, None, None), Some(session));
    // A field's focus and the hover of a node drag still serve as the anchor, in that order.
    let other = DomNodeId { dom: DomId::ROOT_ID, node: NodeHierarchyItemId::from_crate_internal(Some(NodeId::new(0))) };
    assert_eq!(autoscroll_anchor(lw, Some(other), None), Some(other));

    mouse(&mut runner, 60.0, 60.0, false);
    assert_eq!(
        autoscroll_anchor(&runner.layout_window, None, None),
        None,
        "with the button up no drag is in flight and the session gives no anchor"
    );
}
