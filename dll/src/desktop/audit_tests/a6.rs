//! A6, input and hit-testing.

/// A6-08: a window event's callbacks are found through the styled DOM's list of window
/// listeners, not by a walk over every node of every DOM.
mod window_listeners {
    use azul_core::{
        callbacks::CoreCallback,
        dom::{Dom, EventFilter, HoverEventFilter, NodeId, WindowEventFilter},
        refany::{OptionRefAny, RefAny},
        styled_dom::StyledDom,
    };

    use crate::desktop::shell2::common::event::nodes_listening_to_window_events;

    fn callback() -> CoreCallback {
        CoreCallback {
            cb: 0usize,
            ctx: OptionRefAny::None,
        }
    }

    /// `body` with `n` children. Child `i` (node `i + 1`) has a hover handler when `i % 3 == 0`
    /// (a map's labels), and a window handler when `i` is in `window`.
    fn dom_of(n: usize, window: &[usize]) -> Dom {
        let children: Vec<Dom> = (0..n)
            .map(|i| {
                let mut child = Dom::create_div();
                if i % 3 == 0 {
                    child = child.with_callback(
                        EventFilter::Hover(HoverEventFilter::MouseEnter),
                        RefAny::new(i),
                        callback(),
                    );
                }
                if window.contains(&i) {
                    child = child.with_callback(
                        EventFilter::Window(WindowEventFilter::MouseMove),
                        RefAny::new(i),
                        callback(),
                    );
                }
                child
            })
            .collect();
        Dom::create_body().with_children(children.into())
    }

    /// What the walk over every node finds: the nodes with a window handler, in node order.
    fn walked(styled_dom: &StyledDom) -> Vec<NodeId> {
        let nodes = styled_dom.node_data.as_container();
        (0..nodes.len())
            .map(NodeId::new)
            .filter(|id| {
                nodes.get(*id).is_some_and(|node| {
                    node.get_callbacks()
                        .as_ref()
                        .iter()
                        .any(|cb| matches!(cb.event, EventFilter::Window(_)))
                })
            })
            .collect()
    }

    /// Verifies `nodes_listening_to_window_events` inspects only registered window listeners
    /// (constant count regardless of total DOM size, matching a full tree walk).
    #[test]
    fn a_window_event_looks_at_the_window_listeners_only() {
        let mut visited = Vec::new();
        for n in [300_usize, 1200] {
            let styled = StyledDom::create_from_dom(dom_of(n, &[7, 250]));
            assert_eq!(styled.node_data.as_container().len(), n + 1, "harness");
            let listeners = nodes_listening_to_window_events(&styled);
            assert_eq!(listeners, walked(&styled), "n = {n}");
            assert_eq!(listeners, vec![NodeId::new(8), NodeId::new(251)], "n = {n}");
            visited.push(listeners.len());
        }
        assert_eq!(visited, vec![2, 2], "two listeners at n and at 4 n");
    }

    /// A DOM appended to another keeps its listeners in the list, renumbered: the list follows
    /// the nodes through `append_child`.
    #[test]
    fn appended_doms_keep_their_window_listeners() {
        let mut styled = StyledDom::create_from_dom(dom_of(10, &[2]));
        styled.append_child(StyledDom::create_from_dom(dom_of(5, &[0, 4])));
        let listeners = nodes_listening_to_window_events(&styled);
        assert_eq!(listeners, walked(&styled));
        assert_eq!(listeners.len(), 3);
    }

    /// Verifies `diff::carry_fresh_values` preserves window listeners on matching DOMs and
    /// `NodeField::Callbacks` rejects DOMs whose window listeners changed.
    #[test]
    fn a_kept_dom_has_the_listeners_it_had() {
        use azul_core::layout_inputs::NodeField;

        let mut kept = StyledDom::create_from_dom(dom_of(20, &[3, 11]));
        let fresh = StyledDom::create_from_dom(dom_of(20, &[3, 11]));
        azul_core::diff::carry_fresh_values(
            kept.node_data.as_mut(),
            fresh.node_data.as_ref(),
        );
        assert_eq!(nodes_listening_to_window_events(&kept), walked(&kept));

        let other = StyledDom::create_from_dom(dom_of(20, &[3, 12]));
        let (old, new) = (kept.node_data.as_container(), other.node_data.as_container());
        let alike = (0..old.len()).map(NodeId::new).all(|id| {
            NodeField::Callbacks.reads_alike(&old[id], &new[id])
        });
        assert!(
            !alike,
            "a node that starts to listen to the window is a change of the DOM, not a carry"
        );
    }
}

/// A6-15: pointer device coordinates divide by `present_geometry::frame_dpi_factor` (`dpi / 96`)
/// rather than the truncated three-decimal `WindowSize::get_hidpi_factor()`.
mod pointer_positions {
    use azul_layout::window::present_geometry::frame_dpi_factor as pointer_scale;

    const WINDOWS_RS: &str = include_str!("../shell2/windows/mod.rs");

    /// At 128 DPI (4/3 scale), device `(3000, 1500)` maps to logical `(2250, 1125)`, matching the
    /// rendered pixel; a truncated `1.333` factor shifts 6,292 of 40,970 pixels (up to 2.98 px).
    #[test]
    fn a_pointer_is_at_the_logical_position_its_pixel_is_drawn_at() {
        let scale = pointer_scale(128);
        assert_eq!(3000.0_f32 / scale, 2250.0);
        assert_eq!(1500.0_f32 / scale, 1125.0);
        // What it was: the same division by the three-decimal factor.
        assert!((3000.0_f32 / 1.333 - 2250.5627).abs() < 0.001);

        // Every pixel column of a 4096 px window, at 100 .. 300 % and at the custom scales a
        // three-decimal factor cannot hold (DPI 106, 110, 128): the position the pointer is
        // given is drawn on the pixel the pointer is on.
        for dpi in [96_u32, 106, 110, 120, 128, 144, 168, 192, 216, 288] {
            let scale = pointer_scale(dpi);
            for px in 0..=4096_u16 {
                let px = f32::from(px);
                let logical = px / scale;
                let drawn = logical * scale;
                assert!(
                    (drawn - px).abs() < 0.001,
                    "dpi {dpi}: pixel {px} is logical {logical}, which is drawn at {drawn}"
                );
            }
        }

        assert_eq!(pointer_scale(144), 1.5);
        assert_eq!(pointer_scale(0), 1.0, "a window that was never told its DPI");
    }

