//! Headless text-selection drag parity with the platform shells.

use azul_core::{
    dom::Dom,
    geom::LogicalPosition,
    styled_dom::StyledDom,
    task::DRAG_AUTOSCROLL_TIMER_ID,
    window::CursorPosition,
};

use super::{run_e2e_test_keeping_runner, CallbackChange, E2eTest, Runner};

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
    if result.status != "pass" {
        eprintln!(
            "selection state: anchor={:?}, runner_left={}, window_left={}, prev_left={}, multi_cursor={:?}, cross_block={:?}, timers={:?}",
            runner.layout_window.text_selection_drag_anchor,
            runner.window_state.mouse_state.left_down,
            runner.layout_window.current_window_state.mouse_state.left_down,
            runner.layout_window.prev_left_down,
            runner.layout_window.text_edit_manager.multi_cursor,
            runner.layout_window.text_edit_manager.get_cross_block_selection(),
            runner.layout_window.timers.keys().collect::<Vec<_>>(),
        );
    }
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
