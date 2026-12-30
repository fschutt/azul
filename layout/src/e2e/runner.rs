//! Headless driver for E2E JSON scenarios.
//!
//! [`run_e2e_test`] runs an [`E2eTest`] end-to-end through the REAL server
//! op-dispatch (`super::full::process_debug_event` + the scenario runner
//! `resume_e2e_continuation`, pumped via `super::full::e2e_pump_continuation`) —
//! no HTTP, no timer, no DLL. It emulates the slice of the platform event loop
//! the E2E path needs, and it emulates it by PORTING the DLL, not by
//! approximating it:
//!
//! * [`Runner::apply_user_change`] is a port of `PlatformWindow::apply_user_change`
//!   (`dll/src/desktop/shell2/common/event.rs`) for the `CallbackChange` variants the E2E op set
//!   can produce — DOM mutation included.
//! * [`Runner::regenerate_layout`] / [`Runner::relayout_only`] port `regenerate_layout` /
//!   `incremental_relayout` (`dll/src/desktop/shell2/common/layout.rs`) plus the render + damage
//!   tail of the headless backend (`dll/src/desktop/shell2/headless/mod.rs`).
//! * [`crate::cpu_backend::CpuBackend`] is that backend's CPU renderer - the one the shells run - which is what
//!   fills `LayoutWindow::frame_report` — without it every damage assertion reports "nothing was
//!   repainted (stale screen)".
//! * The font pipeline mirrors `AppInternal::create` + the font-snapshot block at the top of
//!   `regenerate_layout`, because font RESOLUTION differs between "one `FcFontCache::build()` for
//!   the whole process" and "an async registry snapshot re-installed on every DOM regeneration" —
//!   and the corpus contains a scenario (`mock_font_exact_metrics`) whose verdict depends on
//!   exactly that difference.
//!
//! The window/callback scaffolding mirrors the pattern in
//! `tests/contenteditable_e2e.rs` (`LayoutWindow` + `RendererResources::default()`
//! + `ExternalSystemCallbacks::rust_internal()` + `FullWindowState`).

use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex},
    time::Instant,
};

use azul_core::{
    dom::{DomId, DomNodeId, NodeId},
    events::{FocusMovedBy, ProcessEventResult},
    geom::{LogicalPosition, LogicalRect, LogicalSize},
    gl::OptionGlContextPtr,
    hit_test::ScrollPosition,
    refany::{OptionRefAny, RefAny},
    resources::RendererResources,
    styled_dom::{NodeHierarchyItemId, StyledDom},
    window::{MonitorVec, RawWindowHandle},
    xml::ComponentMap,
};
use azul_css::system::SystemStyle;
use azul_layout::{
    callbacks::{CallbackChange, CallbackInfo, CallbackInfoRefData, ExternalSystemCallbacks},
    window::{is_text_of_a_field, LayoutWindow, RecordedText, MAX_EVENT_RECURSION_DEPTH},
    window_state::FullWindowState,
};
use rust_fontconfig::FcFontCache;

use super::{
    full::{
        e2e_pump_continuation, process_debug_event, DebugEvent, DebugRequest, DebugResponseData, TargetHints,
        E2eSession, E2eStepResult, E2eTest, E2eTestResult, ResponseData,
    },
};
use crate::{cpu_backend::CpuBackend, solver3::layout_tree::LayoutNodeId};
use azul_css::system::DarkLightMode;

// The drag of the primary pointer: the gesture samples a scripted press, move and release feed, and what a `DragStart` activates.
#[path = "runner_drag.rs"]
mod runner_drag;

// ── Headless window scaffolding ──────────────────────────────────────────────

// The flags (`resize_pending`, `dpi_pending`, ...) are independent notes the host leaves for the next service pass.
#[allow(clippy::struct_excessive_bools)]
struct Runner {
    layout_window: LayoutWindow,
    renderer_resources: RendererResources,
    system_callbacks: ExternalSystemCallbacks,
    window_state: FullWindowState,
    /// The sync baseline the state-diff pass reads, i.e.
    /// `CommonWindowState::previous_window_state`. `determine_all_events`
    /// derives EVERY synthetic event (MouseDown/Up, KeyDown/Up, `WindowFocusIn`/
    /// Out, WindowMove/Resize) from `current` vs `previous`, so without this
    /// field the diff is always empty and no pointer or key event exists at
    /// all. Advanced by `ModifyWindowState` / `QueueWindowStateSequence`
    /// exactly where the DLL calls `set_previous_window_state`.
    previous_window_state: Option<FullWindowState>,
    /// Pointer→node resolution, i.e. `CommonWindowState::cpu_hit_tester`.
    ///
    /// The runner has no `WebRender`, so this is the same `CpuHitTester` the
    /// headless / CPU-mode desktop backends use, rebuilt from the layout
    /// results (see [`Runner::rebuild_hit_tester`]).
    cpu_hit_tester: azul_layout::headless::CpuHitTester,
    /// CPU renderer + retained damage state (port of the headless backend).
    cpu_backend: CpuBackend,
    /// The app-level font cache, i.e. `AppInternal::fc_cache`. Re-installed on
    /// the layout window's font manager at the top of every `regenerate_layout`,
    /// exactly like the DLL does.
    app_fc_cache: FcFontCache,
    /// The async font registry, i.e. `AppInternal::font_registry`.
    #[cfg(feature = "font_async_registry")]
    font_registry: Option<Arc<azul_layout::FcFontRegistry>>,
    /// Set by a `ModifyWindowState` whose size changed. Consumed by
    /// [`Runner::service`], which then runs the SAME resize decision the
    /// shells run (`LayoutWindow::resize_needs_full_regeneration`): full DOM
    /// regeneration only when a recorded window-size query answer flips or a
    /// CSS breakpoint / orientation is crossed; otherwise a relayout of the
    /// existing `StyledDom` at the new size. This is what lets the corpus
    /// assert `dom_regenerations == 0` across a plain resize.
    resize_pending: bool,
    /// Set by a `ModifyWindowState` whose DPI changed. Always a full
    /// regeneration: a scale change invalidates every cached rasterisation
    /// and every shaped run measured at the old scale.
    dpi_pending: bool,
    /// What a scenario told this window to take for the system's accessibility settings
    /// (`set_system_accessibility`): laid over what the window's style reports, which on this
    /// host is nothing (the runner has no platform to ask).
    accessibility_override: azul_css::accessibility::AccessibilityPreferences,
    /// The language a scenario told this window the system reports (`set_system_language`): laid
    /// over the language the window's style reports, which on this host is the default style's
    /// (the runner has no platform to ask). `None`: the platform's word.
    system_language_override: Option<azul_css::system::SystemLanguage>,
    /// `CallbackChange`s this host could not apply faithfully (see
    /// [`Runner::unsupported`]). Non-empty ⇒ the scenario FAILS: it asked the
    /// engine to do something the headless runner cannot do, so whatever it
    /// asserted afterwards was asserted against a window where that something
    /// never happened.
    unsupported_changes: Vec<String>,
    /// The redraw a rendered frame asked for, i.e. the platform loop's
    /// `request_redraw()`.
    ///
    /// PORT of the tail of every DLL present path (x11 `mod.rs:4031`, wayland
    /// `mod.rs:4761`, windows `mod.rs:1062`/`1297`, macos `mod.rs:6334`):
    ///
    /// ```ignore
    /// // If any scrollbar is actively fading (0 < opacity < 1), schedule
    /// // another frame so the fade-out animation runs to completion.
    /// if lw.gpu_state_manager.scrollbar_fade_active { self.request_redraw(); }
    /// ```
    ///
    /// This host had no such re-arm, so the frame driven by `tick_ms` /
    /// `wait_frame` was the LAST one: a `wait` yields with a resume deadline,
    /// the pump sleeps, and `service()` then finds no pending change and
    /// renders nothing. Every state that settles on ELAPSED TIME — and the
    /// scrollbar fade, at `fade_delay` 500 ms + `fade_duration` 200 ms, is the
    /// one the corpus exercises — stayed frozen at whatever the last explicit
    /// frame left behind, so `scrollbar_fade_active` was still true when the
    /// scenario asked whether the window had settled.
    pending_redraw: bool,
    /// The step the scenario runs next is an `insert_node`: when this one inserted
    /// a node too, its frame is not drawn, the last insert of the run draws it. A
    /// run of N inserts is one relayout, not N, and the shells do the same, where
    /// the inserts of a callback are one frame. Set by the pump loop before each
    /// [`Runner::service`].
    coalesce_frame: bool,
    /// A relayout was left undrawn for a run of inserts and is owed: the next
    /// [`Runner::service`] draws it, even when the step it serves asks for nothing
    /// (an insert the op refused).
    frame_owed: bool,
    /// The APP raised `flags.close_requested` (`close_window`, the e2e
    /// `close` op, a pushed window state) and the close protocol has not run
    /// for it yet - `CommonWindowState::close_unconfirmed`. Served at the end
    /// of the frame ([`Runner::confirm_app_close`]), where the headless loop
    /// serves it.
    close_unconfirmed: bool,
    /// The web view "browser" - the same recorder the headless backend
    /// drives (`managers::webview::WebViewRecorder`): it loads nothing, and
    /// reports every load it is asked for as a navigation request, so a
    /// scenario plays the rest (`simulate_webview_*`).
    webview_recorder: crate::managers::webview::WebViewRecorder,
    /// The work of the frames that started with a layout pass ([`FrameWork`]): the window's clock says `0` for a frame that only
    /// repainted, so the frame a scenario's last step drew tells nothing about the one before it.
    #[cfg(test)]
    frame_work: FrameWork,
}

/// What the frames of a run cost, from what the window's own clock (`LayoutWindow::frame_timings`) reported for each frame that started
/// with a layout pass: the layout, the display list and the CPU paint of that frame (`frame_work_us`). A frame that only repainted says
/// `0` there and is not counted. Two records, so the run keeps a fixed size however many frames it draws.
#[cfg(test)]
#[derive(Debug, Default, Clone, Copy)]
pub(super) struct FrameWork {
    /// How many frames started with a layout pass.
    pub frames: u64,
    /// The last of them.
    pub last: crate::window::FrameTimings,
    /// The one that took longest.
    pub worst: crate::window::FrameTimings,
}

#[cfg(test)]
impl FrameWork {
    /// Notes the timings the window reports after a frame was drawn.
    fn note(&mut self, timings: crate::window::FrameTimings) {
        if timings.frame_work_us == 0 {
            return;
        }
        self.frames += 1;
        self.last = timings;
        if timings.frame_work_us >= self.worst.frame_work_us {
            self.worst = timings;
        }
    }
}

impl Runner {
    fn new(width: f32, height: f32, dpi: u32, animations: bool) -> Self {
        let mut ws = FullWindowState::default();
        ws.size.dimensions = LogicalSize::new(width, height);
        ws.size.dpi = dpi;

        // Port of `AppInternal::create`'s font setup: the app starts with an
        // async registry and an EMPTY `FcFontCache` (or a disk-cache snapshot);
        // the cache is populated from the registry at the first layout. This is
        // NOT the same as handing the window one eagerly-built `FcFontCache`:
        // the registry snapshot replaces the window's cache handle, which is
        // what makes in-memory (`register_named_font`) families behave the way
        // they do in a real app.
        #[cfg(feature = "font_async_registry")]
        let (app_fc_cache, font_registry) = {
            // `FcFontRegistry::new()` already returns an `Arc<Self>`.
            let registry = azul_layout::FcFontRegistry::new();
            // As `AppInternal::create`: the generic families as Chrome
            // resolves them (macOS `sans-serif` = Helvetica).
            azul_layout::font::loading::use_browser_generic_families(&registry.cache);
            let had_cache = registry.load_from_disk_cache();
            registry.spawn_scout_and_builders();
            // DETERMINISM: block until the scout has published the font set
            // (no-op when a disk cache was loaded; 5 s cap inside).
            //
            // Without this the fonts a DOM resolves depend on HOW FAR the
            // background builders happened to get before that particular
            // layout ran — so the same scenario resolves a 1-font fallback
            // chain when a step services a mount immediately and a 7-font one
            // when a `wait` delays it, and any assertion over font resources
            // silently measures thread scheduling. A verdict that moves with
            // background-thread progress is exactly the flake class this suite
            // exists to eliminate.
            registry.wait_for_scout();
            let cache = if had_cache.is_some() {
                registry.shared_cache()
            } else {
                FcFontCache::default()
            };
            (cache, Some(registry))
        };
        #[cfg(not(feature = "font_async_registry"))]
        let app_fc_cache = FcFontCache::build();

        Self {
            layout_window: {
                let mut lw = LayoutWindow::new(app_fc_cache.clone()).expect("LayoutWindow::new");
                // Tweens OFF unless the scenario asked for them (`setup.animations`).
                // The default stays off so a scenario that never drives the clock
                // cannot screenshot geometry mid-glide — but "off, always, with no
                // flag" is what left the animated caret and the selection tween
                // with ZERO e2e coverage. Turning them on is deterministic here:
                // `run_e2e_test` freezes this thread's clock and only `tick_ms` /
                // `wait` advance it, so a tween's progress is a pure function of
                // the ops the scenario ran.
                lw.system_animations_override = Some(if animations {
                    azul_core::resources::SystemAnimations::default()
                } else {
                    azul_core::resources::SystemAnimations::disabled()
                });
                // A recording web view backend, as the headless shell has.
                lw.webviews
                    .set_platform(crate::managers::webview::WebViewPlatform::Backend);
                // The runner paints on the CPU and registers no font and no image
                // with a renderer: the renderer-side resource counters read what the
                // display lists draw instead of `RendererResources`, which stays empty
                // (E2E-R8).
                super::full::e2e_set_virtual_renderer(&lw);
                lw
            },
            renderer_resources: RendererResources::default(),
            system_callbacks: ExternalSystemCallbacks::rust_internal(),
            window_state: ws,
            previous_window_state: None,
            cpu_hit_tester: azul_layout::headless::CpuHitTester::new(),
            cpu_backend: CpuBackend {
                // An offscreen canvas: reproducible, whatever desktop the tests run on.
                follow_system_background: false,
                ..CpuBackend::new()
            },
            app_fc_cache,
            #[cfg(feature = "font_async_registry")]
            font_registry,
            resize_pending: false,
            dpi_pending: false,
            accessibility_override: azul_css::accessibility::AccessibilityPreferences::default(),
            system_language_override: None,
            unsupported_changes: Vec::new(),
            pending_redraw: false,
            coalesce_frame: false,
            frame_owed: false,
            close_unconfirmed: false,
            webview_recorder: crate::managers::webview::WebViewRecorder::new(),
            #[cfg(test)]
            frame_work: FrameWork::default(),
        }
    }

    fn now(&self) -> azul_core::task::Instant {
        (self.system_callbacks.get_system_time_fn.cb)()
    }

    /// Bring the window's tooltip up to date, as a shell does after its pass. What a shell would show
    /// is in the manager (`TooltipManager::visible_text`); its timer is one of the window's.
    fn sync_tooltip(&mut self) {
        let now = self.now();
        let _shown = self
            .layout_window
            .tooltip_step(&now, &self.window_state, &SystemStyle::default());
    }

    /// One frame of the scroll easings (a smooth `scroll_into_view`, the glide of a key that scrolls a box), on the
    /// runner's clock. What a shell does before it paints a frame; the one body is the scroll manager's.
    /// Returns whether a repaint is owed.
    fn advance_scroll_easings(&mut self) -> bool {
        let clock = self.system_callbacks.get_system_time_fn.cb;
        self.layout_window
            .scroll_manager
            .advance_easings(|| clock())
    }

    /// Build a `CallbackInfo` over the current window/state and run `f` with it.
    /// `ref_data` and the transient locals it borrows are dropped when `f`
    /// returns, releasing the borrow so the caller can relayout.
    fn with_callback_info<R>(
        &self,
        changes: &Arc<Mutex<Vec<CallbackChange>>>,
        f: impl FnOnce(&mut CallbackInfo) -> R,
    ) -> R {
        let previous_window_state: Option<FullWindowState> = None;
        let gl_context = OptionGlContextPtr::None;
        let scroll_states: BTreeMap<DomId, BTreeMap<NodeHierarchyItemId, ScrollPosition>> =
            BTreeMap::new();
        let window_handle = RawWindowHandle::Unsupported;

        let ref_data = CallbackInfoRefData {
            layout_window: &self.layout_window,
            renderer_resources: &self.renderer_resources,
            previous_window_state: &previous_window_state,
            current_window_state: &self.window_state,
            gl_context: &gl_context,
            current_scroll_manager: &scroll_states,
            current_window_handle: &window_handle,
            system_callbacks: &self.system_callbacks,
            system_style: Arc::new(SystemStyle::default()),
            monitors: Arc::new(Mutex::new(MonitorVec::from_const_slice(&[]))),
            #[cfg(feature = "icu")]
            icu_localizer: crate::icu::IcuLocalizerHandle::default(),
            ctx: core::cell::RefCell::new(OptionRefAny::None),
        };

        let mut callback_info = CallbackInfo::new(
            &ref_data,
            changes,
            DomNodeId {
                dom: DomId::ROOT_ID,
                node: NodeHierarchyItemId::NONE,
            },
            azul_core::geom::OptionLogicalPosition::None,
            azul_core::geom::OptionLogicalPosition::None,
        );
        f(&mut callback_info)
    }

    /// Run the full layout pipeline for `styled_dom` and re-register scroll nodes.
    ///
    /// `new_generation` is the shells' distinction between `regenerate_layout`
    /// (the app's layout callback built `styled_dom` from its model -
    /// `LayoutWindow::layout_new_generation`) and a relayout of the DOM it
    /// already rendered (`layout_and_generate_display_list`); only the former
    /// may retire acked text edits.
    fn layout(&mut self, styled_dom: StyledDom, new_generation: bool) {
        let mut dbg = Some(Vec::new());
        let laid_out = if new_generation {
            self.layout_window.layout_new_generation(
                styled_dom,
                &self.window_state,
                &self.renderer_resources,
                &self.system_callbacks,
                &mut dbg,
            )
        } else {
            self.layout_window.layout_and_generate_display_list(
                styled_dom,
                &self.window_state,
                &self.renderer_resources,
                &self.system_callbacks,
                &mut dbg,
            )
        };
        laid_out.expect("layout_and_generate_display_list");
        // Same CRITICAL sync as the DLL paths (regenerate_layout's tail /
        // incremental_relayout): the cached state is the "old size" the resize
        // decision diffs against. Without it, every resize after the first
        // compared against the size of the last FULL layout — conservative
        // (extra full regenerations), but wrong.
        self.layout_window.current_window_state = self.window_state.clone();
        self.register_scroll_nodes();
        self.rebuild_hit_tester();
    }

    /// Rebuild [`Runner::cpu_hit_tester`] from the current layout results.
    ///
    /// Port of the headless backend's post-`regenerate_layout` rebuild
    /// (`dll/.../shell2/headless/mod.rs`), which carries this comment: *without
    /// this rebuild that tester stays empty, so every click hit-tests to
    /// nothing and widget callbacks never fire*.
    ///
    /// Called from exactly two places, and both are load-bearing:
    ///
    /// * [`Runner::layout`] — the single funnel every layout pass goes through (`regenerate_layout`
    ///   for mount / remount / resize / DPI, and `relayout_only` for an in-place DOM or style
    ///   mutation). Rebuilding here is what keeps a `click` after a `set_node_text` from testing
    ///   the pre-mutation geometry.
    /// * the tail of [`Runner::service`] — the paths that produce a new frame WITHOUT running
    ///   layout (`ShouldReRenderCurrentWindow`, `ShouldUpdateDisplayListCurrentWindow`,
    ///   `UpdateHitTesterAndProcessAgain` — the last one names it outright) all land there, and a
    ///   display-list rebuild can move the `VirtualView` placements this tester translates child
    ///   DOMs by. It also guarantees the invariant that actually matters: at the START of every op
    ///   the tester agrees with the frame on screen. A stale tester does not fail loudly — it
    ///   silently answers with the WRONG node, which is worse than the `unsupported` refusal this
    ///   replaced.
    fn rebuild_hit_tester(&mut self) {
        self.cpu_hit_tester.rebuild_from_layout_with_gpu(
            &self.layout_window.layout_results,
            Some(&self.layout_window.gpu_state_manager),
        );
    }

    /// Port of `PlatformWindow::update_hit_test_at`
    /// (`dll/src/desktop/shell2/common/event.rs`): resolve the pointer position
    /// to nodes and publish the result on the hover manager, which is where
    /// `determine_all_events` reads the mouse target from and where
    /// `CallbackInfo::get_hit_node` / text selection look it up.
    ///
    /// The CPU→`FullHitTest` conversion is the SAME function the desktop
    /// shells' `perform_hit_test` uses
    /// ([`azul_layout::headless::convert_cpu_hit_test_to_full`]) — not a
    /// re-derivation.
    fn update_hit_test_at(&mut self, position: LogicalPosition) {
        use azul_layout::managers::hover::InputPointId;
        self.update_hit_test_for(InputPointId::Mouse, position);
    }

    /// [`Self::update_hit_test_at`] for ANY input point (9b-ii-c): a second
    /// seat's hit test goes into that seat's own hover history, so its press
    /// is targeted at the node under that cursor - the same split the dll's
    /// `update_seat_hit_test_at` makes.
    fn update_hit_test_for(
        &mut self,
        input_id: azul_layout::managers::hover::InputPointId,
        position: LogicalPosition,
    ) {
        let hit_test = self.full_hit_test_at(position);
        self.layout_window
            .hover_manager
            .push_hit_test(input_id, hit_test);
    }

    /// What lies under `position`, with the scroll offsets and the painted transforms of now: the answer of
    /// `PlatformWindow::perform_hit_test`, which publishes nothing.
    fn full_hit_test_at(&self, position: LogicalPosition) -> azul_core::hit_test::FullHitTest {
        let focused_node = self.layout_window.focus_manager.get_focused_node().copied();
        let scroll_manager = &self.layout_window.scroll_manager;
        let gpu = &self.layout_window.gpu_state_manager;
        let resolve = |d: DomId, n: NodeId| {
            scroll_manager.get_current_offset(d, n)
        };
        let resolve_tf = |d: DomId, n: NodeId| {
            gpu.painted_transform_of(d, n)
        };
        let hits = self
            .cpu_hit_tester
            .hit_test_scrolled(position, &resolve, &resolve_tf);
        azul_layout::headless::convert_cpu_hit_test_to_full(
            &self.cpu_hit_tester,
            &hits,
            focused_node,
            &self.layout_window.layout_results,
            position,
            &resolve,
            &resolve_tf,
        )
    }

    /// Publish one hit test per live touch point and drive the gesture
    /// manager's per-finger sessions.
    ///
    /// This is the port of the X11 XI2 touch handler
    /// (`dll/src/desktop/shell2/linux/x11/mod.rs`), which does exactly these
    /// two things next to writing `touch_state`: it feeds
    /// `gesture_drag_manager.touch_down/touch_move/touch_up` (what
    /// `detect_pinch` / `detect_rotation` / `detect_swipe_direction` consume)
    /// and lets the state-diff pass derive the touch events.
    ///
    /// DELIBERATE DEVIATION: the shells pass the pointer's SCREEN position as
    /// the second coordinate; a headless window has no screen, so the window
    /// position is reused. Only multi-window gesture bookkeeping reads it.
    fn sync_touch_points(&mut self, old_points: &[azul_core::window::TouchPoint]) {
        use azul_layout::managers::hover::InputPointId;

        let now = self.now();
        let window_position = self.window_state.position;
        let focused_node = self.layout_window.focus_manager.get_focused_node().copied();
        let new_points: Vec<azul_core::window::TouchPoint> =
            self.window_state.touch_state.touch_points.as_ref().to_vec();

        for point in &new_points {
            let hit_test = {
                let scroll_manager = &self.layout_window.scroll_manager;
                let gpu = &self.layout_window.gpu_state_manager;
                let resolve = |d: DomId, n: NodeId| {
                    scroll_manager.get_current_offset(d, n)
                };
                let resolve_tf = |d: DomId, n: NodeId| {
                    gpu.painted_transform_of(d, n)
                };
                let hits =
                    self.cpu_hit_tester
                        .hit_test_scrolled(point.position, &resolve, &resolve_tf);
                azul_layout::headless::convert_cpu_hit_test_to_full(
                    &self.cpu_hit_tester,
                    &hits,
                    focused_node,
                    &self.layout_window.layout_results,
                    point.position,
                    &resolve,
                    &resolve_tf,
                )
            };
            self.layout_window
                .hover_manager
                .push_hit_test(InputPointId::Touch(point.id), hit_test);

            match old_points.iter().find(|q| q.id == point.id) {
                None => self.layout_window.gesture_drag_manager.touch_down(
                    point.id,
                    point.position,
                    now.clone(),
                    window_position,
                    point.position,
                ),
                Some(before) if before.position != point.position => {
                    let _ = self.layout_window.gesture_drag_manager.touch_move(
                        point.id,
                        point.position,
                        now.clone(),
                        point.position,
                    );
                }
                Some(_) => {}
            }
        }
        for point in old_points {
            if !new_points.iter().any(|p| p.id == point.id) {
                self.layout_window.gesture_drag_manager.touch_up(
                    point.id,
                    point.position,
                    now.clone(),
                    point.position,
                );
            }
        }
    }

    /// Drop the hover history of every touch point that is no longer down.
    ///
    /// Runs at the END of [`Runner::service`], not inside
    /// [`Runner::sync_touch_points`]: `determine_all_events` resolves the
    /// TARGET of a `TouchEnd` through that history, so purging before the pass
    /// would send every touch-up to the mouse target instead of to the node the
    /// finger was actually on. Purging afterwards keeps
    /// `HoverManager::hover_histories` from growing one entry per touch id
    /// forever, which is exactly the kind of per-interaction growth the
    /// `[idle/growth]` family exists to catch.
    fn purge_ended_touch_points(&mut self) {
        use azul_layout::managers::hover::InputPointId;

        let live: Vec<u64> = self
            .window_state
            .touch_state
            .touch_points
            .as_ref()
            .iter()
            .map(|p| p.id)
            .collect();
        let stale: Vec<InputPointId> = self
            .layout_window
            .hover_manager
            .get_active_input_points()
            .into_iter()
            .filter(|id| matches!(id, InputPointId::Touch(t) if !live.contains(t)))
            .collect();
        for id in stale {
            self.layout_window.hover_manager.remove_input_point(&id);
        }
    }

    /// Apply the `CallbackChange`s the runner pushed this pump, then finish the
    /// frame the way the platform event loop does.
    ///
    /// `needs_update` is the debug-op `needs_update` flag: the DLL's debug timer
    /// returns `Update::RefreshDom` for it, which the event loop turns into a
    /// full `regenerate_layout()`.
    fn service(&mut self, changes: &Arc<Mutex<Vec<CallbackChange>>>, needs_update: bool) {
        let drained = changes
            .lock()
            .map_or_default(|mut c| std::mem::take(&mut *c));
        // The step is one or more inserts and nothing else: its frame may be left to
        // the run of inserts it belongs to (see `coalesce_frame` below).
        let inserts_only = !drained.is_empty()
            && drained
                .iter()
                .all(|ch| matches!(ch, CallbackChange::InsertChildNode { .. }));

        // Each change is applied IN ORDER, as it is drained — NOT collapsed into
        // "the last one wins". The real shell runs `apply_user_change` once per
        // change and takes the MAX of the results; collapsing loses transient
        // states (a `key_down`+`key_up` pair that lands in a single continuation
        // slice would leave only the key-RELEASED state, and Tab-to-focus-next
        // would silently do nothing).
        // The redraw the PREVIOUS frame asked for (see `pending_redraw`). The
        // platform loops service `request_redraw()` on the next turn of the
        // loop, which is exactly here — and it is the only thing that lets a
        // time-driven animation advance across a step that pushes no change of
        // its own (`wait`).
        let mut result = if core::mem::take(&mut self.pending_redraw) {
            ProcessEventResult::ShouldReRenderCurrentWindow
        } else {
            ProcessEventResult::DoNothing
        };
        for ch in drained {
            result = result.max(self.apply_user_change(&ch));
        }
        // Timers, AFTER this pass's changes: an op that ARMS a timer (focusing a
        // contenteditable arms the caret blink) has to have armed it before the
        // pump looks, or the timer would always be one op late.
        result = result.max(self.pump_timers());
        // Resumable-API completions issued by the ops above (a click callback
        // that called `FilePath::read_bytes(.., data, on_result)`) resume
        // here, after their requesting activation returned - the same
        // ordering the DLL shells give them.
        result = result.max(self.pump_completed_requests());
        // The web views: the ops of this pass's layouts and commands reach
        // the recorder, and what it (or a `simulate_webview_*` op) reported
        // runs the views' callbacks - the dll's web view pump, ported.
        result = result.max(self.pump_webviews());
        // Gamepad snapshots the scripted backend parked (the `gamepad_*` ops):
        // a shell folds them in at its next event pass, which in a scripted
        // run is this one, so the pad's events and readers see them by the
        // next step.
        if !self.layout_window.app_services.gamepad.is_empty() {
            // The window-state delta of this step was told by the pass its
            // change ran; this pass is for the pad alone and must not tell it again.
            self.previous_window_state = Some(self.window_state.clone());
            result = result.max(self.process_window_events(0));
        }
        // The ops above committed text through `apply_user_change` (a
        // `text_input` op is `CreateTextInput`), never through the event
        // pass - the post-commit notifications they owe are drained here.
        result = result.max(self.dispatch_text_notifications());
        if needs_update {
            result = result.max(ProcessEventResult::ShouldRegenerateDomCurrentWindow);
        }
        // A pending mount/unmount always needs the DOM rebuilt, even if the op
        // that produced it somehow did not set `needs_update`. (`RemountDom`
        // already returns `ShouldRegenerateDomCurrentWindow` from
        // `apply_user_change`; this covers a mount left dirty by an earlier
        // pass that never got to regenerate.)
        if self.layout_window.e2e_mount.is_dirty() {
            result = result.max(ProcessEventResult::ShouldRegenerateDomCurrentWindow);
        }
        // RESIZE POLICY (user ruling 2026-08-08) — the same decision every
        // desktop shell makes, through the same LayoutWindow fn, so the corpus
        // tests exactly what the shells run. A DPI change is always a full
        // regeneration; a size change re-invokes layout() only when a recorded
        // window-size query answer flips or a CSS breakpoint / orientation is
        // crossed. Everything else re-flows the existing StyledDom.
        if self.dpi_pending {
            result = result.max(ProcessEventResult::ShouldRegenerateDomCurrentWindow);
        } else if self.resize_pending {
            let old_logical = self
                .layout_window
                .current_window_state
                .size
                .get_logical_size();
            let full = self
                .layout_window
                .resize_needs_full_regeneration(old_logical, self.window_state.size.dimensions);
            result = result.max(if full {
                ProcessEventResult::ShouldRegenerateDomCurrentWindow
            } else {
                ProcessEventResult::ShouldIncrementalRelayout
            });
        }
        // The ROOT stands on the insets it was last laid out for: the simulated device (`display_preset`) or a
        // window that starts or stops drawing under the bars (`extend_into_safe_area`) moves them with no change of
        // size, and the layout pass that puts the root where they leave it is owed - what the shells ask for when
        // the system's insets arrive (port of the check the DLL's `ModifyWindowState` arm makes).
        if self
            .layout_window
            .safe_area_moved_since_layout(&self.window_state)
        {
            result = result.max(ProcessEventResult::ShouldRegenerateDomCurrentWindow);
        }

        // The scroll easings move one step with the frame, as a shell moves them before it paints: a `wait` is a
        // turn of this loop on a clock it has moved, and the glide of a smooth scroll is where that clock puts it.
        // Idle windows are not charged a frame: nothing is asked of the manager when no easing runs.
        if self.advance_scroll_easings() {
            result = result.max(ProcessEventResult::ShouldReRenderCurrentWindow);
        }

        // This step inserted a node and the next one inserts another: the tree this
        // one leaves is the one that insert changes, and only the last insert of the
        // run needs a frame. A step of any other kind is framed at once, and so is
        // anything that asks for more than the relayout every insert asks for. A
        // relayout left undrawn before is drawn by the next call, whatever it is.
        if core::mem::take(&mut self.frame_owed) {
            result = result.max(ProcessEventResult::ShouldIncrementalRelayout);
        }
        if core::mem::take(&mut self.coalesce_frame)
            && inserts_only
            && result == ProcessEventResult::ShouldIncrementalRelayout
        {
            self.frame_owed = true;
            return;
        }

        // An edit that moves a box is laid out, as in the shells (`PlatformWindow::apply_system_change`).
        if result != ProcessEventResult::DoNothing {
            result = self.layout_window.with_owed_layout(result);
        }

        self.layout_window.sync_frame_report();
        self.layout_window.frame_report.terminal_result = result as u8;

        self.run_frame(result);

        // The system's style changed in this op (`set_system_accessibility`): the window's
        // listeners (`WindowEventFilter::SystemStyleChanged`) hear it in a pass of their own,
        // after the frame that carries the new style - what a shell does at its next turn.
        if self.layout_window.system_style_notice.is_pending() {
            let told = self.process_window_events(0);
            self.run_frame(told);
        }

        self.arm_tween_timer();

        // Keep servicing the redraws the frames themselves ask for, until the
        // window stops changing. The platform loops do this across turns of the
        // event loop; here it has to happen INSIDE one `service()`, because the
        // next thing the pump runs is the scenario's next step — and if that
        // step is an idleness assertion, it reads whatever this call left
        // behind. The scrollbar fade is 700 ms of WALL CLOCK (`fade_delay` 500 +
        // `fade_duration` 200) and each headless frame costs about a
        // millisecond, so this is a real-time-paced loop, exactly like a shell
        // redrawing at the display's rate — not a spin that fabricates time.
        self.pump_pending_redraws();

        // A close the app asked for during this frame: the protocol runs
        // now, against the DOM this frame built - where the headless loop
        // runs it (phase 2b, after events, timers and frames).
        self.confirm_app_close();

        // The frame is now final for this op. Re-derive the pointer→node map
        // from it so the NEXT op's hit test cannot read geometry that a
        // display-list-only path (the render-only arms above) just moved. See
        // [`Runner::rebuild_hit_tester`].
        if !self.layout_window.tooltip.is_idle() {
            self.sync_tooltip();
        }
        self.rebuild_hit_tester();
        self.purge_ended_touch_points();
    }

    /// THE close protocol for a close the APP raised - port of the dll's
    /// `PlatformWindow::confirm_app_close` / `run_close_protocol` /
    /// `request_window_close`: the flag is lowered and that state taken as
    /// the event-diff baseline, raised again, and one pass runs, so
    /// `EventType::WindowClose` fires and the app's
    /// `WindowEventFilter::CloseRequested` callbacks hear it. A callback that
    /// called `prevent_window_close()` lowered the flag: the close is vetoed,
    /// and what the vetoing pass asked for (the "Save changes?" question) is
    /// framed. Otherwise the flag stands - the window is closing. The
    /// rebuild `run_close_protocol` builds first is already built here: this
    /// runs after the frame.
    fn confirm_app_close(&mut self) {
        if !core::mem::take(&mut self.close_unconfirmed) {
            return;
        }
        // `request_window_close`: lower a flag that is already up and take
        // that as the baseline (the dll's `discard_input_delta`), so the pass
        // sees a false -> true transition.
        self.window_state.flags.close_requested = false;
        self.previous_window_state = Some(self.window_state.clone());
        self.window_state.flags.close_requested = true;
        let result = self.process_window_events(0);
        let confirmed = self.window_state.flags.close_requested;
        if !confirmed && result != ProcessEventResult::DoNothing {
            self.run_frame(result);
            self.pump_pending_redraws();
        }
    }

    /// Frame one `ProcessEventResult` the way the platform loop does: the
    /// regeneration, relayout, display-list rebuild or repaint it asks for.
    fn run_frame(&mut self, result: ProcessEventResult) {
        match result {
            ProcessEventResult::DoNothing => {}
            ProcessEventResult::ShouldRegenerateDomCurrentWindow
            | ProcessEventResult::ShouldRegenerateDomAllWindows => self.regenerate_layout(),
            ProcessEventResult::ShouldIncrementalRelayout => self.relayout_only(),
            // The name IS the contract. A paint-only restyle (`:hover` /
            // `:focus` changing a colour) mutates the styled DOM's property
            // cache and asks for exactly this — but the DISPLAY LIST still
            // carries the old paint, so rendering without rebuilding it shows
            // the pre-restyle pixels and reports zero damage.
            //
            // This was invisible while every pointer op set `needs_update`: the
            // forced `regenerate_layout()` rebuilt the display list as a side
            // effect, so `:hover` appeared to work for the wrong reason. With
            // the op no longer fabricating that rebuild, the arm has to do the
            // work its own name promises.
            //
            // `UpdateHitTesterAndProcessAgain` is grouped here because it ranks
            // ABOVE `ShouldUpdateDisplayListCurrentWindow` in
            // `ProcessEventResult`'s order — it may never do less work than the
            // result it dominates. (The real shells map it to a full
            // regeneration; a display-list rebuild is the floor, not the cap.)
            ProcessEventResult::ShouldUpdateDisplayListCurrentWindow
            | ProcessEventResult::UpdateHitTesterAndProcessAgain => {
                self.layout_window
                    .regenerate_display_list_for_dom(DomId::ROOT_ID);
                self.render_and_record();
            }
            ProcessEventResult::ShouldReRenderCurrentWindow => self.render_and_record(),
        }
    }

    /// The press of a click: the caret goes to the clicked character, as the shells apply
    /// `SystemChange::TextSelectionClick`.
    fn apply_text_selection_click(
        &mut self,
        position: LogicalPosition,
        timestamp: &azul_core::task::Instant,
    ) -> ProcessEventResult {
        let time_ms = self.now().duration_since(timestamp).as_millis_u64();
        if self
            .layout_window
            .process_mouse_click_for_selection(position, time_ms)
            .is_some()
        {
            ProcessEventResult::ShouldReRenderCurrentWindow
        } else {
            ProcessEventResult::DoNothing
        }
    }

    /// The move of a drag extends the selection, unless a node is being dragged, as the shells apply
    /// `SystemChange::TextSelectionDrag`.
    fn apply_text_selection_drag(
        &mut self,
        start_position: LogicalPosition,
        current_position: LogicalPosition,
    ) -> ProcessEventResult {
        if !self.layout_window.gesture_drag_manager.is_node_drag_active()
            && self
                .layout_window
                .process_mouse_drag_for_selection(start_position, current_position)
                .is_some()
        {
            ProcessEventResult::ShouldReRenderCurrentWindow
        } else {
            ProcessEventResult::DoNothing
        }
    }

    /// Register the shared selection-drag autoscroll timer once.
    fn start_autoscroll_timer(&mut self) -> ProcessEventResult {
        if crate::drag_autoscroll::arm_timer(&mut self.layout_window).is_some() {
            ProcessEventResult::ShouldReRenderCurrentWindow
        } else {
            ProcessEventResult::DoNothing
        }
    }

    /// Release the autoscroll driver when the pointer or drag ends.
    fn stop_autoscroll_timer(&mut self) -> ProcessEventResult {
        crate::drag_autoscroll::disarm_timer(&mut self.layout_window);
        ProcessEventResult::DoNothing
    }

    /// Arm the caret / selection tween driver if the display-list pass this
    /// frame ran left a tween in flight — port of the shared site at the tail
    /// of the DLL's `process_window_events`
    /// (`dll/src/desktop/shell2/common/event.rs`). The timer self-terminates
    /// via its `RefAny`'d flag when the tween finishes, so there is no matching
    /// stop call.
    ///
    /// PLACEMENT DIFFERS FROM THE DLL ON PURPOSE. The DLL arms inside the event
    /// pass because a shell's frame ends there; this host's frame ends in
    /// [`Runner::service`], and the ops that move a caret (`text_input`,
    /// `move_cursor`, `set_text_selection`) reach `apply_user_change` straight
    /// from `service` without a state-diff pass. Arming inside
    /// `process_window_events` alone would leave every op-driven tween
    /// un-driven — which is indistinguishable, from a scenario, from the tween
    /// not existing.
    fn arm_tween_timer(&mut self) {
        use azul_core::task::CARET_TWEEN_TIMER_ID;

        if !self.layout_window.text_edit_manager.tween.is_active()
            || self
                .layout_window
                .timers
                .contains_key(&CARET_TWEEN_TIMER_ID)
        {
            return;
        }
        let timer = self.layout_window.create_caret_tween_timer();
        self.layout_window.add_timer(CARET_TWEEN_TIMER_ID, timer);
    }

    /// Run every timer that is due, i.e. the timer half of the DLL's
    /// `PlatformWindow::process_timers_and_threads` +
    /// `PlatformWindow::invoke_expired_timers`
    /// (`dll/src/desktop/shell2/common/event.rs`).
    ///
    /// WHY IT EXISTS: `AddTimer` / `RemoveTimer` / `StartCursorBlinkTimer` /
    /// `StopCursorBlinkTimer` were all declared `unsupported("no timer driver")`
    /// — every one of `LayoutWindow`'s pieces (`tick_timers`, `run_single_timer`,
    /// `time_until_next_timer_ms`) existed, but nothing in this host ever drove
    /// them. Caret blink was therefore untestable and any behaviour that only
    /// happens on a timer expiry could not be expressed as a scenario.
    ///
    /// TIME. `Instant::now()` honours the thread-scoped test clock that the
    /// `tick_ms` op advances (`azul_core::task::advance_test_clock_ms`), so a
    /// scenario drives timers by *asserting* time rather than by sleeping
    /// through it: `tick_ms 600` expires a 530 ms blink, deterministically, in
    /// microseconds.
    ///
    /// READINESS is decided by `Timer::invoke`, not here — `tick_timers`
    /// deliberately returns every registered timer and `invoke` returns
    /// `DoNothing`/`Continue` for one whose delay or interval has not elapsed.
    /// That is why pumping on every `service()` is cheap and correct rather
    /// than a spin.
    ///
    /// The `Update` a timer callback returns is NOT the only way a rebuild gets
    /// requested (465060f5b): `apply_user_change` runs a whole event pass for
    /// `ModifyWindowState` / `CreateTextInput`, and a user callback dispatched
    /// inside it can itself return `Update::RefreshDom`, which surfaces as a
    /// `ShouldRegenerateDom*` RESULT. Folding both into one `max` is what keeps
    /// a requested DOM rebuild from being downgraded to a relayout of the DOM it
    /// was supposed to replace — the bug just fixed on the DLL side.
    fn pump_timers(&mut self) -> ProcessEventResult {
        use azul_core::{callbacks::Update, task::TimerId};

        if self.layout_window.timers.is_empty() {
            return ProcessEventResult::DoNothing;
        }

        let frame_start = self.now();
        let due: Vec<TimerId> = self.layout_window.tick_timers(frame_start.clone());
        let drag_autoscroll_fired = due.contains(&azul_core::task::DRAG_AUTOSCROLL_TIMER_ID);

        let window_handle = RawWindowHandle::Unsupported;
        let gl_context = OptionGlContextPtr::None;

        let mut result = ProcessEventResult::DoNothing;
        let mut needs_dom_regeneration = false;

        for timer_id in due {
            let (changes, update) = {
                let Self {
                    layout_window,
                    window_state,
                    previous_window_state,
                    renderer_resources,
                    system_callbacks,
                    ..
                } = self;
                layout_window.run_single_timer(
                    timer_id.id,
                    frame_start.clone(),
                    &window_handle,
                    &gl_context,
                    Arc::new(SystemStyle::default()),
                    system_callbacks,
                    previous_window_state,
                    window_state,
                    renderer_resources,
                )
            };

            // Applied IMMEDIATELY, before the next timer runs, so inter-timer
            // visibility works: a timer that removes another timer must actually
            // have removed it by the time that one is reached. (A `Timer` that
            // asked to terminate arrives here as a `RemoveTimer` change appended
            // by `run_single_timer` itself.)
            for change in &changes {
                result = result.max(self.apply_user_change(change));
            }
            if matches!(update, Update::RefreshDom | Update::RefreshDomAllWindows) {
                needs_dom_regeneration = true;
            }
        }

        // A stationary pointer outside the box still extends the selection on each autoscroll
        // tick, exactly as the shells' timer tail does.
        if drag_autoscroll_fired
            && crate::drag_autoscroll::extend_selection_on_tick(
                &mut self.layout_window,
                &self.window_state.mouse_state.cursor_position,
                self.window_state.mouse_state.left_down,
            )
        {
            result = result.max(ProcessEventResult::ShouldUpdateDisplayListCurrentWindow);
        }

        if needs_dom_regeneration {
            result = result.max(ProcessEventResult::ShouldRegenerateDomCurrentWindow);
        }
        result
    }

    /// Deliver every completed resumable-API request — the E2E-host twin of
    /// `PlatformWindow::invoke_completed_requests`. Loops because a resume may
    /// issue (and, on desktop, synchronously complete) the next request; the
    /// cap keeps a resume that re-requests forever from hanging the run.
    fn pump_completed_requests(&mut self) -> ProcessEventResult {
        use azul_core::callbacks::Update;

        const MAX_RESUME_ROUNDS: usize = 1024;

        let window_handle = RawWindowHandle::Unsupported;
        let gl_context = OptionGlContextPtr::None;

        let mut result = ProcessEventResult::DoNothing;
        let mut needs_dom_regeneration = false;

        for _ in 0..MAX_RESUME_ROUNDS {
            let completed = crate::request::take_completed();
            if completed.is_empty() {
                break;
            }
            let (changes, update) = {
                let Self {
                    layout_window,
                    window_state,
                    previous_window_state,
                    renderer_resources,
                    system_callbacks,
                    ..
                } = self;
                layout_window.run_completed_requests(
                    completed,
                    &window_handle,
                    &gl_context,
                    Arc::new(SystemStyle::default()),
                    system_callbacks,
                    previous_window_state,
                    window_state,
                    renderer_resources,
                )
            };
            for change in &changes {
                result = result.max(self.apply_user_change(change));
            }
            if matches!(update, Update::RefreshDom | Update::RefreshDomAllWindows) {
                needs_dom_regeneration = true;
            }
        }

        if needs_dom_regeneration {
            result = result.max(ProcessEventResult::ShouldRegenerateDomCurrentWindow);
        }
        result
    }

    /// The web view pump - port of the dll's (`common::webview::pump`) with
    /// the recorder as its backend: placements synced, the ops applied, and
    /// every report (the recorder's, a scenario's simulated ones) dispatched
    /// at its view's node, the answer to a navigation request going back.
    /// Rounds, because a callback's command (`webview_navigate`) makes ops
    /// that make reports; the cap keeps a callback that navigates forever
    /// from hanging the run.
    fn pump_webviews(&mut self) -> ProcessEventResult {
        use azul_core::callbacks::Update;

        const MAX_WEBVIEW_ROUNDS: usize = 64;

        let mut result = ProcessEventResult::DoNothing;
        for _ in 0..MAX_WEBVIEW_ROUNDS {
            self.layout_window.sync_webview_placements();
            for op in self.layout_window.webviews.take_ops() {
                self.webview_recorder.apply(&op);
            }
            let mut reports = self.webview_recorder.take_reports();
            reports.extend(self.layout_window.webviews.take_simulated());
            if reports.is_empty() {
                break;
            }
            for report in reports {
                let now = self.now();
                let event = self.layout_window.webviews.begin_report(&report, &now);
                let dispatched = event.is_some();
                let prevented = if let Some(event) = event {
                    let (r, update, any_prevented, _) = self.dispatch_events_propagated(&[event]);
                    result = result.max(r);
                    if matches!(update, Update::RefreshDom | Update::RefreshDomAllWindows) {
                        result = result.max(ProcessEventResult::ShouldRegenerateDomCurrentWindow);
                    }
                    any_prevented
                } else {
                    false
                };
                let allowed = self
                    .layout_window
                    .webviews
                    .finish_report(&report, dispatched, prevented);
                if let (Some(allow), true) = (allowed, report.request != 0) {
                    self.webview_recorder.decide(report.id, report.request, allow);
                }
            }
        }
        result
    }

    /// Service the redraws a rendered frame asked for (`pending_redraw`), until
    /// the window stops changing.
    ///
    /// The cap is a SAFETY NET for a flag that never clears, not the expected
    /// exit: the scrollbar fade is driven by a monotonic clock, so it always
    /// terminates on its own. Hitting the cap deliberately leaves the state
    /// machine visibly un-settled rather than hanging the run — which is the
    /// outcome `assert_state_machines_idle` exists to report.
    fn pump_pending_redraws(&mut self) {
        const MAX_REDRAW_FRAMES: usize = 4096;
        let mut frames = 0usize;
        while self.pending_redraw && frames < MAX_REDRAW_FRAMES {
            self.render_and_record();
            frames += 1;
        }
    }

    /// Port of the DLL's `dismiss_on_escape` and `dismiss_outside_on_press`
    /// (`process_transient_dismissal`) + the owed focus restore, for the
    /// runner's popups.
    ///
    /// The runner never reconciles transient windows, so a popup a widget
    /// opened (`set_transient_window_open`) is only a FORCED-OPEN node here -
    /// and nothing closed it on Escape: the key ran the default `ClearFocus`
    /// and the next Tab restarted from the first stop. Now a fresh Escape
    /// dismisses every forced-open popup whose policy allows it (the manager
    /// records the focus it owes back), the Escape is SPENT like the DLL's
    /// `consume_keyboard_delta` (no `ClearFocus`), and the owed focus - with
    /// its ring - is handed back at once, unless the user has moved it
    /// (the runner has no "next pass" hook to defer it to).
    ///
    /// A fresh mouse press closes every forced-open popup whose policy is
    /// `outside` / `outside-only`, unless it landed on the popup's ANCHOR
    /// (its parent: the invoker decides about a press on itself, or its
    /// release would re-open it). A popup is laid out as its own window
    /// (`display: none` in its parent), so any other press in this window is
    /// outside it - as in the dll, where the parent sees the press. An inline-
    /// docked or torn-off one is content / a window of its own and stays. The
    /// press is NOT spent: it goes on to whatever it landed on.
    ///
    /// Each dismissed node then gets `ComponentEventFilter::Dismissed`, the
    /// lifecycle event `LayoutWindow::dismiss_transient_window` queues in the
    /// dll (built by the same `create_dismiss_event`, anchored on the node's
    /// parent like a placement), so a widget clears its own `open` flag here
    /// too. Dispatched at once: the runner never drains
    /// `pending_lifecycle_events`. Returns what that dispatch asks for.
    fn dismiss_popups_on_escape_or_outside_press(&mut self) -> ProcessEventResult {
        use azul_core::{
            dom::NodeType,
            transient::{TransientDismiss, TransientDock},
            window::{CursorPosition, VirtualKeyCode},
        };

        let esc = |s: &FullWindowState| {
            s.keyboard_state
                .pressed_virtual_keycodes
                .as_ref()
                .contains(&VirtualKeyCode::Escape)
        };
        let a_button_is_down = |s: &FullWindowState| {
            s.mouse_state.left_down || s.mouse_state.right_down || s.mouse_state.middle_down
        };
        let Some(previous) = self.previous_window_state.as_ref() else {
            return ProcessEventResult::DoNothing;
        };
        let by_escape = esc(&self.window_state) && !esc(previous);
        let by_press = a_button_is_down(&self.window_state) && !a_button_is_down(previous);
        if !by_escape && !by_press {
            return ProcessEventResult::DoNothing;
        }
        let press_at = match self.window_state.mouse_state.cursor_position {
            CursorPosition::InWindow(p) => Some(p),
            _ => None,
        };
        // Each popup's anchor: its parent's rect, the anchor a placement
        // would have had (the dll reports `placement.anchor_rect`). Read
        // before the nodes close, while the parent still has its rect.
        let anchor_of = |lw: &LayoutWindow, node: NodeId| {
            lw.layout_results
                .get(&DomId::ROOT_ID)
                .and_then(|lr| {
                    lr.styled_dom
                        .node_hierarchy
                        .as_container()
                        .get(node)
                        .and_then(azul_core::styled_dom::NodeHierarchyItem::parent_id)
                })
                .and_then(|parent| {
                    lw.get_node_rect_in_viewport(DomNodeId {
                        dom: DomId::ROOT_ID,
                        node: NodeHierarchyItemId::from_crate_internal(Some(parent)),
                    })
                })
                .unwrap_or_else(LogicalRect::zero)
        };
        let on = |rect: LogicalRect| {
            press_at.is_some_and(|p| {
                p.x >= rect.origin.x
                    && p.x <= rect.origin.x + rect.size.width
                    && p.y >= rect.origin.y
                    && p.y <= rect.origin.y + rect.size.height
            })
        };
        let targets: Vec<(NodeId, LogicalRect)> = {
            let lw = &self.layout_window;
            let Some(lr) = lw.layout_results.get(&DomId::ROOT_ID) else {
                return ProcessEventResult::DoNothing;
            };
            let nodes = lr.styled_dom.node_data.as_container();
            lw.transient_windows
                .forced_open_nodes()
                .iter()
                .copied()
                .filter_map(|n| {
                    let Some(NodeType::TransientWindow(cfg)) =
                        nodes.get(n).map(azul_core::dom::NodeData::get_node_type)
                    else {
                        return None;
                    };
                    let anchor = anchor_of(lw, n);
                    let escape_closes = by_escape
                        && matches!(cfg.dismiss, TransientDismiss::Outside | TransientDismiss::Escape);
                    let press_closes = by_press
                        && matches!(
                            cfg.dismiss,
                            TransientDismiss::Outside | TransientDismiss::OutsideOnly
                        )
                        && cfg.dock != TransientDock::Inline
                        && !cfg.torn
                        && !on(anchor);
                    (escape_closes || press_closes).then_some((n, anchor))
                })
                .collect()
        };
        if targets.is_empty() {
            return ProcessEventResult::DoNothing;
        }
        // ==== E1: the `Dismissed` event ====
        let now = self.now();
        let dismissed_events: Vec<azul_core::events::SyntheticEvent> = targets
            .iter()
            .map(|(node, anchor)| {
                azul_core::diff::create_dismiss_event(*node, DomId::ROOT_ID, &now, *anchor)
            })
            .collect();
        for (node, _) in targets {
            // No window is open in the runner, so `dismiss` returns None - its
            // bookkeeping (forced-open released, focus owed, node held
            // dismissed) is what counts.
            drop(self.layout_window.transient_windows.dismiss(node));
        }
        // The Escape is spent (a press is not: it goes on to its target).
        if by_escape {
            let keyboard = self.window_state.keyboard_state.clone();
            if let Some(previous) = self.previous_window_state.as_mut() {
                previous.keyboard_state = keyboard;
            }
        }
        if let Some((target, visible)) = self
            .layout_window
            .transient_windows
            .take_pending_focus_restore()
        {
            let now = self.layout_window.focus_manager.get_focused_node().copied();
            if now.is_none() || now == Some(target) {
                self.layout_window
                    .focus_manager
                    .set_focused_node_with_visibility(Some(target), visible);
            }
        }
        // The widgets hear it (a `Dismissed` handler clears its `open` flag).
        let (result, update, _, _) = self.dispatch_events_propagated(&dismissed_events);
        if matches!(
            update,
            azul_core::callbacks::Update::RefreshDom
                | azul_core::callbacks::Update::RefreshDomAllWindows
        ) {
            result.max(ProcessEventResult::ShouldRegenerateDomCurrentWindow)
        } else {
            result
        }
    }

    /// Port of `PlatformWindow::process_window_events`
    /// (`dll/src/desktop/shell2/common/event.rs`) — the state-diff pass, and the
    /// thing `FrameReport::relayout_iterations` counts.
    ///
    /// The DLL records `max(depth + 1)` in an observability wrapper around this
    /// function and sets `hit_depth_cap` when the recursion is broken off at
    /// `MAX_EVENT_RECURSION_DEPTH`. Both are ported here VERBATIM, because the
    /// number an assertion reads has to mean the same thing in both hosts:
    ///
    /// * `0` — no event pass ran at all. That is what an idle frame looks like: a clock tick with
    ///   no state delta produces a repaint and nothing else.
    /// * `1` — one pass, converged.
    /// * `>1` — the pass had to be re-entered (a callback changed state that raised new events);
    ///   this is the invalidation-loop signal.
    ///
    /// Before this existed the runner hard-coded `1` inside the
    /// `ModifyWindowState` arm, so an idle frame reported the same number as a
    /// converged event pass and `assert_work_bounded` could not tell "no work"
    /// from "one pass of work".
    ///
    /// The pass itself mirrors the DLL's ordering: determine events → `:hover`
    /// restyle → user callbacks → click-to-focus → keyboard default action →
    /// focus events → re-entry. It used to run ONLY the keyboard branch, which
    /// is why no pointer op could focus a node headlessly.
    fn process_window_events(&mut self, depth: usize) -> ProcessEventResult {
        let result = self.process_window_events_inner(depth);
        if depth == 0 {
            self.layout_window.forget_what_the_pass_told();
        }
        result
    }

    /// Inner implementation of [`Self::process_window_events`].
    fn process_window_events_inner(&mut self, depth: usize) -> ProcessEventResult {
        #[allow(clippy::cast_possible_truncation)]
        let depth_u32 = depth as u32;
        self.layout_window.sync_frame_report();
        let r = &mut self.layout_window.frame_report;
        r.relayout_iterations = r.relayout_iterations.max(depth_u32 + 1);

        if depth >= MAX_EVENT_RECURSION_DEPTH {
            // The DLL log_warn's here and returns; the flag is what turns that
            // silent cap into a red assertion.
            self.layout_window.frame_report.hit_depth_cap = true;
            return ProcessEventResult::DoNothing;
        }

        // The gamepad half of the shells' capability pump, at the same point:
        // the snapshots the controller backend parked are folded in before
        // determination, so the events they raise fire in this pass.
        if depth == 0 {
            self.drain_gamepad_states();
        }

        // ── 0. ESCAPE / AN OUTSIDE PRESS DISMISSES POPUPS (port of the DLL's
        // `dismiss_on_escape` / `dismiss_outside_on_press` in
        // `process_transient_dismissal`, which runs before determination).
        // What the popups' `Dismissed` handlers ask for is this pass's too.
        let dismissal = if depth == 0 {
            self.dismiss_popups_on_escape_or_outside_press()
        } else {
            ProcessEventResult::DoNothing
        };

        // ── 1. EVENT DETERMINATION ───────────────────────────────────────
        //
        // `determine_all_events` is the ONLY thing that turns a window-state
        // delta into events. It reads the pointer target off the hover
        // manager, which the callers of this pass (`ModifyWindowState`,
        // `QueueWindowStateSequence`, `RequestHitTestUpdate`) fill in via
        // `update_hit_test_at` — exactly as the DLL's platform layer does
        // before calling `process_window_events`.
        let previous_state = self
            .previous_window_state
            .clone()
            .unwrap_or_else(|| self.window_state.clone());
        let timestamp = self.now();
        let wheel_delta = self.layout_window.scroll_manager.pending_wheel_event;
        let mut synthetic_events = {
            let lw = &self.layout_window;
            let providers: Vec<&dyn azul_core::events::EventProvider> = vec![
                &lw.text_input_manager,
                &lw.sensor_manager,
                &lw.gamepad_manager,
                &lw.geolocation_manager,
                &lw.permission_manager,
                &lw.biometric_manager,
                &lw.keyring_manager,
                &lw.clipboard_manager,
                // The start and the end of a scroll gesture (`ScrollStart` / `ScrollEnd`).
                &lw.scroll_manager,
                // An input method's composition (`CompositionStart` / `Update` / `End`).
                &lw.text_edit_manager,
                &lw.media_session_manager,
                // Media playback (11c) — the six media events fire from here.
                &lw.media_player_manager,
                // The system's style changed (`set_system_accessibility` and the like).
                &lw.system_style_notice,
            ];
            azul_layout::event_determination::determine_all_events(
                &self.window_state,
                &previous_state,
                &lw.hover_manager,
                &lw.focus_manager,
                &lw.file_drop_manager,
                Some(&lw.gesture_drag_manager),
                &providers,
                wheel_delta,
                self.layout_window.scroll_manager.pending_wheel_seat,
                timestamp,
            )
        };
        // The hover change of the pointer's last hit test is told by this
        // pass (the events above). The passes that follow without a new hit
        // test must not tell it again: the shells' pass marks it the same
        // way (`process_window_events_inner`, audit A6-09).
        self.layout_window
            .hover_manager
            .mark_hover_changes_delivered();

        // THE POINTER CAPTURES: the explicit one a node asked for (`CallbackInfo::capture_pointer`) and the press-target
        // capture (the node a button was pressed on gets that button's release even when the pointer released
        // elsewhere), in the one body the shells call (`LayoutWindow::apply_input_captures`, `input_capture.rs`). A pointer
        // click ran no handler in this harness while the device was fine, once, because `press_targets` stayed empty here
        // (the step had not been ported); the capture a widget stored (`CallbackChange::CapturePointer`) was never applied
        // here either, so a scenario's drag that left the node's box stopped following the mouse. Called, not copied: the
        // order of the two steps decides how many releases a capturing node hears.
        self.layout_window.apply_input_captures(&mut synthetic_events);

        // Clear the one-shot pending-event flags now that this pass has
        // collected them — one event per change, not one per frame (the DLL
        // does this at the same point, right after determination).
        {
            let lw = &mut self.layout_window;
            lw.file_drop_manager.mark_events_delivered();
            lw.system_style_notice.clear_pending_event();
            lw.sensor_manager.clear_pending_event();
            lw.gamepad_manager.clear_pending_event();
            // A connect or an unplug is one event each; left queued, it
            // would fire again in every later pass (the shells drain it here too).
            drop(lw.gamepad_manager.take_pending_hotplug());
            lw.geolocation_manager.clear_pending_event();
            lw.permission_manager.clear_pending_changed();
            lw.biometric_manager.clear_pending_event();
            lw.keyring_manager.clear_pending_event();
            lw.clipboard_manager.clear_pending_event();
            // One start and one end per gesture: `get_pending_events` takes `&self`.
            lw.scroll_manager.pending_scroll_phase.clear();
            // One CompositionStart / Update / End per IME step, as in the DLL:
            // a phase left queued would fire again on every later pass.
            lw.text_edit_manager.tell_composition_steps();
            lw.gesture_drag_manager.clear_pen_event_pending();
            lw.gesture_drag_manager.clear_native_gesture();
            lw.gesture_drag_manager.note_pinch_dispatched();
            lw.media_player_manager.clear_pending_event();
        }

        if synthetic_events.is_empty() {
            return dismissal;
        }
        // As in the shells' pass, and before the callbacks: one of them may show its own tip.
        self.layout_window.tooltip.note_events(&synthetic_events);

        let mut result = dismissal;

        // ── 2. `:hover` AND `:active` ────────────────────────────────────
        // The targets of THIS pass, restyled now so pure-CSS rules take effect without a DOM
        // regeneration: the shells' own function.
        result = result.max(self.layout_window.show_pointer_states(&synthetic_events));

        // The hit test the callbacks (and the click-to-focus pass below) see.
        let hit_test_for_dispatch = self
            .layout_window
            .hover_manager
            .get_current(&azul_layout::managers::hover::InputPointId::Mouse)
            .cloned();

        // The shells latch the press point before interpreting the event. The anchor, not the
        // current pointer, identifies a selection drag and its autoscroll box.
        crate::drag_autoscroll::latch_press_anchor(
            &mut self.layout_window,
            self.window_state.mouse_state.left_down,
            self.window_state.mouse_state.cursor_position.get_position(),
            crate::drag_autoscroll::finger_is_down(self.window_state.touch_state.touch_points.as_ref()),
            hit_test_for_dispatch.as_ref(),
        );

        // ── 2b. PRE-CALLBACK INPUT INTERPRETER ───────────────────────────
        //
        // Port of the DLL's `pre_filter` step (`event.rs`: build
        // `InputInterpreterInfo`, call `layout_window.input_interpreter`, then
        // apply the resulting pre-callback `SystemChange`s BEFORE user dispatch).
        // THIS STAGE DID NOT EXIST: the runner derived the KeyDown event but
        // never ran the interpreter, so the keyboard editing ops it produces —
        // arrow-key caret movement and Backspace/Delete
        // (`SystemChange::ApplySelectionOp`) — were silently dropped. Every
        // keyboard-delete e2e test only passed because the `key_down` op used to
        // shortcut Backspace/Delete straight to the C-API `delete_backward`; once
        // that shortcut is removed to match native macOS, the real path has to
        // run here. We apply `ApplySelectionOp` (arrows / Backspace / Delete) via
        // the same `apply_selection_op` the DLL's arm calls, and the click, the
        // drag, undo, redo and select-all the same way; the changes below that
        // arm that are not ported are listed where the match ends.
        let pre_filter_system_changes;
        {
            use azul_core::events::{InputInterpreterInfo, InputInterpreterState, SystemChange};
            let pre_filter = {
                let lw = &self.layout_window;
                // The other seats' focus, so a seat's key resolves against
                // its own field here too (9b-ii-a-i-d-iv).
                let seat_focus =
                    azul_core::events::seat_focus_of_events(&synthetic_events, &lw.focus_manager);
                let info = InputInterpreterInfo {
                    seat_focus: &seat_focus,
                    events: &synthetic_events,
                    hit_test: hit_test_for_dispatch.as_ref(),
                    keyboard_state: &self.window_state.keyboard_state,
                    mouse_state: &self.window_state.mouse_state,
                    state: InputInterpreterState {
                        focused_node: lw.focus_manager.get_focused_node().copied(),
                        // Mirrors the dll shell: only a text-editing focus
                        // claims the arrow keys; every other focused widget
                        // gets to see them.
                        focus_is_editable: lw
                            .focus_manager
                            .get_focused_node()
                            .and_then(|f| {
                                let node = f.node.into_crate_internal()?;
                                let lr = lw.layout_results.get(&f.dom)?;
                                Some(crate::solver3::getters::is_node_contenteditable_inherited(
                                    &lr.styled_dom,
                                    node,
                                ))
                            })
                            .unwrap_or(false),
                        click_count: 1,
                        drag_start_position: lw.text_selection_drag_anchor,
                        has_selection: lw
                            .text_edit_manager
                            .multi_cursor
                            .as_ref()
                            .is_some_and(|mc| {
                                mc.selections.iter().any(|s| {
                                    matches!(
                                        &s.selection,
                                        azul_core::selection::Selection::Range(_)
                                    )
                                })
                            }),
                        // Mirrors the dll shell: a focus with a Paste
                        // callback (a terminal) asks for the paste chord.
                        focus_hears_paste: lw
                            .focus_manager
                            .get_focused_node()
                            .and_then(|f| {
                                let node = f.node.into_crate_internal()?;
                                let lr = lw.layout_results.get(&f.dom)?;
                                Some(crate::solver3::getters::node_has_callback_for(
                                    &lr.styled_dom,
                                    node,
                                    azul_core::dom::EventFilter::Focus(
                                        azul_core::events::FocusEventFilter::Paste,
                                    ),
                                ))
                            })
                            .unwrap_or(false),
                    },
                };
                azul_core::events::default_input_interpreter(&info)
            };
            for change in &pre_filter.system_changes {
                match change {
                    SystemChange::ApplySelectionOp {
                        target,
                        op,
                        seat_id,
                    } => {
                        if self
                            .layout_window
                            .apply_selection_op_for_seat(*seat_id, *target, op)
                        {
                            // (It put what it changed into the list.)
                            result = result.max(ProcessEventResult::ShouldReRenderCurrentWindow);
                        }
                    }
                    // The press places its caret after its callbacks, unless one stopped it.
                    change
                        if azul_core::events::is_vetoable_press_default(
                            change,
                            &pre_filter.system_changes,
                        ) => {}
                    SystemChange::TextSelectionClick {
                        position,
                        timestamp,
                    } => {
                        result = result.max(self.apply_text_selection_click(*position, timestamp));
                    }
                    SystemChange::TextSelectionDrag {
                        start_position,
                        current_position,
                    } => {
                        result =
                            result.max(self.apply_text_selection_drag(*start_position, *current_position));
                    }
                    // The dll's `UndoTextEdit` / `RedoTextEdit` arms, through
                    // the same `LayoutWindow` body (EVENTS7). The primary's
                    // undo keys are default actions now (below); this is the
                    // change for whatever still asks for it directly.
                    SystemChange::UndoTextEdit { target } => {
                        if self.layout_window.undo_text_edit(azul_core::window::PRIMARY_POINTER_SEAT, *target) {
                            result = result
                                .max(ProcessEventResult::ShouldUpdateDisplayListCurrentWindow);
                        }
                    }
                    SystemChange::RedoTextEdit { target } => {
                        if self.layout_window.redo_text_edit(azul_core::window::PRIMARY_POINTER_SEAT, *target) {
                            result = result
                                .max(ProcessEventResult::ShouldUpdateDisplayListCurrentWindow);
                        }
                    }
                    // Ctrl/Cmd+A: every block of the focused editing host,
                    // through the body the shells apply the shortcut with. The
                    // arm did not exist, so the shortcut of a scenario selected no
                    // text and the caret stayed a caret.
                    SystemChange::SelectAllText => {
                        if self.layout_window.select_all_in_focus() {
                            result = result
                                .max(ProcessEventResult::ShouldUpdateDisplayListCurrentWindow);
                        }
                    }
                    SystemChange::StartAutoScrollTimer => {
                        result = result.max(self.start_autoscroll_timer());
                    }
                    SystemChange::StopAutoScrollTimer => {
                        result = result.max(self.stop_autoscroll_timer());
                    }
                    // Still unported: AddCursorAtClick (Cmd+click multi-cursor)
                    // and the clipboard trio (deferred post-callback in the DLL).
                    _ => {}
                }
            }
            pre_filter_system_changes = pre_filter.system_changes;
        }

        // ── 3. USER CALLBACK DISPATCH (W3C capture → target → bubble) ────
        let old_focus = self.layout_window.focus_manager.get_focused_node().copied();
        let (changes_result, callback_update, prevent_default, scroll_prevented) =
            self.dispatch_events_propagated(&synthetic_events);
        crate::drag_autoscroll::end_vetoed_press(
            &mut self.layout_window,
            &pre_filter_system_changes,
            prevent_default,
            crate::drag_autoscroll::holds_a_press(&synthetic_events),
        );
        result = result.max(changes_result);

        // ── 3a. THE DRAG A POINTER STARTED OR ENDED ───────────────────────
        // After the callbacks, as the dll's "Auto-activate node drag" block: a `DragStart` activates the drag (a draggable node, else a
        // window drag), a `DragEnd` lets it go.
        result = result.max(self.apply_drag_events(&synthetic_events));

        // The wheel delta has now been delivered; clear it so no later pass
        // re-fires a stale Scroll event.
        //
        // THE WHEEL HAS ONE CONSUMER (the DLL does the same, shell2/common/
        // event.rs): a `Scroll` callback that vetoed the default claimed the
        // gesture, so the container scroll queued at ingress must be taken
        // back — otherwise the widget's answer is ADDED to the page scroll
        // instead of replacing it.
        if scroll_prevented {
            self.layout_window
                .scroll_manager
                .cancel_queued_scroll_input();
        }
        self.layout_window
            .scroll_manager
            .forget_queued_scroll_input();
        self.layout_window.scroll_manager.pending_wheel_event = None;

        let should_recurse = matches!(
            callback_update,
            azul_core::callbacks::Update::RefreshDom
                | azul_core::callbacks::Update::RefreshDomAllWindows
        );
        if should_recurse {
            result = result.max(ProcessEventResult::ShouldRegenerateDomCurrentWindow);
        }

        // ── 3b. POST-CALLBACK TEXT INPUT ─────────────────────────────────
        //
        // Port of the DLL's `post_callback_filter_system_changes` →
        // `SystemChange::ApplyPendingTextInput` → `ApplyTextChangeset` tail.
        // The DECISION is not re-derived here: the same `azul_core` function
        // both hosts call answers it.
        //
        // THIS STAGE DID NOT EXIST. Text recorded but not yet applied — which
        // is what a native shell has at this point in the pass, because it
        // calls `record_text_input` BEFORE running the pass — was never landed
        // by this host, and a callback's `prevent_default()` never killed a
        // recorded edit either. The e2e corpus could reach text only through
        // `CallbackChange::CreateTextInput`, whose own arm records, dispatches
        // and applies in one go; a KeyDown handler's veto is structurally
        // invisible to that shape, so no scenario could express the thing every
        // shell does on every keystroke.
        {
            use azul_core::events::SystemChange;

            let new_focus_now = self.layout_window.focus_manager.get_focused_node().copied();
            let post_changes = azul_core::events::post_callback_filter_system_changes(
                prevent_default,
                &pre_filter_system_changes,
                old_focus,
                new_focus_now,
            );
            for change in &post_changes {
                match change {
                    SystemChange::TextSelectionClick {
                        position,
                        timestamp,
                    } => {
                        result = result.max(self.apply_text_selection_click(*position, timestamp));
                    }
                    SystemChange::TextSelectionDrag {
                        start_position,
                        current_position,
                    } => {
                        result =
                            result.max(self.apply_text_selection_drag(*start_position, *current_position));
                    }
                    SystemChange::StartAutoScrollTimer => {
                        result = result.max(self.start_autoscroll_timer());
                    }
                    SystemChange::StopAutoScrollTimer => {
                        result = result.max(self.stop_autoscroll_timer());
                    }
                    SystemChange::ScrollSelectionIntoView => {
                        if self.layout_window.reveal_selection_for_input() {
                            result = result.max(ProcessEventResult::ShouldUpdateDisplayListCurrentWindow);
                        }
                    }
                    SystemChange::SetFocus {
                        new_focus,
                        old_focus,
                        moved_by,
                    } => {
                        result = result.max(self.set_focus(*new_focus, *old_focus, *moved_by));
                    }
                    _ => {}
                }
            }
            if post_changes
                .iter()
                .any(|c| matches!(c, SystemChange::ApplyPendingTextInput))
            {
                // The shells' tail, not a port of it: land the pending
                // edits and reveal the caret only when one landed.
                let landed = self.layout_window.apply_pending_text_and_reveal();
                result = result.max(landed.event_result());
            } else if prevent_default {
                // A vetoed edit must DIE, not wait: the pending record would
                // otherwise survive into the next pass, whose unconditional
                // apply would land the vetoed character late.
                self.layout_window.text_input_manager.clear_changeset();
            }
        }

        // ── 4. MOUSE CLICK-TO-FOCUS (W3C default action) ─────────────────
        // The deepest focusable ancestor of the deepest hit node takes focus
        // on MouseDown. This is the default action that makes `click` able to
        // focus anything at all — before the hit tester was wired, the ONLY
        // way to move focus headlessly was Tab.
        let mut mouse_click_focus_changed = false;
        if !prevent_default
            && synthetic_events
                .iter()
                .any(|e| e.event_type == azul_core::events::EventType::MouseDown)
        {
            // ONE rule, shared with the dll (9g-ii-e-ii): the nearest focusable
            // ancestor of the FRONT-MOST hit, along its event path - its own
            // DOM, then on through the node hosting a VirtualView page (user
            // ruling 2026-10-03). This used to walk every hit DOM and let the
            // last focusable win, so a focusable node merely UNDER a
            // VirtualView page took a click meant for the page.
            // The hit test of the seat that PRESSED (9b-ii-c): a second
            // cursor's press focuses what is under the second cursor, not
            // what the primary happens to hover.
            let press_seat = synthetic_events
                .iter()
                .find(|e| e.event_type == azul_core::events::EventType::MouseDown)
                .map_or(
                    azul_core::window::PRIMARY_POINTER_SEAT,
                    azul_layout::managers::hover::seat_of_event,
                );
            let hit_for_focus = if press_seat == azul_core::window::PRIMARY_POINTER_SEAT {
                hit_test_for_dispatch.clone()
            } else {
                self.layout_window
                    .hover_manager
                    .get_current(&azul_layout::managers::hover::InputPointId::for_seat(
                        press_seat,
                    ))
                    .cloned()
            };
            let clicked_focusable_node = hit_for_focus.as_ref().and_then(|hit_test| {
                let results = &self.layout_window.layout_results;
                let virtual_views = &self.layout_window.virtual_view_manager;
                crate::managers::hover::focusable_under_pointer(
                    hit_test,
                    |dom_id, nid| {
                        results.get(&dom_id).is_some_and(|lr| {
                            lr.styled_dom
                                .node_data
                                .as_container()
                                .get(nid)
                                .is_some_and(azul_core::dom::NodeData::is_focusable)
                        })
                    },
                    |dom_id, nid| {
                        results
                            .get(&dom_id)
                            .and_then(|lr| lr.styled_dom.event_parent_of(nid))
                    },
                    // Past a `VirtualView` page's root the walk goes on at
                    // its host (user ruling 2026-10-03).
                    |dom_id| virtual_views.host_of_nested_dom(dom_id),
                )
            });

            if press_seat != azul_core::window::PRIMARY_POINTER_SEAT {
                // The DLL's `SystemChange::SetSeatFocus` (9b-ii-a-i-d-iv): a second
                // seat's press moves ITS focus onto the focusable under ITS
                // cursor, or to nothing; the primary's focus, caret and ring
                // are untouched.
                //
                // Through `set_seat_focus` rather than a second copy of its
                // body, which is why this was broken: the copy moved the seat's
                // focus and scrolled it into view but never ran the
                // `:seat-focus` restyle the method carries, so a seat's CLICK
                // changed focus without restyling anything and only the
                // `set_seat_focus` OP could make the pseudo-class paint.
                let seat_old = self
                    .layout_window
                    .focus_manager
                    .focused_node_for(press_seat);
                if seat_old != clicked_focusable_node {
                    result = result.max(self.set_seat_focus(press_seat, clicked_focusable_node));
                }
            } else if let Some(new_focus_target) = clicked_focusable_node {
                if old_focus.and_then(|f| f.node.into_crate_internal())
                    != new_focus_target.node.into_crate_internal()
                {
                    result = result.max(self.set_focus(Some(new_focus_target), old_focus, FocusMovedBy::PressOrApp));
                    mouse_click_focus_changed = true;
                }
            } else if old_focus.is_some() {
                // Mirror of the DLL: a mousedown that reached no focusable node
                // BLURS (`None` is a legitimate focus target) - except on a
                // scrollbar, which keeps focus like a browser's.
                let on_scrollbar = hit_test_for_dispatch.as_ref().is_some_and(|ht| {
                    ht.hovered_nodes
                        .values()
                        .any(|h| !h.scrollbar_hit_test_nodes.is_empty())
                });
                if !on_scrollbar {
                    result = result.max(self.set_focus(None, old_focus, FocusMovedBy::PressOrApp));
                    mouse_click_focus_changed = true;
                }
            }
        }

        // ── 5. KEYBOARD DEFAULT ACTIONS (Tab / Shift+Tab / Escape) ───────
        // Gated on a KeyDown in THIS pass, like the DLL. Before that gate
        // existed the runner re-ran the action on every recursion level, so a
        // single Tab walked the focus ring MAX_EVENT_RECURSION_DEPTH times and
        // set `hit_depth_cap` on every key press (it only produced the right
        // answer because 7 steps over 3 focusables is a net +1).
        let mut default_action_focus_changed = if !prevent_default
            && synthetic_events
                .iter()
                .any(|e| e.event_type == azul_core::events::EventType::KeyDown)
        {
            let (r, changed) = self.run_keyboard_default_action(&synthetic_events);
            result = result.max(r);
            changed
        } else {
            false
        };

        // ── 5b. GAMEPAD D-PAD DEFAULT ACTION (spatial focus) ─────────────
        // Port of the shells' arm: the buttons that went DOWN since the last
        // pass are drained every pass, vetoed or not, so a press a callback
        // prevented does not fire late in a later pass.
        let gamepad_pressed = self.layout_window.gamepad_manager.take_pending_pressed();
        if !prevent_default && gamepad_pressed != 0 {
            let (r, changed) = self.run_gamepad_default_action(gamepad_pressed, old_focus);
            result = result.max(r);
            default_action_focus_changed |= changed;
        }

        // ── 6. FOCUS EVENTS + RE-ENTRY ───────────────────────────────────
        if (default_action_focus_changed || mouse_click_focus_changed)
            && depth + 1 < MAX_EVENT_RECURSION_DEPTH
        {
            let new_focus = self.layout_window.focus_manager.get_focused_node().copied();

            // Collapse any selection: standard UI behaviour on focus change.
            self.layout_window.collapse_the_selection_beside_the_focus();

            let now = self.now();
            let mut focus_events = Vec::new();
            if let Some(old_node) = old_focus {
                focus_events.push(azul_core::events::SyntheticEvent::new(
                    azul_core::events::EventType::Blur,
                    azul_core::events::EventSource::User,
                    old_node,
                    now.clone(),
                    azul_core::events::EventData::None,
                ));
                // Goes up to the boxes around the field, as in the shell's windows.
                focus_events.push(azul_core::events::SyntheticEvent::new(
                    azul_core::events::EventType::FocusOut,
                    azul_core::events::EventSource::User,
                    old_node,
                    now.clone(),
                    azul_core::events::EventData::None,
                ));
            }
            if let Some(new_node) = new_focus {
                focus_events.push(azul_core::events::SyntheticEvent::new(
                    azul_core::events::EventType::Focus,
                    azul_core::events::EventSource::User,
                    new_node,
                    now.clone(),
                    azul_core::events::EventData::None,
                ));
                focus_events.push(azul_core::events::SyntheticEvent::new(
                    azul_core::events::EventType::FocusIn,
                    azul_core::events::EventSource::User,
                    new_node,
                    now,
                    azul_core::events::EventData::None,
                ));
            }
            if !focus_events.is_empty() {
                let (focus_result, focus_update, _, _) =
                    self.dispatch_events_propagated(&focus_events);
                result = result.max(focus_result);
                if matches!(
                    focus_update,
                    azul_core::callbacks::Update::RefreshDom
                        | azul_core::callbacks::Update::RefreshDomAllWindows
                ) {
                    result = result.max(ProcessEventResult::ShouldRegenerateDomCurrentWindow);
                }
            }

            // CRITICAL (verbatim from the DLL): advance the sync baseline
            // BEFORE recursing, or the SAME MouseDown / Tab is re-detected at
            // depth+1 and its default action fires again on every level.
            self.previous_window_state = Some(self.window_state.clone());
            result = result.max(self.process_window_events(depth + 1));
        } else if should_recurse && depth + 1 < MAX_EVENT_RECURSION_DEPTH {
            self.previous_window_state = Some(self.window_state.clone());
            result = result.max(self.process_window_events(depth + 1));
        }

        // Post-commit text notifications, drained at the end of this pass
        // like every other pass kind (port of the DLL's pass-end law).
        result = result.max(self.dispatch_text_notifications());

        // Finalize pending focus changes (caret init for contenteditable) —
        // the DLL's end-of-pass `SystemChange::FinalizePendingFocusChanges`.
        self.layout_window.finalize_pending_focus_changes();
        if depth == 0 {
            self.sync_tooltip();
        }

        // DELIBERATE DEVIATION, floored not faithful: the DLL returns `result`
        // as-is, so a pass whose events changed nothing observable returns
        // DoNothing and the shell skips the frame. This host's damage
        // machinery is fed by `render_and_record` (see `Runner::service`), and
        // an event pass that produced no frame at all leaves the frame report
        // describing the PREVIOUS op. Flooring at "repaint" costs an extra
        // no-damage render and never hides one.
        result.max(ProcessEventResult::ShouldReRenderCurrentWindow)
    }

    /// A NON-primary seat's focus move (9b-ii-a-i-d): the same body as the
    /// `SetSeatFocusTarget` arm minus the resolution - move only that seat's
    /// entry, scroll it into view and restyle `:seat-focus`. No caret arming
    /// and no `:focus` restyle: the text-edit session stays the primary's
    /// (9b-ii-a-i-d-ii) and `:focus` is the primary's pseudo-class alone.
    fn set_seat_focus(&mut self, seat: u64, new_focus: Option<DomNodeId>) -> ProcessEventResult {
        use azul_layout::managers::scroll_into_view::ScrollIntoViewOptions;
        let now = self.now();
        let lw = &mut self.layout_window;
        let old_focus = lw.focus_manager.focused_node_for(seat);
        lw.focus_manager.set_focused_node_for(seat, new_focus);
        if let Some(n) = new_focus {
            lw.scroll_node_into_view(n, ScrollIntoViewOptions::nearest(), now);
        }
        // `:seat-focus` (9b-ii-a-i-d-iii-a): the same restyle the primary's
        // `:focus` gets, on the seat's own pseudo-class, and only while no
        // OTHER seat still focuses the node that lost this seat.
        let result = apply_seat_focus_restyle(lw, old_focus, new_focus);
        result.max(ProcessEventResult::ShouldReRenderCurrentWindow)
    }

    /// Port of the DLL's `apply_system_change(SystemChange::SetFocus { .. })`:
    /// move focus, scroll the new node into view, and apply the `:focus`
    /// restyle so focus styling lands on THIS frame instead of the next resize.
    fn set_focus(
        &mut self,
        new_focus: Option<DomNodeId>,
        old_focus: Option<DomNodeId>,
        moved_by: FocusMovedBy,
    ) -> ProcessEventResult {
        let now = self.now();
        let window_state = self.window_state.clone();
        let lw = &mut self.layout_window;
        // BEFORE the restyle below, which is what rebuilds the display list the
        // focus ring is emitted into - see the dll's `SystemChange::SetFocus`.
        let action = lw.move_focus(new_focus, moved_by, &window_state, now);
        drive_the_caret_timer(lw, action);

        let mut result = ProcessEventResult::ShouldReRenderCurrentWindow;
        // DOM + node, as in the dll: the same index in another DOM is a
        // different node.
        if old_focus != new_focus {
            result = result.max(apply_focus_restyle(lw, old_focus, new_focus));
        }
        result
    }

    /// The DLL's `tell_recorded_text`: the callbacks of its field hear of the text that was just recorded before it
    /// lands, whoever recorded it: they read what will stand there, and may veto it. Several texts wait: the pass told
    /// the oldest, and the others are told when they have landed ([`LayoutWindow::apply_text_changeset`]).
    fn tell_recorded_text(&mut self) -> (ProcessEventResult, RecordedText) {
        use azul_core::{callbacks::Update, events::EventProvider};

        let now = self.now();
        let waiting = &self.layout_window.text_input_manager;
        if waiting.pending_changesets.len() != 1 {
            return (ProcessEventResult::DoNothing, RecordedText::Accepted);
        }
        let events = waiting.get_pending_events(now);
        let (mut result, update, vetoed, _) = self.dispatch_events_propagated(&events);
        if matches!(update, Update::RefreshDom | Update::RefreshDomAllWindows) {
            result = result.max(ProcessEventResult::ShouldRegenerateDomCurrentWindow);
        }
        if !vetoed {
            return (result, RecordedText::Accepted);
        }
        // No later pass may land it.
        self.layout_window.text_input_manager.clear_changeset();
        (result, RecordedText::Vetoed)
    }

    /// Port of `PlatformWindow::dispatch_events_propagated`
    /// (`dll/src/desktop/shell2/common/event.rs`): plan the callback
    /// invocations for a batch of `SyntheticEvent`s using the W3C
    /// capture→target→bubble model, invoke them, then apply every
    /// `CallbackChange` they produced through [`Runner::apply_user_change`].
    ///
    /// Returns `(max ProcessEventResult, merged Update, any preventDefault)`.
    /// `preventDefault` is what suppresses the click-to-focus and keyboard
    /// default actions above, so this cannot be short-circuited to "no
    /// callbacks exist in an XML mount" — a scenario that mounts a component
    /// carrying callbacks would then silently take the default action anyway.
    #[allow(clippy::too_many_lines)]
    /// Port of the DLL's `dispatch_text_notifications`: deliver the `Input`
    /// (edits committed outside the text-input record pipeline) and
    /// `TextChanged` (every landed edit, after the commit) notifications a
    /// pass left in the layout window. Every pass that can commit text ends
    /// with this - the event pass AND `service`, whose ops (`text_input`,
    /// `key_down`) commit through `apply_user_change` without ever entering
    /// the event pass; before, `TextChanged` never fired for a scripted
    /// keystroke while it fired for a platform one.
    fn dispatch_text_notifications(&mut self) -> ProcessEventResult {
        use azul_core::{
            callbacks::Update,
            events::{EventSource, EventType, SyntheticEvent},
        };

        let mut result = ProcessEventResult::DoNothing;
        let (edited, changed) = self.layout_window.take_text_events();
        let now = self.now();
        for (event_type, targets) in [
            (EventType::Input, edited),
            (EventType::TextChanged, changed),
        ] {
            if targets.is_empty() {
                continue;
            }
            let events: Vec<_> = targets
                .into_iter()
                .map(|(node, data)| {
                    SyntheticEvent::new(event_type, EventSource::User, node, now.clone(), data)
                })
                .collect();
            let (dispatch_result, update, _, _) = self.dispatch_events_propagated(&events);
            result = result.max(dispatch_result);
            if matches!(update, Update::RefreshDom | Update::RefreshDomAllWindows) {
                result = result.max(ProcessEventResult::ShouldRegenerateDomCurrentWindow);
            }
        }
        if let Some(edit) = self.layout_window.take_document_edit_notification(now) {
            let (dispatch_result, update, _, _) = self.dispatch_events_propagated(&[edit]);
            result = result.max(dispatch_result);
            if matches!(update, Update::RefreshDom | Update::RefreshDomAllWindows) {
                result = result.max(ProcessEventResult::ShouldRegenerateDomCurrentWindow);
            }
        }
        result
    }

    fn dispatch_events_propagated(
        &mut self,
        events: &[azul_core::events::SyntheticEvent],
    ) -> (ProcessEventResult, azul_core::callbacks::Update, bool, bool) {
        use azul_core::{
            callbacks::{CoreCallbackData, Update},
            events::EventFilter,
            id::NodeId as CoreNodeId,
        };

        struct PlannedInvocation {
            dom_id: DomId,
            node_id: NodeId,
            callback_data: CoreCallbackData,
            /// Which event this callback answers: a `preventDefault` vetoes
            /// THIS event's default action and nothing else in the pass.
            event_type: azul_core::events::EventType,
            /// Whose event it is: the callback reads the caret of that keyboard.
            seat_id: u64,
            /// The event's index in `events`: propagation is controlled per
            /// event (the dll's dispatcher does the same).
            event_index: usize,
        }

        self.layout_window.sound_the_press(events);
        self.record_the_sounds();

        // Phase 1 — build the dispatch plan (read-only over the layout window).
        let planned_callbacks: Vec<PlannedInvocation> = {
            let lw = &self.layout_window;
            let focused_node = lw.focus_manager.get_focused_node().copied();
            let mut planned = Vec::new();

            for (event_index, event) in events.iter().enumerate() {
                let event_filters =
                    azul_core::events::event_type_to_filters(event.event_type, &event.data);

                for filter in &event_filters {
                    match filter {
                        // FocusIn and FocusOut say "this element or one inside it": the box around a
                        // field hears them too.
                        EventFilter::Hover(_)
                        | EventFilter::Focus(
                            azul_core::events::FocusEventFilter::FocusIn
                            | azul_core::events::FocusEventFilter::FocusOut,
                        ) => {
                            // The shell's plan (core's, one for both): along the
                            // path that goes on past a `VirtualView` page's root
                            // at its host; a key along the hovered node's path
                            // too (`event_pointer_target`).
                            let layout_results = &lw.layout_results;
                            let virtual_views = &lw.virtual_view_manager;
                            let reached = azul_core::events::hover_callbacks_along_paths(
                                event,
                                *filter,
                                lw.event_pointer_target(event),
                                &|dom| layout_results.get(&dom).map(|lr| &lr.styled_dom),
                                &|dom| virtual_views.host_of_nested_dom(dom),
                            );
                            for (at, callback_data) in reached {
                                let Some(node_id) = at.node.into_crate_internal() else {
                                    continue;
                                };
                                planned.push(PlannedInvocation {
                                    dom_id: at.dom,
                                    node_id,
                                    callback_data,
                                    event_type: event.event_type,
                                    seat_id: azul_layout::managers::hover::seat_of_event(event),
                                    event_index,
                                });
                            }
                        }
                        EventFilter::Focus(_) => {
                            // Focus events fire on the focused node only -
                            // except the focus TRANSITION itself, which names
                            // its node: `Blur` / `FocusOut` / `Change` are aimed
                            // at the node that just LOST focus, `Focus` /
                            // `FocusIn` at the one that gained it, and by the
                            // time they are dispatched the focus manager
                            // already points at the new node. (Mirror of the
                            // shell's `dispatch_events_propagated`.)
                            let is_transition = matches!(
                                event.event_type,
                                azul_core::events::EventType::Blur
                                    | azul_core::events::EventType::FocusOut
                                    | azul_core::events::EventType::Change
                                    | azul_core::events::EventType::Focus
                                    | azul_core::events::EventType::FocusIn
                            );
                            let focused = if is_transition {
                                Some(event.target)
                            } else if is_text_of_a_field(event.event_type) {
                                Some(lw.listener_of_text(event.target))
                            } else {
                                focused_node
                            };
                            let Some(focused) = focused else {
                                continue;
                            };
                            let Some(node_id) = focused.node.into_crate_internal() else {
                                continue;
                            };
                            let Some(lr) = lw.layout_results.get(&focused.dom) else {
                                continue;
                            };
                            let ndc = lr.styled_dom.node_data.as_container();
                            let Some(nd) = ndc.get(node_id) else { continue };
                            for cb in nd.get_callbacks().as_ref() {
                                if cb.event == *filter {
                                    planned.push(PlannedInvocation {
                                        dom_id: focused.dom,
                                        node_id,
                                        callback_data: cb.clone(),
                                        event_type: event.event_type,
                                        seat_id: azul_layout::managers::hover::seat_of_event(event),
                                        event_index,
                                    });
                                }
                            }
                        }
                        EventFilter::Window(window_filter) => {
                            // Window events fire on EVERY node carrying a
                            // matching callback: found through the list each
                            // styled DOM keeps of its window listeners, as the
                            // shells' dispatch does (A6-08), not by walking every
                            // node of every DOM for every event of the pass (a
                            // pointer move is one, a hover change five).
                            //
                            // When the listener hears THIS event, as the shells
                            // ask: an element losing the hover is not the
                            // pointer leaving the window.
                            if !azul_core::events::window_listener_hears(*window_filter, event) {
                                continue;
                            }
                            for (dom_id, lr) in &lw.layout_results {
                                let ndc = lr.styled_dom.node_data.as_container();
                                for node_id in window_listeners(&lr.styled_dom) {
                                    let Some(nd) = ndc.get(node_id) else { continue };
                                    for cb in nd.get_callbacks().as_ref() {
                                        if cb.event == *filter {
                                            planned.push(PlannedInvocation {
                                                dom_id: *dom_id,
                                                node_id,
                                                callback_data: cb.clone(),
                                                event_type: event.event_type,
                                                seat_id:
                                                    azul_layout::managers::hover::seat_of_event(
                                                        event,
                                                    ),
                                                event_index,
                                            });
                                        }
                                    }
                                }
                            }
                        }
                        EventFilter::Application(_) | EventFilter::External(_) => {
                            // Application / External events fire on EVERY node
                            // carrying a matching callback (they have no list of
                            // listeners and are rare). External (media, 11c)
                            // joins them because a player's state change is not
                            // hit-tested: there is no node under a `TimeUpdate`.
                            for (dom_id, lr) in &lw.layout_results {
                                let ndc = lr.styled_dom.node_data.as_container();
                                for node_idx in 0..ndc.len() {
                                    let node_id = CoreNodeId::new(node_idx);
                                    let Some(nd) = ndc.get(node_id) else { continue };
                                    for cb in nd.get_callbacks().as_ref() {
                                        if cb.event == *filter {
                                            planned.push(PlannedInvocation {
                                                dom_id: *dom_id,
                                                node_id,
                                                callback_data: cb.clone(),
                                                event_type: event.event_type,
                                                seat_id:
                                                    azul_layout::managers::hover::seat_of_event(
                                                        event,
                                                    ),
                                                event_index,
                                            });
                                        }
                                    }
                                }
                            }
                        }
                        EventFilter::Component(_) => {
                            // Lifecycle events carry their target node; no
                            // propagation.
                            let dom_id = event.target.dom;
                            let Some(node_id) = event.target.node.into_crate_internal() else {
                                continue;
                            };
                            let Some(lr) = lw.layout_results.get(&dom_id) else {
                                continue;
                            };
                            let ndc = lr.styled_dom.node_data.as_container();
                            let Some(nd) = ndc.get(node_id) else { continue };
                            for cb in nd.get_callbacks().as_ref() {
                                if cb.event == *filter {
                                    planned.push(PlannedInvocation {
                                        dom_id,
                                        node_id,
                                        callback_data: cb.clone(),
                                        event_type: event.event_type,
                                        seat_id: azul_layout::managers::hover::seat_of_event(event),
                                        event_index,
                                    });
                                }
                            }
                        }
                    }
                }
            }
            planned
        };

        if planned_callbacks.is_empty() {
            return (ProcessEventResult::DoNothing, Update::DoNothing, false, false);
        }

        // Phase 2 — invoke.
        let previous_window_state = self.previous_window_state.clone();
        let gl_context = OptionGlContextPtr::None;
        let window_handle = RawWindowHandle::Unsupported;
        let system_style = Arc::new(SystemStyle::default());

        let mut all_updates: Vec<Update> = Vec::new();
        let mut all_changes: Vec<CallbackChange> = Vec::new();
        let mut any_prevent_default = false;
        // WHICH event was vetoed (the dll does the same): a key handler's
        // `preventDefault` must not take back the scroll a wheel earned.
        let mut prevented_event_types: std::collections::BTreeSet<azul_core::events::EventType> =
            std::collections::BTreeSet::new();
        // Propagation control is PER EVENT: a release carries a Click and a
        // DoubleClick, and a click handler's stopPropagation ends the click's
        // propagation only (the dll's `dispatch_events_propagated`).
        let mut propagation_stopped = false;
        let mut propagation_stopped_node: Option<(DomId, NodeId)> = None;
        let mut immediately_stopped = false;
        let mut current_event: Option<usize> = None;

        for planned in planned_callbacks {
            if current_event != Some(planned.event_index) {
                current_event = Some(planned.event_index);
                propagation_stopped = false;
                propagation_stopped_node = None;
                immediately_stopped = false;
            }
            // W3C stopPropagation: remaining handlers on the SAME node still
            // run; the event's handlers on other nodes do not.
            if immediately_stopped
                || (propagation_stopped
                    && propagation_stopped_node
                        .is_none_or(|(dom, nid)| dom != planned.dom_id || nid != planned.node_id))
            {
                continue;
            }

            let mut callback =
                azul_layout::callbacks::Callback::from_core(planned.callback_data.callback);
            let hit_node = DomNodeId {
                dom: planned.dom_id,
                node: NodeHierarchyItemId::from_crate_internal(Some(planned.node_id)),
            };

            let (changes, update) = {
                let lw = &mut self.layout_window;
                lw.text_edit_manager.heard_seat = planned.seat_id;
                lw.invoke_single_callback_at(
                    hit_node,
                    &mut callback,
                    &mut planned.callback_data.refany.clone(),
                    &window_handle,
                    &gl_context,
                    system_style.clone(),
                    &ExternalSystemCallbacks::rust_internal(),
                    &previous_window_state,
                    &self.window_state,
                    &self.renderer_resources,
                )
            };

            all_updates.push(update);

            let mut should_stop_immediate = false;
            let mut should_stop_propagation = false;
            for change in &changes {
                match change {
                    CallbackChange::PreventDefault => {
                        any_prevent_default = true;
                        prevented_event_types.insert(planned.event_type);
                    }
                    CallbackChange::StopImmediatePropagation => should_stop_immediate = true,
                    CallbackChange::StopPropagation => should_stop_propagation = true,
                    _ => {}
                }
            }
            all_changes.extend(changes.into_iter().map(|change| {
                crate::tooltip::with_cause(change, planned.event_type, hit_node)
            }));

            if should_stop_propagation && !propagation_stopped {
                propagation_stopped = true;
                propagation_stopped_node = Some((planned.dom_id, planned.node_id));
            }
            if should_stop_immediate {
                immediately_stopped = true;
            }
        }

        let is_answering = events
            .iter()
            .any(|event| is_text_of_a_field(event.event_type));
        let edits = &mut self.layout_window.text_edit_manager;
        edits.heard_seat = azul_core::window::PRIMARY_POINTER_SEAT;
        let was_answering = core::mem::replace(&mut edits.is_answering, is_answering);
        let mut changes_result = ProcessEventResult::DoNothing;
        for change in &all_changes {
            changes_result = changes_result.max(self.apply_user_change(change));
        }
        self.layout_window.text_edit_manager.is_answering = was_answering;

        let merged_update = all_updates
            .iter()
            .copied()
            .fold(Update::DoNothing, Update::max);

        let scroll_prevented =
            prevented_event_types.contains(&azul_core::events::EventType::Scroll);
        (
            changes_result,
            merged_update,
            any_prevent_default,
            scroll_prevented,
        )
    }

    /// Port of `PlatformWindow::apply_user_change`
    /// (`dll/src/desktop/shell2/common/event.rs`) for the `CallbackChange`
    /// variants the E2E op set can produce. Each arm mirrors the DLL's arm —
    /// including its relayout / display-list bookkeeping, which is what makes
    /// the damage the assertions observe the SAME damage the real host produces.
    #[allow(clippy::too_many_lines)]
    fn apply_user_change(&mut self, change: &CallbackChange) -> ProcessEventResult {
        match change {
            CallbackChange::StartHttpServer { .. } | CallbackChange::StopHttpServer => {
                ProcessEventResult::DoNothing
            }
            // The frame tap is state of the window, not of a shell: the headless frame is the CPU
            // frame, so a scenario's tap hears the very frames a real window's would.
            CallbackChange::SetFrameTap { tap } => {
                self.layout_window.frame_tap = Some(tap.clone());
                // (The tap hears the next frame, whole: it is asked for.)
                ProcessEventResult::ShouldReRenderCurrentWindow
            }
            CallbackChange::ClearFrameTap => {
                self.layout_window.frame_tap = None;
                ProcessEventResult::DoNothing
            }
            // A script asking to run a script. The headless runner is ALREADY
            // executing a scenario when it gets here, and `E2eSession` has one
            // continuation slot per window — accepting this would overwrite
            // the run in progress with no trace. Refused loudly rather than
            // silently, because a scenario that quietly stops half way is the
            // worst of the available outcomes.
            // Cancelling in the headless runner: nothing here was started by
            // ExecuteE2eJson (it refuses, below), so there is never a handle
            // to cancel. A no-op, not an error — see `stop_e2e_json`.
            // The headless runner is where the animation e2e tests actually
            // execute, so this arm is the one that matters: it steps the
            // integrator by an exact `dt` with no wall clock involved, which is
            // what makes a mid-flight assertion reproducible.
            // The headless runner drives the same physics timer, so a wheel
            // gesture closes here exactly as it does in a shell — otherwise an
            // e2e scenario would never see `ScrollEnd` and could not pin it.
            // The end is told by a pass at once, as the shells' arm does: the physics timer that closes a wheel
            // gesture runs none, and the end would wait for the next input.
            CallbackChange::SettleScrollGesture => {
                self.layout_window.scroll_manager.settle_scroll_gesture();
                if self
                    .layout_window
                    .scroll_manager
                    .pending_scroll_phase
                    .is_empty()
                {
                    ProcessEventResult::DoNothing
                } else {
                    self.process_window_events(0)
                }
            }

            // The headless runner drives the same state machine as a shell,
            // so an e2e scenario can pin the six media events.
            CallbackChange::MediaTransport { node, op } => {
                self.layout_window.media_player_manager.apply(*node, *op);
                ProcessEventResult::DoNothing
            }
            // Engine state too: the command is queued on the manager, where
            // a scenario's `list_webviews` sees what the backend would do.
            CallbackChange::WebViewCommand { node, command } => {
                let _ = self.layout_window.webviews.queue_command(*node, command);
                ProcessEventResult::DoNothing
            }
            // Delivered by `pump_webviews`, after this pass's changes.
            CallbackChange::SimulateWebViewReport { report } => {
                self.layout_window.webviews.push_simulated(report.clone());
                ProcessEventResult::DoNothing
            }

            CallbackChange::SetAnimationMomentum {
                node,
                velocity_x,
                velocity_y,
            } => {
                if let Some(n) = node.node.into_crate_internal() {
                    self.layout_window
                        .apply_animation_momentum(n, *velocity_x, *velocity_y);
                }
                ProcessEventResult::ShouldUpdateDisplayListCurrentWindow
            }

            CallbackChange::TickAnimations { dt_micros, steps } => {
                // Idle-transparent: `tick_ms` routes through here on EVERY
                // scenario (one engine clock), so a tick with nothing to
                // animate must not charge the window a display-list pass —
                // that turned every timer-driven damage assertion
                // (caret blink's "idle frame does no work") into FULL damage.
                let had_work = !self.layout_window.animations.is_empty()
                    || self.layout_window.has_zombies()
                    || self.layout_window.has_track_work()
                    || self.layout_window.scroll_manager.has_active_animations();
                if !had_work {
                    return ProcessEventResult::DoNothing;
                }
                let dt = *dt_micros as f32 / 1_000_000.0;
                for _ in 0..(*steps).max(1) {
                    self.layout_window.tick_animations(dt);
                }
                // The easing of a smooth scroll (`scroll_into_view` smooth, a programmatic `scroll_to`) is advanced by the
                // scroll manager's own tick, which every shell calls once per rendered frame. A tick is a frame: without
                // this a smooth scroll stays at its start offset for ever and `wait_settled` reports "a scroll easing"
                // until its timeout. (A turn of `service` moves it as well, so a plain `wait` is enough.)
                let scroll_ticked = self.advance_scroll_easings();
                // Sample the tracks for THIS frame — may invoke COMPONENT
                // animation functions with a full TimerCallbackInfo; their
                // queued changes apply exactly like timer changes.
                let track_changes = {
                    let frame_start = self.now();
                    let Self {
                        layout_window,
                        window_state,
                        previous_window_state,
                        renderer_resources,
                        system_callbacks,
                        ..
                    } = self;
                    layout_window.run_track_frames(
                        dt,
                        frame_start,
                        &RawWindowHandle::Unsupported,
                        &OptionGlContextPtr::None,
                        Arc::new(SystemStyle::default()),
                        system_callbacks,
                        previous_window_state,
                        window_state,
                        renderer_resources,
                    )
                };
                let mut extra = ProcessEventResult::DoNothing;
                for ch in &track_changes {
                    extra = extra.max(self.apply_user_change(ch));
                }
                // The one decision every frame driver takes after a tick: a
                // layout-affecting `animation` transition (width, margins)
                // re-solves; values patched into the DL in place or bound by
                // key (a transform tween, a FLIP slide) only re-render - the
                // DL / GPU-value diff turns them into bounded damage; anything
                // else rebuilds the display list.
                let frame_work = extra.max(self.layout_window.take_animation_frame_work());
                if scroll_ticked {
                    frame_work.max(ProcessEventResult::ShouldReRenderCurrentWindow)
                } else {
                    frame_work
                }
            }

            CallbackChange::StopE2eJson { .. } => ProcessEventResult::DoNothing,

            CallbackChange::ExecuteE2eJson { .. } => {
                crate::e2e::full::log(
                    crate::e2e::full::LogLevel::Warn,
                    crate::e2e::full::LogCategory::Callbacks,
                    "execute_e2e_json ignored: already inside an E2E run. Nested                      scripts would overwrite the outer run's continuation. This holds                      for BOTH execution modes: Sync would additionally block the very                      thread that has to drive the outer run.",
                    None,
                );
                ProcessEventResult::DoNothing
            }

            // === Window State ===
            CallbackChange::ModifyWindowState { state } => {
                // A pushed state that RAISES the close flag (the CSD
                // titlebar's close button) asks for a close, like
                // `close_window` - port of the dll arm.
                if state.flags.close_requested && !self.window_state.flags.close_requested {
                    self.close_unconfirmed = true;
                }
                let mut old = std::mem::replace(&mut self.window_state, state.clone());
                // THE PRESS ROUTER, port of the DLL's arm: a scripted press,
                // move or release of the primary pointer (`mouse_down`,
                // `click`, a callback's push) reaches the same scrollbar-first
                // arbitration a physical one does. What the scrollbar layer
                // takes is folded into `old`, the baseline the pass diffs
                // against, so the press does not ALSO become a `MouseDown` on
                // the content under the bar.
                let pointer_to_scrollbar = self.window_state.mouse_state != old.mouse_state && {
                    let now = self.now();
                    let current = self.window_state.mouse_state;
                    self.layout_window
                        .route_pointer_transition(&mut old.mouse_state, &current, now)
                };
                let size_changed = self.window_state.size.dimensions != old.size.dimensions;
                let dpi_changed = self.window_state.size.dpi != old.size.dpi;
                let mouse_state_changed = self.window_state.mouse_state != old.mouse_state;
                // For the gesture sessions below (`record_scripted_pointer_sample`): was a button down before this change.
                let pointer_was_down = old.mouse_state.left_down || old.mouse_state.right_down || old.mouse_state.middle_down;
                // The other cursors (9b-ii-c): the dll's arm makes the same
                // distinction, or a seat op would neither hit-test nor diff.
                let seats_changed = self.window_state.pointer_seats != old.pointer_seats;
                if size_changed {
                    self.resize_pending = true;
                }
                if dpi_changed {
                    self.dpi_pending = true;
                }
                if state.flags.close_requested {
                    return ProcessEventResult::DoNothing;
                }

                // Port of the DLL's `anything_changed` gate: the state-diff pass
                // runs ONCE per ModifyWindowState **that actually changed
                // something**, and NOT AT ALL for a state re-push. That gate is
                // what makes `relayout_iterations` mean what it says — a
                // repaint request (`tick_ms` / `wait_frame`, which re-push the
                // current state) is not an event pass and must not be counted
                // as one.
                // `touch_state` was MISSING from this list, and the string
                // `touch_state` appeared nowhere in this file. A touch op
                // mutated the state, the gate answered "nothing changed", the
                // pass never ran and no touch event was ever determined — with
                // no `unsupported`, no `send_err` and a green `ok`. 48 corpus
                // lines executed nothing and passed.
                let touch_state_changed = self.window_state.touch_state != old.touch_state;
                // Captured BEFORE `old` is moved into `previous_window_state`
                // below; `sync_touch_points` needs the previous point set to
                // tell a new finger from a moved one.
                let old_touch_points: Vec<azul_core::window::TouchPoint> = if touch_state_changed {
                    old.touch_state.touch_points.as_ref().to_vec()
                } else {
                    Vec::new()
                };
                let anything_changed = size_changed
                    || dpi_changed
                    || touch_state_changed
                    || seats_changed
                    || self.window_state.mouse_state != old.mouse_state
                    || self.window_state.keyboard_state != old.keyboard_state
                    // The other seats' keyboards (9b-ii-a-i-d-v-a): the same
                    // hole as `touch_state` above - a seat `key_down` op
                    // mutated `keyboard_seats`, the gate said "nothing
                    // changed", no pass ran, and the seat-Tab scenario
                    // reported the seat's focus unmoved with no error.
                    || self.window_state.keyboard_seats != old.keyboard_seats
                    || self.window_state.window_focused != old.window_focused
                    || self.window_state.flags.has_focus != old.flags.has_focus
                    || self.window_state.position != old.position;

                let mut result = ProcessEventResult::ShouldReRenderCurrentWindow;
                if anything_changed || pointer_to_scrollbar {
                    // Advance the sync baseline BEFORE the pass — it is what
                    // `determine_all_events` diffs `current` against, so
                    // forgetting it makes every event pass see a zero delta
                    // and produce nothing. A push the scrollbar took whole
                    // advances it too: its delta is spent.
                    self.previous_window_state = Some(old);
                }
                // Mouse state changed → re-resolve the pointer target before
                // the pass, exactly where the DLL calls `update_hit_test_at`.
                if mouse_state_changed {
                    if let Some(pos) = self.window_state.mouse_state.cursor_position.get_position()
                    {
                        self.update_hit_test_at(pos);
                    }
                    // A press, move or release the scrollbar did not take is an input session's, as a device's is: the
                    // gesture manager sees it, and a move past the threshold becomes a `DragStart`.
                    if !pointer_to_scrollbar {
                        self.record_scripted_pointer_sample(pointer_was_down);
                    }
                }
                // Same idea for touch, one hit test PER FINGER — see
                // [`Runner::sync_touch_points`].
                if seats_changed {
                    let seats: Vec<(u64, Option<LogicalPosition>)> = self
                        .window_state
                        .pointer_seats
                        .as_ref()
                        .iter()
                        .map(|s| (s.seat_id, s.state.cursor_position.get_position()))
                        .collect();
                    for (seat_id, pos) in seats {
                        if let Some(pos) = pos {
                            self.update_hit_test_for(
                                azul_layout::managers::hover::InputPointId::for_seat(seat_id),
                                pos,
                            );
                        }
                    }
                }
                if touch_state_changed {
                    self.sync_touch_points(&old_touch_points);
                }
                if anything_changed {
                    result = result.max(self.process_window_events(0));
                }
                result
            }

            // === Focus ===
            // A NON-primary seat's focus (9b-ii-a-i-d): the DLL's arm - resolve
            // against that seat's own focus, move only its entry, scroll it
            // into view. No caret arming: the text-edit session stays the
            // primary's (9b-ii-a-i-d-ii).
            CallbackChange::SetSeatFocusTarget { seat_id, target } => {
                use azul_layout::managers::{
                    focus_cursor::{resolve_focus_target, FocusResolution},
                    scroll_into_view::ScrollIntoViewOptions,
                };

                let now = self.now();
                let lw = &mut self.layout_window;
                let current = lw.focus_manager.focused_node_for(*seat_id);
                let out_of_scope = lw.focus_out_of_scope_doms();
                let new_focus = match resolve_focus_target(
                    target,
                    &lw.layout_results,
                    current,
                    &out_of_scope,
                ) {
                    Ok(FocusResolution::Resolved(n)) => Some(n),
                    Ok(FocusResolution::ClearRequested) => None,
                    Ok(FocusResolution::NotFound | FocusResolution::Deferred) | Err(_) => {
                        return ProcessEventResult::DoNothing;
                    }
                };
                if new_focus == current {
                    return ProcessEventResult::DoNothing;
                }
                lw.focus_manager.set_focused_node_for(*seat_id, new_focus);
                if let Some(n) = new_focus {
                    lw.scroll_node_into_view(n, ScrollIntoViewOptions::nearest(), now);
                }
                ProcessEventResult::ShouldReRenderCurrentWindow
            }
            CallbackChange::SetFocusTarget { target } => {
                use azul_layout::managers::{
                    focus_cursor::{resolve_focus_target_or_defer, FocusResolution},
                    scroll_into_view::ScrollIntoViewOptions,
                };

                let now = self.now();
                let window_state = self.window_state.clone();
                let lw = &mut self.layout_window;
                // `resolve_focus_target` cannot tell "matched nothing" from "no
                // layout exists to match against yet": both are `Ok(None)`, and
                // this arm applied that as CLEAR FOCUS. A `set_focus` issued
                // before the first layout — the ordinary case for a `create`
                // callback — therefore vanished, which is what apps papered
                // over with a short timer. `Deferred` means do NOTHING: the
                // target is parked on the focus manager and re-resolved by
                // `finalize_pending_focus_changes` after the next layout pass.
                let out_of_scope = lw.focus_out_of_scope_doms();
                match resolve_focus_target_or_defer(
                    &mut lw.focus_manager,
                    target,
                    &lw.layout_results,
                    &out_of_scope,
                ) {
                    Ok(FocusResolution::Resolved(new_focus)) => {
                        // Both ends are restyled, as in the DLL's arm: `:focus` begins on the node that takes the focus and ends on
                        // the one that loses it. Without it a focus an app (or `focus_node`, `focus_next`) set was invisible.
                        let old_focus = lw.focus_manager.get_focused_node().copied();
                        lw.focus_manager.set_focused_node(Some(new_focus));
                        lw.scroll_node_into_view(new_focus, ScrollIntoViewOptions::nearest(), now);
                        arm_caret_for_focus(lw, Some(new_focus), &window_state);
                        lw.finalize_pending_focus_changes();
                        apply_focus_restyle(lw, old_focus, Some(new_focus))
                            .max(ProcessEventResult::ShouldReRenderCurrentWindow)
                    }
                    Ok(FocusResolution::ClearRequested) => {
                        let old_focus = lw.focus_manager.get_focused_node().copied();
                        lw.focus_manager.set_focused_node(None);
                        arm_caret_for_focus(lw, None, &window_state);
                        lw.finalize_pending_focus_changes();
                        apply_focus_restyle(lw, old_focus, None)
                            .max(ProcessEventResult::ShouldReRenderCurrentWindow)
                    }
                    // A MISS is not a clear: a selector that matched nothing
                    // (e.g. a VirtualView that has not materialized yet) must
                    // not destroy the current focus/caret.
                    Ok(FocusResolution::NotFound) => ProcessEventResult::DoNothing,
                    Ok(FocusResolution::Deferred) => ProcessEventResult::DoNothing,
                    Err(_) => ProcessEventResult::DoNothing,
                }
            }

            // === Content Modifications ===
            CallbackChange::ChangeNodeAccessibilityState { node_id, states } => {
                // The shells' arm: the declaration is written onto the node in place and the
                // accessibility tree reads it (`LayoutWindow::set_node_accessibility_states`), so an
                // e2e scenario observes the tree a real host would hand to assistive technology.
                // Widgets that toggle WITHOUT rebuilding (accordion, switch, checkbox) publish
                // through here, so a scenario asserting on announced state needs it applied.
                if let Some(nid) = node_id.node.into_crate_internal() {
                    let _ = self
                        .layout_window
                        .set_node_accessibility_states(node_id.dom, nid, states);
                }
                ProcessEventResult::DoNothing
            }
            CallbackChange::ChangeNodeAccessibilityValue { node_id, value } => {
                if let Some(nid) = node_id.node.into_crate_internal() {
                    let _ = self
                        .layout_window
                        .set_node_accessibility_value(node_id.dom, nid, value);
                }
                ProcessEventResult::DoNothing
            }
            CallbackChange::ChangeNodeText { node_id, text } => {
                let dom_id = node_id.dom;
                let Some(internal_node_id) = node_id.node.into_crate_internal() else {
                    return ProcessEventResult::DoNothing;
                };
                // The text AND what the user typed over it (the app's text
                // wins, as `input.value = ..` does): `set_node_text`, shared
                // with the shells.
                //
                // NO-OP SHORT CIRCUIT (inside it). Setting the text to the
                // byte-identical string used to throw away the ENTIRE
                // incremental shaped-text cache and re-shape every run in the
                // DOM, then relayout the whole root — the maximum work in the
                // engine, for a write that changed nothing. It also went green:
                // the re-shape reproduces identical glyphs, so the display list
                // is identical, so the damage is `none` and
                // `assert_damage {"kind":"none"}` passed while the engine did
                // everything. That IS over-invalidation, and it was invisible
                // to every assertion the harness had. (Unless the user typed
                // there: then the DOM agrees and the screen does not.)
                if !self
                    .layout_window
                    .set_node_text(dom_id, internal_node_id, text)
                {
                    return ProcessEventResult::DoNothing;
                }
                // NO cache reset (USER mandate: per-IFC text patching). The
                // reconcile fingerprints node CONTENT, so the changed text
                // node hashes differently, misses its cached shaping, and
                // re-shapes exactly its own IFC — while the warm tree and the
                // previous display list survive, which is what lets the
                // STRUCTURE-PRESERVED DL patch splice every untouched node
                // and re-emit only the edited paragraph. The old
                // `reset_incremental()` here was the hammer that made every
                // text edit a cold full pass and a full-frame repaint.
                // Staleness is guarded by bug_dom_mutation_no_damage's pixel
                // LIVENESS assert; the cheapness by dl_text_patch.
                ProcessEventResult::ShouldIncrementalRelayout
            }

            CallbackChange::RecordDocumentEdit { changeset } => {
                self.layout_window.record_document_edit(changeset.clone());
                ProcessEventResult::DoNothing
            }
            CallbackChange::MarkDocumentEditApplied { id } => {
                let _ = self.layout_window.mark_document_edit_applied(*id);
                ProcessEventResult::DoNothing
            }
            CallbackChange::MarkDocumentEditAppliedWithInverse { id, inverse } => {
                let _ = self
                    .layout_window
                    .mark_document_edit_applied_with_inverse(*id, inverse.clone());
                ProcessEventResult::DoNothing
            }
            CallbackChange::MarkTextRevisionSynced { revision } => {
                self.layout_window.mark_text_revision_synced(*revision);
                ProcessEventResult::DoNothing
            }
            CallbackChange::UndoStructuralEdit => {
                let _ = self.layout_window.undo_structural_edit();
                ProcessEventResult::DoNothing
            }
            CallbackChange::RedoStructuralEdit => {
                let _ = self.layout_window.redo_structural_edit();
                ProcessEventResult::DoNothing
            }

            CallbackChange::ChangeNodeImage {
                dom_id,
                node_id,
                image,
                update_type: _,
                dirty_rect,
            } => {
                // The content chokepoint: overlay write + journal + in-place DL
                // patch (paint tier) or incremental-cache reset (relayout
                // tier). The StyledDom is NEVER mutated.
                let result =
                    self.layout_window
                        .apply_content_change(crate::overlay::ContentChange::Image {
                            dom_id: *dom_id,
                            node_id: *node_id,
                            image: image.clone(),
                            dirty_rect: *dirty_rect,
                        });
                result.tier.to_process_event_result()
            }

            CallbackChange::ChangeNodeImageMask {
                dom_id,
                node_id,
                mask,
            } => self
                .layout_window
                .apply_content_change(crate::overlay::ContentChange::ImageMask {
                    dom_id: *dom_id,
                    node_id: *node_id,
                    mask: mask.clone(),
                })
                .tier
                .to_process_event_result(),

            CallbackChange::ChangeNodeCssProperties {
                dom_id,
                node_id,
                properties,
            } => {
                // The shells' arm (`apply_user_change` with `defer_content_layout` set): the
                // chokepoint owns inline-vec sync, cascade restyle and the tier, and lays
                // NOTHING out itself (`apply_content_change_for_host`). The one relayout - or
                // display-list rebuild - the returned tier asks for is `run_frame`'s, run once
                // on the result of the pass; every result this runner collects is acted on by
                // `service`, so no write here is one that nothing would lay out.
                //
                // Without this the write laid the window out at once AND `run_frame` laid it
                // out again for the tier: every geometry override cost 2 `layout_passes` (a
                // shell: 1), and the second pass diffed against the display list the first had
                // cached - the `justify-content` stale frame of `gen-e2e` batch 2 (line 27).
                self.layout_window
                    .apply_content_change_for_host(crate::overlay::ContentChange::NodeCss {
                        dom_id: *dom_id,
                        node_id: *node_id,
                        props: properties.as_ref().to_vec(),
                        override_only: false,
                    })
                    .tier
                    .to_process_event_result()
            }

            CallbackChange::OverrideNodeCssProperties {
                dom_id,
                node_id,
                properties,
            } => self
                .layout_window
                .apply_content_change(crate::overlay::ContentChange::NodeCss {
                    dom_id: *dom_id,
                    node_id: *node_id,
                    props: properties.as_ref().to_vec(),
                    override_only: true,
                })
                .tier
                .to_process_event_result(),

            // The shells' arm, like `ChangeNodeCssProperties` above: written here, laid out
            // once by `run_frame` on the tier.
            CallbackChange::SetNodeStyle {
                dom_id,
                node_id,
                style,
            } => self
                .layout_window
                .apply_content_change_for_host(crate::overlay::ContentChange::NodeStyle {
                    dom_id: *dom_id,
                    node_id: *node_id,
                    style: style.clone(),
                })
                .tier
                .to_process_event_result(),

            // Mirror of the DLL arms: the queue is drained before the frame
            // (`render_and_record`), and the view's own list is what changes -
            // a repaint, not a rebuild of the host's list.
            CallbackChange::UpdateVirtualView { dom_id, node_id } => {
                let mut updates = BTreeMap::new();
                let mut set = azul_core::FastBTreeSet::new();
                set.insert(*node_id);
                updates.insert(*dom_id, set);
                self.layout_window.queue_virtual_view_updates(updates);
                ProcessEventResult::ShouldReRenderCurrentWindow
            }

            CallbackChange::UpdateAllVirtualViews => {
                self.layout_window.queue_all_virtual_view_reinvoke();
                ProcessEventResult::ShouldReRenderCurrentWindow
            }

            // A frame invokes a canvas only when its inputs changed; these are
            // the app's explicit "draw again" (as in the shells).
            CallbackChange::UpdateImageCallback { dom_id, node_id } => {
                self.layout_window.invalidate_image_callback(*dom_id, *node_id);
                ProcessEventResult::ShouldReRenderCurrentWindow
            }
            CallbackChange::UpdateAllImageCallbacks => {
                self.layout_window.invalidate_all_image_callbacks();
                ProcessEventResult::ShouldReRenderCurrentWindow
            }
            // As in the shells: the material backgrounds render again under
            // the new light; the same light again is nothing.
            CallbackChange::SetMaterialLight { light } => {
                if self.layout_window.set_material_light(*light) {
                    ProcessEventResult::ShouldUpdateDisplayListCurrentWindow
                } else {
                    ProcessEventResult::DoNothing
                }
            }
            // The app's one light: published for every window, adopted here
            // at once (materials and light-following shadows anew).
            CallbackChange::SetAppLight { light } => {
                azul_core::light::set_app_light(*light);
                if self.layout_window.adopt_app_light() {
                    ProcessEventResult::ShouldUpdateDisplayListCurrentWindow
                } else {
                    ProcessEventResult::DoNothing
                }
            }

            // === DOM structure ===
            CallbackChange::InsertChildNode {
                dom_id,
                parent_node_id,
                node_type_str,
                position,
                classes,
                id,
            } => {
                let lw = &mut self.layout_window;
                if let Some(layout_result) = lw.layout_results.get_mut(dom_id) {
                    let parent_idx = parent_node_id.index();
                    if parent_idx < layout_result.styled_dom.node_data.as_ref().len() {
                        let node_type = parse_node_type_from_str(node_type_str.as_str());
                        let mut dom = azul_core::dom::Dom::create_node(node_type);
                        if let Some(id_str) = id.as_ref() {
                            dom = dom.with_id(id_str.clone());
                        }
                        for class in classes {
                            dom = dom.with_class(class.clone());
                        }
                        // The node goes in as the creation of the styled DOM
                        // would have placed it: the retained author sheet, its
                        // generated content and inheritance. A parent off the
                        // rightmost spine cannot take it; it then goes under the
                        // root.
                        let _ = layout_result
                            .styled_dom
                            .insert_runtime_child(*parent_node_id, dom.root);
                        let _ = position; // only append-as-last-child is representable
                    }
                }
                // The tree changed shape: the incremental layout cache would
                // otherwise reuse the old tree. The relayout this asks for lays the
                // new tree out and builds its display list; a list built here would
                // be one of the OLD layout tree, thrown away by that relayout.
                lw.layout_cache.reset_incremental();
                ProcessEventResult::ShouldIncrementalRelayout
            }

            // The DLL's arm is the same call: one definition of what a deleted node leaves behind.
            CallbackChange::DeleteNode { dom_id, node_id } => {
                self.layout_window.delete_node(*dom_id, *node_id);
                ProcessEventResult::ShouldIncrementalRelayout
            }

            CallbackChange::SetNodeIdsAndClasses {
                dom_id,
                node_id,
                ids_and_classes,
            } => {
                // The names AND the cascade they select: `LayoutWindow::set_node_ids_and_classes`
                // restyles from the retained sheet and is shared with the shells' arm. This
                // arm used to write the names and nothing else, so the new class's rules never
                // applied and a colour-only class swap was a dead control; the classes a node
                // already has are no change. (`scripts/gen_e2e_cases.py` reads the word
                // "restyle" in the 600 characters after this arm's name to release the held
                // `idle/noop-class` family - keep it here.)
                if self
                    .layout_window
                    .set_node_ids_and_classes(*dom_id, *node_id, ids_and_classes)
                {
                    ProcessEventResult::ShouldIncrementalRelayout
                } else {
                    ProcessEventResult::DoNothing
                }
            }

            // Port of the DLL arm: a roving tab stop moved. The Tab order is
            // read from the node data on every Tab press, so the flag write is
            // the whole change.
            CallbackChange::SetNodeTabIndex {
                dom_id,
                node_id,
                tab_index,
            } => {
                if let Some(layout_result) = self.layout_window.layout_results.get_mut(dom_id) {
                    let idx = node_id.index();
                    if idx < layout_result.styled_dom.node_data.as_ref().len() {
                        layout_result.styled_dom.node_data.as_container_mut()[*node_id]
                            .set_tab_index(*tab_index);
                        // As the shells' pass does (A6-16b).
                        layout_result.styled_dom.rebuild_derived_node_lists();
                    }
                }
                ProcessEventResult::DoNothing
            }

            CallbackChange::RemountDom { xml } => {
                // The E2E `mount` / `unmount` document is per-window state, not
                // a process-global sink: store it on the window and let
                // `regenerate_layout` read it back on the next pass.
                self.layout_window
                    .e2e_mount
                    .set(xml.as_ref().map(|s| s.as_str().to_string()));
                ProcessEventResult::ShouldRegenerateDomCurrentWindow
            }

            // === Scroll ===
            CallbackChange::ScrollTo {
                dom_id,
                node_id,
                position,
                unclamped,
            } => {
                let now = self.now();
                if let Some(internal_node_id) = node_id.into_crate_internal() {
                    let queued = self.layout_window.apply_scroll_offset(
                        *dom_id,
                        internal_node_id,
                        *position,
                        *unclamped,
                        now,
                    );
                    if queued {
                        return ProcessEventResult::ShouldUpdateDisplayListCurrentWindow;
                    }
                }
                ProcessEventResult::ShouldReRenderCurrentWindow
            }

            // #28 (a): mirror of the DLL arm — full-geometry reconfigure
            // (Some = set, None = keep) via the two stores a VV invoke
            // writes, WITHOUT re-invoking the callback.
            CallbackChange::SetVirtualViewGeometry {
                dom_id,
                node_id,
                materialized,
                virtual_rect,
            } => {
                if let Some(internal_node_id) = node_id.into_crate_internal() {
                    self.layout_window.apply_virtual_view_geometry(
                        *dom_id,
                        internal_node_id,
                        (*materialized).into(),
                        (*virtual_rect).into(),
                    );
                }
                ProcessEventResult::ShouldReRenderCurrentWindow
            }

            CallbackChange::SetKeyboardInset { height } => {
                let now = self.now();
                // The reveal as a shell that reports every frame of the keyboard's animation asks for it: the page moves at once.
                self.layout_window.set_keyboard_inset(*height, now, false);
                ProcessEventResult::ShouldRegenerateDomCurrentWindow
            }

            CallbackChange::ScrollIntoView { node_id, options } => {
                let now = self.now();
                // The window's own reveal, as the shells call it: it knows where the on-screen keyboard's top edge is.
                self.layout_window.scroll_node_into_view(*node_id, *options, now);
                ProcessEventResult::ShouldReRenderCurrentWindow
            }

            // === Font cache ===
            CallbackChange::ReloadSystemFonts => {
                self.layout_window
                    .font_manager
                    .replace_fc_cache(FcFontCache::build());
                ProcessEventResult::DoNothing
            }

            // === Propagation control (consumed by the dispatch loop) ===
            CallbackChange::StopPropagation
            | CallbackChange::StopImmediatePropagation
            | CallbackChange::PreventDefault => ProcessEventResult::DoNothing,

            // === Window lifetime ===
            CallbackChange::CloseWindow => {
                // A REQUEST, like the window manager's (port of the dll arm):
                // the close protocol runs for it at the end of the frame
                // (`confirm_app_close`), so CloseRequested can veto it.
                if !self.window_state.flags.close_requested {
                    self.close_unconfirmed = true;
                }
                self.window_state.flags.close_requested = true;
                ProcessEventResult::DoNothing
            }

            // === Text editing ===
            CallbackChange::InsertText {
                dom_id,
                node_id,
                text,
            } => {
                let landed = self
                    .layout_window
                    .insert_text_from_app(*dom_id, *node_id, text.as_str());
                landed.event_result().max(ProcessEventResult::ShouldReRenderCurrentWindow)
            }
            CallbackChange::DeleteBackward { dom_id, node_id } => {
                self.apply_capi_delete(*dom_id, *node_id, false)
            }
            CallbackChange::DeleteForward { dom_id, node_id } => {
                self.apply_capi_delete(*dom_id, *node_id, true)
            }
            // Same route as every `MoveCursor{Left,Right,…}` arm, and as the
            // DLL's. Setting the cursor straight on the multi-cursor state
            // skips the display-list rebuild `handle_cursor_movement` does, so
            // a programmatic move repainted the OLD caret position — the
            // pre-fix body the DLL already replaced. `extend_selection` is
            // false because this variant carries an absolute cursor, not a
            // movement.
            CallbackChange::MoveCursor {
                dom_id,
                node_id,
                cursor,
            } => {
                self.layout_window
                    .handle_cursor_movement(*dom_id, *node_id, *cursor, false);
                ProcessEventResult::ShouldReRenderCurrentWindow
            }
            CallbackChange::SetSelection {
                dom_id,
                node_id,
                selection,
            } => {
                let node = DomNodeId {
                    dom: *dom_id,
                    node: NodeHierarchyItemId::from_crate_internal(Some(*node_id)),
                };
                self.layout_window.set_app_selection(node, *selection);
                ProcessEventResult::ShouldReRenderCurrentWindow
            }
            CallbackChange::SetTextChangeset { changeset } => {
                self.layout_window
                    .text_input_manager
                    .set_changeset(changeset.clone());
                ProcessEventResult::DoNothing
            }
            CallbackChange::ToggleTextFormat { host, format } => {
                let _ = self.layout_window.toggle_text_format(*host, *format);
                ProcessEventResult::DoNothing
            }
            CallbackChange::ResetEditorContent { host, caret_at_end } => {
                let _ = self
                    .layout_window
                    .reset_editor_content(*host, *caret_at_end);
                ProcessEventResult::ShouldRegenerateDomCurrentWindow
            }
            CallbackChange::PlaceCaretsAfterRebuild { dom, places, how } => {
                self.layout_window.place_carets_after_rebuild(*dom, places.clone(), *how);
                ProcessEventResult::DoNothing
            }
            CallbackChange::ShowPeople { people, waits: true } => {
                self.layout_window.show_people_after_rebuild(people.clone());
                ProcessEventResult::DoNothing
            }
            CallbackChange::ShowPeople { people, waits: false } => {
                self.layout_window.show_people(people);
                ProcessEventResult::ShouldReRenderCurrentWindow
            }

            // === Cursor movement ===
            CallbackChange::MoveCursorLeft { .. }
            | CallbackChange::MoveCursorRight { .. }
            | CallbackChange::MoveCursorUp { .. }
            | CallbackChange::MoveCursorDown { .. }
            | CallbackChange::MoveCursorToLineStart { .. }
            | CallbackChange::MoveCursorToLineEnd { .. }
            | CallbackChange::MoveCursorToDocumentStart { .. }
            | CallbackChange::MoveCursorToDocumentEnd { .. } => {
                self.layout_window.apply_app_cursor_move(change);
                ProcessEventResult::ShouldReRenderCurrentWindow
            }

            // The runner has no window stack and shows no overlays: BACK does what Escape does to a popup.
            CallbackChange::PressBack => {
                if self.layout_window.dismiss_top_overlay_on_escape() {
                    ProcessEventResult::ShouldRegenerateDomCurrentWindow
                } else {
                    ProcessEventResult::DoNothing
                }
            }

            // The shells' arm: Ctrl+A over the host of the node (`LayoutWindow::select_all_text`).
            CallbackChange::SelectAllText { dom_id, node_id } => {
                let target = DomNodeId {
                    dom: *dom_id,
                    node: NodeHierarchyItemId::from_crate_internal(Some(*node_id)),
                };
                if self.layout_window.select_all_text(target) {
                    ProcessEventResult::ShouldUpdateDisplayListCurrentWindow
                } else {
                    ProcessEventResult::DoNothing
                }
            }

            // === Multi-cursor / selection ===
            CallbackChange::AddCursor {
                dom_id,
                node_id,
                cursor,
            } => {
                let node = DomNodeId {
                    dom: *dom_id,
                    node: NodeHierarchyItemId::from_crate_internal(Some(*node_id)),
                };
                self.layout_window.add_app_cursor(node, *cursor);
                ProcessEventResult::ShouldUpdateDisplayListCurrentWindow
            }
            CallbackChange::AddSelectionRange {
                dom_id,
                node_id,
                range,
            } => {
                let node = DomNodeId {
                    dom: *dom_id,
                    node: NodeHierarchyItemId::from_crate_internal(Some(*node_id)),
                };
                self.layout_window.add_app_selection_range(node, *range);
                ProcessEventResult::ShouldUpdateDisplayListCurrentWindow
            }
            CallbackChange::RemoveSelectionById { selection_id } => {
                let lw = &mut self.layout_window;
                if let Some(mc) = lw.text_edit_manager.multi_cursor.as_mut() {
                    let _ = mc.remove_selection(*selection_id);
                    lw.text_edit_manager.mark_dirty();
                }
                ProcessEventResult::ShouldUpdateDisplayListCurrentWindow
            }
            CallbackChange::SetSelectAllRange { target, range } => {
                self.layout_window
                    .set_app_selection(*target, azul_core::selection::Selection::Range(*range));
                ProcessEventResult::DoNothing
            }
            CallbackChange::ProcessTextSelectionClick { position, time_ms } => {
                self.layout_window
                    .process_mouse_click_for_selection(*position, *time_ms);
                ProcessEventResult::ShouldReRenderCurrentWindow
            }
            CallbackChange::ScrollActiveCursorIntoView => {
                self.layout_window
                    .reveal_for_input(crate::managers::scroll_state::RevealRequest::Caret);
                ProcessEventResult::ShouldReRenderCurrentWindow
            }

            // === Cursor blink STATE (the blink TIMER is a separate story, below) ===
            CallbackChange::SetCursorVisibility { visible } => {
                let lw = &mut self.layout_window;
                lw.text_edit_manager.blink.set_visibility(*visible);
                match lw.refresh_carets() {
                    crate::window::CaretRefresh::NoCaret => ProcessEventResult::ShouldUpdateDisplayListCurrentWindow,
                    _ => ProcessEventResult::ShouldReRenderCurrentWindow,
                }
            }
            CallbackChange::ToggleCursorVisibility => {
                let now = self.now();
                let lw = &mut self.layout_window;
                if lw.text_edit_manager.blink.should_blink(&now) {
                    lw.text_edit_manager.blink.toggle_visibility();
                } else {
                    lw.text_edit_manager.blink.set_visibility(true);
                }
                match lw.refresh_carets() {
                    crate::window::CaretRefresh::NoCaret => ProcessEventResult::ShouldUpdateDisplayListCurrentWindow,
                    _ => ProcessEventResult::ShouldReRenderCurrentWindow,
                }
            }
            CallbackChange::ResetCursorBlink => {
                let now = self.now();
                self.layout_window
                    .text_edit_manager
                    .blink
                    .reset_blink_on_input(now);
                ProcessEventResult::DoNothing
            }

            // === Drag & drop payload (the GESTURE that starts a drag is input) ===
            CallbackChange::SetDragData { mime_type, data } => {
                if let Some(ctx) = self
                    .layout_window
                    .gesture_drag_manager
                    .get_drag_context_mut()
                {
                    if let Some(node_drag) = ctx.as_node_drag_mut() {
                        node_drag
                            .drag_data
                            .set_data(mime_type.clone(), data.clone());
                    }
                }
                ProcessEventResult::DoNothing
            }
            CallbackChange::AcceptDrop => {
                if let Some(ctx) = self
                    .layout_window
                    .gesture_drag_manager
                    .get_drag_context_mut()
                {
                    if let Some(node_drag) = ctx.as_node_drag_mut() {
                        node_drag.drop_accepted = true;
                    }
                }
                ProcessEventResult::DoNothing
            }
            CallbackChange::SetDropEffect { effect } => {
                if let Some(ctx) = self
                    .layout_window
                    .gesture_drag_manager
                    .get_drag_context_mut()
                {
                    if let Some(node_drag) = ctx.as_node_drag_mut() {
                        node_drag.drop_effect = *effect;
                    }
                }
                ProcessEventResult::DoNothing
            }
            CallbackChange::SetDragImage { id, offset } => {
                self.layout_window.gesture_drag_manager.set_drag_image(
                    crate::managers::gesture::DragImage {
                        id: id.clone(),
                        offset: *offset,
                    },
                );
                ProcessEventResult::DoNothing
            }

            // ── NOT SUPPORTED HEADLESSLY ────────────────────────────────────
            //
            // Everything below needs a facility this host does not have. Each
            // one FAILS THE SCENARIO by name (see `Runner::unsupported`) instead
            // of being dropped on the floor: a change that is silently ignored
            // produces a test that executes nothing and PASSES, which in a
            // generated corpus is indistinguishable from a real pass and would
            // certify thousands of scenarios that never ran.
            //
            // The variants are listed EXPLICITLY, with no `_` arm, so that a new
            // `CallbackChange` in `layout/src/callbacks.rs` is a COMPILE ERROR
            // here and forces a decision: port it (preferred — the reference is
            // `dll/src/desktop/shell2/common/event.rs::apply_user_change`) or
            // declare it unsupported.

            // Synthetic pointer input. `click` / `double_click` / `drag` all
            // land here: a SEQUENCE of window states that has to be applied ONE
            // AT A TIME, each with its own hit test and its own state-diff pass
            // — collapsing them to "the last one wins" would leave only the
            // button-RELEASED state and no MouseDown would ever exist (the same
            // transient-input bug documented in `Runner::service`).
            CallbackChange::QueueWindowStateSequence { states } => {
                let mut result = ProcessEventResult::DoNothing;
                // As in the DLL's arm: a queued state sets the window's own fields only where it differs from the state before it in
                // the sequence, so that a callback that ran between two states (a click's handler that sets the display preset) is not
                // undone by a later state that was built before it.
                let mut before = (
                    self.window_state.title.clone(),
                    self.window_state.size,
                    self.window_state.position,
                    self.window_state.flags,
                );
                for queued_state in states {
                    let mut old = self.window_state.clone();
                    // THE PRESS ROUTER for each queued state, as in
                    // `ModifyWindowState`: the `click` op queues move / down /
                    // up, and a down on a scrollbar is the scrollbar's.
                    let pointer_to_scrollbar = old.mouse_state != queued_state.mouse_state && {
                        let now = self.now();
                        self.layout_window.route_pointer_transition(
                            &mut old.mouse_state,
                            &queued_state.mouse_state,
                            now,
                        )
                    };
                    // The gesture sessions below (`record_scripted_pointer_sample`).
                    let mouse_state_changed = old.mouse_state != queued_state.mouse_state;
                    let pointer_was_down = old.mouse_state.left_down || old.mouse_state.right_down || old.mouse_state.middle_down;
                    self.previous_window_state = Some(old.clone());

                    // The DLL copies exactly these fields (not the whole
                    // state): the queued states are built from a clone of the
                    // current state, so anything else would be a no-op copy.
                    {
                        let current = &mut self.window_state;
                        current.mouse_state = queued_state.mouse_state;
                        current.keyboard_state = queued_state.keyboard_state.clone();
                        if queued_state.title != before.0 {
                            current.title = queued_state.title.clone();
                        }
                        if queued_state.size != before.1 {
                            current.size = queued_state.size;
                        }
                        if queued_state.position != before.2 {
                            current.position = queued_state.position;
                        }
                        if queued_state.flags != before.3 {
                            current.flags = queued_state.flags;
                        }
                    }
                    before = (
                        queued_state.title.clone(),
                        queued_state.size,
                        queued_state.position,
                        queued_state.flags,
                    );
                    // Not in the DLL's arm, which has no equivalent bookkeeping:
                    // this host caches rasterisations per size/DPI, so a queued
                    // size change has to invalidate them or the frame keeps the
                    // old scale (`ModifyWindowState` does the same).
                    if self.window_state.size.dimensions != old.size.dimensions {
                        self.resize_pending = true;
                    }
                    if self.window_state.size.dpi != old.size.dpi {
                        self.dpi_pending = true;
                    }

                    // A pointer the scrollbar took is not over the content:
                    // no hover re-resolve for it, as on a physical thumb drag.
                    if !pointer_to_scrollbar {
                        use azul_core::window::CursorPosition;
                        match queued_state.mouse_state.cursor_position {
                            CursorPosition::InWindow(pos) => self.update_hit_test_at(pos),
                            // The pointer left the window: nothing is under it, as the shells' leave handlers
                            // (X11 `LeaveNotify`, Wayland `handle_pointer_leave`) clear the hover chain.
                            CursorPosition::OutOfWindow(_) => {
                                self.layout_window.hover_manager.push_hit_test(
                                    azul_layout::managers::hover::InputPointId::Mouse,
                                    azul_core::hit_test::FullHitTest::empty(None),
                                );
                            }
                            CursorPosition::Uninitialized => {}
                        }
                    }

                    // As in `ModifyWindowState`: an input session's press / move / release, as a device's is.
                    if mouse_state_changed && !pointer_to_scrollbar {
                        self.record_scripted_pointer_sample(pointer_was_down);
                    }

                    result = result.max(self.process_window_events(0));
                    if pointer_to_scrollbar {
                        result = result.max(ProcessEventResult::ShouldReRenderCurrentWindow);
                    }
                }
                result
            }
            CallbackChange::RequestHitTestUpdate { position } => {
                self.update_hit_test_at(*position);
                ProcessEventResult::DoNothing
            }
            // PORT of the DLL's arm (`common::event::apply_user_change`): the drag manager takes the
            // gesture the platform would have reported, THEN the event pass runs at once so a latched
            // gesture (a DoubleClick, a LongPress) dispatches before the next change. The gesture
            // needs no platform here: the manager is the layout window's own.
            CallbackChange::InjectNativeGesture { gesture } => {
                self.layout_window
                    .gesture_drag_manager
                    .inject_native_gesture(*gesture);
                self.process_window_events(0)
            }

            // Accessibility action, i.e. what a screen reader asks for.
            //
            // PORT of the DLL's arm, which routes through
            // `PlatformWindow::dispatch_accessibility_actions`: apply the action
            // to the managers, THEN dispatch the synthetic events it mapped to.
            // Doing only the first half is the exact bug the DLL shipped once —
            // AT-SPI `do_action` was accepted, decoded to the right node, and
            // then invoked no callback at all — so this host does both halves or
            // the port is worthless.
            //
            // Not `unsupported`: nothing here needs a platform. The whole action
            // path lives in `LayoutWindow`, which this host owns.
            CallbackChange::PerformAccessibilityAction {
                dom_id,
                node_id,
                action,
            } => {
                use azul_core::events::{
                    EventData, EventFilter, EventSource, EventType, FocusEventFilter,
                    HoverEventFilter, KeyModifiers, MouseButton, MouseEventData, SyntheticEvent,
                };

                let affected = self.layout_window.process_accessibility_action(
                    *dom_id,
                    *node_id,
                    action.clone(),
                    azul_core::task::Instant::now(),
                );

                // NOT gated on `affected.is_empty()`. Focus / Blur / the
                // Scroll* family / SetTextSelection all mutate manager state and
                // map to NO callback, so their affected map is empty while the
                // screen is genuinely stale — which is why every platform
                // backend calls `request_redraw()` unconditionally after a
                // batch. `ShouldReRenderCurrentWindow` is this host's equivalent.
                {
                    let timestamp = self.now();
                    let mut events = Vec::new();
                    for (node, (filters, _needs_relayout)) in &affected {
                        // Synthetic pointer events carry the node's centre so a
                        // callback reading the cursor position sees an in-bounds
                        // point (same choice the DLL makes).
                        let centre = self.layout_window.get_node_layout_rect(*node).map_or(
                            LogicalPosition { x: 0.0, y: 0.0 },
                            |r| LogicalPosition {
                                x: r.origin.x + r.size.width / 2.0,
                                y: r.origin.y + r.size.height / 2.0,
                            },
                        );
                        let mouse_data = || {
                            EventData::Mouse(MouseEventData {
                                position: centre,
                                button: MouseButton::Left,
                                buttons: 0,
                                modifiers: KeyModifiers::default(),
                                ..Default::default()
                            })
                        };
                        for f in filters {
                            let (event_type, data) = match f {
                                // The default action is a click (`process_accessibility_action`): the DLL maps it to
                                // `Click`, and this port must, or no `Hover(Click)` callback is reached.
                                EventFilter::Hover(HoverEventFilter::Click) => {
                                    (EventType::Click, mouse_data())
                                }
                                EventFilter::Hover(HoverEventFilter::MouseUp)
                                | EventFilter::Focus(FocusEventFilter::MouseUp) => {
                                    (EventType::MouseUp, mouse_data())
                                }
                                EventFilter::Hover(HoverEventFilter::MouseDown)
                                | EventFilter::Focus(FocusEventFilter::MouseDown) => {
                                    (EventType::MouseDown, mouse_data())
                                }
                                _ => continue,
                            };
                            events.push(SyntheticEvent::new(
                                event_type,
                                EventSource::Synthetic,
                                *node,
                                timestamp.clone(),
                                data,
                            ));
                        }
                    }

                    // The action already moved focus / scroll / cursor state, so
                    // the frame is stale even when it mapped to no callback.
                    let mut result = ProcessEventResult::ShouldReRenderCurrentWindow;
                    if !events.is_empty() {
                        let (r, _update, _, _) = self.dispatch_events_propagated(&events);
                        result = result.max(r);
                    }
                    result
                }
            }

            // === Timers ===
            //
            // Port of the DLL's four arms. There, `lw.timers.insert(..)` records
            // the timer and the platform trait's `start_timer` arms the OS
            // wakeup that will get the loop back to `process_timers_and_threads`.
            // This host has no OS: `LayoutWindow::timers` IS the registry and
            // [`Runner::pump_timers`] IS the loop, so the insert alone is the
            // whole job. Time comes from `Instant::now()`, which honours the
            // thread-scoped test clock the `tick_ms` op advances, so a timer
            // fires when the SCENARIO says it does — no sleeping, no race.
            //
            // HOW THE FIRST TWO ARE REACHED FROM A SCENARIO. `AddTimer` /
            // `RemoveTimer` are produced by `CallbackInfo::add_timer` /
            // `remove_timer`, an APP-callback API — and a scenario is HTML + CSS
            // + ops, so it cannot install the Rust `TimerCallback` fn pointer an
            // `AddTimer` carries. The `add_timer` / `remove_timer` DEBUG OPS
            // (`DebugEvent::AddTimer` / `RemoveTimer` in `full.rs`) close that
            // gap: they build a timer around a callback the e2e module itself
            // owns and push it through the same two `CallbackInfo` methods a
            // real app calls, so these arms run for real.
            // `e2e/op-add-remove-timer.json` is the guard.
            CallbackChange::AddTimer { timer_id, timer } => {
                self.layout_window.add_timer(*timer_id, timer.clone());
                ProcessEventResult::DoNothing
            }
            CallbackChange::RemoveTimer { timer_id } => {
                self.layout_window.remove_timer(timer_id);
                ProcessEventResult::DoNothing
            }
            CallbackChange::StartCursorBlinkTimer => {
                use azul_core::task::CURSOR_BLINK_TIMER_ID;
                // Idempotent, like the DLL's arm: re-arming an already-running
                // blink would reset `last_run` and stall the caret forever under
                // a stream of input events.
                if !self
                    .layout_window
                    .text_edit_manager
                    .blink
                    .is_blink_timer_active()
                {
                    self.layout_window
                        .text_edit_manager
                        .blink
                        .set_blink_timer_active(true);
                    let window_state = self.window_state.clone();
                    let timer = self.layout_window.create_cursor_blink_timer(&window_state);
                    self.layout_window.add_timer(CURSOR_BLINK_TIMER_ID, timer);
                }
                ProcessEventResult::DoNothing
            }
            CallbackChange::StopCursorBlinkTimer => {
                use azul_core::task::CURSOR_BLINK_TIMER_ID;
                if self
                    .layout_window
                    .text_edit_manager
                    .blink
                    .is_blink_timer_active()
                {
                    self.layout_window
                        .text_edit_manager
                        .blink
                        .set_blink_timer_active(false);
                }
                self.layout_window.remove_timer(&CURSOR_BLINK_TIMER_ID);
                ProcessEventResult::DoNothing
            }

            // No thread pump: nothing polls thread writebacks.
            CallbackChange::AddThread { .. } => self.unsupported(
                "AddThread",
                "no thread pump — the writeback would never run",
            ),
            CallbackChange::RemoveThread { .. } => {
                self.unsupported("RemoveThread", "no thread pump")
            }
            CallbackChange::StopThread { .. } => self.unsupported("StopThread", "no thread pump"),

            // The e2e `paste` op: the content is handed in, so no OS
            // clipboard is needed - the rest is the dll's paste.
            CallbackChange::Paste { content } => self.apply_paste(content),
            // The runner's clipboard is the window's own copy content, not the
            // OS one: `SetCopyContent` stores it and `PasteFromClipboard`
            // hands it back to the same paste path a Ctrl+V takes. A scenario
            // copies and pastes inside one window, so this is faithful.
            CallbackChange::PasteFromClipboard => {
                let Some(content) = self.layout_window.clipboard_manager.get_copy_content().cloned()
                else {
                    return ProcessEventResult::DoNothing;
                };
                self.apply_paste(&content)
            }
            CallbackChange::SetCopyContent { target: _, content } => {
                self.take_copy(content);
                ProcessEventResult::DoNothing
            }
            CallbackChange::SetCutContent { target: _, content } => {
                self.take_copy(content);
                ProcessEventResult::DoNothing
            }
            CallbackChange::CreateNewWindow { .. } => {
                self.unsupported("CreateNewWindow", "single-window host")
            }
            CallbackChange::SetSystemAudioTakeover { .. } => {
                self.unsupported("SetSystemAudioTakeover", "no system audio")
            }
            // Raising changes window stacking, which nothing in a headless
            // scenario can observe - the DOM, the layout and the state are
            // the same either way - so honouring it as a no-op IS faithful
            // (unlike the arms above, whose effect a scenario would miss).
            CallbackChange::RaiseWindow => ProcessEventResult::DoNothing,
            // Pure manager state: forget the failure and ask again now, the
            // way the dll's pump does on its next turn.
            CallbackChange::RetryGlobalHotkey { hotkey } => {
                let hotkeys = self.layout_window.global_hotkeys.shared();
                hotkeys.retry(*hotkey);
                drop(hotkeys.sync());
                ProcessEventResult::DoNothing
            }
            CallbackChange::SetPointerLock { locked } => {
                // No pointer to grab headlessly, but the FLAG is the thing
                // `RawMouseMotion` is gated on, so honouring it here is what
                // lets a scenario exercise raw motion at all.
                self.layout_window
                    .current_window_state
                    .mouse_state
                    .is_cursor_locked = *locked;
                ProcessEventResult::DoNothing
            }
            CallbackChange::BeginInteractiveMove => {
                self.unsupported("BeginInteractiveMove", "no window manager")
            }
            // One surface, like the headless window: the menu is shown inside it by the next Dom
            // pass, as the shells do for a phone or a window with `display_preset`. Placed and
            // opened with the shells' own functions.
            CallbackChange::OpenMenu {
                menu,
                position,
                anchor,
            } => {
                let cursor = self.window_state.mouse_state.cursor_position.get_position();
                let at = crate::menu_overlay::resolve_open_menu_position(
                    *position,
                    menu.position,
                    cursor,
                    *anchor,
                );
                let window = self.window_state.size.dimensions;
                if self.layout_window.open_menu_at(menu, at, *anchor, window) {
                    ProcessEventResult::ShouldRegenerateDomCurrentWindow
                } else {
                    ProcessEventResult::DoNothing
                }
            }
            // Pointer capture is pure engine state: mirror the DLL arm.
            CallbackChange::CapturePointer { node, seat_id } => {
                self.layout_window.pointer_capture = Some(crate::managers::hover::PointerCapture {
                    seat_id: *seat_id,
                    node: *node,
                });
                ProcessEventResult::DoNothing
            }
            CallbackChange::ReleasePointerCapture => {
                self.layout_window.pointer_capture = None;
                ProcessEventResult::DoNothing
            }
            // The hold is engine state too; the popup window it leads to is a
            // second platform window the headless runner does not create, but
            // the manager's bookkeeping (and a scenario asserting on it) works.
            CallbackChange::SetTransientWindowOpen { node, open } => {
                let Some(node_id) = node.node.into_crate_internal() else {
                    return ProcessEventResult::DoNothing;
                };
                if node.dom != DomId::ROOT_ID {
                    return ProcessEventResult::DoNothing;
                }
                // FOCUS RETURN, the same bookkeeping as the desktop shell's
                // arm: remember where focus is as the popup opens, hand it
                // back (with its ring) when the callback closes it. Without
                // it no scenario could cover focus return at all.
                let focus_now = self.layout_window.focus_manager.get_focused_node().copied();
                let restore_to = if *open {
                    if let Some(focused) = focus_now {
                        let visible = self.layout_window.focus_manager.focus_is_visible;
                        self.layout_window
                            .transient_windows
                            .remember_focus_before_open(node_id, focused, visible);
                    }
                    None
                } else {
                    self.layout_window
                        .transient_windows
                        .take_focus_before_open(node_id)
                };
                if self
                    .layout_window
                    .transient_windows
                    .set_forced_open(node_id, *open)
                {
                    if let Some((target, visible)) = restore_to {
                        self.layout_window
                            .focus_manager
                            .set_focused_node_with_visibility(Some(target), visible);
                    }
                    ProcessEventResult::ShouldRegenerateDomCurrentWindow
                } else {
                    ProcessEventResult::DoNothing
                }
            }
            // A control INSIDE an overlay closes "its window": the user dismissing it, exactly as the
            // shell's arm (`Dismissed`, the focus owed back, paid below by the focus return).
            CallbackChange::DismissTransientWindow { node } => {
                let Some(node_id) = node.node.into_crate_internal() else {
                    return ProcessEventResult::DoNothing;
                };
                if node.dom != DomId::ROOT_ID {
                    return ProcessEventResult::DoNothing;
                }
                if self.layout_window.dismiss_transient_window(node_id).is_some() {
                    if let Some((target, visible)) = self
                        .layout_window
                        .transient_windows
                        .take_pending_focus_restore()
                    {
                        self.layout_window
                            .focus_manager
                            .set_focused_node_with_visibility(Some(target), visible);
                    }
                    ProcessEventResult::ShouldRegenerateDomCurrentWindow
                } else {
                    ProcessEventResult::DoNothing
                }
            }
            CallbackChange::SetTransientWindowTorn { node, torn } => {
                let Some(node_id) = node.node.into_crate_internal() else {
                    return ProcessEventResult::DoNothing;
                };
                if node.dom != DomId::ROOT_ID {
                    return ProcessEventResult::DoNothing;
                }
                if self.layout_window.set_transient_window_torn(node_id, *torn) {
                    ProcessEventResult::ShouldRegenerateDomCurrentWindow
                } else {
                    ProcessEventResult::DoNothing
                }
            }
            CallbackChange::PickScreenColor => {
                // The request is recorded (a scenario can assert the widget
                // asked); there is no screen to read headless, so the answer
                // is an immediate "cancelled" on the next pass.
                let channel = self.layout_window.app_services.eyedropper.clone();
                let id = self
                    .layout_window
                    .eyedropper_manager
                    .begin_request(&channel);
                channel.push_result(crate::managers::eyedropper::EyedropperResult {
                    request_id: id,
                    color: None,
                });
                ProcessEventResult::DoNothing
            }
            CallbackChange::ShowTooltip { text, anchor, cause } => {
                self.layout_window.tooltip.ask(*cause, text, *anchor);
                self.sync_tooltip();
                ProcessEventResult::DoNothing
            }
            CallbackChange::HideTooltip { cause } => {
                self.layout_window.tooltip.withdraw(*cause);
                self.sync_tooltip();
                ProcessEventResult::DoNothing
            }
            CallbackChange::TooltipTimer => {
                self.layout_window.tooltip.note_timer();
                self.sync_tooltip();
                ProcessEventResult::DoNothing
            }

            // css-id registrations go through the content chokepoint into the
            // LayoutWindow's OWN ImageCache (the single authority) — the DL
            // build resolves `background-image: url(...)` against it, so the
            // returned tier makes the change visible NOW (the old handler was
            // `unsupported`, and the DLL's was `DoNothing`).
            CallbackChange::AddImageToCache { id, image } => {
                let result = self.layout_window.apply_content_change(
                    crate::overlay::ContentChange::ImageById {
                        id: id.clone(),
                        image: Some(image.clone()),
                    },
                );
                result.tier.to_process_event_result()
            }
            CallbackChange::RemoveImageFromCache { id } => {
                let result = self.layout_window.apply_content_change(
                    crate::overlay::ContentChange::ImageById {
                        id: id.clone(),
                        image: None,
                    },
                );
                result.tier.to_process_event_result()
            }

            // No app data / undo manager: the runner's `RefAny` app data is `()`,
            // so a snapshot or an undo would restore nothing.
            // The runner owns its LayoutWindow directly, and every arm here
            // returns a ProcessEventResult.
            CallbackChange::PlayHaptic { request } => {
                self.layout_window.haptic_manager.play_request(*request);
                // No repaint: a haptic changes nothing on screen.
                ProcessEventResult::DoNothing
            }
            CallbackChange::PlaySound { sound, asked_by } => {
                self.layout_window.sound_manager.play_asked_by(*asked_by, *sound);
                self.record_the_sounds();
                // No repaint: a sound changes nothing on screen.
                ProcessEventResult::DoNothing
            }
            CallbackChange::SetSoundsMuted { muted } => {
                self.layout_window.sound_manager.set_muted(*muted);
                ProcessEventResult::DoNothing
            }
            CallbackChange::SetWidgetSounds { sounds } => {
                self.layout_window.sound_manager.set_widget_sounds(*sounds);
                ProcessEventResult::DoNothing
            }
            CallbackChange::RequestSoftKeyboard { visible } => {
                self.layout_window
                    .text_edit_manager
                    .request_soft_keyboard(*visible);
                ProcessEventResult::DoNothing
            }
            CallbackChange::SetNowPlaying { info } => {
                // Recorded, never published: the runner is headless and has no
                // session bus. Recording it anyway is what lets a test assert
                // that a callback published what it meant to.
                self.layout_window.media_session_manager.set(info.clone());
                // No repaint: the media widget is not part of this window.
                ProcessEventResult::DoNothing
            }
            CallbackChange::SetRemoteSelections { owner, spans } => {
                let _ = self.layout_window.show_person(*owner, spans.as_ref());
                ProcessEventResult::ShouldReRenderCurrentWindow
            }
            CallbackChange::SetTextMarks { host, spans } => {
                if self.layout_window.set_text_marks(*host, spans.as_ref()) {
                    ProcessEventResult::ShouldReRenderCurrentWindow
                } else {
                    ProcessEventResult::DoNothing
                }
            }
            CallbackChange::SetSelectionOwnerColor { owner, color } => {
                self.layout_window
                    .text_edit_manager
                    .set_owner_color(*owner, (*color).into_option());
                ProcessEventResult::ShouldReRenderCurrentWindow
            }
            CallbackChange::CommitUndoSnapshot => {
                self.unsupported("CommitUndoSnapshot", "no app-data undo manager")
            }
            CallbackChange::UndoAppState => {
                self.unsupported("UndoAppState", "no app-data undo manager")
            }
            CallbackChange::RedoAppState => {
                self.unsupported("RedoAppState", "no app-data undo manager")
            }

            // Text input. `process_text_input` records the changeset and
            // reports the affected nodes; the host then dispatches one `Input`
            // event per node and only THEN applies the changeset, so an
            // `On::Input` callback observes the pre-edit text exactly as it
            // does in the DLL. Applying only the first half would edit the text
            // while no callback ever fired.
            CallbackChange::WheelInput { delta_x, delta_y } => {
                // Port of the DLL arm: the platform wheel ingress against the
                // hover hit test, then the physics timer applies the queued
                // input. This runner has no shell to arm the timer at a pass
                // tail, so it is armed here when the queue was idle.
                use azul_core::task::SCROLL_MOMENTUM_TIMER_ID;

                use crate::managers::{
                    hover::InputPointId,
                    scroll_state::{ScrollInputDevice, ScrollInputSource},
                };
                let now = self.now();
                // What is under the pointer is read now, as the shells do on every wheel event:
                // the layout may have changed under a pointer that did not move (a tab switched, a
                // panel hidden), and the hit test from the last motion would name the old box.
                if let Some(pos) = self.window_state.mouse_state.cursor_position.get_position() {
                    self.update_hit_test_at(pos);
                }
                let lw = &mut self.layout_window;
                let recorded = lw.scroll_manager.record_scroll_from_hit_test(
                    *delta_x,
                    *delta_y,
                    ScrollInputSource::WheelDiscrete,
                    ScrollInputDevice::MouseWheel,
                    &lw.hover_manager,
                    &InputPointId::Mouse,
                    now,
                );
                if recorded.is_some() && !lw.timers.contains_key(&SCROLL_MOMENTUM_TIMER_ID) {
                    use crate::{
                        scroll_timer::{scroll_physics_timer_callback, ScrollPhysicsState},
                        timer::{Timer, TimerCallbackType},
                    };
                    let physics = lw
                        .system_style
                        .as_ref()
                        .map_or_default(|s| s.scroll_physics);
                    let interval_ms = physics.timer_interval_ms.max(1);
                    let state =
                        ScrollPhysicsState::new(lw.scroll_manager.get_input_queue(), physics);
                    // `Timer::create` takes `Into<TimerCallback>`: the fn item must be the fn pointer first.
                    let callback: TimerCallbackType = scroll_physics_timer_callback;
                    let timer = Timer::create(
                        RefAny::new(state),
                        callback,
                        self.system_callbacks.get_system_time_fn,
                    )
                    .with_interval(azul_core::task::Duration::System(
                        azul_core::task::SystemTimeDiff::from_millis(u64::from(interval_ms)),
                    ));
                    self.layout_window
                        .add_timer(SCROLL_MOMENTUM_TIMER_ID, timer);
                }
                self.process_window_events(0)
            }
            CallbackChange::CreateTextInput { text } => {
                let affected_nodes = self.layout_window.process_text_input(text.as_str());
                if affected_nodes.is_empty() {
                    return ProcessEventResult::DoNothing;
                }

                // A callback veto kills the recorded edit - same as the DLL.
                let (result, told) = self.tell_recorded_text();
                if told == RecordedText::Vetoed {
                    return result;
                }

                let landed = self.layout_window.apply_pending_text_and_reveal();
                result.max(landed.event_result())
            }

            // An input method's composition: the DLL's arms, step for step.
            // The `LayoutWindow` calls are the ones every shell's IME client
            // makes; a commit inserts through the typed-text arm above, and
            // the pass after it fires the Composition* event the step queued.
            CallbackChange::ImePreedit {
                text,
                cursor_begin,
                cursor_end,
            } => {
                self.layout_window.ime_set_preedit(
                    text.as_str().to_string(),
                    *cursor_begin,
                    *cursor_end,
                );
                self.process_window_events(0)
                    .max(ProcessEventResult::ShouldReRenderCurrentWindow)
            }
            CallbackChange::ImeCommit { text } => {
                let mut result = ProcessEventResult::ShouldReRenderCurrentWindow;
                if self.layout_window.ime_commit(text.as_str()) {
                    result = result.max(self.apply_user_change(&CallbackChange::CreateTextInput {
                        text: text.clone(),
                    }));
                }
                result.max(self.process_window_events(0))
            }
            CallbackChange::ImeCancel => {
                self.layout_window.ime_cancel();
                self.process_window_events(0)
                    .max(ProcessEventResult::ShouldReRenderCurrentWindow)
            }

            // The runner mounts XML documents; it never invokes a layout
            // callback, which is the only thing a route switch changes.
            CallbackChange::SwitchRoute { .. } => {
                self.unsupported("SwitchRoute", "no layout callback — the runner mounts XML")
            }
            CallbackChange::SetLocale { locale } => {
                // The runner mounts XML and runs no `layout()` callback, so
                // nothing here can depend on the locale beyond its strings:
                // re-localize the mounted text in place (the shell's path for
                // a `layout()` that never read the locale).
                let _ = self.layout_window.set_locale(locale.as_str());
                if self.layout_window.relocalize_laid_out_text() {
                    ProcessEventResult::ShouldIncrementalRelayout
                } else {
                    ProcessEventResult::DoNothing
                }
            }
            CallbackChange::SetMode { mode } => {
                // One window and no `layout()` callback: the mode is this
                // window's, and a flip of what it shows is a restyle of the
                // mounted DOM. The runner never publishes the app-global
                // mode - scenarios run side by side in one process. Its
                // "desktop" is its system style.
                let desktop = match self.layout_window.system_style.as_deref().map(|s| s.mode)
                {
                    Some(DarkLightMode::Dark) => DarkLightMode::Dark,
                    _ => DarkLightMode::Light,
                };
                self.layout_window.mode = *mode;
                let target = self.layout_window.window_mode_for(desktop);
                if self.window_state.mode == target {
                    ProcessEventResult::DoNothing
                } else {
                    self.window_state.mode = target;
                    ProcessEventResult::ShouldIncrementalRelayout
                }
            }
            CallbackChange::SetAccessibilityOverride { preferences, reset } => {
                // One window and no platform to ask: its style is the scenario's, and the
                // preferences it reports are the override alone. A restyle of the mounted DOM
                // re-reads them (a text scale re-solves every size), as a shell's adoption of
                // the changed style does.
                self.accessibility_override = if *reset {
                    *preferences
                } else {
                    self.accessibility_override.overlaid(preferences)
                };
                // A window that never had a style (the headless one has none until something sets
                // it) takes the default one first, as a shell's window takes its discovered one at
                // creation: the first style is no change, the override is.
                if self.layout_window.system_style.is_none() {
                    self.layout_window
                        .set_system_style(Arc::new(SystemStyle::default()));
                }
                let mut style = self
                    .layout_window
                    .system_style
                    .as_deref()
                    .cloned()
                    .unwrap_or_default();
                if style.preferences == self.accessibility_override {
                    ProcessEventResult::DoNothing
                } else {
                    style.set_preferences(self.accessibility_override);
                    self.layout_window.set_system_style(Arc::new(style));
                    // (The window event `SystemStyleChanged` is told by the pass `service` runs
                    // after this op's frame, as a shell's next turn does.)
                    ProcessEventResult::ShouldIncrementalRelayout
                }
            }
            CallbackChange::SetSystemAnimations { on } => {
                self.layout_window.set_system_animations(*on);
                ProcessEventResult::DoNothing
            }
            CallbackChange::SetSystemLanguageOverride { locale } => {
                // One window and no platform to ask: the language the style reports is the
                // override, else the default style's. What a shell does when the system's language
                // moves, in the shape this host has: the text of the mounted DOM is translated
                // again in place (the mounted XML has no `layout()` to run), the style is the
                // window's new one, and the pass `service` runs after this op's frame tells
                // `SystemStyleChanged`.
                self.system_language_override = azul_css::system::SystemLanguage::from_platform_tag(
                    locale.as_str(),
                    self.layout_window.known_languages.as_ref(),
                );
                if self.layout_window.system_style.is_none() {
                    self.layout_window
                        .set_system_style(Arc::new(SystemStyle::default()));
                }
                let mut style = self
                    .layout_window
                    .system_style
                    .as_deref()
                    .cloned()
                    .unwrap_or_default();
                // (`SystemStyle` has a `Drop`: a field cannot be moved out of its default; the language's own default is the same en-US.)
                let wanted = self.system_language_override.clone().unwrap_or_default();
                if style.language == wanted {
                    ProcessEventResult::DoNothing
                } else {
                    style.language = wanted;
                    self.layout_window.set_system_style(Arc::new(style));
                    // The runner's text is the mounted document's: whatever it holds that the
                    // localizer translates is translated into the language the window now has.
                    let _ = self.layout_window.relocalize_laid_out_text();
                    ProcessEventResult::ShouldIncrementalRelayout
                }
            }
            CallbackChange::SetTheme { theme } => {
                // One window, and the choice is this window's: the runner
                // never publishes the app-global theme (scenarios run side by
                // side in one process). A theme switch is a DOM RECREATION,
                // and the runner's DOM source is its mounted document: mount
                // it again, so the next pass rebuilds it under the new theme
                // (any DOM mutation an earlier op made to it is dropped, as a
                // rebuilt `layout()` would drop it).
                // `AZ_THEME` outranks the switch here too.
                let theme = azul_core::app_theme::resolve_app_theme(Some(theme.as_str()));
                if self.layout_window.app_theme == theme {
                    ProcessEventResult::DoNothing
                } else {
                    self.layout_window.app_theme = theme;
                    let mounted = self.layout_window.e2e_mount.xml().map(str::to_string);
                    if mounted.is_some() {
                        self.layout_window.e2e_mount.set(mounted);
                    }
                    ProcessEventResult::ShouldRegenerateDomCurrentWindow
                }
            }
        }
    }

    /// A copy that a callback asked for goes into the window's own copy content, and the callback hears of it as from a
    /// desktop that took it (`CopyAnswered` in the next pass).
    fn take_copy(&mut self, content: &azul_layout::managers::selection::ClipboardContent) {
        use azul_core::clipboard::CopyAnswer;
        use azul_layout::managers::clipboard::AppCopy;

        let clipboard = &mut self.layout_window.clipboard_manager;
        clipboard.set_copy_content(content.clone());
        clipboard.copy_has(AppCopy::of(content, AppCopy::Answered(CopyAnswer::Accepted)));
    }

    /// The `CallbackChange::Paste` arm - the same arm as the dll's
    /// (`dll/src/desktop/shell2/common/event.rs::apply_user_change`), which is
    /// the dll's deferred clipboard block for a Ctrl+V with the content handed
    /// in: stage it as the paste content (what a `Paste` callback reads
    /// through `get_clipboard_content`), dispatch `Paste` at the focus, and
    /// unless a callback vetoed it run the engine's paste
    /// (`LayoutWindow::paste_clipboard_content`) and land what it recorded.
    /// The staged content is cleared afterwards either way.
    fn apply_paste(
        &mut self,
        content: &azul_layout::managers::selection::ClipboardContent,
    ) -> ProcessEventResult {
        use azul_core::{
            callbacks::Update,
            events::{EventData, EventSource, EventType, SyntheticEvent},
        };
        use azul_layout::window::PasteOutcome;

        let target = self
            .layout_window
            .focus_manager
            .get_focused_node()
            .copied()
            .unwrap_or(DomNodeId {
                dom: DomId::ROOT_ID,
                node: NodeHierarchyItemId::from_crate_internal(Some(NodeId::ZERO)),
            });
        self.layout_window
            .clipboard_manager
            .set_paste_content(content.clone());
        let now = self.now();
        let paste_event = SyntheticEvent::new(
            EventType::Paste,
            EventSource::User,
            target,
            now,
            EventData::None,
        );
        let (mut result, update, prevented, _) = self.dispatch_events_propagated(&[paste_event]);
        if matches!(update, Update::RefreshDom | Update::RefreshDomAllWindows) {
            result = result.max(ProcessEventResult::ShouldRegenerateDomCurrentWindow);
        }
        if !prevented {
            result = result.max(match self.layout_window.paste_clipboard_content(content) {
                PasteOutcome::Nothing => ProcessEventResult::DoNothing,
                PasteOutcome::Text => ProcessEventResult::ShouldUpdateDisplayListCurrentWindow,
                PasteOutcome::Structural => ProcessEventResult::ShouldIncrementalRelayout,
            });
            // A plain paste RECORDS its text (`process_text_input`), which is told
            // as typed text is; an op has no pass after it that would land it.
            let (heard, _) = self.tell_recorded_text();
            result = result.max(heard);
            let landed = self.layout_window.apply_pending_text_and_reveal();
            result = result.max(landed.event_result());
        }
        self.layout_window.clipboard_manager.clear_paste();
        result
    }

    /// Port of `PlatformWindow::apply_capi_delete`
    /// (`dll/src/desktop/shell2/common/event.rs`) — the `DeleteBackward` /
    /// `DeleteForward` arms, routed onto the SAME path Backspace and Delete
    /// take.
    ///
    /// This host used to carry the PRE-FIX body the DLL deleted: primary
    /// CURSOR only via `text3::edit::delete_backward` / `delete_forward`, so a
    /// Range selection was invisible to it (it deleted one grapheme next to the
    /// selection's cursor instead of the selection), nothing was recorded for
    /// undo, and the caret kept blinking through the edit. A scenario that
    /// deleted through this host therefore validated semantics no shell has.
    fn apply_capi_delete(
        &mut self,
        dom_id: DomId,
        node_id: NodeId,
        forward: bool,
    ) -> ProcessEventResult {
        let target = DomNodeId {
            dom: dom_id,
            node: NodeHierarchyItemId::from_crate_internal(Some(node_id)),
        };
        let now = self.now();
        let lw = &mut self.layout_window;
        if lw.delete_selection(target, forward).is_none() {
            return ProcessEventResult::DoNothing;
        }
        lw.text_edit_manager.blink.reset_blink_on_input(now);
        ProcessEventResult::ShouldUpdateDisplayListCurrentWindow
    }

    /// Record a `CallbackChange` this host cannot apply faithfully, and FAIL the
    /// scenario for it (`run_e2e_test` turns a non-empty list into a red test).
    ///
    /// This is deliberately not a `log_warn` and not a `DoNothing`: an ignored
    /// change makes a scenario that exercises nothing report the same "pass" as
    /// one that exercised everything.
    fn unsupported(&mut self, variant: &str, why: &str) -> ProcessEventResult {
        self.unsupported_changes.push(format!(
            "e2e runner: CallbackChange::{variant} is not supported by the headless runner \
             ({why}) — this scenario cannot be executed faithfully (port the arm from \
             dll/src/desktop/shell2/common/event.rs::apply_user_change)"
        ));
        ProcessEventResult::DoNothing
    }

    /// Port of `common::layout::regenerate_layout` + the headless backend's
    /// render/damage tail: refresh the font snapshot, install the pending mount
    /// document (or keep the already-mounted, possibly-mutated DOM), re-run
    /// layout and render a frame.
    fn regenerate_layout(&mut self) {
        self.refresh_font_snapshot();

        self.layout_window.sync_frame_report();
        self.layout_window.frame_report.dom_regenerations = self
            .layout_window
            .frame_report
            .dom_regenerations
            .saturating_add(1);

        // E2E `mount` override: replace the DOM wholesale with the test's inline
        // XML+CSS document, but ONLY when the mount is dirty — otherwise keep the
        // already-mounted DOM (with any debug DOM mutations applied to it).
        let mount_change = self
            .layout_window
            .e2e_mount
            .take_dirty()
            .then(|| self.layout_window.e2e_mount.xml().map(str::to_string));
        // Whether this pass produces a genuinely NEW tree. Only then is there
        // anything to reconcile: the `None` arm below reuses the SAME
        // `StyledDom` (it is taken back out of `layout_results`), so diffing it
        // against itself would be meaningless work.
        let mut is_new_tree = false;
        let styled_dom = match mount_change {
            Some(Some(xml)) => match azul_layout::xml::parse_xml_to_styled_dom(&xml) {
                Ok(mut sd) => {
                    // The mount's virtual views, in this document as in every one
                    // the mount parses (a theme switch re-parses it).
                    super::apply_mount_views(&self.layout_window, &mut sd);
                    is_new_tree = true;
                    Some(sd)
                }
                Err(_) => None,
            },
            Some(None) => {
                // `unmount`: drop the mounted document entirely.
                self.layout_window.layout_results.clear();
                // ... and with it the scrollbars that were still to fade out
                // (`window_still_moving` would wait for bars that are gone).
                self.layout_window
                    .gpu_state_manager
                    .scrollbar_fade_left_ms
                    .clear();
                self.cpu_backend.previous_display_list = None;
                self.resize_pending = false;
                self.dpi_pending = false;
                return;
            }
            None => self
                .layout_window
                .layout_results
                .remove(&DomId::ROOT_ID)
                .map(|lr| lr.styled_dom),
        };

        let Some(mut styled_dom) = styled_dom else {
            self.resize_pending = false;
            self.dpi_pending = false;
            return;
        };

        // A DPI or size change invalidates every cached rasterisation and every
        // shaped run measured at the old scale.
        if self.resize_pending || self.dpi_pending {
            self.layout_window.clear_caches();
            self.resize_pending = false;
            self.dpi_pending = false;
        }

        // Step 3.4 of `regenerate_layout`: re-run inheritance + rebuild the
        // compact cache on the composed tree.
        styled_dom.recompute_inheritance_and_compact_cache();

        // RECONCILE. This runner is a hand-port of the desktop
        // `regenerate_layout` and, until now, omitted this step entirely — so
        // nothing keyed on `node_moves` (state transfer, manager remap,
        // CSS-override migration, animation) was exercised by ANY headless
        // test. Both implementations now call the same pair.
        let now = self.now();
        let pending = if is_new_tree {
            Some(
                self.layout_window
                    .begin_reconciliation(DomId::ROOT_ID, &mut styled_dom, now),
            )
        } else {
            None
        };
        // An `autofocus` node that mounted takes the focus, as in the desktop shell.
        if let Some(n) = pending.as_ref().and_then(|p| p.autofocus) {
            self.layout_window
                .focus_mounted_autofocus(DomNodeId {
                    dom: DomId::ROOT_ID,
                    node: NodeHierarchyItemId::from_crate_internal(Some(n)),
                });
        }

        self.layout(styled_dom, true);

        // Last geometry exists now, so pairs complete and enters start.
        if let Some(pending) = pending {
            self.layout_window
                .finish_reconciliation(DomId::ROOT_ID, &pending);

            // REBUILD the display list once, if anything started animating.
            //
            // Ordering makes this unavoidable: the display list is produced by
            // `layout_and_generate_display_list`, but a FLIP cannot be computed
            // until AFTER layout (it needs Last geometry), so the list above was
            // built while no animation keys existed — and the builder only emits
            // `PushReferenceFrame` for a node that HAS a key. Without this pass
            // the per-frame transform updates have nothing to drive and the
            // element jumps to its destination instead of travelling there.
            //
            // Once per transition START, not per frame: every subsequent frame
            // is a pure GPU-key update, which is the property the whole design
            // rests on.
            if !self.layout_window.animations.is_empty() {
                // DISPLAY LIST only — the solved layout is reused untouched.
                // `regenerate_display_list_for_dom` also hands the builder the
                // GPU value cache, which is what lets it see the animation keys
                // minted a moment ago and emit the reference frames.
                self.layout_window
                    .regenerate_display_list_for_dom(DomId::ROOT_ID);
            }
        }

        // Parity with the DLL's `regenerate_layout` tail: a focus parked
        // before the FIRST layout is applied right after the layout that made
        // it resolvable, so the caret is seeded in this very frame.
        if self.layout_window.focus_manager.has_deferred_focus_target() {
            self.layout_window.finalize_pending_focus_changes();
        }

        // The menus this layout opened or closed.
        self.record_the_sounds();
        self.render_and_record();
    }

    /// The sounds asked for since the last call are decided and recorded, never played: the runner is headless, so
    /// `assert_sound` reads the recording. No clock: a run records every request (the pacing belongs to a shell that has
    /// a real one).
    fn record_the_sounds(&mut self) {
        let audio = self.layout_window.system_style.as_deref().map_or_default(|style| style.audio);
        let platform = azul_core::sound::SoundPlatform::current();
        self.layout_window.sound_manager.record_without_playing(platform, audio, None, "headless");
    }

    /// Port of `common::layout::incremental_relayout` + the headless backend's
    /// render/damage tail: re-run layout on the EXISTING (already mutated)
    /// `StyledDom`, then render.
    ///
    /// This is NOT the same as `regenerate_layout()` for an in-place DOM
    /// mutation: `regenerate_layout` short-circuits on
    /// `is_layout_equivalent(old, new)`, and after an in-place mutation "old"
    /// and "new" are the same DOM — so layout would be skipped and the frame
    /// would keep the pre-mutation shaped text and geometry forever.
    fn relayout_only(&mut self) {
        // The resize fast path lands here: the pending size change is consumed
        // by re-laying-out the existing StyledDom at the new
        // `self.window_state` size — WITHOUT `clear_caches()`. Keeping the
        // warm shaping/intrinsics caches is the entire point of the fast path
        // (shaping depends on font size and DPI, not on the viewport); DPI
        // changes never come through here (always a full regeneration).
        self.resize_pending = false;
        // Only the styled DOM is kept: the rest of the old result (its `layout_tree`, the very
        // `Arc` the solver's cache holds) goes before the pass. Held across it, the pass found the
        // tree shared and copied it whole (`solver3::cache::unshare`) on every resize (A3-window-09).
        let styled_dom = self
            .layout_window
            .layout_results
            .remove(&DomId::ROOT_ID)
            .map(|layout_result| layout_result.styled_dom);
        if let Some(styled_dom) = styled_dom {
            self.layout(styled_dom, false);
        }
        self.render_and_record();
    }

    /// CPU-render the current frame and publish its damage onto the
    /// `LayoutWindow`, where `CallbackInfo::get_layout_window()` — and therefore
    /// an E2E assertion — can see it.
    fn render_and_record(&mut self) {
        // The shells drain the queued VirtualView re-invocations right before
        // every frame (`drain_virtual_view_updates`, dll/.../common/layout.rs):
        // an edge approach seen by the ScrollTo arm, a `trigger_virtual_view_rerender`
        // from a callback. This host never did — a `wheel` past a view's edge
        // queued a re-materialization that no frame ran, so the pages stayed
        // frozen on their first window in E2E while the shells moved on.
        // (The re-materialized child's list is built by the invoke itself and
        // the parent's item is re-pointed by the drain; the hit tester is
        // re-derived at the end of `service()`.)
        self.layout_window.process_pending_virtual_view_updates(
            &self.window_state,
            &self.renderer_resources,
            &self.system_callbacks,
        );

        // The scrollbar thumb transform and fade opacity live in the GPU value
        // cache, which the WebRender builders refresh every frame and the CPU
        // path has to refresh by hand. `LayoutWindow::refresh_scrollbar_gpu_cache_for_cpu_frame`
        // says so in its own doc comment ("before `CpuBackend::render_frame`"),
        // and ALL SEVEN DLL platform loops call it — this host did not. So the
        // cache was only ever advanced by a full relayout: `scrollbar_fade_active`
        // never became true, `has_gpu_damage` never became true from a fade, and
        // NO SCROLLBAR FADE WAS OBSERVABLE IN E2E AT ALL. The `full.rs:5285`
        // leak check for "an idle scrollbar'd window re-presenting forever"
        // could not fire either.
        //
        // `prepare_frame_cpu` is the shared per-frame content preparation
        // (journal frame clock + RenderImageCallback invocation through the
        // content chokepoint + that scrollbar refresh). Before it existed this
        // host never invoked image callbacks at all — every callback image
        // rendered as the announced grey placeholder in E2E.
        let gpu_cache_moved = self.layout_window.prepare_frame_cpu();

        let width = self.window_state.size.dimensions.width;
        let height = self.window_state.size.dimensions.height;
        #[allow(clippy::cast_precision_loss)]
        let dpi = self.window_state.size.dpi as f32 / 96.0;
        self.cpu_backend.render_frame(
            &self.layout_window,
            &self.renderer_resources,
            width,
            height,
            dpi,
        );
        let paint = self.cpu_backend.last_frame_damage.clone();
        let present = self.cpu_backend.last_present_damage.clone();
        self.layout_window.record_frame(paint, present);
        #[cfg(test)]
        self.frame_work.note(self.layout_window.frame_timings());

        // "If any scrollbar is actively fading (0 < opacity < 1), schedule
        // another frame so the fade-out animation runs to completion." — the
        // tail of every DLL present path, ported. See `Runner::pending_redraw`.
        //
        // `gpu_cache_moved` is the extra term the DLL does not need and this
        // host does: the frame that lands the fade on opacity 0.0 clears
        // `scrollbar_fade_active` and still repaints the strip the scrollbar
        // vacated, so stopping on the flag alone leaves the LAST frame carrying
        // damage. A shell does not care (nothing asks it whether it settled);
        // an idleness assertion reads exactly that frame. One more frame after
        // the last change is what makes "settled" observable.
        self.pending_redraw =
            self.layout_window.gpu_state_manager.scrollbar_fade_active || gpu_cache_moved;

        // Publish the DAMAGE-DRIVEN framebuffer so `assert_damage_sound`'s
        // `pixel_identity` check can compare it against an independent full
        // repaint (`CallbackInfo::take_screenshot`). Only this host can: the DLL
        // presents from the GPU, which is why the op FAILS there rather than
        // silently skipping the check.
        #[cfg(feature = "cpurender")]
        if let Some(frame) = self.cpu_backend.last_frame.as_ref() {
            super::full::e2e_set_presented_frame(&self.layout_window, frame);
        }
    }

    /// Port of the font-snapshot block at the top of `regenerate_layout`: the
    /// window's font cache is re-installed from the async registry (or from the
    /// app-level cache when there is none) before every DOM regeneration.
    fn refresh_font_snapshot(&mut self) {
        #[cfg(feature = "font_async_registry")]
        if let Some(registry) = self.font_registry.as_ref() {
            // Avoid replacing a complete font cache with an incomplete snapshot
            // while the background builder threads are still parsing fonts.
            let current_cache_empty = self.layout_window.font_manager.fc_cache.is_empty();
            let build_complete = registry.is_build_complete();
            if current_cache_empty || build_complete {
                let font_stacks = rust_fontconfig::config::tokenize_common_families(
                    rust_fontconfig::OperatingSystem::current(),
                );
                registry.request_fonts(&font_stacks);
                self.layout_window
                    .font_manager
                    .replace_fc_cache(registry.shared_cache());
            }
            return;
        }
        // Fallback: use the app-level cache directly.
        self.layout_window
            .font_manager
            .replace_fc_cache(self.app_fc_cache.clone());
    }

    /// Port of the DLL event loop's keyboard-default-action pass: Tab →
    /// FocusNext/Previous, Escape → `ClearFocus`. Runs once per pass that saw a
    /// `KeyDown`, which is the DLL's `has_key_event` gate.
    ///
    /// Returns `(result, focus_changed)`; the caller uses `focus_changed` to
    /// decide whether to dispatch Blur/Focus and re-enter the pass.
    ///
    /// Runs once per SEAT that has a `KeyDown` in `synthetic_events`, in
    /// arrival order (9b-ii-a-i-d-v-a): each seat's own keyboard state and
    /// own focus drive its action, the same loop the dll shell runs. Before
    /// this the runner read only the primary's keyboard and focus, so a seat's
    /// Tab in a scenario did nothing (the seat's keycode lives in ITS keyboard
    /// state, which the primary-only read never saw).
    fn run_keyboard_default_action(
        &mut self,
        synthetic_events: &[azul_core::events::SyntheticEvent],
    ) -> (ProcessEventResult, bool) {
        let mut seats: Vec<u64> = Vec::new();
        for e in synthetic_events
            .iter()
            .filter(|e| e.event_type == azul_core::events::EventType::KeyDown)
        {
            let seat = azul_layout::managers::hover::seat_of_event(e);
            if !seats.contains(&seat) {
                seats.push(seat);
            }
        }
        let mut result = ProcessEventResult::DoNothing;
        let mut changed = false;
        for seat in seats {
            let (r, c) = self.run_keyboard_default_action_for_seat(seat);
            result = result.max(r);
            changed |= c;
        }
        (result, changed)
    }

    /// Fold the gamepad snapshots waiting in the app's queue into the manager, in arrival order,
    /// as the shells' capability pump does. A scenario's backend is the `gamepad_*` ops, which park
    /// their snapshots in that queue exactly where gilrs would.
    fn drain_gamepad_states(&mut self) {
        let lw = &mut self.layout_window;
        for state in lw.app_services.gamepad.drain() {
            lw.gamepad_manager.set_state(state);
        }
    }

    /// The focus move a newly pressed D-pad button asks for (port of the shells' arm):
    /// `pressed` is the EDGE mask of this pass, so a held button moves focus once. The move
    /// shows the focus ring, as a D-pad is a keyboard-class navigation device; no node in that
    /// direction keeps the current focus. Returns whether the primary focus changed.
    fn run_gamepad_default_action(
        &mut self,
        pressed: u32,
        focused: Option<DomNodeId>,
    ) -> (ProcessEventResult, bool) {
        use azul_layout::{
            default_actions::{default_action_to_focus_target, determine_gamepad_default_action},
            managers::focus_cursor::FocusResolution,
        };

        let action = determine_gamepad_default_action(pressed);
        let Some(target) = default_action_to_focus_target(&action) else {
            return (ProcessEventResult::DoNothing, false);
        };
        let Ok(FocusResolution::Resolved(new_focus)) = self
            .layout_window
            .resolve_focus_target_live(&target, focused)
        else {
            return (ProcessEventResult::DoNothing, false);
        };
        if Some(new_focus) == focused {
            return (ProcessEventResult::DoNothing, false);
        }
        (self.set_focus(Some(new_focus), focused, FocusMovedBy::Keys), true)
    }

    /// One seat's slice of [`Self::run_keyboard_default_action`]. The
    /// returned `focus_changed` is only ever `true` for the PRIMARY seat: the
    /// pass's Blur/Focus re-entry reads the primary's focus, and a seat's
    /// focus move has no Blur/Focus dispatch in the runner (the dll's seat
    /// drain owns that; 9b-ii-a-i-d-iii is the open styling/a11y half).
    fn run_keyboard_default_action_for_seat(&mut self, seat: u64) -> (ProcessEventResult, bool) {
        use azul_core::events::DefaultAction;
        use azul_layout::default_actions::default_action_to_focus_target;

        let is_primary = seat == azul_core::window::PRIMARY_POINTER_SEAT;
        let ks = if is_primary {
            self.window_state.keyboard_state.clone()
        } else {
            self.window_state
                .keyboard_seat(seat)
                .cloned()
                .unwrap_or_else(|| self.window_state.keyboard_state.clone())
        };
        let focused = self.layout_window.focus_manager.focused_node_for(seat);
        let editing_state = self
            .layout_window
            .build_editing_query_state_for_seat(seat, focused);
        // LIVE spatial navigation (scroll offsets, transforms, focus scope),
        // the same call the dll shell makes.
        let action = self.layout_window.keyboard_default_action(
            &ks,
            focused,
            false,
            editing_state.as_ref(),
        );
        #[cfg(feature = "std")]
        if self.layout_window.settings.e2e.act_debug {
            std::eprintln!(
                "[act] seat={} key={:?} focused={:?} action={:?}",
                seat,
                ks.current_virtual_keycode,
                focused,
                action.action
            );
        }
        if !action.has_action() {
            return (ProcessEventResult::DoNothing, false);
        }

        match &action.action {
            // The DIRECTIONAL four were missing here (9a-i-b-i): the shells
            // apply every focus action through the same resolver, but the
            // headless runner listed only the Tab family, so an arrow that
            // the decision function had already resolved to a focus move did
            // nothing in a scenario - the spatial-navigation corpus could
            // never have gone green, or red.
            DefaultAction::FocusNext
            | DefaultAction::FocusPrevious
            | DefaultAction::FocusFirst
            | DefaultAction::FocusLast
            | DefaultAction::FocusUp
            | DefaultAction::FocusDown
            | DefaultAction::FocusLeft
            | DefaultAction::FocusRight => {
                let Some(target) = default_action_to_focus_target(&action.action) else {
                    return (ProcessEventResult::DoNothing, false);
                };
                let Ok(resolved) = self
                    .layout_window
                    .resolve_focus_target_live(&target, focused)
                else {
                    return (ProcessEventResult::DoNothing, false);
                };
                // Tab with nothing tabbable is a MISS, not a clear — keep the
                // current focus (mirrors the dll shell arm).
                use azul_layout::managers::focus_cursor::FocusResolution;
                let new_focus = match resolved {
                    FocusResolution::Resolved(n) => Some(n),
                    FocusResolution::ClearRequested => None,
                    FocusResolution::NotFound | FocusResolution::Deferred => {
                        return (ProcessEventResult::DoNothing, false);
                    }
                };
                if new_focus == focused {
                    return (ProcessEventResult::DoNothing, false);
                }
                if !is_primary {
                    return (self.set_seat_focus(seat, new_focus), false);
                }
                // `:focus-visible`: this is the KEYBOARD route, so the ring
                // shows. Mirrors the dll shell's arm - the runner is a port of
                // it, and a modality set in only one of the two would make the
                // harness disagree with the device about whether focus is
                // indicated.
                (self.set_focus(new_focus, focused, FocusMovedBy::Keys), true)
            }
            DefaultAction::ClearFocus => {
                if focused.is_none() {
                    return (ProcessEventResult::DoNothing, false);
                }
                if !is_primary {
                    return (self.set_seat_focus(seat, None), false);
                }
                if self.layout_window.escape_in_a_text() {
                    return (ProcessEventResult::ShouldUpdateDisplayListCurrentWindow, false);
                }
                (self.set_focus(None, focused, FocusMovedBy::PressOrApp), true)
            }
            DefaultAction::InsertLineBreakAtCursor { target } => {
                // Same as the DLL shells: plain-text Enter records a literal
                // "\n" and applies it directly (the apply tail already ran
                // this pass). Veto is honored by the !prevent_default gate
                // around default actions.
                if let Some(node_id) = target.node.into_crate_internal() {
                    let old_inline = self
                        .layout_window
                        .get_text_before_textinput(target.dom, node_id);
                    let old_text = self
                        .layout_window
                        .extract_text_from_inline_content(&old_inline);
                    use crate::managers::text_input::TextInputSource;
                    self.layout_window.text_input_manager.record_input(
                        *target,
                        "\n".to_string(),
                        old_text,
                        TextInputSource::Keyboard,
                    );
                    let r = self
                        .layout_window
                        .apply_pending_text_and_reveal()
                        .event_result();
                    // Applied outside the record pipeline's event window —
                    // owe the host its Input dispatch (drained at pass tail).
                    self.layout_window
                        .text_edit_manager
                        .owe_edit_notice(*target, azul_core::window::PRIMARY_POINTER_SEAT);
                    (r, false)
                } else {
                    (ProcessEventResult::DoNothing, false)
                }
            }
            DefaultAction::SplitBlockAtCursor { .. }
            | DefaultAction::MergeWithPrevious { .. }
            | DefaultAction::MergeWithNext { .. } => {
                // Same one-liner as the DLL shells: structural edits record;
                // a materialized preview paints on the next relayout.
                if self
                    .layout_window
                    .record_structural_default_action_for_seat(seat, &action.action)
                    .is_some()
                {
                    (ProcessEventResult::ShouldIncrementalRelayout, false)
                } else {
                    (ProcessEventResult::DoNothing, false)
                }
            }
            // ACTIVATION (Enter / Space on a focused element). Dispatches the
            // SAME synthetic Click the dll shell sends, which
            // `matches_hover_filter` maps onto `HoverEventFilter::MouseUp` -
            // the very filter the accessibility path already resolves
            // `AccessibilityAction::Default` to (window.rs). Keyboard, screen
            // reader and pointer activation therefore all reach one listener
            // set. Without this arm the runner fell through to DoNothing, so
            // the headless harness could not see the device bug at all.
            DefaultAction::ActivateFocusedElement { target } => {
                // Pressed until the key goes up (`show_pointer_states`), as in the shells.
                let mut pressed_look = ProcessEventResult::DoNothing;
                if let Some(node) = target.node.into_crate_internal() {
                    self.layout_window.focus_manager.pressed_by_key = true;
                    pressed_look = self.layout_window.restyle_pressed(
                        &BTreeMap::from([(target.dom, vec![node])]),
                        azul_layout::state_looks::PressedBefore::Stay,
                    );
                }
                let click = azul_core::events::SyntheticEvent::new(
                    azul_core::events::EventType::Click,
                    azul_core::events::EventSource::User,
                    *target,
                    self.now(),
                    azul_core::events::EventData::None,
                );
                let (r, _update, _, _) = self.dispatch_events_propagated(&[click]);
                (pressed_look.max(r), false)
            }
            // An arrow key that spatial navigation turned into a SCROLL of a
            // named container. Port of the dll arm, through the same
            // `LayoutWindow` helper, except that the runner applies the offset
            // at once (its `ScrollTo` arm does the same): scenario time is
            // virtual, and an eased scroll would make the offset depend on
            // frame pacing.
            DefaultAction::ScrollContainer {
                container,
                direction,
                amount,
            } => {
                let now = self.now();
                let scrolled = self.layout_window.scroll_container_by_keyboard(
                    *container,
                    *direction,
                    *amount,
                    std::time::Duration::from_millis(0).into(),
                    now,
                );
                if scrolled {
                    self.layout_window.scroll_manager.calculate_scrollbar_states();
                    (ProcessEventResult::ShouldReRenderCurrentWindow, false)
                } else {
                    (ProcessEventResult::DoNothing, false)
                }
            }
            // Ctrl/Cmd+B / I / U: the typing style at the caret, as the dll
            // shell sets it.
            //
            // The toggle changes nothing on screen, so the editing host hears
            // it: `TypingStyleChanged`, after the toggle (EVENTS7) - the
            // shell's dispatch, ported.
            DefaultAction::ToggleTextFormat { target, format } => {
                if !(is_primary && self.layout_window.toggle_text_format(*target, *format)) {
                    return (ProcessEventResult::DoNothing, false);
                }
                let changed = azul_core::events::SyntheticEvent::new(
                    azul_core::events::EventType::TypingStyleChanged,
                    azul_core::events::EventSource::User,
                    *target,
                    self.now(),
                    azul_core::events::EventData::None,
                );
                let (r, update, _, _) = self.dispatch_events_propagated(&[changed]);
                if matches!(
                    update,
                    azul_core::callbacks::Update::RefreshDom
                        | azul_core::callbacks::Update::RefreshDomAllWindows
                ) {
                    return (
                        r.max(ProcessEventResult::ShouldRegenerateDomCurrentWindow),
                        false,
                    );
                }
                (r, false)
            }
            // ==== E1: `ScrollFocusedContainer` ====
            // PgUp / PgDn / Space / Home / End, and an arrow with nowhere to
            // go: the nearest overflowing box around this seat's focus (or
            // the node under the pointer), through the helper the dll arm
            // calls - applied at once, like `ScrollContainer` above.
            DefaultAction::ScrollFocusedContainer { direction, amount } => {
                let now = self.now();
                let scrolled = self.layout_window.scroll_focused_container_by_keyboard(
                    focused,
                    *direction,
                    *amount,
                    std::time::Duration::from_millis(0).into(),
                    now,
                );
                if scrolled {
                    self.layout_window.scroll_manager.calculate_scrollbar_states();
                    (ProcessEventResult::ShouldReRenderCurrentWindow, false)
                } else {
                    (ProcessEventResult::DoNothing, false)
                }
            }
            // Ctrl/Cmd+Z, Ctrl/Cmd+Shift+Z / Y after the callbacks: the
            // editing host's text undo / redo unless an editor with its own
            // history vetoed it - the dll's arms, through the same
            // `LayoutWindow` body (EVENTS7). The primary's only: a second
            // seat's key is its `SeatShortcut`.
            DefaultAction::UndoTextEdit { target } => {
                if is_primary && self.layout_window.undo_text_edit(azul_core::window::PRIMARY_POINTER_SEAT, *target) {
                    (ProcessEventResult::ShouldUpdateDisplayListCurrentWindow, false)
                } else {
                    (ProcessEventResult::DoNothing, false)
                }
            }
            DefaultAction::RedoTextEdit { target } => {
                if is_primary && self.layout_window.redo_text_edit(azul_core::window::PRIMARY_POINTER_SEAT, *target) {
                    (ProcessEventResult::ShouldUpdateDisplayListCurrentWindow, false)
                } else {
                    (ProcessEventResult::DoNothing, false)
                }
            }
            // Ctrl/Cmd+A with no focus, over static text no callback claimed: the
            // dll's arm, through the same `LayoutWindow` body as the shortcut of an
            // editing focus.
            DefaultAction::SelectAllText => {
                if is_primary && self.layout_window.select_all_in_focus() {
                    (ProcessEventResult::ShouldUpdateDisplayListCurrentWindow, false)
                } else {
                    (ProcessEventResult::DoNothing, false)
                }
            }
            _ => (ProcessEventResult::DoNothing, false),
        }
    }

    /// Publish layout's scroll containers into the `ScrollManager`.
    ///
    /// This used to be a hand-maintained PORT of the dll's copy, so a scroll
    /// bug could be fixed in one host and left standing in the other. Both
    /// call the same function now.
    fn register_scroll_nodes(&mut self) {
        let now = self.now();
        crate::managers::scroll_registration::register_scroll_nodes(&mut self.layout_window, &now);
    }
}

/// `:seat-focus` restyle for a NON-primary seat (9b-ii-a-i-d-iii-a), the port
/// of the DLL's `apply_seat_focus_restyle`: the node that lost this seat's
/// focus drops the pseudo-class unless another seat still focuses it, the
/// node that gained it takes it.
fn apply_seat_focus_restyle(
    layout_window: &mut LayoutWindow,
    old_focus: Option<DomNodeId>,
    new_focus: Option<DomNodeId>,
) -> ProcessEventResult {
    use azul_core::diff::ChangeAccumulator;

    let old_focus = old_focus.filter(|n| {
        layout_window
            .focus_manager
            .seats_focusing(n)
            .iter()
            .all(|s| *s == 0)
    });
    let per_dom = layout_window.focus_change_per_dom(old_focus, new_focus);
    if per_dom.is_empty() {
        return ProcessEventResult::DoNothing;
    }
    let mut result = ProcessEventResult::DoNothing;
    for (dom_id, crate::window::DomFocusChange { lost, gained, .. }) in per_dom {
        let Some(layout_result) = layout_window.layout_results.get_mut(&dom_id) else {
            result = result.max(ProcessEventResult::ShouldReRenderCurrentWindow);
            continue;
        };
        let restyle_result = layout_result
            .styled_dom
            .restyle_on_seat_focus_change(lost, gained);
        let r = if restyle_result.changed_nodes.is_empty()
            && lost.is_none()
            && gained.is_none()
        {
            // A DOM the seat's focus only passes through (the host of a `VirtualView`):
            // nothing to rebuild, as the shell's twin.
            ProcessEventResult::ShouldReRenderCurrentWindow
        } else if restyle_result.changed_nodes.is_empty() || restyle_result.gpu_only_changes {
            repaint_restyled_dom(layout_window, dom_id)
        } else {
            let mut accumulator = ChangeAccumulator::new();
            accumulator.merge_restyle_result(&restyle_result);
            if accumulator.needs_layout() {
                ProcessEventResult::ShouldIncrementalRelayout
            } else if accumulator.needs_paint_only() {
                repaint_restyled_dom(layout_window, dom_id)
            } else {
                ProcessEventResult::ShouldReRenderCurrentWindow
            }
        };
        result = result.max(r);
    }
    result
}

/// Port of the DLL's `repaint_restyled_dom`: a restyle that changed paint only rebuilds the
/// display list of the DOM it touched, here, and the frame is a repaint of it. The root's list
/// is not what a restyle of a `VirtualView`'s nodes changes.
fn repaint_restyled_dom(layout_window: &mut LayoutWindow, dom_id: DomId) -> ProcessEventResult {
    layout_window.regenerate_display_list_for_dom(dom_id);
    ProcessEventResult::ShouldReRenderCurrentWindow
}

/// Port of the DLL's `apply_focus_restyle` (`.../common/event.rs`): apply the
/// `:focus` / `:focus-within` state change to the styled DOM and classify how
/// much work the resulting property deltas need.
///
/// Without this a click (or a Tab) moved focus but left the node painted
/// unfocused until the next full DOM regeneration.
fn apply_focus_restyle(
    layout_window: &mut LayoutWindow,
    old_focus: Option<DomNodeId>,
    new_focus: Option<DomNodeId>,
) -> ProcessEventResult {
    let mut result = ProcessEventResult::DoNothing;
    for (dom_id, change) in layout_window.focus_change_per_dom(old_focus, new_focus) {
        result = result.max(apply_focus_restyle_in_dom(layout_window, dom_id, change));
    }
    result
}

/// `:focus` / `:focus-within` restyle of ONE DOM for nodes of THAT DOM.
fn apply_focus_restyle_in_dom(
    layout_window: &mut LayoutWindow,
    dom_id: DomId,
    change: crate::window::DomFocusChange,
) -> ProcessEventResult {
    use azul_core::{diff::ChangeAccumulator, styled_dom::FocusChange};

    let (old_focus, new_focus) = (change.lost, change.gained);

    // The states before the flip: a declared `animation` fades from them.
    let before = layout_window.node_states(dom_id, old_focus.into_iter().chain(new_focus));
    // Whether the new focus is SEEN (`:focus-visible`), as the shell's twin.
    let visible = layout_window.focus_manager.focus_is_visible;
    let Some(layout_result) = layout_window.layout_results.get_mut(&dom_id) else {
        return ProcessEventResult::ShouldReRenderCurrentWindow;
    };

    let mut restyle_result = layout_result.styled_dom.restyle_on_focus_change(
        FocusChange {
            lost_focus: old_focus,
            gained_focus: new_focus,
        },
        (change.lost_within, change.gained_within),
    );
    if let (Some(gained), true) = (new_focus, visible) {
        restyle_result.merge(
            layout_result
                .styled_dom
                .restyle_on_focus_visibility(gained, true),
        );
    }
    let _faded = layout_window.seed_state_change_transitions(dom_id, &before, &restyle_result.changed_nodes);

    if restyle_result.changed_nodes.is_empty() && old_focus.is_none() && new_focus.is_none() {
        // A host the focus only passes through (the `VirtualView` around it) paints
        // neither the caret nor the ring: its list is what it was.
        return ProcessEventResult::ShouldReRenderCurrentWindow;
    }
    if restyle_result.changed_nodes.is_empty() {
        // Nothing the cascade calls a change, but the caret and the
        // `:focus`-conditional paint are built FROM focus state.
        return repaint_restyled_dom(layout_window, dom_id);
    }
    // As the shell does, before the classification: the layout pass that follows lays out the
    // nodes this names - without it a padding that `:focus-within` changes is not laid out.
    layout_window.stage_css_dirty(dom_id, &restyle_result);
    if restyle_result.gpu_only_changes {
        return repaint_restyled_dom(layout_window, dom_id);
    }

    let mut accumulator = ChangeAccumulator::new();
    accumulator.merge_restyle_result(&restyle_result);
    if accumulator.needs_layout() {
        ProcessEventResult::ShouldIncrementalRelayout
    } else if accumulator.needs_paint_only() {
        // THE SAME LAW AS THE SHELL (33d875e27): a producer of the
        // ShouldUpdateDisplayList tier rebuilds its own list; the tier only
        // asks to present. This copy of the function had the same hole, so
        // `pressing_tab_leaves_a_visible_focus_ring` below could not see the
        // defect it exists to catch - a gate with the wrong premise.
        repaint_restyled_dom(layout_window, dom_id)
    } else {
        ProcessEventResult::ShouldReRenderCurrentWindow
    }
}

/// Port of the caret half of the DLL's `SystemChange::SetFocus` /
/// `CallbackChange::SetFocusTarget` handling.
///
/// `handle_focus_change_for_cursor_blink` is what FLAGS a contenteditable focus
/// for caret initialisation; `finalize_pending_focus_changes` (already called at
/// the end of every pass) is what turns that flag into a real cursor. The runner
/// called only the second one, so the flag was never set, no cursor was ever
/// created, and `text_input` went through `record_text_input` (which only needs a
/// focused node) into `apply_text_changeset` (which needs a CURSOR) and produced
/// zero dirty nodes — a silent no-op with focus in place.
///
/// The returned `CursorBlinkTimerAction` is HONOURED: this host now has a timer
/// driver ([`Runner::pump_timers`]), so focusing a contenteditable really
/// registers `CURSOR_BLINK_TIMER_ID` and leaving one really removes it. The
/// action used to be dropped on the floor with "no timer driver, the caret is
/// drawn steady instead of blinking", which made caret blink untestable.
///
/// The DLL splits this over two seams — the platform trait's
/// `start_timer` / `stop_timer` arm the OS wakeup, and
/// `CallbackChange::StartCursorBlinkTimer` is what inserts the `Timer` into
/// `LayoutWindow::timers`. Here the two are the same thing: `timers` IS the
/// driver, so `Start` inserts and `Stop` removes, exactly as the DLL's
/// `StartCursorBlinkTimer` / `StopCursorBlinkTimer` arms do.
fn arm_caret_for_focus(
    layout_window: &mut LayoutWindow,
    new_focus: Option<DomNodeId>,
    window_state: &FullWindowState,
) {
    let action = layout_window.handle_focus_change_for_cursor_blink(new_focus, window_state);
    drive_the_caret_timer(layout_window, action);
}

/// The timer of the caret's blink starts, starts again with another interval or ends, as `action` says.
fn drive_the_caret_timer(layout_window: &mut LayoutWindow, action: azul_layout::CursorBlinkTimerAction) {
    use azul_core::task::CURSOR_BLINK_TIMER_ID;
    use azul_layout::CursorBlinkTimerAction;

    match action {
        CursorBlinkTimerAction::Start(timer) => {
            layout_window.add_timer(CURSOR_BLINK_TIMER_ID, timer);
        }
        CursorBlinkTimerAction::Restart(timer) => {
            layout_window.remove_timer(&CURSOR_BLINK_TIMER_ID);
            layout_window.add_timer(CURSOR_BLINK_TIMER_ID, timer);
        }
        CursorBlinkTimerAction::Stop => {
            layout_window.remove_timer(&CURSOR_BLINK_TIMER_ID);
        }
        CursorBlinkTimerAction::NoChange => {}
    }
}

/// Port of `parse_node_type_from_str` (dll/.../common/event.rs) — the `insert_node`
/// op's `node_type` string (`"div"`, `"p"`, `"text:HELLO"`, …) → `NodeType`.
fn parse_node_type_from_str(s: &str) -> azul_core::dom::NodeType {
    use azul_core::dom::NodeType;
    if let Some(text) = s.strip_prefix("text:") {
        // The text holds its characters as the input rule has them, as every text does.
        let text = azul_css::input_chars::normalize_input_text(text).into_owned();
        return NodeType::Text(azul_css::css::BoxOrStatic::heap(text.into()));
    }
    match s.to_lowercase().as_str() {
        "html" => NodeType::Html,
        "head" => NodeType::Head,
        "body" => NodeType::Body,
        "p" => NodeType::P,
        "article" => NodeType::Article,
        "section" => NodeType::Section,
        "nav" => NodeType::Nav,
        "aside" => NodeType::Aside,
        "header" => NodeType::Header,
        "footer" => NodeType::Footer,
        "main" => NodeType::Main,
        "h1" => NodeType::H1,
        "h2" => NodeType::H2,
        "h3" => NodeType::H3,
        "h4" => NodeType::H4,
        "h5" => NodeType::H5,
        "h6" => NodeType::H6,
        "br" => NodeType::Br,
        "hr" => NodeType::Hr,
        "pre" => NodeType::Pre,
        "blockquote" => NodeType::BlockQuote,
        "ul" => NodeType::Ul,
        "ol" => NodeType::Ol,
        "li" => NodeType::Li,
        "table" => NodeType::Table,
        "thead" => NodeType::THead,
        "tbody" => NodeType::TBody,
        "tr" => NodeType::Tr,
        "th" => NodeType::Th,
        "td" => NodeType::Td,
        "form" => NodeType::Form,
        "label" => NodeType::Label,
        "input" => NodeType::Input,
        "button" => NodeType::Button,
        _ => NodeType::Div,
    }
}

fn fail_result(test: &E2eTest, reason: &str) -> E2eTestResult {
    E2eTestResult {
        name: test.name.clone(),
        status: "fail".into(),
        skip_reason: None,
        duration_ms: 0,
        step_count: test.steps.len(),
        steps_passed: 0,
        steps_failed: test.steps.len(),
        steps: Vec::new(),
        final_screenshot: Some(format!("[runner] {reason}")),
    }
}

/// Run a single E2E JSON test end-to-end through the REAL server op-dispatch,
/// headlessly. Returns the server's own [`E2eTestResult`] (pass/fail + per-step
/// results) — the same value the HTTP `run_e2e_tests` command produces.
#[must_use]
/// The nodes of `styled_dom` that listen to a window event (`EventFilter::Window`), in node order and
/// once each: `StyledDom::nodes_with_window_callbacks`, the list `StyledDom::create` makes and the
/// appends extend (the shells' `nodes_listening_to_window_events`, A6-08; a deleted node's emptied
/// handlers match nothing).
fn window_listeners(styled_dom: &StyledDom) -> Vec<NodeId> {
    let mut nodes: Vec<NodeId> = styled_dom
        .nodes_with_window_callbacks
        .as_ref()
        .iter()
        .filter_map(NodeHierarchyItemId::into_crate_internal)
        .collect();
    nodes.sort_unstable();
    nodes.dedup();
    nodes
}

#[must_use]
pub fn run_e2e_test(test: &E2eTest) -> E2eTestResult {
    run_e2e_test_with_dom(test, None)
}

/// [`run_e2e_test`] in a window that runs under `settings` (`LayoutWindow::set_settings`): the
/// environment as a host read it once at the start - the traces of the runner (`AZ_ACT_DEBUG`,
/// `AZ_ANIM_DEBUG`), the solver's and the text group's switches. [`run_e2e_test`] runs under the
/// defaults, the behaviour of an empty environment.
#[must_use]
pub fn run_e2e_test_with_settings(
    test: &E2eTest,
    settings: &crate::settings::LayoutSettings,
) -> E2eTestResult {
    run_e2e_test_inner(test, None, None, None, settings, Vec::new()).0
}

/// [`run_e2e_test`] on a document built in Rust: `initial_dom` is laid out
/// BEFORE the first step runs, in place of the empty body a scenario
/// without a `mount` op starts from. The steps then drive that tree through
/// the same ops (`click`, `text_input`, ...) a JSON scenario uses — which is
/// how the widgets (whose DOM no HTML `mount` can express: they carry
/// datasets, callbacks and empty text nodes) get exercised end to end.
pub(super) fn run_e2e_test_with_dom(test: &E2eTest, initial_dom: Option<StyledDom>) -> E2eTestResult {
    run_e2e_test_keeping_runner(test, initial_dom).0
}

/// [`run_e2e_test_with_dom`], handing the finished [`Runner`] back so a test
/// can inspect what the scenario left on screen (the display list, the
/// managers) beyond what the ops themselves assert.
fn run_e2e_test_keeping_runner(
    test: &E2eTest,
    initial_dom: Option<StyledDom>,
) -> (E2eTestResult, Runner) {
    run_e2e_test_inner(
        test,
        initial_dom,
        None,
        None,
        &crate::settings::LayoutSettings::default().for_own_scenarios(),
        Vec::new(),
    )
}

/// [`run_e2e_test_keeping_runner`] in a window that belongs to the app behind `services`
/// (`LayoutWindow::join_app`): the queues the scenario's ops reach (the notification mailbox
/// and recorder, ...) are the test's own, so it can fill them before the scenario runs and read
/// them after.
#[cfg(test)]
fn run_e2e_test_in_app(
    test: &E2eTest,
    services: &crate::managers::app_services::AppServices,
) -> (E2eTestResult, Runner) {
    run_e2e_test_inner(
        test,
        None,
        None,
        Some(services),
        &crate::settings::LayoutSettings::default().for_own_scenarios(),
        Vec::new(),
    )
}

/// [`run_e2e_test`] as an application's window runs it: `app_data` is the
/// app's data the ops receive, and the window takes `config`'s E2E commands
/// and catch-all handler (`LayoutWindow::set_app_e2e`), as every shell does.
#[cfg(test)]
pub(crate) fn run_e2e_test_with_app(
    test: &E2eTest,
    app_data: RefAny,
    config: &azul_core::resources::AppConfig,
) -> E2eTestResult {
    run_e2e_test_inner(
        test,
        None,
        Some((app_data, config)),
        None,
        &crate::settings::LayoutSettings::default().for_own_scenarios(),
        Vec::new(),
    )
    .0
}

/// [`run_e2e_test_with_app`] in a window that has `workers` from its start: threads an app would
/// have started (`CallbackInfo::add_thread`), which this runner cannot take from a command
/// (`CallbackChange::AddThread` is unsupported here: it has no thread pump). The tests of the wait
/// for the window's background work use it.
#[cfg(test)]
pub(crate) fn run_e2e_test_with_workers(
    test: &E2eTest,
    app_data: RefAny,
    config: &azul_core::resources::AppConfig,
    workers: Vec<(azul_core::task::ThreadId, crate::thread::Thread)>,
) -> E2eTestResult {
    run_e2e_test_inner(
        test,
        None,
        Some((app_data, config)),
        None,
        &crate::settings::LayoutSettings::default().for_own_scenarios(),
        workers,
    )
    .0
}

/// The app state of a scenario run without an app: a JSON document (`{}` to
/// start). It has the serialize and deserialize hooks an app registers, so
/// `get_app_state`, `set_app_state` and the app-state undo ops work on it, and
/// `set_app_state` rebuilds the DOM from scratch the way an app's state change
/// does.
struct ScenarioState(azul_core::json::Json);

extern "C" fn serialize_scenario_state(mut state: RefAny) -> azul_core::json::Json {
    state
        .downcast_ref::<ScenarioState>()
        .map_or_else(azul_core::json::Json::null, |s| s.0.clone())
}

extern "C" fn deserialize_scenario_state(
    json: azul_core::json::Json,
) -> crate::json::ResultRefAnyString {
    crate::json::ResultRefAnyString::Ok(RefAny::new(ScenarioState(json)))
}

fn scenario_state() -> RefAny {
    let empty = azul_core::json::Json::object(azul_core::json::JsonKeyValueVec::from_vec(Vec::new()));
    let mut state = RefAny::new(ScenarioState(empty));
    state.set_serialize_fn(serialize_scenario_state as usize);
    state.set_deserialize_fn(deserialize_scenario_state as usize);
    state
}

fn run_e2e_test_inner(
    test: &E2eTest,
    initial_dom: Option<StyledDom>,
    app: Option<(RefAny, &azul_core::resources::AppConfig)>,
    services: Option<&crate::managers::app_services::AppServices>,
    settings: &crate::settings::LayoutSettings,
    workers: Vec<(azul_core::task::ThreadId, crate::thread::Thread)>,
) -> (E2eTestResult, Runner) {
    let (results, runner) = run_e2e_tests_in_one_window_with_workers(
        core::slice::from_ref(test),
        initial_dom,
        app,
        services,
        settings,
        workers,
    );
    let result = match results {
        Ok(results) => results
            .into_iter()
            .next()
            .unwrap_or_else(|| fail_result(test, "RunE2eTests returned no results")),
        Err(reason) => fail_result(test, &reason),
    };

    // A scenario that asked the engine for something this host cannot do is
    // RED, no matter what its assertions said: they were evaluated against a
    // window where that something never happened. Reported per unsupported
    // change, by name — see `Runner::unsupported`.
    let result = unsupported_to_failure(result, &runner.unsupported_changes);
    (result, runner)
}

/// The tests of ONE scenario file, in order, in one window - as the shells run
/// a file given by `AZ_E2E`: the window, its state and the app's data go from
/// one test to the next, and the real runner (`resume_e2e_continuation`) is
/// what starts each test. The window is the first test's (`setup`).
/// `Err`: why the run gave no results.
#[cfg(test)]
fn run_e2e_tests_in_one_window(
    tests: &[E2eTest],
    initial_dom: Option<StyledDom>,
    app: Option<(RefAny, &azul_core::resources::AppConfig)>,
    services: Option<&crate::managers::app_services::AppServices>,
    settings: &crate::settings::LayoutSettings,
) -> (Result<Vec<E2eTestResult>, String>, Runner) {
    run_e2e_tests_in_one_window_with_workers(tests, initial_dom, app, services, settings, Vec::new())
}

/// [`run_e2e_tests_in_one_window`] in a window that has `workers` from its start.
fn run_e2e_tests_in_one_window_with_workers(
    tests: &[E2eTest],
    initial_dom: Option<StyledDom>,
    app: Option<(RefAny, &azul_core::resources::AppConfig)>,
    services: Option<&crate::managers::app_services::AppServices>,
    settings: &crate::settings::LayoutSettings,
    workers: Vec<(azul_core::task::ThreadId, crate::thread::Thread)>,
) -> (Result<Vec<E2eTestResult>, String>, Runner) {
    let Some(test) = tests.first() else {
        return (
            Err("no tests to run".to_string()),
            Runner::new(800.0, 600.0, 96, false),
        );
    };
    if settings.e2e.anim_debug {
        eprintln!("[scenario] {}", test.name);
    }
    // Start this scenario on a clean clock. The `tick_ms` / `wait` ops advance a
    // clock scoped to the calling thread, and worker threads are reused across
    // scenarios — without this reset the next scenario scheduled onto this
    // thread would start with the previous one's accumulated offset.
    azul_core::task::reset_test_clock();
    // ...and then STOP real time for this thread, so engine time is a pure
    // function of the ops this scenario runs. Otherwise elapsed time is
    // (what the scenario asked for) + (what this build, under this load, spent
    // computing), and the suite runs scenarios 8-wide: that second term is large
    // and varies run to run, which is enough to flip an assertion on a blinking
    // caret's phase while the same scenario passes 10/10 in isolation.
    //
    // Only the ENGINE clock stops. The harness keeps measuring itself with
    // `wall_clock_now()`, so reported step durations stay real.
    azul_core::task::freeze_test_clock();

    // This scenario's own scheduler slot. It is a LOCAL, not a `Runner` field,
    // only because `Runner::with_callback_info` takes `&mut self` and the
    // dispatcher needs `&mut` on the session at the same time — borrowck, not
    // ambient state. It has exactly the lifetime of this run.
    let mut session = E2eSession::new();

    let (w, h, dpi, animations) = match &test.setup {
        // A setup past the window caps fails the test before its first step
        // (`limits::check_test_config`); the window it names is never made, so
        // the scenario's window starts at the default size instead.
        Some(s)
            if super::limits::check_test_config(
                Some((s.window_width, s.window_height, s.dpi)),
                0,
            )
            .is_err() =>
        {
            (800.0, 600.0, 96, s.animations)
        }
        Some(s) => (
            s.window_width as f32,
            s.window_height as f32,
            s.dpi,
            s.animations,
        ),
        None => (800.0, 600.0, 96, false),
    };
    let mut runner = Runner::new(w, h, dpi, animations);
    runner.layout_window.set_settings(settings.clone());
    // The window's own hit tester traces its queries when the settings say so (`AZ_TRACE_HIT`), as
    // the shells' do.
    runner
        .cpu_hit_tester
        .set_trace(runner.layout_window.settings.window.trace_hit);
    if let Some(services) = services {
        runner.layout_window.join_app(services);
    }
    // a scripted run shows no system sheet: a `share` is recorded for `assert_shared`
    runner.layout_window.app_services.share.record_instead();
    for (id, thread) in workers {
        runner.layout_window.add_thread(id, thread);
    }
    if let Some(dom) = initial_dom {
        // The mount-less `regenerate_layout` arm takes the CURRENT tree back
        // out of `layout_results`, so laying the document out once here is
        // all it takes for every later pass to keep it.
        runner.layout(dom, true);
    }

    let (tx, rx) = std::sync::mpsc::channel();
    let request = DebugRequest {
        request_id: 1,
        event: DebugEvent::RunE2eTests {
            tests: tests.to_vec(),
            snapshots: None,
            // The runner froze this thread's clock before the first request.
            frozen_clock: false,
        },
        asked_by: super::reach::AskedBy::Person,
        window_id: None,
        wait_for_render: false,
        dom_id: None,
        hints: TargetHints::default(),
        response_tx: tx,
        answered: Mutex::new(None),
    };
    let mut app_data = match app {
        Some((data, config)) => {
            runner.layout_window.set_app_e2e(config);
            runner.layout_window.set_app_node_identity(config);
            runner.layout_window.set_app_user_select(config);
            data
        }
        None => scenario_state(),
    };
    // The app's debug server starts with the builtin library (the palette's
    // HTML elements); the in-crate runner must see the same map.
    let component_map = Arc::new(Mutex::new(ComponentMap::with_builtin()));
    let callback_changes: Arc<Mutex<Vec<CallbackChange>>> = Arc::new(Mutex::new(Vec::new()));

    // First dispatch: RunE2eTests sets up the continuation and runs it until the
    // first yield (or completion).
    let needs_update = runner.with_callback_info(&callback_changes, |ci| {
        process_debug_event(&request, ci, &mut app_data, &component_map, &mut session)
    });
    runner.service(&callback_changes, needs_update);

    // Pump the continuation until it terminates (the result is sent on the final
    // resume). A generous cap guards against a non-terminating scenario.
    let mut iterations = 0usize;
    loop {
        let (needs_update, still_pending, resume_not_before) = runner
            .with_callback_info(&callback_changes, |ci| {
                e2e_pump_continuation(ci, &mut session)
            });

        // `resume_not_before` is set by exactly ONE thing: `{"op": "wait",
        // "real": true}`, a wall-clock wait for work outside the process (map
        // tiles over HTTPS in scripts/screenshot_single.sh). It belongs to a LIVE
        // window, where the shell keeps pumping its event loop until the deadline.
        //
        // This runner used to `std::thread::sleep` to the deadline, and it must
        // not go back to that: a sleeping corpus is pinned to realtime — the
        // exact regression that made `bug_font_never_removed` red only on
        // unoptimized builds — and `Instant::now()` panics on wasm32. A plain
        // `wait` advances the injectable clock instead, which is what every
        // corpus scenario uses.
        //
        // So a real wait here is refused, loudly, with the reason.
        assert!(
            resume_not_before.is_none(),
            "e2e runner: scenario '{}' uses a wall-clock wait (`\"real\": true`). Those are for a \
             live window only — this headless runner keeps scenario time virtual. Use a plain \
             `wait` (it advances the injectable clock), or run the scenario against a real \
             window with AZ_E2E.",
            test.name,
        );
        // A run of `insert_node` steps is one frame: this step's frame is the next
        // insert's to draw, unless something else follows (`Runner::coalesce_frame`).
        runner.coalesce_frame = session.next_step_op() == Some("insert_node");
        runner.service(&callback_changes, needs_update);

        if !still_pending {
            break;
        }
        iterations += 1;
        assert!(
            iterations < 100_000,
            "e2e runner: continuation for '{}' did not terminate",
            test.name
        );
    }

    let results = match rx.try_recv() {
        Ok(DebugResponseData::Ok {
            data: Some(ResponseData::E2eResults(r)),
            ..
        }) => Ok(r.results),
        Ok(DebugResponseData::Ok { .. }) => {
            Err("RunE2eTests returned a non-E2eResults response".to_string())
        }
        Ok(DebugResponseData::Err(e)) => Err(e),
        Ok(DebugResponseData::PendingScreenshot(_)) => {
            Err("RunE2eTests returned a screenshot".to_string())
        }
        Err(_) => Err("RunE2eTests produced no response".to_string()),
    };
    (results, runner)
}

/// Fold the runner's unsupported-change log into the scenario result, turning a
/// pass that skipped work into a named failure.
fn unsupported_to_failure(mut result: E2eTestResult, unsupported: &[String]) -> E2eTestResult {
    if unsupported.is_empty() {
        return result;
    }
    // Deduplicate: one line per distinct facility, not one per applied change.
    let mut seen: Vec<&String> = Vec::new();
    for u in unsupported {
        if !seen.contains(&u) {
            seen.push(u);
        }
    }
    let next_index = result.steps.len();
    for (i, message) in seen.iter().enumerate() {
        result.steps.push(E2eStepResult {
            step_index: next_index + i,
            op: "unsupported_callback_change".to_string(),
            status: "fail".to_string(),
            duration_ms: 0,
            logs: Vec::new(),
            screenshot: None,
            error: Some((*message).clone()),
            response: None,
        });
    }
    result.status = "fail".to_string();
    result.steps_failed += seen.len();
    result.step_count = result.steps.len();
    result
}

// ── Un-fork pins ─────────────────────────────────────────────────────────────
//
// This host is a PORT of the shells, not a second implementation, so every
// place it re-derived behaviour instead of calling the engine is a place where
// a scenario could go green on semantics no user has. These pin the three that
// had actually drifted.

#[cfg(test)]
mod tests {
    use azul_core::{
        callbacks::{CaretTweenInfo, Update},
        dom::{Dom, NodeId as CoreNodeId},
        events::EventFilter,
        geom::LogicalRect,
        refany::RefAny,
        selection::{CursorAffinity, GraphemeClusterId, SelectionRange, TextCursor},
        task::{advance_test_clock_ms, freeze_test_clock, reset_test_clock, Duration},
        window::{VirtualKeyCode, VirtualKeyCodeVec},
    };
    use azul_layout::{
        callbacks::{CallbackInfo, CallbackType},
        solver3::display_list::DisplayListItem,
    };

    use super::*;

    /// body = 0, div (contenteditable) = 1, text = 2.
    const EDITOR: usize = 1;

    const CSS: &str = "* { margin: 0; padding: 0; } body { font-size: 16px; width: 600px; }";

    fn cursor(byte: u32) -> azul_core::selection::TextCursor {
        TextCursor {
            cluster_id: GraphemeClusterId {
                source_run: 0,
                start_byte_in_run: byte,
            },
            affinity: CursorAffinity::Leading,
        }
    }

    fn editor_node() -> DomNodeId {
        DomNodeId {
            dom: DomId::ROOT_ID,
            node: NodeHierarchyItemId::from_crate_internal(Some(NodeId::new(EDITOR))),
        }
    }

    /// A runner with one contenteditable div laid out and an editing session on
    /// it — the shape every text scenario mounts.
    fn editor_runner(content: &str, animations: bool, on_key_down: Option<CallbackType>) -> Runner {
        let listeners = on_key_down
            .map(|cb| {
                (
                    EventFilter::Focus(azul_core::events::FocusEventFilter::VirtualKeyDown),
                    RefAny::new(()),
                    cb,
                )
            })
            .into_iter()
            .collect();
        editor_runner_with(content, animations, listeners)
    }

    /// [`editor_runner`] whose editor carries `listeners` (filter, data,
    /// callback).
    fn editor_runner_with(
        content: &str,
        animations: bool,
        listeners: Vec<(EventFilter, RefAny, CallbackType)>,
    ) -> Runner {
        reset_test_clock();
        freeze_test_clock();

        let mut editor = Dom::create_div().with_contenteditable(true).with_child(
            Dom::create_text_do_not_use_without_block_level_wrapper(content),
        );
        for (filter, data, cb) in listeners {
            editor = editor.with_callback(filter, data, cb as usize);
        }
        let mut dom = Dom::create_body().with_child(editor);
        let (css, _) = azul_css::parser2::new_from_str(CSS);
        let styled_dom = StyledDom::create(&mut dom, css);

        let mut runner = Runner::new(800.0, 600.0, 96, animations);
        runner.layout(styled_dom, true);
        runner
            .layout_window
            .focus_manager
            .set_focused_node(Some(editor_node()));
        let block = runner
            .layout_window
            .text_block_of(editor_node())
            .expect("the editor is a text block");
        runner
            .layout_window
            .text_edit_manager
            .initialize_editing(cursor(0), block, 0);
        runner
            .layout_window
            .text_edit_manager
            .blink
            .set_visibility(true);
        runner
            .layout_window
            .regenerate_display_list_for_dom(DomId::ROOT_ID);
        runner
    }

    fn text_of(runner: &Runner) -> String {
        let content = runner
            .layout_window
            .get_text_before_textinput(DomId::ROOT_ID, NodeId::new(EDITOR));
        runner
            .layout_window
            .extract_text_from_inline_content(&content)
    }

    /// The LAST `CursorRect` item = the primary caret (the rule the tween
    /// post-pass itself uses).
    fn caret_rect(runner: &Runner) -> LogicalRect {
        runner
            .layout_window
            .get_layout_result(&DomId::ROOT_ID)
            .expect("layout result")
            .display_list
            .items
            .iter()
            .rev()
            .find_map(|item| match item {
                DisplayListItem::CursorRect { bounds, .. } => Some(bounds.0),
                _ => None,
            })
            .expect("the display list carries a caret")
    }

    fn no_changes() -> Arc<Mutex<Vec<CallbackChange>>> {
        Arc::new(Mutex::new(Vec::new()))
    }

    /// Press a printable key the way a shell does: RECORD the text into the
    /// changeset first, then run the state-diff pass (this is what the
    /// `key_down` op's `text` parameter drives).
    fn press_key_with_text(runner: &mut Runner, key: VirtualKeyCode, text: &str) {
        use azul_layout::managers::text_input::PendingTextEdit;

        let focused = runner
            .layout_window
            .focus_manager
            .get_focused_node()
            .copied()
            .expect("a focused node");
        let node_id = focused.node.into_crate_internal().expect("a real node");
        let old_inline = runner
            .layout_window
            .get_text_before_textinput(focused.dom, node_id);
        let old_text = runner
            .layout_window
            .extract_text_from_inline_content(&old_inline);
        let _ = runner.apply_user_change(&CallbackChange::SetTextChangeset {
            changeset: PendingTextEdit {
                node: focused,
                inserted_text: text.into(),
                old_text: old_text.into(),
            },
        });

        let mut state = runner.window_state.clone();
        state.keyboard_state.current_virtual_keycode = Some(key).into();
        state.keyboard_state.pressed_virtual_keycodes = VirtualKeyCodeVec::from_vec(vec![key]);
        let _ = runner.apply_user_change(&CallbackChange::ModifyWindowState { state });
    }

    extern "C" fn veto_key_down(_data: RefAny, mut info: CallbackInfo) -> Update {
        info.prevent_default();
        Update::DoNothing
    }

    extern "C" fn observe_key_down(_data: RefAny, _info: CallbackInfo) -> Update {
        Update::DoNothing
    }

    // ── 1. The C-API delete arms ─────────────────────────────────────────────

    #[test]
    fn capi_delete_backward_deletes_the_whole_selection() {
        let mut runner = editor_runner("hello world", false, None);
        runner
            .layout_window
            .text_edit_manager
            .multi_cursor
            .as_mut()
            .expect("editing session")
            .set_single_range(SelectionRange {
                start: cursor(0),
                end: cursor(6),
            });

        let _ = runner.apply_user_change(&CallbackChange::DeleteBackward {
            dom_id: DomId::ROOT_ID,
            node_id: NodeId::new(EDITOR),
        });

        // The pre-fix body deleted ONE grapheme at the range's cursor
        // (`get_primary_cursor` answers `range.end`), leaving "hellworld".
        assert_eq!(
            text_of(&runner),
            "world",
            "the whole range goes, not one grapheme at the primary cursor"
        );
    }

    #[test]
    fn capi_delete_forward_deletes_the_whole_selection() {
        let mut runner = editor_runner("hello world", false, None);
        runner
            .layout_window
            .text_edit_manager
            .multi_cursor
            .as_mut()
            .expect("editing session")
            .set_single_range(SelectionRange {
                start: cursor(0),
                end: cursor(6),
            });

        let _ = runner.apply_user_change(&CallbackChange::DeleteForward {
            dom_id: DomId::ROOT_ID,
            node_id: NodeId::new(EDITOR),
        });

        assert_eq!(text_of(&runner), "world");
    }

    #[test]
    fn capi_delete_records_undo_and_holds_the_caret_solid() {
        let mut runner = editor_runner("hello world", false, None);
        // A caret, not a range: the undo record and the blink reset are owed to
        // every delete, not only to the selection case.
        runner
            .layout_window
            .text_edit_manager
            .multi_cursor
            .as_mut()
            .expect("editing session")
            .set_single_cursor(cursor(5));
        runner
            .layout_window
            .text_edit_manager
            .blink
            .set_visibility(false);
        assert!(
            runner.layout_window.undo_redo_manager.next_undo(CoreNodeId::new(EDITOR)).is_none(),
            "premise: nothing is undoable before the delete"
        );

        let _ = runner.apply_user_change(&CallbackChange::DeleteBackward {
            dom_id: DomId::ROOT_ID,
            node_id: NodeId::new(EDITOR),
        });

        assert_eq!(text_of(&runner), "hell world");
        assert!(
            runner.layout_window.undo_redo_manager.next_undo(CoreNodeId::new(EDITOR)).is_some(),
            "a delete is an undoable edit — the pre-fix body recorded nothing"
        );
        assert!(
            runner.layout_window.text_edit_manager.blink.is_visible,
            "editing keeps the caret solid, same as typing"
        );
    }

    // ── 2. Tweens are reachable, and deterministic on the virtual clock ──────

    #[test]
    fn animations_off_lands_the_caret_immediately() {
        let mut runner = editor_runner("hello world", false, None);
        let before = caret_rect(&runner);

        let _ = runner.apply_user_change(&CallbackChange::MoveCursor {
            dom_id: DomId::ROOT_ID,
            node_id: NodeId::new(EDITOR),
            cursor: cursor(6),
        });

        assert!(
            runner.layout_window.text_edit_manager.tween.caret.is_none(),
            "`setup.animations` defaults to off, so no tween is ever armed"
        );
        assert!(
            (caret_rect(&runner).origin.x - before.origin.x).abs() > 1.0,
            "premise: byte 6 is a different x from byte 0"
        );
    }

    #[test]
    fn animations_on_tweens_the_caret_on_the_virtual_clock() {
        const STEP_MS: u64 = 20;
        const DURATION_MS: u64 = 60;

        let mut runner = editor_runner("hello world", true, None);
        let changes = no_changes();
        let from = caret_rect(&runner);

        let _ = runner.apply_user_change(&CallbackChange::MoveCursor {
            dom_id: DomId::ROOT_ID,
            node_id: NodeId::new(EDITOR),
            cursor: cursor(6),
        });

        let track = runner
            .layout_window
            .text_edit_manager
            .tween
            .caret
            .clone()
            .expect("`setup.animations: true` arms the caret tween");
        assert_eq!(track.from, from, "the tween starts from the RENDERED rect");
        let to = track.to;
        assert!(
            (to.origin.x - from.origin.x).abs() > 1.0,
            "premise: the caret really moved"
        );
        assert_eq!(
            caret_rect(&runner),
            from,
            "at t = 0 the caret is still painted where it was — the move is a glide, not a jump"
        );

        // The driver timer is armed by the frame tail, exactly like the shells'.
        runner.service(&changes, false);
        assert!(
            runner
                .layout_window
                .timers
                .contains_key(&azul_core::task::CARET_TWEEN_TIMER_ID),
            "an in-flight tween arms its 16ms driver"
        );

        // Fixed steps on the FROZEN clock: the geometry at step k is a pure
        // function of k, so this asserts a number, not a race.
        for step in 1..=2u64 {
            let _ = advance_test_clock_ms(STEP_MS);
            runner.service(&changes, false);

            let t = Duration::from_millis(STEP_MS * step).div(&Duration::from_millis(DURATION_MS));
            let expected = azul_core::resources::SystemAnimations::default()
                .caret_tween
                .invoke(
                RefAny::new(()),
                CaretTweenInfo {
                    past: from,
                    current: to,
                    t,
                },
            );
            assert_eq!(
                caret_rect(&runner),
                expected,
                "step {step}: the caret sits at the interpolator's answer for t = {t}"
            );
            assert_ne!(caret_rect(&runner), to, "step {step}: still in flight");
        }

        let _ = advance_test_clock_ms(STEP_MS);
        runner.service(&changes, false);
        assert_eq!(
            caret_rect(&runner),
            to,
            "the tween lands exactly on the target at its duration"
        );
        assert!(
            runner.layout_window.text_edit_manager.tween.caret.is_none(),
            "and retires itself"
        );
    }

    // ── 3. One text ingress: the shells' record-then-pass ────────────────────

    #[test]
    fn the_shell_ingress_lands_the_text() {
        let mut runner = editor_runner("ab", false, Some(observe_key_down));

        press_key_with_text(&mut runner, VirtualKeyCode::X, "X");

        assert_eq!(
            text_of(&runner),
            "Xab",
            "text recorded before the pass is applied BY the pass — the stage this host did not \
             have"
        );
    }

    /// The op wiring, end to end through `process_debug_event`: `key_down`
    /// carrying `text` must record BEFORE the pass and the pass must land it.
    /// The tests above drive `apply_user_change` directly and so cannot see a
    /// mistake in the op itself.
    #[test]
    fn the_key_down_op_types_through_the_shell_ingress() {
        let test: super::E2eTest = serde_json::from_value(serde_json::json!({
            "name": "key_down_text_ingress",
            "setup": { "window_width": 400, "window_height": 200, "dpi": 96 },
            "steps": [
                { "op": "mount",
                  "html": ["<div id=\"ed\" contenteditable=\"true\">ab</div>"],
                  "css": ["html, body { margin: 0; padding: 0; }",
                          "body { font-size: 24px; color: black; background: white; }",
                          "#ed { width: 300px; height: 60px; background: white; }"] },
                { "op": "wait_frame" },
                { "op": "focus_node", "selector": "#ed" },
                { "op": "wait_frame" },
                { "op": "key_down", "key": "x", "text": "X" },
                { "op": "key_up", "key": "x" },
                { "op": "wait_frame" },
                { "op": "assert_text", "selector": "#ed", "expected": "abX" }
            ]
        }))
        .expect("scenario json");

        let result = run_e2e_test(&test);
        assert_eq!(
            result.status, "pass",
            "the key_down text ingress must type at the caret focus_node seeded (end of text): \
             {:#?}",
            result.steps
        );
    }

    /// What `get_key_modifiers().shift` returned inside the last
    /// `record_shift` call: 0 = never called, 1 = no Shift, 2 = Shift.
    static SHIFT_SEEN: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);

    extern "C" fn record_shift(_data: RefAny, info: CallbackInfo) -> Update {
        let seen = if info.get_key_modifiers().shift { 2 } else { 1 };
        SHIFT_SEEN.store(seen, std::sync::atomic::Ordering::SeqCst);
        Update::DoNothing
    }

    /// AzCalculator E2E (2026-10-02): `7 Shift+8 6 Enter` gave 786, not 42.
    /// The `key_down` op puts `LShift` into the pressed set, but a callback's
    /// `get_key_modifiers()` reads the STORED `KeyboardState::modifiers`, which
    /// every native backend re-derives with `sync_modifiers()` after touching
    /// the set. `tap_key` syncs on its own, so only the op path shows it.
    #[test]
    fn a_key_down_callback_sees_the_shift_the_key_down_op_holds() {
        let mut runner = editor_runner("ab", false, Some(record_shift));
        let mut session = E2eSession::new();
        let mut app_data = RefAny::new(());
        let component_map = Arc::new(Mutex::new(ComponentMap::with_builtin()));
        let changes: Arc<Mutex<Vec<CallbackChange>>> = Arc::new(Mutex::new(Vec::new()));
        let mut op = |runner: &mut Runner, event: DebugEvent| {
            let (tx, _rx) = std::sync::mpsc::channel();
            let request = DebugRequest {
                request_id: 1,
                event,
                asked_by: super::super::reach::AskedBy::Person,
                window_id: None,
                wait_for_render: false,
                dom_id: None,
                hints: TargetHints::default(),
                response_tx: tx,
                answered: Mutex::new(None),
            };
            let needs_update = runner.with_callback_info(&changes, |ci| {
                process_debug_event(&request, ci, &mut app_data, &component_map, &mut session)
            });
            runner.service(&changes, needs_update);
        };
        let shift = super::super::full::Modifiers {
            shift: true,
            ..Default::default()
        };

        op(
            &mut runner,
            DebugEvent::KeyDown {
                key: "8".into(),
                modifiers: shift,
                text: None,
                seat: 0,
            },
        );
        assert_eq!(
            SHIFT_SEEN.load(std::sync::atomic::Ordering::SeqCst),
            2,
            "the KeyDown callback must see the Shift the op holds (0 = not called, 1 = no Shift)"
        );
        assert!(runner.window_state.keyboard_state.modifiers.shift);

        op(
            &mut runner,
            DebugEvent::KeyUp {
                key: "8".into(),
                modifiers: Default::default(),
                seat: 0,
            },
        );
        assert!(
            !runner.window_state.keyboard_state.modifiers.shift,
            "a key_up without Shift releases it"
        );
    }

    /// What `get_key_modifiers().shift` returned in the last
    /// `record_shift_after_a_tap` call: 0 = never called, 1 = no Shift, 2 = Shift.
    static SHIFT_AFTER_TAP: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);

    extern "C" fn record_shift_after_a_tap(_data: RefAny, info: CallbackInfo) -> Update {
        let seen = if info.get_key_modifiers().shift { 2 } else { 1 };
        SHIFT_AFTER_TAP.store(seen, std::sync::atomic::Ordering::SeqCst);
        Update::DoNothing
    }

    /// AzCalculator E2E (2026-10-02), after the sync fix: `7 Shift+8 6 Enter`
    /// gave `7 x 7 = 49`. A script's Shift+8 tap is `key_down 8 {shift}` +
    /// `key_up 8 {shift}`; the key_up keeps Shift down (its modifiers are the
    /// state at release) and the next `key_down 6 {}` only ever ADDED
    /// modifiers, so 6 typed with Shift still held - `^`, not 6.
    #[test]
    fn a_key_down_without_shift_releases_a_shift_an_earlier_op_held() {
        let mut runner = editor_runner("ab", false, Some(record_shift_after_a_tap));
        let mut session = E2eSession::new();
        let mut app_data = RefAny::new(());
        let component_map = Arc::new(Mutex::new(ComponentMap::with_builtin()));
        let changes: Arc<Mutex<Vec<CallbackChange>>> = Arc::new(Mutex::new(Vec::new()));
        let mut op = |runner: &mut Runner, event: DebugEvent| {
            let (tx, _rx) = std::sync::mpsc::channel();
            let request = DebugRequest {
                request_id: 1,
                event,
                asked_by: super::super::reach::AskedBy::Person,
                window_id: None,
                wait_for_render: false,
                dom_id: None,
                hints: TargetHints::default(),
                response_tx: tx,
                answered: Mutex::new(None),
            };
            let needs_update = runner.with_callback_info(&changes, |ci| {
                process_debug_event(&request, ci, &mut app_data, &component_map, &mut session)
            });
            runner.service(&changes, needs_update);
        };
        let shift = || super::super::full::Modifiers {
            shift: true,
            ..Default::default()
        };
        let key = |key: &str, down: bool, modifiers: super::super::full::Modifiers| {
            if down {
                DebugEvent::KeyDown {
                    key: key.into(),
                    modifiers,
                    text: None,
                    seat: 0,
                }
            } else {
                DebugEvent::KeyUp {
                    key: key.into(),
                    modifiers,
                    seat: 0,
                }
            }
        };

        op(&mut runner, key("8", true, shift()));
        op(&mut runner, key("8", false, shift()));
        op(&mut runner, key("6", true, Default::default()));
        assert_eq!(
            SHIFT_AFTER_TAP.load(std::sync::atomic::Ordering::SeqCst),
            1,
            "the 6 comes without Shift: the op says Shift is not held (1 = no Shift, 2 = Shift)"
        );
        assert!(!runner.window_state.keyboard_state.is_key_down(VirtualKeyCode::LShift));

        // A modifier pressed as the key itself stays down.
        op(&mut runner, key("6", false, Default::default()));
        op(&mut runner, key("LShift", true, Default::default()));
        assert!(
            runner.window_state.keyboard_state.is_key_down(VirtualKeyCode::LShift),
            "key_down LShift presses Shift even without a shift modifier"
        );
    }

    /// Every key a window-level `VirtualKeyDown` callback saw, in order.
    static WINDOW_KEYS: std::sync::Mutex<Vec<VirtualKeyCode>> = std::sync::Mutex::new(Vec::new());

    extern "C" fn record_window_key(_data: RefAny, info: CallbackInfo) -> Update {
        if let Some(vk) = info.get_current_keyboard_state().current_virtual_keycode.into_option() {
            WINDOW_KEYS.lock().unwrap().push(vk);
        }
        Update::DoNothing
    }

    /// AzCalculator E2E (2026-10-02): `1 2 3 Backspace` left `123` - its
    /// window-level key handler (as every app's) must see Backspace like
    /// any other key, through the same ops, also while a NON-editable element
    /// has the focus (the `=` key the mouse clicked last): the input
    /// interpreter claimed Backspace/Delete for a text edit wherever focus was
    /// and swallowed them (`AddAndSkip`), as it once did the arrows.
    #[test]
    fn a_window_key_handler_sees_backspace_like_any_other_key() {
        for focused in [false, true] {
            WINDOW_KEYS.lock().unwrap().clear();
            window_key_handler_sees_backspace(focused);
        }
    }

    fn window_key_handler_sees_backspace(focused: bool) {
        let mut key = Dom::create_div()
            .with_child(Dom::create_text_do_not_use_without_block_level_wrapper("="));
        key.set_tab_index(azul_core::dom::TabIndex::Auto);
        let body = Dom::create_body()
            .with_child(key)
            .with_callback(
                EventFilter::Window(azul_core::events::WindowEventFilter::VirtualKeyDown),
                RefAny::new(()),
                record_window_key as usize,
            );
        let mut dom = body;
        let (css, _) = azul_css::parser2::new_from_str(CSS);
        let styled_dom = StyledDom::create(&mut dom, css);
        let mut runner = Runner::new(800.0, 600.0, 96, false);
        runner.layout(styled_dom, true);
        if focused {
            // body = 0, the "=" key = 1.
            runner.layout_window.focus_manager.set_focused_node(Some(DomNodeId {
                dom: DomId::ROOT_ID,
                node: NodeHierarchyItemId::from_crate_internal(Some(NodeId::new(1))),
            }));
        }
        let mut session = E2eSession::new();
        let mut app_data = RefAny::new(());
        let component_map = Arc::new(Mutex::new(ComponentMap::with_builtin()));
        let changes: Arc<Mutex<Vec<CallbackChange>>> = Arc::new(Mutex::new(Vec::new()));
        let mut op = |runner: &mut Runner, event: DebugEvent| {
            let (tx, _rx) = std::sync::mpsc::channel();
            let request = DebugRequest {
                request_id: 1,
                event,
                asked_by: super::super::reach::AskedBy::Person,
                window_id: None,
                wait_for_render: false,
                dom_id: None,
                hints: TargetHints::default(),
                response_tx: tx,
                answered: Mutex::new(None),
            };
            let needs_update = runner.with_callback_info(&changes, |ci| {
                process_debug_event(&request, ci, &mut app_data, &component_map, &mut session)
            });
            runner.service(&changes, needs_update);
        };
        for key in ["1", "2", "3", "backspace"] {
            op(
                &mut runner,
                DebugEvent::KeyDown {
                    key: key.into(),
                    modifiers: Default::default(),
                    text: None,
                    seat: 0,
                },
            );
            op(
                &mut runner,
                DebugEvent::KeyUp {
                    key: key.into(),
                    modifiers: Default::default(),
                    seat: 0,
                },
            );
        }
        let seen = WINDOW_KEYS.lock().unwrap().clone();
        assert_eq!(
            seen,
            [VirtualKeyCode::Key1, VirtualKeyCode::Key2, VirtualKeyCode::Key3, VirtualKeyCode::Back],
            "the window handler sees every key, Backspace included (focused: {focused})"
        );
    }

    #[test]
    fn a_keydown_veto_kills_the_recorded_text() {
        let mut runner = editor_runner("ab", false, Some(veto_key_down));

        press_key_with_text(&mut runner, VirtualKeyCode::X, "X");

        assert_eq!(
            text_of(&runner),
            "ab",
            "a KeyDown callback's prevent_default() vetoes the insertion, exactly as on a real \
             platform"
        );
        assert!(
            runner
                .layout_window
                .text_input_manager
                .get_pending_changeset()
                .is_none(),
            "the vetoed record dies now — surviving into the next pass would land it late"
        );
    }

    // ── 4. The real TextInput widget, through the real ops ───────────────────

    /// THE CLASS (AzWidgets 2026-08-22, "the TextInput shows a caret but
    /// typing paints nothing"): the widget is `div[contenteditable] >
    /// [p.placeholder (contenteditable=false), p.value > ""]`, focused by a
    /// CLICK (the FocusReceived path seeds the caret) and typed into through
    /// the shells' text ingress. The engine's buffer is the value `<p>`'s text
    /// — the placeholder is walled off — and the RENDERED side must follow:
    /// the typed glyph is painted, the placeholder (hidden by the widget's own
    /// TextInput callback) is not, and the value reads back.
    /// The `:focus` border is an INLINE conditional property
    /// (`CssPropertyWithConditions::on_focus`, #4286f4) - a focus restyle
    /// reports `changed_nodes=0` for it by design and relies on the
    /// display-list rebuild resolving the flag. Pin that the rebuild really
    /// paints it, and that blurring removes it.
    #[test]
    fn clicking_the_text_input_paints_the_focus_border() {
        use azul_layout::widgets::text_input::TextInput;

        let widget = TextInput::create()
            .with_placeholder("Type something...".into())
            .dom();
        let mut dom = Dom::create_body().with_child(widget);
        let (css, _) = azul_css::parser2::new_from_str(
            "* { margin: 0; padding: 0; } body { font-size: 16px; width: 600px; height: 200px; }",
        );
        let styled_dom = StyledDom::create(&mut dom, css);

        let test: super::E2eTest = serde_json::from_value(serde_json::json!({
            "name": "text_input_focus_border",
            "setup": { "window_width": 600, "window_height": 200, "dpi": 96 },
            "steps": [
                { "op": "wait_frame" },
                { "op": "click", "selector": ".__azul-native-text-input-container" },
                { "op": "wait_frame" }
            ]
        }))
        .expect("scenario json");

        let (result, runner) = run_e2e_test_keeping_runner(&test, Some(styled_dom));
        assert_eq!(result.status, "pass", "{:#?}", result.steps);

        // The per-side colour types are distinct wrappers
        // (Option<CssPropertyValue<StyleBorder*Color>>) and ColorU's Debug
        // prints hex, so compare on the Debug rendering of the sides -
        // #4286f4 is a colour nothing else in the demo uses.
        let has_focus_border = runner
            .layout_window
            .get_layout_result(&DomId::ROOT_ID)
            .expect("layout result")
            .display_list
            .items
            .iter()
            .any(|item| {
                matches!(item, DisplayListItem::Border { colors, .. }
                if format!("{colors:?}").contains("#4286f4"))
            });
        assert!(
            has_focus_border,
            "after clicking, the container must paint its :focus border (#4286f4)"
        );
    }

    /// A mousedown on nothing focusable BLURS. The click-to-focus block was
    /// acquisition-only, so the TextInput kept focus, caret, blink timer and
    /// editing session after a click that left it (device report 2026-08-25,
    /// re-reported 2026-08-31).
    #[test]
    fn clicking_outside_a_focused_text_input_blurs_it() {
        use azul_layout::widgets::text_input::TextInput;

        let widget = TextInput::create()
            .with_placeholder("Type something...".into())
            .dom();
        let mut dom = Dom::create_body().with_child(widget);
        let (css, _) = azul_css::parser2::new_from_str(
            "* { margin: 0; padding: 0; } body { font-size: 16px; width: 600px; height: 200px; }",
        );
        let styled_dom = StyledDom::create(&mut dom, css);

        let test: super::E2eTest = serde_json::from_value(serde_json::json!({
            "name": "text_input_blur_on_click_outside",
            "setup": { "window_width": 600, "window_height": 200, "dpi": 96 },
            "steps": [
                { "op": "wait_frame" },
                { "op": "click", "selector": ".__azul-native-text-input-container" },
                { "op": "wait_frame" },
                { "op": "get_focus_state" },
                { "op": "assert_response", "contains": "__azul-native-text-input-container" },
                // Far away from the field, on bare body.
                { "op": "click", "x": 590.0, "y": 190.0 },
                { "op": "wait_frame" },
                { "op": "get_focus_state" },
                { "op": "assert_response", "contains": "\"has_focus\":false" }
            ]
        }))
        .expect("scenario json");

        let (result, _runner) = run_e2e_test_keeping_runner(&test, Some(styled_dom));
        assert_eq!(
            result.status, "pass",
            "a click on bare body must blur the TextInput: {:#?}",
            result.steps
        );
    }

    #[test]
    fn pressing_tab_with_no_focus_lands_on_the_first_text_input() {
        use azul_layout::widgets::text_input::TextInput;

        let widget = TextInput::create()
            .with_placeholder("Type something...".into())
            .dom();
        let mut dom = Dom::create_body().with_child(widget);
        let (css, _) = azul_css::parser2::new_from_str(
            "* { margin: 0; padding: 0; } body { font-size: 16px; width: 600px; height: 200px; }",
        );
        let styled_dom = StyledDom::create(&mut dom, css);

        let test: super::E2eTest = serde_json::from_value(serde_json::json!({
            "name": "tab_focuses_first_input",
            "setup": { "window_width": 600, "window_height": 200, "dpi": 96 },
            "steps": [
                { "op": "wait_frame" },
                { "op": "key_down", "key": "Tab" },
                { "op": "wait_frame" },
                { "op": "get_focus_state" },
                { "op": "assert_response", "contains": "\"has_focus\":true" }
            ]
        }))
        .expect("scenario json");

        let (result, _runner) = run_e2e_test_keeping_runner(&test, Some(styled_dom));
        assert_eq!(
            result.status, "pass",
            "Tab with nothing focused must focus the first tab stop (the contenteditable \
             TextInput container): {:#?}",
            result.steps
        );
    }

    #[test]
    fn clicking_the_empty_right_half_of_a_text_input_seats_a_caret() {
        use azul_layout::widgets::text_input::TextInput;

        let widget = TextInput::create()
            .with_placeholder("Type something...".into())
            .dom();
        let mut dom = Dom::create_body().with_child(widget);
        let (css, _) = azul_css::parser2::new_from_str(
            "* { margin: 0; padding: 0; } body { font-size: 16px; width: 600px; height: 200px; }",
        );
        let styled_dom = StyledDom::create(&mut dom, css);

        // The placeholder text is ~130px wide; x=500 is far past it, inside
        // the empty right half of the 600px field. The DEVICE bug: such a
        // click focused the field but never seated/painted a caret - only a
        // click ON the glyphs did.
        let test: super::E2eTest = serde_json::from_value(serde_json::json!({
            "name": "empty_area_click_seats_caret",
            "setup": { "window_width": 600, "window_height": 200, "dpi": 96 },
            "steps": [
                { "op": "wait_frame" },
                { "op": "click", "x": 500.0, "y": 13.0 },
                { "op": "wait_frame" },
                { "op": "get_focus_state" },
                { "op": "assert_response", "contains": "\"has_focus\":true" },
                { "op": "get_cursor_state" },
                { "op": "assert_response", "contains": "\"has_cursor\":true" }
            ]
        }))
        .expect("scenario json");

        let (result, _runner) = run_e2e_test_keeping_runner(&test, Some(styled_dom));
        assert_eq!(
            result.status, "pass",
            "a click in the empty part of the field must focus it AND seat a visible caret: {:#?}",
            result.steps
        );
    }

    #[test]
    fn tabbing_into_a_filled_input_seats_the_caret_at_the_end() {
        use azul_layout::widgets::text_input::TextInput;

        let widget = TextInput::create().with_text("42".into()).dom();
        let mut dom = Dom::create_body().with_child(widget);
        let (css, _) = azul_css::parser2::new_from_str(
            "* { margin: 0; padding: 0; } body { font-size: 16px; width: 600px; height: 200px; }",
        );
        let styled_dom = StyledDom::create(&mut dom, css);

        // THE DEVICE BUG (2026-08-31): tabbing into the filled NumberInput
        // showed '4|2' - the mid-pass finalize burned its retry budget on
        // transient layout absence and locked in the (0,0)+Trailing seed.
        // End-of-text for "42": the resolved caret byte 2 (`get_cursor_state`
        // reports the resolved position, not the cluster start), Trailing.
        let test: super::E2eTest = serde_json::from_value(serde_json::json!({
            "name": "tab_seats_caret_at_end",
            "setup": { "window_width": 600, "window_height": 200, "dpi": 96 },
            "steps": [
                { "op": "wait_frame" },
                { "op": "key_down", "key": "Tab" },
                { "op": "wait_frame" },
                { "op": "get_cursor_state" },
                { "op": "assert_response", "contains": "\"position\":2" },
                { "op": "get_cursor_state" },
                { "op": "assert_response", "contains": "\"affinity\":\"trailing\"" }
            ]
        }))
        .expect("scenario json");

        let (result, _runner) = run_e2e_test_keeping_runner(&test, Some(styled_dom));
        assert_eq!(
            result.status, "pass",
            "Tab into a filled input must seat the caret at the END of the text, never mid-text: \
             {:#?}",
            result.steps
        );
    }

    #[test]
    fn clicking_a_text_area_on_its_placeholder_starts_the_caret() {
        use azul_layout::widgets::text_area::TextArea;

        let widget = TextArea::create()
            .with_placeholder("Multi-line text area...".into())
            .dom();
        let mut dom = Dom::create_body().with_child(widget);
        let (css, _) = azul_css::parser2::new_from_str(
            "* { margin: 0; padding: 0; } body { font-size: 16px; width: 600px; height: 300px; }",
        );
        let styled_dom = StyledDom::create(&mut dom, css);

        // THE DEVICE BUG (2026-08-31): the prompt used to be an overlay <p>
        // INSIDE the editable host, so a click that landed on the prompt text
        // hit that node - not the value line - and no caret session started
        // ("clicking the textarea while the placeholder is there doesn't start
        // the cursor blink"). The prompt is an engine-painted attribute now,
        // so there is no node there to hit: the click reaches the editable.
        let test: super::E2eTest = serde_json::from_value(serde_json::json!({
            "name": "text_area_click_on_prompt_starts_caret",
            "setup": { "window_width": 600, "window_height": 300, "dpi": 96 },
            "steps": [
                { "op": "wait_frame" },
                // Directly over where the prompt's glyphs paint.
                { "op": "click", "x": 40.0, "y": 12.0 },
                { "op": "wait_frame" },
                { "op": "get_focus_state" },
                { "op": "assert_response", "contains": "\"has_focus\":true" },
                { "op": "get_cursor_state" },
                { "op": "assert_response", "contains": "\"has_cursor\":true" },
                { "op": "get_cursor_state" },
                { "op": "assert_response", "contains": "\"blink_timer_active\":true" }
            ]
        }))
        .expect("scenario json");

        let (result, _runner) = run_e2e_test_keeping_runner(&test, Some(styled_dom));
        assert_eq!(
            result.status, "pass",
            "a click on the placeholder text must focus the area AND start a blinking caret: {:#?}",
            result.steps
        );
    }

    #[test]
    fn typing_then_tabbing_into_a_filled_input_still_seats_the_caret_at_the_end() {
        use azul_layout::widgets::text_input::TextInput;

        // Two fields: an empty one to type into, then a FILLED one to tab to.
        let mut dom = Dom::create_body()
            .with_child(TextInput::create().dom())
            .with_child(TextInput::create().with_text("42".into()).dom());
        let (css, _) = azul_css::parser2::new_from_str(
            "* { margin: 0; padding: 0; } body { font-size: 16px; width: 600px; height: 300px; }",
        );
        let styled_dom = StyledDom::create(&mut dom, css);

        // THE DEVICE BUG (2026-08-31, second report): typing into the first
        // field and THEN tabbing lands the caret MID-TEXT in the second one
        // ("4|2"), i.e. at the byte offset the PREVIOUS field's session held,
        // instead of at the end of the new field's own text.
        let test: super::E2eTest = serde_json::from_value(serde_json::json!({
            "name": "type_then_tab_seats_caret_at_end",
            "setup": { "window_width": 600, "window_height": 300, "dpi": 96 },
            "steps": [
                { "op": "wait_frame" },
                { "op": "key_down", "key": "Tab" },
                { "op": "wait_frame" },
                { "op": "key_down", "key": "x", "text": "x" },
                { "op": "key_up", "key": "x" },
                { "op": "wait_frame" },
                { "op": "key_down", "key": "Tab" },
                { "op": "wait_frame" },
                { "op": "get_cursor_state" },
                { "op": "assert_response", "contains": "\"position\":2" },
                { "op": "get_cursor_state" },
                { "op": "assert_response", "contains": "\"affinity\":\"trailing\"" }
            ]
        }))
        .expect("scenario json");

        let (result, _runner) = run_e2e_test_keeping_runner(&test, Some(styled_dom));
        assert_eq!(
            result.status, "pass",
            "after typing, Tab must seat the caret at the END of the next field's own text, not \
             at the previous session's byte offset: {:#?}",
            result.steps
        );
    }

    /// KEYBOARD ACCESSIBILITY, end to end through the headless window:
    /// Tab must reach a non-text widget and Space must ACTIVATE it (W3C:
    /// Space activates buttons and toggles, Enter activates buttons/links).
    ///
    /// Asserts a REAL CALLBACK FIRED, not merely that "something changed" -
    /// an `assert_changed` here passed while the device did nothing at all,
    /// because a focus restyle counts as a change. The bug it now covers:
    /// activation dispatches a synthetic `EventType::Click`, which matched
    /// no `HoverEventFilter::MouseUp` listener, so every widget ignored
    /// Enter and Space.
    /// A POINTER CLICK must activate a button, exactly once.
    ///
    /// The keyboard half is covered by
    /// `tab_then_space_activates_a_button_through_its_callback`; this is the
    /// mouse half, and it is the one that broke when widgets moved from
    /// `MouseUp` to `Click` (device: clicking a widget set focus but ran no
    /// handler).
    #[test]
    fn a_pointer_click_activates_a_button_exactly_once() {
        use azul_core::refany::RefAny;
        use azul_layout::widgets::button::{Button, ButtonOnClickCallbackType};

        #[derive(Debug)]
        struct Count(u32);

        extern "C" fn on_click(
            mut data: RefAny,
            _: azul_layout::callbacks::CallbackInfo,
        ) -> azul_core::callbacks::Update {
            if let Some(mut c) = data.downcast_mut::<Count>() {
                c.0 += 1;
            }
            azul_core::callbacks::Update::DoNothing
        }

        let mut count = RefAny::new(Count(0));
        let mut dom = Dom::create_body().with_child(
            Button::create("Press me".into())
                .with_on_click(count.clone(), on_click as ButtonOnClickCallbackType)
                .dom(),
        );
        let (css, _) = azul_css::parser2::new_from_str(
            "* { margin: 0; padding: 0; } body { font-size: 16px; width: 400px; height: 200px; }",
        );
        let styled_dom = StyledDom::create(&mut dom, css);

        let test: super::E2eTest = serde_json::from_value(serde_json::json!({
            "name": "pointer_click_activates",
            "setup": { "window_width": 400, "window_height": 200, "dpi": 96 },
            "steps": [
                { "op": "wait_frame" },
                { "op": "click", "selector": ".__azul-native-button" },
                { "op": "wait_frame" },
                { "op": "wait_frame" }
            ]
        }))
        .expect("scenario json");

        let (result, _runner) = run_e2e_test_keeping_runner(&test, Some(styled_dom));
        assert_eq!(result.status, "pass", "{:#?}", result.steps);
        let n = count.downcast_ref::<Count>().map_or(0, |c| c.0);
        assert_eq!(n, 1, "a click must run the handler exactly once, ran {n}x");
    }

    #[test]
    fn tab_then_space_activates_a_button_through_its_callback() {
        use azul_core::refany::RefAny;
        use azul_layout::widgets::button::Button;

        #[derive(Debug)]
        struct Fired(bool);

        extern "C" fn on_click(
            mut data: RefAny,
            _: azul_layout::callbacks::CallbackInfo,
        ) -> azul_core::callbacks::Update {
            if let Some(mut f) = data.downcast_mut::<Fired>() {
                f.0 = true;
            }
            azul_core::callbacks::Update::DoNothing
        }

        let mut fired = RefAny::new(Fired(false));
        let mut dom = Dom::create_body().with_child(
            Button::create("Press me".into())
                .with_on_click(
                    fired.clone(),
                    on_click as azul_layout::widgets::button::ButtonOnClickCallbackType,
                )
                .dom(),
        );
        let (css, _) = azul_css::parser2::new_from_str(
            "* { margin: 0; padding: 0; } body { font-size: 16px; width: 400px; height: 200px; }",
        );
        let styled_dom = StyledDom::create(&mut dom, css);

        let test: super::E2eTest = serde_json::from_value(serde_json::json!({
            "name": "keyboard_activation",
            "setup": { "window_width": 400, "window_height": 200, "dpi": 96 },
            "steps": [
                { "op": "wait_frame" },
                { "op": "key_down", "key": "Tab" },
                { "op": "wait_frame" },
                { "op": "get_focus_state" },
                { "op": "assert_response", "contains": "\"has_focus\":true" },
                { "op": "key_down", "key": "Space" },
                { "op": "key_up", "key": "Space" },
                { "op": "wait_frame" }
            ]
        }))
        .expect("scenario json");

        let (result, _runner) = run_e2e_test_keeping_runner(&test, Some(styled_dom));
        assert_eq!(
            result.status, "pass",
            "Tab must focus the button: {:#?}",
            result.steps
        );
        assert!(
            fired.downcast_ref::<Fired>().is_some_and(|f| f.0),
            "Space on a focused button must run its click callback",
        );
    }

    /// THE A11Y HALF of the same contract: a screen reader's default action
    /// must run the SAME callback keyboard activation runs.
    ///
    /// `process_accessibility_action(Default)` resolves to
    /// `EventFilter::Hover(MouseUp)`, and keyboard activation dispatches an
    /// `EventType::Click` whose planned filters now include that same generic
    /// MouseUp - so pointer, keyboard and assistive technology all converge on
    /// one listener set instead of three near-miss ones.
    #[test]
    fn an_accessibility_default_action_resolves_to_the_activation_filter() {
        use azul_core::{
            a11y::AccessibilityAction,
            dom::{DomId, NodeId},
            events::{EventFilter, HoverEventFilter},
        };
        use azul_layout::widgets::button::Button;

        let mut dom = Dom::create_body().with_child(Button::create("Press me".into()).dom());
        let (css, _) = azul_css::parser2::new_from_str(
            "* { margin: 0; padding: 0; } body { font-size: 16px; width: 400px; height: 200px; }",
        );
        let styled_dom = StyledDom::create(&mut dom, css);

        let test: super::E2eTest = serde_json::from_value(serde_json::json!({
            "name": "a11y_default_action",
            "setup": { "window_width": 400, "window_height": 200, "dpi": 96 },
            "steps": [{ "op": "wait_frame" }]
        }))
        .expect("scenario json");
        let (_result, mut runner) = run_e2e_test_keeping_runner(&test, Some(styled_dom));

        let affected = runner.layout_window.process_accessibility_action(
            DomId::ROOT_ID,
            NodeId::new(1),
            AccessibilityAction::Default,
            runner.now(),
        );

        let filters: Vec<EventFilter> = affected.values().flat_map(|(f, _)| f.clone()).collect();
        assert!(
            filters.contains(&EventFilter::Hover(HoverEventFilter::Click)),
            "the a11y default action must resolve to the same activation filter keyboard \
             activation reaches, got {filters:?}",
        );
    }

    /// FocusLost goes to the node that LOST focus.
    ///
    /// The focus transition is dispatched after the focus manager already
    /// points at the new node. Planning the `Blur` on "whatever is focused
    /// now" handed FocusLost to the NEW node (which has no such handler) and
    /// never to the old one - so a widget's `on_focus_lost` hook never ran
    /// and the `RefreshDom` it asked for never happened (AzWidgets' TextArea
    /// after a Tab).
    #[test]
    fn focus_lost_reaches_the_node_that_lost_it() {
        use azul_core::{
            dom::{IdOrClass, TabIndex},
            events::FocusEventFilter,
        };

        #[derive(Debug)]
        struct Seen {
            lost_on_a: u32,
            received_on_b: u32,
        }

        extern "C" fn lost_on_a(mut data: RefAny, _: CallbackInfo) -> Update {
            if let Some(mut s) = data.downcast_mut::<Seen>() {
                s.lost_on_a += 1;
            }
            Update::RefreshDom
        }
        extern "C" fn received_on_b(mut data: RefAny, _: CallbackInfo) -> Update {
            if let Some(mut s) = data.downcast_mut::<Seen>() {
                s.received_on_b += 1;
            }
            Update::DoNothing
        }

        let mut seen = RefAny::new(Seen {
            lost_on_a: 0,
            received_on_b: 0,
        });
        let field = |class: &str| {
            let mut d = Dom::create_div()
                .with_ids_and_classes(vec![IdOrClass::Class(class.into())].into());
            d.set_tab_index(TabIndex::Auto);
            d.with_child(Dom::create_text_do_not_use_without_block_level_wrapper(
                class,
            ))
        };
        let a = field("a").with_callback(
            EventFilter::Focus(FocusEventFilter::FocusLost),
            seen.clone(),
            lost_on_a as usize,
        );
        let b = field("b").with_callback(
            EventFilter::Focus(FocusEventFilter::FocusReceived),
            seen.clone(),
            received_on_b as usize,
        );
        let mut dom = Dom::create_body().with_child(a).with_child(b);
        let (css, _) = azul_css::parser2::new_from_str(
            "* { margin: 0; padding: 0; } body { font-size: 16px; width: 400px; height: 200px; } \
             .a, .b { display: block; width: 120px; height: 30px; }",
        );
        let styled_dom = StyledDom::create(&mut dom, css);

        let test: super::E2eTest = serde_json::from_value(serde_json::json!({
            "name": "focus_lost_target",
            "setup": { "window_width": 400, "window_height": 200, "dpi": 96 },
            "steps": [
                { "op": "wait_frame" },
                { "op": "click", "selector": ".a" },
                { "op": "wait_frame" },
                { "op": "get_focus_state" },
                { "op": "assert_response", "contains": "div.a" },
                { "op": "key_down", "key": "Tab" },
                { "op": "wait_frame" },
                { "op": "get_focus_state" },
                { "op": "assert_response", "contains": "div.b" }
            ]
        }))
        .expect("scenario json");
        let (result, _runner) = run_e2e_test_keeping_runner(&test, Some(styled_dom));
        assert_eq!(result.status, "pass", "{:#?}", result.steps);

        let s = seen.downcast_ref::<Seen>().expect("the counter");
        assert_eq!(s.received_on_b, 1, "premise: focus arrived at B and B was told");
        assert_eq!(
            s.lost_on_a, 1,
            "the node that LOST focus must get its FocusLost callback"
        );
    }

    /// The box around two fields hears each time the focus comes to one of them or leaves it.
    ///
    /// Example: a form saves on the `FocusOut` of its box. FocusOut goes up from the field to the
    /// box, in a window of the shell and in a scenario; `FocusLost` stays with the field itself.
    #[test]
    fn the_box_around_a_field_hears_the_focus_come_and_go() {
        use azul_core::{
            dom::{IdOrClass, TabIndex},
            events::FocusEventFilter,
        };

        #[derive(Debug, Default)]
        struct Heard {
            came: u32,
            went: u32,
            lost: u32,
        }

        extern "C" fn came(mut data: RefAny, _: CallbackInfo) -> Update {
            if let Some(mut heard) = data.downcast_mut::<Heard>() {
                heard.came += 1;
            }
            Update::DoNothing
        }
        extern "C" fn went(mut data: RefAny, _: CallbackInfo) -> Update {
            if let Some(mut heard) = data.downcast_mut::<Heard>() {
                heard.went += 1;
            }
            Update::DoNothing
        }
        extern "C" fn lost(mut data: RefAny, _: CallbackInfo) -> Update {
            if let Some(mut heard) = data.downcast_mut::<Heard>() {
                heard.lost += 1;
            }
            Update::DoNothing
        }

        let mut heard = RefAny::new(Heard::default());
        let field = |class: &str| {
            let mut d = Dom::create_div()
                .with_ids_and_classes(vec![IdOrClass::Class(class.into())].into());
            d.set_tab_index(TabIndex::Auto);
            d.with_child(Dom::create_text_do_not_use_without_block_level_wrapper(
                class,
            ))
        };
        let form = Dom::create_div()
            .with_callback(
                EventFilter::Focus(FocusEventFilter::FocusIn),
                heard.clone(),
                came as usize,
            )
            .with_callback(
                EventFilter::Focus(FocusEventFilter::FocusOut),
                heard.clone(),
                went as usize,
            )
            .with_callback(
                EventFilter::Focus(FocusEventFilter::FocusLost),
                heard.clone(),
                lost as usize,
            )
            .with_child(field("a"))
            .with_child(field("b"));
        let mut dom = Dom::create_body().with_child(form);
        let (css, _) = azul_css::parser2::new_from_str(
            "* { margin: 0; padding: 0; } body { font-size: 16px; width: 400px; height: 200px; } \
             .a, .b { display: block; width: 120px; height: 30px; }",
        );
        let styled_dom = StyledDom::create(&mut dom, css);

        let test: super::E2eTest = serde_json::from_value(serde_json::json!({
            "name": "focus_in_and_out_of_a_box",
            "setup": { "window_width": 400, "window_height": 200, "dpi": 96 },
            "steps": [
                { "op": "wait_frame" },
                { "op": "click", "selector": ".a" },
                { "op": "wait_frame" },
                { "op": "get_focus_state" },
                { "op": "assert_response", "contains": "div.a" },
                { "op": "key_down", "key": "Tab" },
                { "op": "wait_frame" },
                { "op": "get_focus_state" },
                { "op": "assert_response", "contains": "div.b" }
            ]
        }))
        .expect("scenario json");
        let (result, _runner) = run_e2e_test_keeping_runner(&test, Some(styled_dom));
        assert_eq!(result.status, "pass", "{:#?}", result.steps);

        let heard = heard.downcast_ref::<Heard>().expect("the counter");
        assert_eq!(heard.came, 2, "the focus came to A and then to B");
        assert_eq!(heard.went, 1, "the focus left A");
        assert_eq!(heard.lost, 0, "FocusLost is for the field, not for the box");
    }

    /// THE FOCUS RING reached by the REAL keyboard path.
    ///
    /// `focus_ring_tween.rs` covers the ring itself by setting focus
    /// directly on the focus manager; this covers the integration - a plain
    /// Tab keypress through the window must leave a ring on screen, with NO
    /// author CSS anywhere. That is the half that was missing on the device:
    /// focus and Enter/Space activation both worked, but nothing said which
    /// control had focus, which looks exactly like Tab doing nothing.
    #[test]
    fn pressing_tab_leaves_a_visible_focus_ring() {
        use azul_layout::{solver3::display_list::DisplayListItem, widgets::button::Button};

        let mut dom = Dom::create_body().with_child(Button::create("Press me".into()).dom());
        let (css, _) = azul_css::parser2::new_from_str(
            "* { margin: 0; padding: 0; } body { font-size: 16px; width: 400px; height: 200px; }",
        );
        let styled_dom = StyledDom::create(&mut dom, css);

        let test: super::E2eTest = serde_json::from_value(serde_json::json!({
            "name": "focus_ring_via_tab",
            "setup": { "window_width": 400, "window_height": 200, "dpi": 96 },
            "steps": [
                { "op": "wait_frame" },
                { "op": "key_down", "key": "Tab" },
                { "op": "wait_frame" }
            ]
        }))
        .expect("scenario json");
        let (result, mut runner) = run_e2e_test_keeping_runner(&test, Some(styled_dom));
        assert_eq!(result.status, "pass", "{:#?}", result.steps);

        // The e2e runner disables system animations so screenshots are
        // deterministic, and the ring's duration lives there - so ask for the
        // DEFAULT config explicitly, which is the one shipping apps get.
        runner.layout_window.system_animations_override =
            Some(azul_core::resources::SystemAnimations::default());
        // The ring is appended LAST by the tween post-pass.
        runner
            .layout_window
            .regenerate_display_list_for_dom(DomId::ROOT_ID);
        let lr = runner
            .layout_window
            .get_layout_result(&DomId::ROOT_ID)
            .expect("dom 0");
        let last_is_ring = matches!(
            lr.display_list.items.last(),
            Some(DisplayListItem::Border { .. })
        );
        assert!(
            runner
                .layout_window
                .focus_manager
                .get_focused_node()
                .is_some(),
            "premise: Tab focused something",
        );
        assert!(
            last_is_ring,
            "Tab must leave a focus ring appended to the display list; last item was {:?}",
            lr.display_list.items.last().map(std::mem::discriminant),
        );
    }

    /// A focused Slider must respond to the arrow keys (1% of the range,
    /// 10% with Ctrl) - device report 2026-09-01: "the arrow keys for
    /// sliders do not work at all".
    #[test]
    fn tab_then_arrow_key_moves_a_slider() {
        use azul_core::refany::RefAny;
        use azul_layout::widgets::slider::{Slider, SliderOnValueChangeCallbackType, SliderState};

        #[derive(Debug)]
        struct Seen(Option<f32>);

        extern "C" fn on_change(
            mut data: RefAny,
            _: azul_layout::callbacks::CallbackInfo,
            state: SliderState,
        ) -> azul_core::callbacks::Update {
            if let Some(mut s) = data.downcast_mut::<Seen>() {
                s.0 = Some(state.value);
            }
            azul_core::callbacks::Update::DoNothing
        }

        let mut seen = RefAny::new(Seen(None));
        let mut dom = Dom::create_body().with_child(
            Slider::create(50.0, 0.0, 100.0)
                .with_on_value_change(seen.clone(), on_change as SliderOnValueChangeCallbackType)
                .dom(),
        );
        let (css, _) = azul_css::parser2::new_from_str(
            "* { margin: 0; padding: 0; } body { font-size: 16px; width: 400px; height: 200px; }",
        );
        let styled_dom = StyledDom::create(&mut dom, css);

        let test: super::E2eTest = serde_json::from_value(serde_json::json!({
            "name": "slider_arrow_keys",
            "setup": { "window_width": 400, "window_height": 200, "dpi": 96 },
            "steps": [
                { "op": "wait_frame" },
                { "op": "key_down", "key": "Tab" },
                { "op": "wait_frame" },
                { "op": "get_focus_state" },
                { "op": "assert_response", "contains": "\"has_focus\":true" },
                { "op": "key_down", "key": "Right" },
                { "op": "key_up", "key": "Right" },
                { "op": "wait_frame" }
            ]
        }))
        .expect("scenario json");

        let (result, _runner) = run_e2e_test_keeping_runner(&test, Some(styled_dom));
        assert_eq!(
            result.status, "pass",
            "Tab must focus the slider: {:#?}",
            result.steps
        );
        let got = seen.downcast_ref::<Seen>().and_then(|s| s.0);
        assert_eq!(
            got,
            Some(51.0),
            "Right arrow on a focused slider must step 1% of the range (50 -> 51)",
        );
    }

    #[test]
    fn typing_into_the_text_input_widget_paints_the_glyph() {
        use azul_layout::widgets::text_input::TextInput;

        let widget = TextInput::create()
            .with_placeholder("Type something...".into())
            .dom();
        let mut dom = Dom::create_body().with_child(widget);
        let (css, _) = azul_css::parser2::new_from_str(
            "* { margin: 0; padding: 0; } body { font-size: 16px; width: 600px; }",
        );
        let styled_dom = StyledDom::create(&mut dom, css);

        let test: super::E2eTest = serde_json::from_value(serde_json::json!({
            "name": "text_input_widget_types",
            "setup": { "window_width": 600, "window_height": 200, "dpi": 96 },
            "steps": [
                { "op": "wait_frame" },
                { "op": "click", "selector": ".__azul-native-text-input-container" },
                { "op": "wait_frame" },
                { "op": "wait", "ms": 50 },
                { "op": "get_focus_state" },
                { "op": "assert_response", "contains": "__azul-native-text-input-container" },
                { "op": "snapshot_frame", "as": "focused_empty" },
                { "op": "text_input", "text": "Xy" },
                { "op": "wait_frame" },
                { "op": "wait", "ms": 50 },
                { "op": "assert_text", "selector": ".__azul-native-text-input-container", "expected": "Xy" },
                { "op": "assert_changed", "vs": "focused_empty", "min_damage_rects": 1 }
            ]
        }))
        .expect("scenario json");

        let (result, runner) = run_e2e_test_keeping_runner(&test, Some(styled_dom));
        assert_eq!(
            result.status, "pass",
            "typing into the TextInput widget must land in its value: {:#?}",
            result.steps
        );

        // What is on screen: every glyph run the final display list carries.
        let runs: Vec<usize> = runner
            .layout_window
            .get_layout_result(&DomId::ROOT_ID)
            .expect("layout result")
            .display_list
            .items
            .iter()
            .filter_map(|item| match item {
                DisplayListItem::Text { glyphs, .. } => Some(glyphs.len()),
                _ => None,
            })
            .collect();
        assert!(
            runs.contains(&2),
            "the typed text `Xy` must be PAINTED as a two-glyph run: {runs:?}"
        );
        assert!(
            !runs.iter().any(|n| *n > 2),
            "the placeholder prompt must be hidden once there is text: {runs:?}"
        );
    }

    /// Build a `TextInput` widget in a laid-out headless window, type `abc` into
    /// it through the shell key ingress, and return the runner focused on it.
    ///
    /// The widget's shape is `container[contenteditable] > placeholder + value`,
    /// with the inline layout living on the VALUE child, not the focused
    /// container — the exact shape the keyboard-delete regression turns on.
    fn text_input_runner_typed_abc() -> (Runner, DomNodeId, NodeId) {
        use azul_layout::widgets::text_input::TextInput;

        let widget = TextInput::create()
            .with_placeholder("Type something...".into())
            .dom();
        let mut dom = Dom::create_body().with_child(widget);
        let (css, _) = azul_css::parser2::new_from_str(
            "* { margin: 0; padding: 0; } body { font-size: 16px; width: 400px; }",
        );
        let styled_dom = StyledDom::create(&mut dom, css);

        // key_up between keystrokes: two identical consecutive key_downs are a
        // Some(k)->Some(k) diff (no fresh VirtualKeyDown), so the shell ingress
        // needs the release to re-arm — exactly what a real user does.
        let test: super::E2eTest = serde_json::from_value(serde_json::json!({
            "name": "text_input_typed_abc",
            "setup": { "window_width": 400, "window_height": 200, "dpi": 96 },
            "steps": [
                { "op": "wait_frame" },
                { "op": "click", "selector": ".__azul-native-text-input-container" },
                { "op": "wait_frame" },
                { "op": "key_down", "key": "a", "text": "a" }, { "op": "key_up", "key": "a" },
                { "op": "key_down", "key": "b", "text": "b" }, { "op": "key_up", "key": "b" },
                { "op": "key_down", "key": "c", "text": "c" }, { "op": "key_up", "key": "c" },
                { "op": "wait_frame" }
            ]
        }))
        .expect("scenario json");

        let (_result, runner) = run_e2e_test_keeping_runner(&test, Some(styled_dom));
        let focused = runner
            .layout_window
            .focus_manager
            .get_focused_node()
            .copied()
            .expect("clicking the text input must focus its container");
        let node_id = focused
            .node
            .into_crate_internal()
            .expect("the focused container has a node id");
        (runner, focused, node_id)
    }

    fn text_input_value(runner: &Runner, dom: DomId, node_id: NodeId) -> String {
        runner.layout_window.extract_text_from_inline_content(
            &runner.layout_window.get_text_before_textinput(dom, node_id),
        )
    }

    /// The direct-call regression: `apply_selection_op` with a Delete op on the
    /// focused TextInput HOST must delete a character.
    ///
    /// Before the fix, `apply_selection_op` read the inline layout from the host
    /// node and returned `false` the instant it was `None` — which it always is
    /// for a widget whose IFC lives on a value child — so keyboard Backspace /
    /// Delete / arrow keys were DEAD in every TextInput / TextArea. Mouse editing
    /// worked (hit testing resolves the child), and the C-API delete path worked
    /// (it never consulted the host's layout), so nothing caught it.
    #[test]
    fn keyboard_delete_op_deletes_inside_a_text_input_widget() {
        use azul_core::events::{SelectionDirection, SelectionMode, SelectionOp, SelectionStep};

        let (mut runner, focused, node_id) = text_input_runner_typed_abc();

        assert_eq!(
            text_input_value(&runner, focused.dom, node_id),
            "abc",
            "typing through the shell ingress must fill the value node",
        );
        // The precondition that IS the bug: the focused host block carries no
        // inline layout — the value child does. `apply_selection_op` must not
        // treat that as "nothing to edit".
        assert!(
            runner
                .layout_window
                .get_inline_layout_for_node(focused.dom, node_id)
                .is_none(),
            "precondition: the TextInput host block has no inline layout of its own",
        );

        let backspace = SelectionOp::new(
            SelectionDirection::Backward,
            SelectionStep::Character,
            SelectionMode::Delete,
        );
        assert!(
            runner.layout_window.apply_selection_op(focused, &backspace),
            "apply_selection_op(Delete) must report an edit (it used to bail on the host's \
             missing inline layout)",
        );
        assert_eq!(
            text_input_value(&runner, focused.dom, node_id),
            "ab",
            "Backspace must remove the last character of the value node",
        );

        // A range delete (select-all then Backspace) must clear it too.
        let select_all = SelectionOp::new(
            SelectionDirection::Backward,
            SelectionStep::Document,
            SelectionMode::Extend,
        );
        runner
            .layout_window
            .apply_selection_op(focused, &select_all);
        let delete_range = SelectionOp::new(
            SelectionDirection::Backward,
            SelectionStep::Character,
            SelectionMode::Delete,
        );
        runner
            .layout_window
            .apply_selection_op(focused, &delete_range);
        assert_eq!(
            text_input_value(&runner, focused.dom, node_id),
            "",
            "selecting the whole value and pressing Backspace must clear it",
        );
    }

    /// The end-to-end regression through the SAME shell ingress a real keystroke
    /// takes: a `key_down {"key":"Backspace"}` op must delete a character.
    ///
    /// This pins the unification — the e2e `key_down` op used to shortcut
    /// Backspace/Delete straight to the C-API `delete_backward()` (a DIFFERENT
    /// code path than native macOS, which routes KeyDown(Back) →
    /// `SystemChange::ApplySelectionOp` → `apply_selection_op`). That shortcut
    /// hid the dead keyboard-delete: every backspace test passed while the real
    /// path was broken. The op now drives the real path, so this test exercises
    /// exactly what the user's keyboard does.
    #[test]
    fn key_down_backspace_op_deletes_through_the_shell_ingress() {
        use azul_layout::widgets::text_input::TextInput;

        let widget = TextInput::create()
            .with_placeholder("Type something...".into())
            .dom();
        let mut dom = Dom::create_body().with_child(widget);
        let (css, _) = azul_css::parser2::new_from_str(
            "* { margin: 0; padding: 0; } body { font-size: 16px; width: 400px; }",
        );
        let styled_dom = StyledDom::create(&mut dom, css);

        let test: super::E2eTest = serde_json::from_value(serde_json::json!({
            "name": "key_down_backspace",
            "setup": { "window_width": 400, "window_height": 200, "dpi": 96 },
            "steps": [
                { "op": "wait_frame" },
                { "op": "click", "selector": ".__azul-native-text-input-container" },
                { "op": "wait_frame" },
                { "op": "key_down", "key": "a", "text": "a" }, { "op": "key_up", "key": "a" },
                { "op": "key_down", "key": "b", "text": "b" }, { "op": "key_up", "key": "b" },
                { "op": "key_down", "key": "c", "text": "c" }, { "op": "key_up", "key": "c" },
                { "op": "wait_frame" },
                { "op": "key_down", "key": "Backspace" }, { "op": "key_up", "key": "Backspace" },
                { "op": "wait_frame" }
            ]
        }))
        .expect("scenario json");

        let (_result, runner) = run_e2e_test_keeping_runner(&test, Some(styled_dom));
        let focused = runner
            .layout_window
            .focus_manager
            .get_focused_node()
            .copied()
            .expect("clicking the text input must focus its container");
        let node_id = focused.node.into_crate_internal().expect("focused node id");
        assert_eq!(
            text_input_value(&runner, focused.dom, node_id),
            "ab",
            "a Backspace key_down must delete the last character through the real \
             ApplySelectionOp path (not the C-API shortcut the harness used to take)",
        );
    }

    // ── 5. The app's text beats the user's typing when the app sets it ───────

    /// The text leaf of the value line of the text field hosted at `host`
    /// (`container > p > text`).
    fn value_leaf(runner: &Runner, dom: DomId, host: NodeId) -> DomNodeId {
        let lr = runner
            .layout_window
            .get_layout_result(&dom)
            .expect("laid out");
        let hierarchy = lr.styled_dom.node_hierarchy.as_container();
        let line = hierarchy[host]
            .first_child_id(host)
            .expect("the field has its value line");
        let leaf = hierarchy[line]
            .first_child_id(line)
            .expect("the value line has its text leaf");
        DomNodeId {
            dom,
            node: NodeHierarchyItemId::from_crate_internal(Some(leaf)),
        }
    }

    /// `change`, queued the way a callback queues it, and the pass that
    /// applies it (relayout included).
    fn apply_as_callback(runner: &mut Runner, change: CallbackChange) {
        let changes = Arc::new(Mutex::new(vec![change]));
        runner.service(&changes, false);
    }

    /// HTML's `input.value = ..` after the user typed: the app's text is what
    /// the field shows. `ChangeNodeText` used to write only the DOM's text
    /// node, which the engine's overlay of the user's uncommitted typing
    /// outranks - so a widget could set its field's text from a callback only
    /// while nobody had typed into it.
    #[test]
    fn change_node_text_replaces_the_text_the_user_typed() {
        let (mut runner, focused, node_id) = text_input_runner_typed_abc();
        assert_eq!(
            text_input_value(&runner, focused.dom, node_id),
            "abc",
            "premise: the user typed into the field"
        );
        let leaf = value_leaf(&runner, focused.dom, node_id);

        apply_as_callback(
            &mut runner,
            CallbackChange::ChangeNodeText {
                node_id: leaf,
                text: "xyz".into(),
            },
        );

        assert_eq!(
            text_input_value(&runner, focused.dom, node_id),
            "xyz",
            "the text the app set must replace what the user typed"
        );
    }

    /// The form-reset shape: the field was BUILT empty, so its DOM text node
    /// already holds the value the app sets. A write the DOM already agrees
    /// with was skipped as a no-op, and the typed text stayed on screen.
    #[test]
    fn change_node_text_to_the_text_the_dom_already_holds_still_replaces_the_typing() {
        let (mut runner, focused, node_id) = text_input_runner_typed_abc();
        let leaf = value_leaf(&runner, focused.dom, node_id);

        apply_as_callback(
            &mut runner,
            CallbackChange::ChangeNodeText {
                node_id: leaf,
                text: "".into(),
            },
        );

        assert_eq!(
            text_input_value(&runner, focused.dom, node_id),
            "",
            "the field must show the app's (empty) text, not the typing"
        );
        let caret = runner
            .layout_window
            .text_edit_manager
            .get_primary_cursor()
            .expect("setting the text does not end the editing session");
        assert_eq!(
            caret.cluster_id.start_byte_in_run, 0,
            "the caret sat at the end of the typed text; it must land inside the new one"
        );
    }

    /// A form reset, end to end through the ops: every text field of the form
    /// - named or not, a text area too - goes back to the value it was built
    /// with, although the user typed into each of them.
    #[test]
    fn a_form_reset_puts_every_typed_field_back_named_or_not() {
        use azul_layout::widgets::{
            button::Button, form::Form, text_area::TextArea, text_input::TextInput,
        };

        let form = Form::create(azul_core::dom::DomVec::from_vec(vec![
            TextInput::create()
                .with_name("user".into())
                .with_text("ann".into())
                .dom()
                .with_id("user".into()),
            TextInput::create()
                .with_text("free".into())
                .dom()
                .with_id("free".into()),
            TextArea::create()
                .with_text("hi".into())
                .dom()
                .with_id("notes".into()),
            Button::create_reset("Clear".into()).dom(),
        ]))
        .dom();
        let mut dom = Dom::create_body().with_child(form);
        let (css, _) = azul_css::parser2::new_from_str(
            "* { margin: 0; padding: 0; } body { font-size: 16px; width: 400px; height: 400px; }",
        );
        let styled_dom = StyledDom::create(&mut dom, css);

        // Tab selects the value of a field of one line, which the typed letter
        // replaces; in the area with several lines it is appended.
        let test: super::E2eTest = serde_json::from_value(serde_json::json!({
            "name": "form_reset_puts_typed_fields_back",
            "setup": { "window_width": 400, "window_height": 400, "dpi": 96 },
            "steps": [
                { "op": "wait_frame" },
                { "op": "key_down", "key": "Tab" }, { "op": "key_up", "key": "Tab" },
                { "op": "wait_frame" },
                { "op": "key_down", "key": "a", "text": "a" }, { "op": "key_up", "key": "a" },
                { "op": "wait_frame" },
                { "op": "key_down", "key": "Tab" }, { "op": "key_up", "key": "Tab" },
                { "op": "wait_frame" },
                { "op": "key_down", "key": "b", "text": "b" }, { "op": "key_up", "key": "b" },
                { "op": "wait_frame" },
                { "op": "key_down", "key": "Tab" }, { "op": "key_up", "key": "Tab" },
                { "op": "wait_frame" },
                { "op": "key_down", "key": "c", "text": "c" }, { "op": "key_up", "key": "c" },
                { "op": "wait_frame" },
                { "op": "assert_text", "selector": "#user", "expected": "a" },
                { "op": "assert_text", "selector": "#free", "expected": "b" },
                { "op": "assert_text", "selector": "#notes", "expected": "hic" },
                { "op": "click", "selector": ".__azul-native-button" },
                { "op": "wait_frame" },
                { "op": "wait_frame" },
                { "op": "assert_text", "selector": "#user", "expected": "ann" },
                { "op": "assert_text", "selector": "#free", "expected": "free" },
                { "op": "assert_text", "selector": "#notes", "expected": "hi" }
            ]
        }))
        .expect("scenario json");

        let (result, _runner) = run_e2e_test_keeping_runner(&test, Some(styled_dom));
        assert_eq!(
            result.status, "pass",
            "a reset must put every field of its form back, typed into or not: {:#?}",
            result.steps
        );
    }

    /// A PASSWORD field keeps no undo history, as in GTK and Qt: its engine
    /// buffer holds the mask, so an undo restores BULLETS the widget cannot
    /// map back onto the real value - the screen and the value part ways (the
    /// undo shortcut is consumed before any callback, so the widget cannot
    /// refuse it) - and a history of a secret is a leak waiting to happen. A
    /// plain field keeps its history.
    #[test]
    fn a_password_field_keeps_no_undo_history() {
        use azul_layout::widgets::text_input::TextInput;

        /// `widget` alone in a window, focused by Tab and typed into.
        fn typed_into(widget: Dom) -> (Runner, NodeId) {
            let mut dom = Dom::create_body().with_child(widget);
            let (css, _) = azul_css::parser2::new_from_str(
                "* { margin: 0; padding: 0; } body { font-size: 16px; width: 400px; }",
            );
            let styled_dom = StyledDom::create(&mut dom, css);
            let test: super::E2eTest = serde_json::from_value(serde_json::json!({
                "name": "type_into_a_field",
                "setup": { "window_width": 400, "window_height": 200, "dpi": 96 },
                "steps": [
                    { "op": "wait_frame" },
                    { "op": "key_down", "key": "Tab" }, { "op": "key_up", "key": "Tab" },
                    { "op": "wait_frame" },
                    { "op": "key_down", "key": "a", "text": "a" }, { "op": "key_up", "key": "a" },
                    { "op": "key_down", "key": "b", "text": "b" }, { "op": "key_up", "key": "b" },
                    { "op": "wait_frame" }
                ]
            }))
            .expect("scenario json");
            let (result, runner) = run_e2e_test_keeping_runner(&test, Some(styled_dom));
            assert_eq!(result.status, "pass", "{:#?}", result.steps);
            let host = runner
                .layout_window
                .focus_manager
                .get_focused_node()
                .copied()
                .expect("Tab focuses the field")
                .node
                .into_crate_internal()
                .expect("the field has a node id");
            (runner, host)
        }

        let (plain, plain_host) = typed_into(TextInput::create().dom());
        assert!(
            plain.layout_window.undo_redo_manager.next_undo(plain_host).is_some(),
            "premise: typing into a plain field is undoable"
        );

        let (password, host) = typed_into(TextInput::create_password().dom());
        assert!(
            password.layout_window.undo_redo_manager.next_undo(host).is_none(),
            "a password field must record no undo history"
        );
    }

    /// The placeholder must not FLICKER while the window is slowly resized.
    ///
    /// User report: "Type something..." blinks during a slow drag-resize. The
    /// placeholder is an absolutely-positioned sibling of the value `<p>`, and
    /// the value `<p>` became a horizontal scroll box (`overflow-x: auto`) when
    /// the caret-reveal was fixed — so every width the resize sweeps through
    /// re-decides whether that box overflows. If any of that feeds back into
    /// whether the placeholder is laid out, it blinks.
    ///
    /// Sweeps one pixel at a time and requires the painted glyph count to be
    /// the SAME on every width: an empty field shows its prompt at 400 px and
    /// at 401 px alike.
    #[test]
    fn the_placeholder_does_not_flicker_while_the_window_resizes() {
        use azul_layout::widgets::text_input::TextInput;

        let widget = TextInput::create()
            .with_placeholder("Type something...".into())
            .dom();
        let mut dom = Dom::create_body().with_child(widget);
        let (css, _) = azul_css::parser2::new_from_str(
            "* { margin: 0; padding: 0; } body { font-size: 16px; }",
        );
        let styled_dom = StyledDom::create(&mut dom, css);

        let test: super::E2eTest = serde_json::from_value(serde_json::json!({
            "name": "placeholder_resize_flicker",
            "setup": { "window_width": 400, "window_height": 200, "dpi": 96 },
            "steps": [ { "op": "wait_frame" } ]
        }))
        .expect("scenario json");

        let (_r, mut runner) = run_e2e_test_keeping_runner(&test, Some(styled_dom));

        let painted = |r: &Runner| -> usize {
            r.layout_window
                .get_layout_result(&DomId::ROOT_ID)
                .map(|lr| {
                    lr.display_list
                        .items
                        .iter()
                        .map(|it| match it {
                            DisplayListItem::Text { glyphs, .. } => glyphs.len(),
                            _ => 0,
                        })
                        .sum()
                })
                .unwrap_or(0)
        };

        let baseline = painted(&runner);
        assert!(
            baseline > 0,
            "precondition: an empty field must paint its placeholder prompt",
        );

        // Slow resize: one pixel per frame, the way a drag delivers it.
        let mut seen: Vec<(f32, usize)> = Vec::new();
        for w in 380..=420 {
            let mut state = runner.window_state.clone();
            state.size.dimensions = azul_core::geom::LogicalSize::new(w as f32, 200.0);
            let _ = runner.apply_user_change(&CallbackChange::ModifyWindowState { state });
            seen.push((w as f32, painted(&runner)));
        }

        let odd: Vec<&(f32, usize)> = seen.iter().filter(|(_, n)| *n != baseline).collect();
        assert!(
            odd.is_empty(),
            "the placeholder blinked while resizing (expected {baseline} glyphs at every width): \
             {odd:?}",
        );
    }

    /// `overscroll-behavior` must travel CSS -> cascade -> ScrollManager.
    ///
    /// The `OverscrollBehavior` enum and every physics branch reading it
    /// existed all along, but nothing ever SET the two state fields — they
    /// were hardcoded to `Auto` at each construction site, and the property was
    /// not in the CSS property table at all, so `contain` and `none` were
    /// unreachable. This walks the whole path a stylesheet takes, through the
    /// same `register_scroll_nodes` the shell and the runner both use.
    fn overscroll_behavior_for(
        css: &str,
    ) -> (
        azul_css::props::style::scrollbar::OverscrollBehavior,
        azul_css::props::style::scrollbar::OverscrollBehavior,
    ) {
        // Inline `with_css` rather than a stylesheet rule: it runs the same
        // declaration parser, so this still proves parse -> CssProperty ->
        // cascade -> ScrollManager, without also depending on selector
        // matching. The child overflows the box, which is what makes the box
        // register as a scroll node at all.
        let mut dom = Dom::create_body()
            .with_css("width: 300px; height: 300px;")
            .with_child(
                Dom::create_div()
                    .with_css(css)
                    .with_child(Dom::create_div().with_css("width: 400px; height: 400px;")),
            );
        let styled_dom = StyledDom::create_from_dom(dom.clone());
        let _ = &mut dom;

        let test: super::E2eTest = serde_json::from_value(serde_json::json!({
            "name": "overscroll_behavior",
            "setup": { "window_width": 300, "window_height": 300, "dpi": 96 },
            "steps": [ { "op": "wait_frame" } ]
        }))
        .expect("scenario json");

        let (_r, runner) = run_e2e_test_keeping_runner(&test, Some(styled_dom));
        // THE BOX (the body's first child), not the first registered scroll
        // node: the body's 8px default margins overflow the 300px window by
        // 16px, so the root viewport is a scroll node too - and sorts first.
        let node = NodeId::new(1);
        assert!(
            runner
                .layout_window
                .scroll_manager
                .get_scroll_states_for_dom(DomId::ROOT_ID)
                .contains_key(&node),
            "the overflowing box must register as a scroll node"
        );
        let st = runner
            .layout_window
            .scroll_manager
            .get_scroll_state(DomId::ROOT_ID, node)
            .expect("a registered node has state");
        (st.overscroll_behavior_x, st.overscroll_behavior_y)
    }

    #[test]
    fn overscroll_behavior_reaches_the_scroll_manager() {
        use azul_css::props::style::scrollbar::OverscrollBehavior;
        const BOX: &str = "width: 100px; height: 100px; overflow: auto;";

        // Absent => the CSS initial value.
        let (x, y) = overscroll_behavior_for(BOX);
        assert_eq!(x, OverscrollBehavior::Auto, "default x");
        assert_eq!(y, OverscrollBehavior::Auto, "default y");

        // The SHORTHAND sets both axes.
        let (x, y) = overscroll_behavior_for(&format!("{BOX} overscroll-behavior: contain;"));
        assert_eq!(x, OverscrollBehavior::Contain, "shorthand must set x");
        assert_eq!(y, OverscrollBehavior::Contain, "shorthand must set y");

        // The LONGHANDS are independent.
        let (x, y) = overscroll_behavior_for(&format!(
            "{BOX} overscroll-behavior-x: none; overscroll-behavior-y: contain;"
        ));
        assert_eq!(x, OverscrollBehavior::None, "longhand x");
        assert_eq!(y, OverscrollBehavior::Contain, "longhand y");
    }

    /// The horizontal caret-reveal regression: typing past the right edge of a
    /// single-line `TextInput` must SCROLL the field so the caret stays visible.
    ///
    /// The container is `overflow-x: auto` + `scrollbar-width: none` so its
    /// overflowing value line makes it a horizontal scroll box the caret-reveal
    /// (`scroll_selection_into_view` → `find_scrollable_ancestor`) can shift. It
    /// regressed on macOS/Linux because those `cfg` blocks still carried
    /// `overflow-x: hidden` (only the Windows block had been fixed): the
    /// container never registered as a scroll node, the reveal found no
    /// scrollable ancestor and bailed, and every character typed past the right
    /// edge walked off-screen with the caret frozen at the last visible glyph —
    /// exactly the "text is invisible when I type" report. `justify-content`
    /// must also be `flex-start`, not `center`: a centred overflowing line puts
    /// the START of the text at negative x, which the clamp `[0, max]` can never
    /// bring back.
    #[test]
    fn typing_past_the_right_edge_scrolls_the_text_input_to_keep_the_caret_visible() {
        use azul_layout::widgets::text_input::TextInput;

        let widget = TextInput::create()
            .with_placeholder("Type something...".into())
            .dom();
        let mut dom = Dom::create_body().with_child(widget);
        // The same 400px body the `abc` helper uses (so the click lands and
        // focuses); the field is then overflowed by TYPING a long line rather
        // than by shrinking the field — which is exactly the user's scenario
        // (a normal-width input filled past its right edge).
        let (css, _) = azul_css::parser2::new_from_str(
            "* { margin: 0; padding: 0; } body { font-size: 16px; width: 400px; }",
        );
        let styled_dom = StyledDom::create(&mut dom, css);

        // ~90 printable characters, each a key_down{text}+key_up pair (two
        // identical consecutive downs are a no-op diff, so the release re-arms
        // the ingress — same reason the `abc` helper alternates down/up). At the
        // 11px value font this line is far wider than the ~396px field.
        // ~250 chars: at the 11px value font this is far wider than the ~394px
        // field, so it overflows several times over (the 88-char string used
        // earlier measured ~390px and merely GRAZED the edge — no overflow).
        let typed: String = "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789"
            .chars()
            .cycle()
            .take(250)
            .collect();
        let mut steps = vec![
            serde_json::json!({ "op": "wait_frame" }),
            serde_json::json!({ "op": "click", "selector": ".__azul-native-text-input-container" }),
            serde_json::json!({ "op": "wait_frame" }),
        ];
        for ch in typed.chars() {
            let s = ch.to_string();
            steps.push(serde_json::json!({ "op": "key_down", "key": s, "text": s }));
            steps.push(serde_json::json!({ "op": "key_up", "key": s }));
        }
        steps.push(serde_json::json!({ "op": "wait_frame" }));

        let test: super::E2eTest = serde_json::from_value(serde_json::json!({
            "name": "text_input_horizontal_scroll_reveal",
            "setup": { "window_width": 500, "window_height": 200, "dpi": 96 },
            "steps": steps,
        }))
        .expect("scenario json");

        let (_result, mut runner) = run_e2e_test_keeping_runner(&test, Some(styled_dom));
        let focused = runner
            .layout_window
            .focus_manager
            .get_focused_node()
            .copied()
            .expect("clicking the text input must focus its container");
        let _node_id = focused.node.into_crate_internal().expect("focused node id");
        let dom = focused.dom;

        // The text3 layer of the bug, pinned directly: `position_one_line`'s
        // per-segment fit test used to DROP every item past `segment.width`
        // even for a nowrap line, so only ~one box-width of glyphs (≈64 of
        // 250) was ever positioned and the tail did not exist to scroll to.
        // Every typed character must be laid out and reach the display list.
        {
            let lr = runner
                .layout_window
                .get_layout_result(&dom)
                .expect("layout result");
            let painted: usize = lr
                .display_list
                .items
                .iter()
                .map(|item| match item {
                    DisplayListItem::Text { glyphs, .. } => glyphs.len(),
                    _ => 0,
                })
                .sum();
            assert!(
                painted >= typed.chars().count(),
                "every typed character must be positioned and painted (white-space:pre must not \
                 truncate at the box edge): painted {painted} glyphs for {} typed characters",
                typed.chars().count(),
            );
        }

        // The single-line field scrolls on the VALUE `<p>`, NOT the container:
        // the container is a block box the value box fills exactly (394 px in a
        // 400 px field), so the overflowing line lives INSIDE the value box and
        // the value box is where the scroll must register. The fix makes that
        // value `<p>` `overflow-x: auto`; before, `overflow-x: hidden` trapped
        // the line and registered no scroll box at all.
        let value_node = *runner
            .layout_window
            .scroll_manager
            .get_scroll_states_for_dom(dom)
            .keys()
            .next()
            .expect(
                "typing past the right edge must register a horizontal scroll box (the value <p> \
                 with overflow-x:auto); none registered — the append-only caret bug",
            );

        // Drive the caret-reveal exactly as a keystroke does: it anchors on the
        // editing session's node (the value <p>), walks to that scroll box and
        // shifts it so the caret stays in view. Idempotent — a re-run after the
        // harness's own reveal is a zero-delta no-op, so the assertion does not
        // hinge on frame timing. That this advances the offset at all proves the
        // reveal's anchor actually reaches the value scroll box.
        runner.layout_window.scroll_selection_into_view(
            azul_layout::window::SelectionScrollType::Cursor,
            azul_layout::window::ScrollMode::Instant,
        );

        let scroll = runner
            .layout_window
            .scroll_manager
            .get_scroll_state(dom, value_node)
            .expect("the value scroll box must carry a scroll state");
        assert!(
            scroll.content_rect.size.width > scroll.container_rect.size.width + 1.0,
            "precondition: the typed line must overflow the field (content {:.1} vs container \
             {:.1})",
            scroll.content_rect.size.width,
            scroll.container_rect.size.width,
        );
        assert!(
            scroll.current_offset.x > 0.0,
            "typing past the right edge must scroll the value box so the caret follows the text; \
             offset.x stayed at {:.1} (append-only / caret frozen — the reveal never reached the \
             value scroll box)",
            scroll.current_offset.x,
        );
    }

    /// P1-7 / C11: the runner's `SetTransientWindowOpen` arm keeps the
    /// desktop shell's focus-return bookkeeping - remember where focus was
    /// as the popup opens, hand it back WITH its ring when the callback
    /// closes it - so an E2E scenario can cover focus return at all.
    #[test]
    fn a_callback_closed_popup_hands_focus_and_ring_back_in_the_runner() {
        use azul_core::{
            dom::{NodeData, NodeType, TabIndex},
            transient::TransientWindowConfig,
        };

        // body = 0, swatch = 1, <transient-window> = 2, its content = 3.
        let popup = Dom::create_from_data(NodeData::create_node(NodeType::TransientWindow(
            TransientWindowConfig::closed(),
        )))
        .with_child(Dom::create_div());
        let mut swatch = Dom::create_div().with_child(popup);
        swatch.set_tab_index(TabIndex::Auto);
        let mut dom = Dom::create_body().with_child(swatch);
        let (css, _) = azul_css::parser2::new_from_str(CSS);
        let styled_dom = StyledDom::create(&mut dom, css);
        let mut runner = Runner::new(800.0, 600.0, 96, false);
        runner.layout(styled_dom, true);

        let node = |i: usize| DomNodeId {
            dom: DomId::ROOT_ID,
            node: NodeHierarchyItemId::from_crate_internal(Some(NodeId::new(i))),
        };
        runner
            .layout_window
            .focus_manager
            .set_focused_node_with_visibility(Some(node(1)), true);
        let _ = runner.apply_user_change(&CallbackChange::SetTransientWindowOpen {
            node: node(2),
            open: true,
        });
        // Focus went elsewhere while the popup was open (into it, or away).
        runner
            .layout_window
            .focus_manager
            .set_focused_node_with_visibility(None, false);
        let _ = runner.apply_user_change(&CallbackChange::SetTransientWindowOpen {
            node: node(2),
            open: false,
        });

        assert_eq!(
            runner.layout_window.focus_manager.get_focused_node().copied(),
            Some(node(1)),
            "closing the popup hands focus back to the swatch that opened it"
        );
        assert!(
            runner.layout_window.focus_manager.focus_is_visible,
            "with the ring it had when the popup opened"
        );
    }

    /// The first node whose classes contain `needle`, in the root dom.
    pub(super) fn node_with_class(runner: &Runner, needle: &str) -> DomNodeId {
        let lr = runner
            .layout_window
            .layout_results
            .get(&DomId::ROOT_ID)
            .expect("root laid out");
        let idx = lr
            .styled_dom
            .node_data
            .as_ref()
            .iter()
            .position(|n| format!("{:?}", n.get_ids_and_classes()).contains(needle))
            .unwrap_or_else(|| panic!("no node with class {needle}"));
        DomNodeId {
            dom: DomId::ROOT_ID,
            node: NodeHierarchyItemId::from_crate_internal(Some(NodeId::new(idx))),
        }
    }

    /// One key down and up through `ModifyWindowState`, as the `key_down` /
    /// `key_up` ops drive it.
    pub(super) fn tap_key(runner: &mut Runner, key: VirtualKeyCode, held: &[VirtualKeyCode]) {
        let mut pressed: Vec<VirtualKeyCode> = held.to_vec();
        pressed.push(key);
        let mut state = runner.window_state.clone();
        state.keyboard_state.current_virtual_keycode = Some(key).into();
        state.keyboard_state.pressed_virtual_keycodes = VirtualKeyCodeVec::from_vec(pressed);
        state.keyboard_state.sync_modifiers();
        let _ = runner.apply_user_change(&CallbackChange::ModifyWindowState { state });
        let mut state = runner.window_state.clone();
        state.keyboard_state.current_virtual_keycode =
            azul_core::window::OptionVirtualKeyCode::None;
        state.keyboard_state.pressed_virtual_keycodes = VirtualKeyCodeVec::from_vec(Vec::new());
        state.keyboard_state.sync_modifiers();
        let _ = runner.apply_user_change(&CallbackChange::ModifyWindowState { state });
    }

    /// USER RULING (open question 2), the runner half: Escape CLOSES a
    /// picker the widget opened (no colour restore) and focus - with its
    /// ring - stays on the swatch, so the next Tab continues from it. The
    /// runner had no Escape dismissal at all: the key ran the default
    /// `ClearFocus`, and the next Tab restarted from the FIRST stop.
    #[test]
    fn escape_closes_a_widget_opened_picker_and_tab_continues_from_its_swatch() {
        use azul_core::dom::{IdOrClass, TabIndex};
        use azul_layout::widgets::color_input::{color_from_hex, ColorInput};

        let stop = |class: &str| {
            let mut d = Dom::create_div()
                .with_ids_and_classes(vec![IdOrClass::Class(class.into())].into())
                .with_child(Dom::create_text_do_not_use_without_block_level_wrapper(
                    class,
                ));
            d.set_tab_index(TabIndex::Auto);
            d
        };
        let mut dom = Dom::create_body()
            .with_child(stop("stop-before"))
            .with_child(ColorInput::create(color_from_hex("#ff5733").expect("a colour")).dom())
            .with_child(stop("stop-after"));
        let (css, _) = azul_css::parser2::new_from_str(
            "* { margin: 0; padding: 0; } body { font-size: 16px; width: 400px; height: 200px; }",
        );
        let styled_dom = StyledDom::create(&mut dom, css);

        let test: super::E2eTest = serde_json::from_value(serde_json::json!({
            "name": "escape_closes_the_picker",
            "setup": { "window_width": 400, "window_height": 200, "dpi": 96 },
            "steps": [
                { "op": "wait_frame" },
                { "op": "key_down", "key": "Tab" },
                { "op": "key_up", "key": "Tab" },
                { "op": "key_down", "key": "Tab" },
                { "op": "key_up", "key": "Tab" },
                { "op": "key_down", "key": "Space" },
                { "op": "key_up", "key": "Space" },
                { "op": "wait_frame" }
            ]
        }))
        .expect("scenario json");
        let (result, mut runner) = run_e2e_test_keeping_runner(&test, Some(styled_dom));
        assert_eq!(result.status, "pass", "{:#?}", result.steps);
        let swatch = node_with_class(&runner, "native_color_input");
        assert_eq!(
            runner.layout_window.focus_manager.get_focused_node().copied(),
            Some(swatch),
            "premise: two Tabs reached the swatch"
        );
        assert_eq!(
            runner.layout_window.transient_windows.forced_open_nodes().len(),
            1,
            "premise: Space opened the picker"
        );

        tap_key(&mut runner, VirtualKeyCode::Escape, &[]);
        assert!(
            runner
                .layout_window
                .transient_windows
                .forced_open_nodes()
                .is_empty(),
            "Escape closed the picker"
        );
        assert_eq!(
            runner.layout_window.focus_manager.get_focused_node().copied(),
            Some(swatch),
            "focus stays on the swatch"
        );
        assert!(
            runner.layout_window.focus_manager.focus_is_visible,
            "as KEYBOARD focus, ringed"
        );

        tap_key(&mut runner, VirtualKeyCode::Tab, &[]);
        assert_eq!(
            runner.layout_window.focus_manager.get_focused_node().copied(),
            Some(node_with_class(&runner, "stop-after")),
            "Tab continues from the swatch to the stop after it"
        );
    }

    /// Engine backlog 11: the runner closed a widget's popup on Escape only.
    /// The real path (the dll's `dismiss_outside_on_press`) also closes an
    /// `outside` popup on a fresh press anywhere but its anchor (the invoker
    /// decides about a press on itself), so a scenario that clicks away from
    /// an open picker saw it stay open.
    #[test]
    fn a_press_outside_a_popup_in_a_scenario_dismisses_it() {
        use azul_layout::widgets::color_input::{color_from_hex, ColorInput};

        // Tab to the swatch, Space opens its picker; then (or not) a press
        // far from the swatch, on bare body.
        let open_the_picker = |then_press_outside: bool| {
            let mut dom = Dom::create_body().with_child(
                ColorInput::create(color_from_hex("#ff5733").expect("a colour")).dom(),
            );
            let (css, _) = azul_css::parser2::new_from_str(
                "* { margin: 0; padding: 0; } body { font-size: 16px; width: 400px; height: \
                 200px; }",
            );
            let styled_dom = StyledDom::create(&mut dom, css);
            let mut steps = vec![
                serde_json::json!({ "op": "wait_frame" }),
                serde_json::json!({ "op": "key_down", "key": "Tab" }),
                serde_json::json!({ "op": "key_up", "key": "Tab" }),
                serde_json::json!({ "op": "key_down", "key": "Space" }),
                serde_json::json!({ "op": "key_up", "key": "Space" }),
                serde_json::json!({ "op": "wait_frame" }),
            ];
            if then_press_outside {
                steps.push(serde_json::json!({ "op": "click", "x": 390.0, "y": 190.0 }));
                steps.push(serde_json::json!({ "op": "wait_frame" }));
            }
            let test: super::E2eTest = serde_json::from_value(serde_json::json!({
                "name": "a_press_outside_closes_the_picker",
                "setup": { "window_width": 400, "window_height": 200, "dpi": 96 },
                "steps": steps
            }))
            .expect("scenario json");
            let (result, runner) = run_e2e_test_keeping_runner(&test, Some(styled_dom));
            assert_eq!(result.status, "pass", "{:#?}", result.steps);
            runner
                .layout_window
                .transient_windows
                .forced_open_nodes()
                .len()
        };

        assert_eq!(open_the_picker(false), 1, "premise: Space opened the picker");
        assert_eq!(
            open_the_picker(true),
            0,
            "the press outside the picker closed it"
        );
    }

    /// Engine backlog 10: the e2e protocol has no paste op, so no scenario can
    /// drive a paste (the runner has no OS clipboard, and a Ctrl+V reads the
    /// real one in the dll). `{"op": "paste", "text", "html"}` must run what a
    /// user's paste runs: the `Paste` callbacks (their `prevent_default`
    /// vetoes it), then `LayoutWindow::paste_clipboard_content` - so a rich
    /// editor keeps the HTML's bold.
    #[test]
    fn a_scenarios_paste_op_pastes_bold_html_into_the_focused_editor() {
        use azul_core::dom::IdOrClass;

        let mut host = Dom::create_div()
            .with_ids_and_classes(vec![IdOrClass::Class("editor".into())].into())
            .with_child(
                Dom::create_p()
                    .with_child(Dom::create_text_do_not_use_without_block_level_wrapper("foo")),
            );
        host.set_contenteditable(true);
        let mut dom = Dom::create_body().with_child(host);
        let (css, _) = azul_css::parser2::new_from_str(
            "* { margin: 0; padding: 0; } body { font-size: 16px; width: 400px; height: 200px; }",
        );
        let styled_dom = StyledDom::create(&mut dom, css);

        let test: super::E2eTest = serde_json::from_value(serde_json::json!({
            "name": "paste_bold_html",
            "setup": { "window_width": 400, "window_height": 200, "dpi": 96 },
            "steps": [
                { "op": "wait_frame" },
                { "op": "focus_node", "selector": ".editor" },
                { "op": "wait_frame" },
                { "op": "paste", "text": "bold", "html": "<b>bold</b>" },
                { "op": "wait_frame" }
            ]
        }))
        .expect("scenario json");
        let (result, runner) = run_e2e_test_keeping_runner(&test, Some(styled_dom));
        assert_eq!(result.status, "pass", "{:#?}", result.steps);

        let edit = runner
            .layout_window
            .unsynced_text_edits()
            .into_iter()
            .find(|e| e.text.as_str().contains("bold"))
            .expect("the paste reached the editor's text");
        #[allow(clippy::cast_possible_truncation)]
        let at = edit.text.as_str().find("bold").expect("pasted") as u32;
        assert!(
            edit.runs
                .as_ref()
                .iter()
                .any(|r| r.formats.bold && r.start <= at && r.end >= at + 4),
            "the pasted word is bold: {:?} in {:?}",
            edit.runs,
            edit.text
        );
    }

    /// The paste op is a user's paste, veto included: the focused node's
    /// `Paste` callbacks run FIRST, and one that calls `prevent_default`
    /// keeps the engine's paste out of the editor (the app pastes itself, or
    /// refuses) - exactly what the dll's deferred clipboard block does for a
    /// Ctrl+V. Without the veto the same scenario lands the text, so the
    /// assertion cannot pass on a paste that never ran at all.
    #[test]
    fn a_paste_callback_that_prevents_default_keeps_the_scenarios_paste_out_of_the_editor() {
        use azul_core::{
            dom::IdOrClass,
            events::{EventFilter, FocusEventFilter},
        };

        let pasted_lands = |vetoed: bool| -> bool {
            let mut host = Dom::create_div()
                .with_ids_and_classes(vec![IdOrClass::Class("editor".into())].into())
                .with_child(Dom::create_p().with_child(
                    Dom::create_text_do_not_use_without_block_level_wrapper("foo"),
                ));
            host.set_contenteditable(true);
            if vetoed {
                host = host.with_callback(
                    EventFilter::Focus(FocusEventFilter::Paste),
                    RefAny::new(()),
                    veto_key_down as usize,
                );
            }
            let mut dom = Dom::create_body().with_child(host);
            let (css, _) = azul_css::parser2::new_from_str(
                "* { margin: 0; padding: 0; } body { font-size: 16px; width: 400px; height: \
                 200px; }",
            );
            let styled_dom = StyledDom::create(&mut dom, css);

            let test: super::E2eTest = serde_json::from_value(serde_json::json!({
                "name": "paste_vetoed_by_a_callback",
                "setup": { "window_width": 400, "window_height": 200, "dpi": 96 },
                "steps": [
                    { "op": "wait_frame" },
                    { "op": "focus_node", "selector": ".editor" },
                    { "op": "wait_frame" },
                    { "op": "paste", "text": "pasted" },
                    { "op": "wait_frame" }
                ]
            }))
            .expect("scenario json");
            let (result, runner) = run_e2e_test_keeping_runner(&test, Some(styled_dom));
            assert_eq!(result.status, "pass", "{:#?}", result.steps);
            runner
                .layout_window
                .unsynced_text_edits()
                .iter()
                .any(|e| e.text.as_str().contains("pasted"))
        };

        assert!(
            pasted_lands(false),
            "premise: without a veto the paste op lands its text"
        );
        assert!(
            !pasted_lands(true),
            "a Paste callback's prevent_default vetoes the engine's paste"
        );
    }

    /// What a field tells its app of the scenario's paste, and of the undo behind it, is the text that stands in it.
    #[test]
    fn a_text_area_tells_its_app_a_scenarios_paste_and_its_undo() {
        use crate::widgets::{
            text_area::{TextArea, TextAreaOnTextInputCallbackType, TextAreaState},
            text_input::{OnTextInputReturn, TextInputValid},
        };

        extern "C" fn hears(mut data: RefAny, _info: CallbackInfo, state: TextAreaState) -> OnTextInputReturn {
            if let Some(mut heard) = data.downcast_mut::<Vec<String>>() {
                heard.push(state.get_text());
            }
            OnTextInputReturn { update: Update::DoNothing, valid: TextInputValid::Yes }
        }

        let mut heard = RefAny::new(Vec::<String>::new());
        let mut dom = Dom::create_body()
            .with_child(TextArea::create().with_on_text_input(heard.clone(), hears as TextAreaOnTextInputCallbackType).dom());
        let (css, _) = azul_css::parser2::new_from_str("body { width: 400px; height: 200px; }");
        let styled_dom = StyledDom::create(&mut dom, css);
        let mac = azul_core::window::mac_shortcut_conventions();
        let primary = serde_json::json!({ "ctrl": !mac, "meta": mac });
        let test: super::E2eTest = serde_json::from_value(serde_json::json!({
            "name": "a_paste_is_told",
            "setup": { "window_width": 400, "window_height": 200, "dpi": 96 },
            "steps": [
                { "op": "wait_frame" },
                { "op": "click", "selector": ".__azul-native-text-area-container" },
                { "op": "wait_frame" },
                { "op": "paste", "text": "pasted" },
                { "op": "wait_frame" },
                { "op": "key_down", "key": "z", "modifiers": primary.clone() },
                { "op": "key_up", "key": "z", "modifiers": primary },
                { "op": "wait_frame" }
            ]
        }))
        .expect("scenario json");
        let (result, _runner) = run_e2e_test_keeping_runner(&test, Some(styled_dom));
        assert_eq!(result.status, "pass", "{:#?}", result.steps);
        let heard = heard.downcast_ref::<Vec<String>>().map(|heard| heard.clone());
        assert_eq!(heard, Some(vec!["pasted".to_string(), String::new()]));
    }

    /// User decision D2 (2026-10-05): the debug server's `focus_node` focuses
    /// like the engine's `FocusTarget::Id` (FIX9-INPUT 3.2) - a node that
    /// cannot hold focus (the row an app named around a widget's field) hands
    /// it to its first focusable descendant, and the op answers with the node
    /// that took it. It refused the row ("cannot hold focus") while
    /// `set_focus` on the same id focused the field. Only a subtree with
    /// nothing focusable in it is still an error.
    #[test]
    fn focus_node_on_an_unfocusable_row_focuses_its_first_focusable_descendant() {
        use azul_core::dom::IdOrClass;

        let focus_scenario = |selector: &str| {
            let mut field = Dom::create_div()
                .with_ids_and_classes(vec![IdOrClass::Class("field".into())].into())
                .with_child(Dom::create_text_do_not_use_without_block_level_wrapper("x"));
            field.set_contenteditable(true);
            let row = Dom::create_div()
                .with_ids_and_classes(vec![IdOrClass::Class("row".into())].into())
                .with_child(
                    Dom::create_div()
                        .with_ids_and_classes(vec![IdOrClass::Class("label".into())].into())
                        .with_child(Dom::create_text_do_not_use_without_block_level_wrapper(
                            "Search",
                        )),
                )
                .with_child(field);
            let mut dom = Dom::create_body().with_child(row);
            let (css, _) = azul_css::parser2::new_from_str(
                "* { margin: 0; padding: 0; } body { font-size: 16px; width: 400px; height: \
                 200px; }",
            );
            let styled_dom = StyledDom::create(&mut dom, css);
            let test: super::E2eTest = serde_json::from_value(serde_json::json!({
                "name": "focus_node_delegates",
                "setup": { "window_width": 400, "window_height": 200, "dpi": 96 },
                "steps": [
                    { "op": "wait_frame" },
                    { "op": "focus_node", "selector": selector },
                    { "op": "wait_frame" }
                ]
            }))
            .expect("scenario json");
            run_e2e_test_keeping_runner(&test, Some(styled_dom))
        };

        let (result, runner) = focus_scenario(".row");
        assert_eq!(result.status, "pass", "{:#?}", result.steps);
        let focused = runner
            .layout_window
            .focus_manager
            .get_focused_node()
            .copied()
            .and_then(|f| f.node.into_crate_internal())
            .expect("focus_node on the row focused a node");
        let node_data = runner.layout_window.layout_results[&DomId::ROOT_ID]
            .styled_dom
            .node_data
            .as_container();
        assert!(
            node_data[focused].has_class("field"),
            "the focus went to the row's first focusable descendant, the field"
        );
        let answer = serde_json::to_string(&result.steps[1].response).expect("json");
        assert!(
            answer.contains(&format!("\"node_id\":{}", focused.index())),
            "focus_node answers with the node that took the focus: {answer}"
        );

        // A subtree with nothing focusable in it still refuses by name.
        let (result, _) = focus_scenario(".label");
        assert_eq!(result.status, "fail", "{:#?}", result.steps);
    }

    /// A 200x100 box with a CLASSIC vertical scrollbar (reserved, always
    /// shown) over 20 rows of 30px. Classic on purpose: whether an overlay
    /// bar or a `scrollbar-width: none` bar exists at all is the
    /// scrollbar-presence question, not the press router's.
    fn classic_scroll_box() -> StyledDom {
        let mut rows = Dom::create_div().with_css(
            "width: 200px; height: 100px; overflow-y: scroll; \
             -azul-scrollbar-visibility: always; scrollbar-width: auto;",
        );
        for _ in 0..20 {
            rows = rows.with_child(Dom::create_div().with_css("height: 30px;"));
        }
        let dom = Dom::create_body()
            .with_css("width: 300px; height: 300px;")
            .with_child(rows);
        StyledDom::create_from_dom(dom)
    }

    /// The classic box's scroll node, its vertical bar and its scroll range,
    /// read off what the scroll manager built for it.
    fn classic_bar(
        runner: &Runner,
    ) -> (
        DomId,
        NodeId,
        azul_layout::managers::scroll_state::ScrollbarState,
        f32,
    ) {
        use azul_core::dom::ScrollbarOrientation;

        let sm = &runner.layout_window.scroll_manager;
        // THE BOX (the body's first child), not merely the first scroll node
        // with a bar: the body's 8px default margins overflow the 300px
        // window by 16px, so the root viewport scrolls and carries a bar too.
        let (dom, node) = (DomId::ROOT_ID, NodeId::new(1));
        assert!(
            sm.get_scrollbar_state(dom, node, ScrollbarOrientation::Vertical)
                .is_some(),
            "the overflowing box must carry a vertical scrollbar"
        );
        let bar = *sm
            .get_scrollbar_state(dom, node, ScrollbarOrientation::Vertical)
            .expect("found above");
        let max_scroll_y = sm
            .get_scroll_node_info(dom, node)
            .expect("a box with a bar has scroll state")
            .max_scroll_y;
        (dom, node, bar, max_scroll_y)
    }

    /// A SCRIPTED press on a scrollbar thumb must reach the same arbitration
    /// as a physical one: scrollbar first, then content.
    ///
    /// The `mouse_down` op ends in `modify_window_state`, and this runner's
    /// `ModifyWindowState` arm went straight to the event pass - there was no
    /// scrollbar routing here at all, so the press became a `MouseDown` on
    /// the box and the following `mouse_move` scrolled nothing. On a device
    /// the same press grabs the thumb (the shell asks the scrollbars first).
    /// That split is why no scenario could reproduce a press a scrollbar
    /// stole from a text field.
    #[test]
    fn a_scripted_drag_on_a_scrollbar_thumb_scrolls_the_box_like_a_physical_drag() {
        use azul_layout::managers::scroll_state::ScrollbarComponent;

        const DRAG_PX: f32 = 20.0;

        // Where the thumb is: lay the box out once and read the bar.
        let settle: super::E2eTest = serde_json::from_value(serde_json::json!({
            "name": "classic_scrollbar_settle",
            "setup": { "window_width": 300, "window_height": 300, "dpi": 96 },
            "steps": [ { "op": "wait_frame" } ]
        }))
        .expect("scenario json");
        let (_settled, laid_out) = run_e2e_test_keeping_runner(&settle, Some(classic_scroll_box()));
        let (dom, node, bar, max_scroll_y) = classic_bar(&laid_out);
        let x = bar.track_rect.origin.x + bar.track_rect.size.width / 2.0;
        let y = bar.track_rect.origin.y + bar.button_size + bar.thumb_offset + bar.thumb_length / 2.0;
        assert!(
            matches!(
                laid_out
                    .layout_window
                    .scroll_manager
                    .hit_test_scrollbars(LogicalPosition::new(x, y))
                    .map(|h| h.component),
                Some(ScrollbarComponent::Thumb)
            ),
            "premise: ({x}, {y}) is on the thumb of the classic bar {bar:?}"
        );
        assert!(max_scroll_y > 0.0, "premise: the box overflows");

        // The same layout again, driven by the ops a script uses.
        let drag: super::E2eTest = serde_json::from_value(serde_json::json!({
            "name": "classic_scrollbar_scripted_drag",
            "setup": { "window_width": 300, "window_height": 300, "dpi": 96 },
            "steps": [
                { "op": "mouse_move", "x": x, "y": y },
                { "op": "mouse_down", "x": x, "y": y, "button": "left" },
                { "op": "mouse_move", "x": x, "y": y + DRAG_PX },
                { "op": "mouse_up", "x": x, "y": y + DRAG_PX, "button": "left" }
            ]
        }))
        .expect("scenario json");
        let (result, runner) = run_e2e_test_keeping_runner(&drag, Some(classic_scroll_box()));
        assert_eq!(
            result.status, "pass",
            "the scripted drag itself must run: {:?}",
            result.steps
        );

        // What a physical thumb drag scrolls: the pointer's travel over the
        // thumb's free travel, times the scroll range.
        let track = bar.track_rect.size.height;
        let expected = (DRAG_PX / (track - bar.thumb_size_ratio * track)) * max_scroll_y;
        let offset = runner
            .layout_window
            .scroll_manager
            .get_current_offset(dom, node)
            .unwrap_or_default();
        assert!(
            (offset.y - expected).abs() < 0.5,
            "dragging the thumb {DRAG_PX}px by script must scroll the box by {expected:.1}px, as \
             the same drag does on a device; the offset is {:.1} (the press went to the content, \
             not to the scrollbar)",
            offset.y,
        );
        assert!(
            runner.layout_window.scrollbar_drag().is_none(),
            "the scripted release must let go of the thumb"
        );
    }

    /// `SetNodeTabIndex` - the roving tab stop of a composite widget - is
    /// applied to the node data the Tab order is collected from, so the very
    /// next Tab press sees it. body = 0 > a = 1 (stop), b = 2 (not a stop),
    /// c = 3 (stop); then the stop moves from a to b.
    #[test]
    fn a_tab_index_written_by_a_callback_moves_the_tab_stop() {
        use std::collections::BTreeSet;

        use azul_core::{callbacks::FocusTarget, dom::TabIndex};
        use azul_layout::managers::focus_cursor::{resolve_focus_target, FocusResolution};

        reset_test_clock();
        freeze_test_clock();
        let item = |t: TabIndex| Dom::create_div().with_tab_index(t);
        let mut dom = Dom::create_body()
            .with_child(item(TabIndex::Auto))
            .with_child(item(TabIndex::NoKeyboardFocus))
            .with_child(item(TabIndex::Auto));
        let (css, _) = azul_css::parser2::new_from_str(CSS);
        let styled_dom = StyledDom::create(&mut dom, css);
        let mut runner = Runner::new(800.0, 600.0, 96, false);
        runner.layout(styled_dom, true);

        let node = |i: usize| DomNodeId {
            dom: DomId::ROOT_ID,
            node: NodeHierarchyItemId::from_crate_internal(Some(NodeId::new(i))),
        };
        let tab_from = |runner: &Runner, from: Option<usize>| {
            resolve_focus_target(
                &FocusTarget::Next,
                &runner.layout_window.layout_results,
                from.map(node),
                &BTreeSet::new(),
            )
        };

        assert_eq!(
            tab_from(&runner, None),
            Ok(FocusResolution::Resolved(node(1))),
            "precondition: a is the first tab stop",
        );
        assert_eq!(
            tab_from(&runner, Some(1)),
            Ok(FocusResolution::Resolved(node(3))),
            "precondition: b starts outside the Tab order",
        );

        let _ = runner.apply_user_change(&CallbackChange::SetNodeTabIndex {
            dom_id: DomId::ROOT_ID,
            node_id: NodeId::new(1),
            tab_index: TabIndex::NoKeyboardFocus,
        });
        let _ = runner.apply_user_change(&CallbackChange::SetNodeTabIndex {
            dom_id: DomId::ROOT_ID,
            node_id: NodeId::new(2),
            tab_index: TabIndex::Auto,
        });

        assert_eq!(
            tab_from(&runner, None),
            Ok(FocusResolution::Resolved(node(2))),
            "the stop moved to b, so Tab from nowhere lands on b",
        );
        assert_eq!(
            tab_from(&runner, Some(2)),
            Ok(FocusResolution::Resolved(node(3))),
            "from b, Tab leaves for c",
        );
        assert_eq!(
            tab_from(&runner, Some(3)),
            Ok(FocusResolution::Resolved(node(2))),
            "from c, Tab wraps to b - a is no longer a stop",
        );

        // A node id past the end of the DOM is ignored rather than panicking.
        let _ = runner.apply_user_change(&CallbackChange::SetNodeTabIndex {
            dom_id: DomId::ROOT_ID,
            node_id: NodeId::new(10_000),
            tab_index: TabIndex::Auto,
        });
    }

    /// Arrow keys walk a scroll box the css-nav-1 way in the HEADLESS runner,
    /// driven through `key_down`, with the live scroll state.
    ///
    /// `body(0) > [scroller(1) > [a0(2), a1(3), a2(4), a3(5)], outside(6)]`:
    /// the scroller is 80px tall (`overflow-y: auto`) and holds four 40px
    /// items, so two are visible at a time; `outside` sits right under it.
    ///
    /// Down from the top: move to the next VISIBLE item; when the next one is
    /// scrolled out of view, SCROLL the box instead; once the box is at its
    /// bottom, leave it for `outside`. Ten presses are more than the eight the
    /// walk needs, and the two spare ones must change nothing.
    #[test]
    fn arrow_down_walks_a_scroll_box_scrolling_it_and_then_leaves_it() {
        use azul_core::dom::TabIndex;

        let item = |h: u32| {
            Dom::create_div()
                .with_tab_index(TabIndex::OverrideInParent(0))
                .with_css(
                    format!("display: block; width: 100px; height: {h}px; margin: 0; padding: 0;")
                        .as_str(),
                )
        };
        let dom = Dom::create_body()
            .with_css("margin: 0; padding: 0;")
            .with_child(
                Dom::create_div()
                    .with_css(
                        "display: block; width: 200px; height: 80px; margin: 0; padding: 0; \
                         overflow-y: auto;",
                    )
                    .with_child(item(40))
                    .with_child(item(40))
                    .with_child(item(40))
                    .with_child(item(40)),
            )
            .with_child(item(20));
        let styled_dom = StyledDom::create_from_dom(dom);

        let mut steps = vec![
            serde_json::json!({ "op": "wait_frame" }),
            serde_json::json!({ "op": "key_down", "key": "Tab" }),
            serde_json::json!({ "op": "key_up", "key": "Tab" }),
            serde_json::json!({ "op": "wait_frame" }),
        ];
        for _ in 0..10 {
            steps.push(serde_json::json!({ "op": "key_down", "key": "Down" }));
            steps.push(serde_json::json!({ "op": "key_up", "key": "Down" }));
            steps.push(serde_json::json!({ "op": "wait_frame" }));
        }
        let test: super::E2eTest = serde_json::from_value(serde_json::json!({
            "name": "arrow_down_walks_a_scroll_box",
            "setup": { "window_width": 400, "window_height": 300, "dpi": 96 },
            "steps": steps,
        }))
        .expect("scenario json");

        let (result, runner) = run_e2e_test_keeping_runner(&test, Some(styled_dom));
        assert_eq!(result.status, "pass", "{:#?}", result.steps);

        let outside = DomNodeId {
            dom: DomId::ROOT_ID,
            node: NodeHierarchyItemId::from_crate_internal(Some(NodeId::new(6))),
        };
        assert_eq!(
            runner.layout_window.focus_manager.focused_node,
            Some(outside),
            "Down must walk the list, scrolling it, and leave it for the box underneath once the \
             list is at its bottom",
        );
        let offset = runner
            .layout_window
            .scroll_manager
            .get_current_offset(DomId::ROOT_ID, NodeId::new(1))
            .unwrap_or_default();
        assert!(
            offset.y >= 60.0,
            "the arrow keys must have scrolled the box to (near) its 80px maximum, got {:.1}",
            offset.y,
        );
    }

    // ── The undo keys in a scenario (EVENTS7) ────────────────────────────────

    /// The key the platform's shortcuts are held with: Cmd under the Mac's
    /// conventions, Ctrl elsewhere (`KeyModifiers::primary_down`).
    fn primary_key() -> VirtualKeyCode {
        if azul_core::window::mac_shortcut_conventions() {
            VirtualKeyCode::LWin
        } else {
            VirtualKeyCode::LControl
        }
    }

    /// An editor that owns its undo history: it vetoes the undo keys' default
    /// action (and lets every other key through).
    extern "C" fn veto_the_undo_keys(_data: RefAny, mut info: CallbackInfo) -> Update {
        let keyboard = info.get_current_keyboard_state();
        let key = keyboard.current_virtual_keycode.into_option();
        if keyboard.primary_down() && matches!(key, Some(VirtualKeyCode::Z | VirtualKeyCode::Y)) {
            info.prevent_default();
        }
        Update::DoNothing
    }

    /// WRITER6 / HEADLESS6: the runner had no arm for the undo keys' default
    /// actions (`DefaultAction::UndoTextEdit` / `RedoTextEdit`) - and had never
    /// applied `SystemChange::UndoTextEdit` either, its body lived in the dll -
    /// so a JSON scenario's Ctrl/Cmd+Z undid nothing. The one body is
    /// `LayoutWindow::undo_text_edit` now, which both hosts call.
    #[test]
    fn a_scenarios_undo_key_undoes_the_typing_and_the_redo_key_redoes_it() {
        let mut runner = editor_runner("abc", false, None);
        press_key_with_text(&mut runner, VirtualKeyCode::X, "x");
        let typed = text_of(&runner);
        assert_ne!(typed, "abc", "premise: the keystroke types into the editor");

        tap_key(&mut runner, VirtualKeyCode::Z, &[primary_key()]);
        assert_eq!(text_of(&runner), "abc", "primary + Z undoes the typing");

        tap_key(
            &mut runner,
            VirtualKeyCode::Z,
            &[primary_key(), VirtualKeyCode::LShift],
        );
        assert_eq!(text_of(&runner), typed, "primary + Shift + Z redoes it");

        tap_key(&mut runner, VirtualKeyCode::Z, &[primary_key()]);
        tap_key(&mut runner, VirtualKeyCode::Y, &[primary_key()]);
        assert_eq!(text_of(&runner), typed, "primary + Y redoes too");
    }

    /// The other half of the browser keydown model in a scenario: an editor
    /// that vetoes the undo key keeps the engine's text undo from running.
    #[test]
    fn a_scenarios_undo_key_vetoed_by_the_editor_undoes_nothing() {
        let mut runner = editor_runner("abc", false, Some(veto_the_undo_keys));
        press_key_with_text(&mut runner, VirtualKeyCode::X, "x");
        let typed = text_of(&runner);
        assert_ne!(typed, "abc", "premise: the keystroke types into the editor");

        tap_key(&mut runner, VirtualKeyCode::Z, &[primary_key()]);
        assert_eq!(text_of(&runner), typed, "the editor's veto stands");
    }

    /// The same through a JSON scenario's ops - click into an editable, type,
    /// then `key_down z` with the primary modifier - the way a corpus
    /// scenario drives it.
    #[test]
    fn a_json_scenarios_undo_key_undoes_the_typing() {
        use azul_core::dom::IdOrClass;

        let mut dom = Dom::create_body().with_child(
            Dom::create_div()
                .with_ids_and_classes(vec![IdOrClass::Class("ed".into())].into())
                .with_contenteditable(true)
                .with_child(Dom::create_text_do_not_use_without_block_level_wrapper(
                    "abc",
                )),
        );
        let (css, _) = azul_css::parser2::new_from_str(
            "* { margin: 0; padding: 0; } body { font-size: 16px; width: 400px; } \
             .ed { height: 40px; }",
        );
        let styled_dom = StyledDom::create(&mut dom, css);

        let mac = azul_core::window::mac_shortcut_conventions();
        let primary = serde_json::json!({ "ctrl": !mac, "meta": mac });
        let test: super::E2eTest = serde_json::from_value(serde_json::json!({
            "name": "undo_key",
            "setup": { "window_width": 400, "window_height": 200, "dpi": 96 },
            "steps": [
                { "op": "wait_frame" },
                { "op": "click", "selector": ".ed" },
                { "op": "wait_frame" },
                { "op": "key_down", "key": "x", "text": "x" }, { "op": "key_up", "key": "x" },
                { "op": "wait_frame" },
                { "op": "key_down", "key": "z", "modifiers": primary.clone() },
                { "op": "key_up", "key": "z", "modifiers": primary.clone() },
                { "op": "wait_frame" }
            ]
        }))
        .expect("scenario json");

        let (_result, runner) = run_e2e_test_keeping_runner(&test, Some(styled_dom));
        let focused = runner
            .layout_window
            .focus_manager
            .get_focused_node()
            .copied()
            .expect("the click focuses the editable");
        let node_id = focused.node.into_crate_internal().expect("focused node id");
        assert_eq!(
            text_input_value(&runner, focused.dom, node_id),
            "abc",
            "the scenario's primary + Z undoes the typed x"
        );
    }

    // ── Ctrl+B with no selection reaches the app (EVENTS7) ──────────────────

    /// What a toolbar's listener read on each `TypingStyleChanged`: whether
    /// the caret's pending format is bold.
    type SeenBold = Arc<Mutex<Vec<Option<bool>>>>;

    extern "C" fn record_typing_bold(mut data: RefAny, info: CallbackInfo) -> Update {
        let bold = info
            .get_typing_formats(editor_node())
            .into_option()
            .map(|formats| formats.bold);
        if let Some(seen) = data.downcast_ref::<SeenBold>() {
            seen.lock().unwrap().push(bold);
        }
        Update::DoNothing
    }

    /// Ctrl+B with no selection was not reported to the app: the engine's Ctrl/Cmd+B at a collapsed caret
    /// toggles the typing style (the next typed text is bold) as the key's
    /// default action - AFTER the KeyDown callbacks ran - and told the app
    /// nothing, so a toolbar's B showed the old state until its next render.
    /// TEXTENG put the formats into the text-edit report; the toggle itself
    /// is now `FocusEventFilter::TypingStyleChanged` at the editing host.
    #[test]
    fn ctrl_b_at_a_caret_tells_the_editor_its_typing_style_changed() {
        let seen: SeenBold = Arc::default();
        let mut runner = editor_runner_with(
            "abc",
            false,
            vec![(
                EventFilter::Focus(azul_core::events::FocusEventFilter::TypingStyleChanged),
                RefAny::new(seen.clone()),
                record_typing_bold as CallbackType,
            )],
        );

        tap_key(&mut runner, VirtualKeyCode::B, &[primary_key()]);
        assert_eq!(
            seen.lock().unwrap().clone(),
            vec![Some(true)],
            "one TypingStyleChanged, after the toggle: the caret now types bold"
        );

        tap_key(&mut runner, VirtualKeyCode::B, &[primary_key()]);
        assert_eq!(
            seen.lock().unwrap().last().copied(),
            Some(Some(false)),
            "toggled back: plain again"
        );
    }
}

// ==== E2E tooling follow-ups (E1): tests ====
// The platform gate, the notification op, `ScrollFocusedContainer` and the
// transient `Dismissed` event. A child of this module, so a test can keep the
// finished `Runner` (`run_e2e_test_keeping_runner`).
#[cfg(test)]
#[path = "tooling_tests.rs"]
mod tooling_tests;

// ==== The `text` target of an op ====
// An equal text first, a text that contains it second, `text_exact` for equal only. A child of this module: the tests run the real
// dispatcher on a headless window.
#[cfg(test)]
#[path = "text_target_tests.rs"]
mod text_target_tests;

// ==== A node named by its accessible name ====
// `accessible_name` and `index` on an op, and on `assert_exists` / `assert_not_exists`. A child of this module, like the text target's.
#[cfg(test)]
#[path = "accessible_name_target_tests.rs"]
mod accessible_name_target_tests;

// ==== A named screenshot ====
// `take_screenshot` with a `name`: the answer carries it, an unsafe one is refused. A child of this module, like the targets' tests.
#[cfg(test)]
#[path = "screenshot_name_tests.rs"]
mod screenshot_name_tests;

// ==== The caret of a text field ====
// `assert_caret`: what it holds and what it refuses.
#[cfg(test)]
#[path = "assert_caret_tests.rs"]
mod assert_caret_tests;
// ==== The caret of a typed text ====
// `assert_caret`, and the keys that move the caret from where typing leaves it.
#[cfg(test)]
#[path = "animation_batch_tests.rs"]
mod animation_batch_tests;
#[cfg(test)]
#[path = "caret_ops_tests.rs"]
mod caret_ops_tests;

// ==== The on-screen keyboard over the debug server ====
// `set_keyboard_inset` and `assert_above_keyboard`: the focused field is scrolled above a keyboard the scenario puts up. A child of
// this module: the tests read the scroll offset the finished `Runner` holds.
#[cfg(test)]
#[path = "keyboard_inset_ops_tests.rs"]
mod keyboard_inset_ops_tests;

// ==== A smooth scroll moves with the waits of a scenario ====
// A smooth scroll is an easing of the scroll manager, moved by the frame of the window: a scenario that waits sees it move. A child
// of this module: the tests read the scroll offset and the easing the finished `Runner` holds.
#[cfg(test)]
#[path = "scroll_easing_ops_tests.rs"]
mod scroll_easing_ops_tests;

// ==== The debug timer waits for the window's first layout ====
// A scenario `AZ_E2E` queued before the window existed is served at the first tick after the
// window's first layout, not before it. A child of this module: it builds the headless `Runner`.
#[cfg(test)]
#[path = "first_layout_tests.rs"]
mod first_layout_tests;

// ==== WEBVIEW17: a `<webview>` sign-in flow, headless ====
// `list_webviews` / `simulate_webview_*` and the app's navigation callback
// catching the loopback redirect. A child of this module for
// `run_e2e_test_keeping_runner`.
#[cfg(test)]
#[path = "webview_tests.rs"]
mod webview_tests;

// The close protocol (INFRA6, user ruling 2026-10-02): a close the APP asks
// for (`close_window`, the e2e `close` op, the CSD titlebar's close button)
// is a REQUEST - `WindowEventFilter::CloseRequested` runs first, and
// `prevent_window_close()` vetoes it - exactly as the headless backend runs
// it (`PlatformWindow::confirm_app_close`).
#[cfg(test)]
mod close_protocol_tests {
    use azul_core::{
        callbacks::Update,
        dom::Dom,
        events::{EventFilter, WindowEventFilter},
        refany::RefAny,
        styled_dom::StyledDom,
    };
    use azul_layout::callbacks::CallbackInfo;

    use super::run_e2e_test_keeping_runner;

    /// How often the window was asked, and whether its answer is "no".
    #[derive(Debug)]
    struct Asked {
        times: u32,
        veto: bool,
    }

    extern "C" fn on_close_requested(mut data: RefAny, mut info: CallbackInfo) -> Update {
        let veto = match data.downcast_mut::<Asked>() {
            Some(mut asked) => {
                asked.times += 1;
                asked.veto
            }
            None => return Update::DoNothing,
        };
        if veto {
            info.prevent_window_close();
        }
        Update::DoNothing
    }

    /// Run `close` against a window whose CloseRequested callback vetoes or
    /// not: (how often it was asked, whether the close still stands).
    fn close_once(veto: bool) -> (u32, bool) {
        let mut asked = RefAny::new(Asked { times: 0, veto });
        let mut dom = Dom::create_body().with_child(Dom::create_div().with_callback(
            EventFilter::Window(WindowEventFilter::CloseRequested),
            asked.clone(),
            on_close_requested as usize,
        ));
        let (css, _) = azul_css::parser2::new_from_str(
            "* { margin: 0; padding: 0; } body { width: 400px; height: 200px; }",
        );
        let styled_dom = StyledDom::create(&mut dom, css);
        let test: super::E2eTest = serde_json::from_value(serde_json::json!({
            "name": "close_protocol",
            "setup": { "window_width": 400, "window_height": 200, "dpi": 96 },
            "steps": [
                { "op": "wait_frame" },
                { "op": "close" },
                { "op": "wait_frame" }
            ]
        }))
        .expect("scenario json");
        let (result, runner) = run_e2e_test_keeping_runner(&test, Some(styled_dom));
        assert_eq!(result.status, "pass", "{:#?}", result.steps);
        let times = asked.downcast_ref::<Asked>().expect("the probe").times;
        (times, runner.window_state.flags.close_requested)
    }

    #[test]
    fn a_close_the_app_asks_for_runs_close_requested_and_a_veto_keeps_the_window() {
        let (asked, closing) = close_once(true);
        assert_eq!(asked, 1, "CloseRequested ran exactly once before anything closed");
        assert!(!closing, "prevent_window_close() kept the window open");
    }

    #[test]
    fn an_unvetoed_close_asks_once_and_stands() {
        let (asked, closing) = close_once(false);
        assert_eq!(asked, 1, "CloseRequested ran exactly once");
        assert!(closing, "nobody vetoed: the close stands");
    }
}

// ==== RULINGS8: a press focuses the nearest focusable ancestor ====
// ...continuing past a `VirtualView` page's root at its host (user ruling
// 2026-10-03). A child of this module for `run_e2e_test_keeping_runner`.
#[cfg(test)]
#[path = "focus_across_virtual_view_tests.rs"]
mod focus_across_virtual_view_tests;

// ==== a window whose design is in no file asks before it closes ====
// A child of this module for `run_e2e_test_keeping_runner`.
#[cfg(test)]
#[path = "close_question_tests.rs"]
mod close_question_tests;

// ==== the prompt of an empty field goes only while that field is edited ====
// A child of this module for `run_e2e_test_keeping_runner`.
#[cfg(test)]
#[path = "prompts_of_many_fields_tests.rs"]
mod prompts_of_many_fields_tests;

// ==== the invariant X6 of `assert_manager_invariants` and the focus rule it rests on ====
// A text session needs no focus, and an editing session ends with the focus of its host.
// A child of this module for `run_e2e_test_keeping_runner`.
#[cfg(test)]
#[path = "manager_invariants_tests.rs"]
mod manager_invariants_tests;

// ==== a hidden virtual view keeps its scroll offset and its mounted nodes ====
// A child of this module for `run_e2e_test_keeping_runner`: it reads the mounts the window queued.
#[cfg(test)]
#[path = "hidden_view_tests.rs"]
mod hidden_view_tests;

// ==== the scripted gamepad backend ====
// A pad connected, pressed, read back and unplugged through the real op
// dispatch. A child of this module so it can read the manager the scenario left.
#[cfg(test)]
#[path = "gamepad_ops_tests.rs"]
mod gamepad_ops_tests;

// ==== pointer events on the nodes of a `VirtualView`'s child document ====
#[cfg(test)]
#[path = "virtual_view_events_tests.rs"]
mod virtual_view_events_tests;

// What a test of a file leaves pressed is let go before the next test of the
// file starts: a test that failed between its `mouse_down` and its `mouse_up`
// no longer makes the test after it fail.
#[cfg(test)]
#[path = "input_release_tests.rs"]
mod input_release_tests;

// ==== the window's own enter and leave reach a window listener, an element's do not ====
#[cfg(test)]
#[path = "window_leave_tests.rs"]
mod window_leave_tests;

// ==== a key reaches the hovered node's path, unless a field takes the typing ====
#[cfg(test)]
#[path = "hover_keys_tests.rs"]
mod hover_keys_tests;

// ==== the start and the end of a scroll gesture reach the box under the pointer ====
#[cfg(test)]
#[path = "scroll_gesture_events_tests.rs"]
mod scroll_gesture_events_tests;

// ==== the system's style changing is one window event ====
#[cfg(test)]
#[path = "system_style_event_tests.rs"]
mod system_style_event_tests;

// ==== reduced motion: the glides of the text editor ====
#[cfg(test)]
#[path = "reduced_motion_tween_tests.rs"]
mod reduced_motion_tween_tests;

// ==== what a plain mouse move over the text labels of a `VirtualView` costs ====
#[cfg(test)]
#[path = "hover_text_cost_tests.rs"]
mod hover_text_cost_tests;

// ==== a window times the frames it presents (`get_frame_timings`) ====
#[cfg(test)]
#[path = "frame_timings_tests.rs"]
mod frame_timings_tests;

// ==== what a frame of a data table with a column of boxes costs at half a million rows ====
#[cfg(test)]
#[path = "data_table_frame_tests.rs"]
mod data_table_frame_tests;

// ==== a press, a move past the threshold and a release are a drag (`DragStart` .. `DragEnd`, `Drop`) ====
#[cfg(test)]
#[path = "drag_events_tests.rs"]
mod drag_events_tests;

// ==== the page of the editor asks, with a project of a stranger open ====
#[cfg(test)]
#[path = "reach_page_tests.rs"]
mod reach_page_tests;

// A11: a resize in the runner hands the layout tree over instead of copying it (A3-window's note on
// `relayout_only`). Needs A3-window's `TREE_COPIES` (bdc770f51, `solver3::cache`) merged first.
#[cfg(test)]
mod audit_a11_tests {
    use azul_core::dom::Dom;

    use super::*;

    /// `assert_memory_growth` (A9's request): against a `snapshot_resources` baseline it passes within
    /// its bound, names a missing snapshot, refuses an unknown parameter and a missing bound.
    /// Mutation: the growth compared with `>=` 0 (any growth fails) -> the first scenario fails on
    /// the bytes a run allocates; the check of `vs` removed -> the second passes.
    #[cfg(feature = "probe")]
    #[test]
    fn a11_memory_growth_is_measured_against_a_snapshot() {
        let run = |steps: serde_json::Value| -> E2eTestResult {
            let test: E2eTest = serde_json::from_value(serde_json::json!({
                "name": "a11_memory_growth",
                "setup": { "window_width": 200, "window_height": 100, "dpi": 96 },
                "steps": steps
            }))
            .expect("scenario json");
            run_e2e_test(&test)
        };
        let ok = run(serde_json::json!([
            { "op": "wait_frame" },
            { "op": "snapshot_resources", "as": "warm" },
            { "op": "wait_frame" },
            { "op": "assert_memory_growth", "vs": "warm", "max_bytes": 1_u64 << 40 }
        ]));
        assert_eq!(ok.status, "pass", "{:#?}", ok.steps);
        for steps in [
            serde_json::json!([{ "op": "assert_memory_growth", "vs": "nowhere", "max_bytes": 1 }]),
            serde_json::json!([{ "op": "snapshot_resources", "as": "a" },
                               { "op": "assert_memory_growth", "vs": "a", "max_byte": 1 }]),
            serde_json::json!([{ "op": "snapshot_resources", "as": "a" },
                               { "op": "assert_memory_growth", "vs": "a" }]),
        ] {
            let bad = run(steps);
            assert_eq!(bad.status, "fail", "{:#?}", bad.steps);
        }
    }

    /// A6-08 in the runner: a window event is planned over the window listeners only. 300 nodes, two
    /// of them listen to the window: the list is those two, and the same nodes a walk over every
    /// node finds. Mutation: `window_listeners` answering every node (the walk) -> 300 != 2.
    #[test]
    fn a11_a_window_event_is_planned_over_the_window_listeners_only() {
        use azul_core::events::{EventFilter, WindowEventFilter};
        let mut body = Dom::create_body();
        for i in 0..300 {
            let mut div = Dom::create_div();
            if i == 17 || i == 211 {
                div = div.with_callback(EventFilter::Window(WindowEventFilter::MouseMove), RefAny::new(()), 0usize);
            }
            body = body.with_child(div);
        }
        let (css, _) = azul_css::parser2::new_from_str("div { height: 1px; }");
        let styled_dom = StyledDom::create(&mut body, css);
        let listeners = window_listeners(&styled_dom);
        let ndc = styled_dom.node_data.as_container();
        let walked = (0..ndc.len())
            .map(NodeId::new)
            .filter(|id| {
                ndc.get(*id).is_some_and(|nd| {
                    nd.get_callbacks().as_ref().iter().any(|cb| matches!(cb.event, EventFilter::Window(_)))
                })
            })
            .collect::<Vec<_>>();
        assert_eq!(listeners.len(), 2, "{listeners:?}");
        assert_eq!(listeners, walked);
    }

    /// Mutation: `relayout_only` keeping the whole old result alive across `self.layout(..)` (the
    /// code before) -> each resize's pass finds the tree shared and copies it: the counter reads 3.
    #[test]
    fn a11_a_resize_in_the_runner_copies_no_layout_tree() {
        let mut dom = Dom::create_body()
            .with_child(Dom::create_div().with_child(Dom::create_div()))
            .with_child(Dom::create_div());
        let (css, _) = azul_css::parser2::new_from_str(
            "* { margin: 0; padding: 0; } div { width: 50%; height: 20px; }",
        );
        let styled_dom = StyledDom::create(&mut dom, css);
        let test: E2eTest = serde_json::from_value(serde_json::json!({
            "name": "a11_resize_copies_no_tree",
            "setup": { "window_width": 400, "window_height": 200, "dpi": 96 },
            "steps": [ { "op": "wait_frame" } ]
        }))
        .expect("scenario json");
        let (_result, mut runner) = run_e2e_test_keeping_runner(&test, Some(styled_dom));

        crate::solver3::cache::TREE_COPIES.with(|copies| copies.set(0));
        // Through `service`, as a scenario's `resize` goes: the resize policy (a size change
        // is `ShouldIncrementalRelayout`, i.e. `relayout_only`) is decided there, from the
        // pending flag `ModifyWindowState` sets. `apply_user_change` + `run_frame` alone
        // repaints at the old size and never reaches `relayout_only` (this test did that
        // first and read a viewport of 400).
        let changes = Arc::new(Mutex::new(Vec::new()));
        for width in [380.0_f32, 360.0, 420.0] {
            let mut state = runner.window_state.clone();
            state.size.dimensions = LogicalSize::new(width, 200.0);
            changes
                .lock()
                .expect("the change queue")
                .push(CallbackChange::ModifyWindowState { state });
            runner.service(&changes, false);
        }
        assert_eq!(
            runner
                .layout_window
                .get_layout_result(&DomId::ROOT_ID)
                .map(|lr| lr.viewport.size.width),
            Some(420.0),
            "the resizes were laid out"
        );
        assert_eq!(
            crate::solver3::cache::TREE_COPIES.with(core::cell::Cell::get),
            0,
            "a resize copied the layout tree: something holds the old result across the pass"
        );
    }
}

#[cfg(test)]
mod scenario_state_tests {
    use super::*;

    /// A scenario run without an app still has an app state: `set_app_state`
    /// replaces it, `get_app_state` and `assert_app_state` read it back, and the
    /// change rebuilds the mounted DOM from scratch, as an app's state change
    /// does. It used to fail with "the app's RefAny has no deserialize fn".
    #[test]
    fn set_app_state_replaces_the_state_and_rebuilds_the_dom() {
        let test: E2eTest = serde_json::from_value(serde_json::json!({
            "name": "scenario_state",
            "config": { "continue_on_failure": true },
            "setup": { "window_width": 200, "window_height": 100, "dpi": 96 },
            "steps": [
                { "op": "mount", "html": ["<p id=\"a\">x</p>"] },
                { "op": "wait_frame" },
                { "op": "reset_frame_counters" },
                { "op": "set_app_state", "state": { "n": 7, "name": "z" } },
                { "op": "wait_frame" },
                { "op": "assert_work_bounded", "exact_dom_regens": 1 },
                { "op": "assert_exists", "selector": "#a" },
                { "op": "assert_app_state", "path": "n", "expected": 7 },
                { "op": "get_app_state" },
                { "op": "assert_response", "contains": "\"name\":\"z\"" }
            ]
        }))
        .expect("scenario json");
        let result = run_e2e_test(&test);
        let failed: Vec<_> = result
            .steps
            .iter()
            .filter(|s| s.status != "pass")
            .map(|s| (s.step_index, s.error.clone()))
            .collect();
        assert!(failed.is_empty(), "{failed:#?}");
    }
}

// `setup.app_state`: restored before step 0 through the hooks of the app's root RefAny; a state that cannot be
// restored fails the setup with the reason, before any step or picture.
#[cfg(test)]
#[path = "app_state_setup_tests.rs"]
mod app_state_setup_tests;

// Text-selection press anchors and drag autoscroll through the real runner.
#[cfg(test)]
#[path = "selection_drag_tests.rs"]
mod selection_drag_tests;