    /// No Win32 handler divides a pointer position by the three-decimal factor (the mouse
    /// messages, the wheel, `WM_POINTER`, `WM_GESTURE`, the OLE drag-over).
    /// Mutation: `get_hidpi_factor()` back in one of them fails this.
    #[test]
    fn no_win32_pointer_position_is_divided_by_the_three_decimal_factor() {
        for cut in [
            "/ hidpi_factor.inner.get()",
            "/ hf.inner.get()",
            "/ hidpi.inner.get()",
        ] {
            assert!(
                !WINDOWS_RS.contains(cut),
                "windows/mod.rs divides a position by the cut factor: `{cut}`"
            );
        }
        assert!(WINDOWS_RS.contains("present_geometry::frame_dpi_factor("));
    }
}

/// A6-11: what a press may start (a text selection drag) is worked out at the press edge,
/// not on every pass.
mod press_edge {
    const EVENT_RS: &str = include_str!("../shell2/common/event.rs");
    const AUTOSCROLL_RS: &str = include_str!("../../../../layout/src/drag_autoscroll.rs");

    /// Verifies the walk of the hit nodes in `latch_press_anchor`, the one latch the shells and the
    /// headless runner share, runs only on the left-button press edge and not on every pointer move.
    #[test]
    fn the_press_analysis_runs_at_the_press_edge_only() {
        assert!(
            EVENT_RS.contains("azul_layout::drag_autoscroll::latch_press_anchor("),
            "the shell hands the pointer state to the shared latch"
        );
        let from = AUTOSCROLL_RS
            .find("pub fn latch_press_anchor(")
            .expect("the shared latch");
        let latch = &AUTOSCROLL_RS[from..];
        let to = latch
            .find("lw.prev_left_down = left_down;")
            .expect("the latch ends where the edge is recorded");
        let latch = &latch[..to];
        let edge = latch
            .find("if left_down && !lw.prev_left_down {")
            .expect("the press edge is tested");
        let analysis = latch
            .find("selection_anchor_at_press(")
            .expect("the latch analyses the hit nodes");
        assert!(analysis > edge, "the analysis of the hit nodes is inside the press edge");
        assert_eq!(
            latch.matches("selection_anchor_at_press(").count(),
            1,
            "the one reader of the answer is the press edge"
        );
    }
}

/// A6-12: macOS sends `-[NSCursor set]` only for a cursor that is not AppKit's current one.
mod macos_cursor {
    const MACOS_RS: &str = include_str!("../shell2/macos/mod.rs");

    /// Verifies `set_cursor` compares AppKit's current cursor before calling `cursor.set()`,
    /// unless overridden by `AZ_CURSOR_SET_ALWAYS`.
    #[test]
    fn the_cursor_is_set_only_when_appkit_has_another_one() {
        let from = MACOS_RS
            .find("pub fn set_cursor(&self, cursor_type: &str)")
            .expect("MacOSWindow::set_cursor");
        let body = &MACOS_RS[from..];
        let set = body.find("cursor.set();").expect("the cursor is set");
        let before_set = &body[..set];
        assert!(before_set.contains("NSCursor::currentCursor()"));
        assert!(before_set.contains("!self.cursor_is_set_on_every_call()"));
        assert!(before_set.contains("return;"));
        // the switch's name is the settings file's (`ShellSettings::cursor_set_always`)
        assert!(include_str!("../shell_settings.rs").contains("\"AZ_CURSOR_SET_ALWAYS\""));
        assert!(MACOS_RS.contains("self.shell_settings().cursor_set_always"));
    }
}

/// A6-17: no hit test is answered by WebRender; macOS does not request its hit tester.
mod one_hit_tester {
    const EVENT_RS: &str = include_str!("../shell2/common/event.rs");
    const MACOS_RS: &str = include_str!("../shell2/macos/mod.rs");

    /// Verifies `perform_hit_test` queries only the layout-based hit tester (never WebRender's)
    /// and that macOS windows skip requesting WebRender's hit tester unless enabled.
    #[test]
    fn no_hit_test_is_answered_by_webrender() {
        let from = EVENT_RS.find("pub fn perform_hit_test(").expect("perform_hit_test");
        let body = &EVENT_RS[from..];
        let to = body.find("macro_rules! impl_platform_window_getters").expect("the end");
        let body = &body[..to];
        assert!(body.contains("cpu_ht.hit_test_scrolled_stamped("));
        assert!(!body.contains("self.hit_tester"), "WebRender's tester is not asked");
        assert!(!EVENT_RS.contains("hit_tester.resolve()"));
        assert!(!EVENT_RS.contains(".hit_tester.as_mut()"));

        let request = MACOS_RS.find(".request_hit_tester(").expect("the request is kept");
        let before = &MACOS_RS[..request];
        let switch = before.rfind("webrender.hit_tester").expect("behind the switch");
        assert!(request - switch < 400, "the request follows its switch");
        assert_eq!(MACOS_RS.matches(".request_hit_tester(").count(), 1);
    }
}
