//! Debug / E2E server, ported into `azul-layout` from the DLL's
//! `desktop::shell2::common::debug_server`.
//!
//! The whole module is gated behind the `e2e-server` feature (declared NOT in
//! `default`), so the lean published crate is byte-for-byte unaffected. The
//! ~12k-line op-dispatch implementation lives verbatim in [`full`]:
//! `process_debug_event` (the op dispatcher), the `DebugEvent` enum, the `E2e*`
//! JSON schema types and the scenario runner (`resume_e2e_continuation`).
//!
//! ONE call site in [`full`] is injected through [`hooks`] so the core dispatch
//! stays host-agnostic: the native window screenshot. The DLL installs the real
//! implementation via [`hooks::set_host_hooks`]; headless callers (the
//! `e2e_json` test, [`run_e2e_test`]) get the `None` default, which ERRORS
//! rather than pretending a screenshot was taken.
//!
//! The `DebugRequest` plumbing (spmc channel + `handle_event_request` + the
//! server statics) is gated behind the `e2e-server-http` sub-feature; it is not
//! needed by the library API path. The pieces that CANNOT live here at all —
//! the TCP listener that serves the debugger UI out of the DLL build script's
//! `OUT_DIR`, and `register_debug_timer(&mut dyn PlatformWindow)` — live in the
//! DLL's `debug_server::platform` and call back into this module.

mod full;
pub use full::*;

// The step `in_window`: steps of a scene that run in another window of the app.
#[cfg(feature = "std")]
mod in_window;
#[cfg(all(test, feature = "std"))]
mod in_window_tests;

// What a window's interface says to a mouse while scenes run: which words can be selected, what can be pressed and
// what the pointer shows over it (`AZ_E2E_INTERFACE`).
#[cfg(feature = "std")]
mod interface;
#[cfg(all(test, feature = "std"))]
mod interface_tests;

// NaN and infinity as JSON: the strings an op takes for them and a response
// writes for them, since JSON itself has no way to spell them.
mod float_words;

// The float words in ops, in responses and in `assert_response`'s `finite`.
#[cfg(test)]
mod float_words_tests;

// One op per `CallbackInfo` method, named like the method (generated ops.rs).
mod callback_api;
pub use callback_api::{CallbackApiOp, CALLBACK_API_OPS, NOT_AN_OP};

// AzBuilder's document model (drag and drop, undo, convert-to-component,
// template components, palette thumbnails) behind the `builder_*` ops.
mod builder;

// What a component library and a component may be called, for every way in.
mod names;
#[cfg(test)]
mod names_test;

// AzBuilder projects: a folder on disk the builder browses, edits and saves
// into (the `project_*` ops), every path confined to the project root.
mod project;

// The question before the window of a design closes: the engine asks it, because the window shows nothing of the app.
mod close_question;

// What a request may touch beyond the window: files, keys, other programs. A test of a stranger's project reaches none of them.
mod reach;
pub use reach::AskedBy;

// What an import may replace: the check, the answer that asks, and files that go in all together.
mod replace;

// AzBuilder's quick exports ("Compile CSS to…", "Subtree → code",
// "Component → code") and what Export > Code writes.
mod export;

// The caps on what one test may make the harness allocate, write or wait for:
// a value past one is refused by name, never clamped.
pub mod limits;

// The links that let a browser into the server: each works once, and for a minute.
#[cfg(feature = "std")]
pub mod links;
#[cfg(all(test, feature = "std"))]
mod links_tests;

// A window, image, string or wait past its cap is refused; one at the cap is not.
#[cfg(test)]
mod limits_tests;

// The input-method ops: a committed composition lands in the focused field,
// a cancelled one leaves nothing, and hostile offsets reach the engine.
#[cfg(test)]
mod ime_ops_tests;


// `assert_file`: a file the app wrote under its data folder (`AZ_E2E_DATA_DIR`), looked at on the disk, every
// path confined to that folder.
mod file_assert;

// `assert_layout`'s arithmetic: a property of a node's box (its middle in a container too) against a number, the window, the parent or
// the node's own font size, and the node's place against another node's.
mod layout_assert;

// The renderer a host without one does not have, as bookkeeping: the fonts and
// images the display lists draw, for the renderer-side counters of
// `assert_resource_counts` (E2E-R8).
mod virtual_renderer;
pub use virtual_renderer::VirtualRenderer;

// Virtual views in a mounted document: `mount`'s `virtual_views` turn an empty element into a
// list of N rows backed by a deterministic, windowed callback (E2E-M1).
mod mount_views;
pub use mount_views::{
    apply_mount_views, apply_tables, apply_views, rows_window, MountTable, MountView, MOUNT_TABLE_MAX_COLUMNS,
    MOUNT_TABLE_MAX_ROWS, MOUNT_VIEW_MAX_ROWS, MOUNT_VIEW_MAX_ROW_HEIGHT,
};

// The engine's own ops of the keyring and the biometric stand-in (`standin_user`, `keyring`,
// `biometric_prompt`): a scenario drives a protected secret's whole flow on any host.
mod standin_ops;

// The scripted gamepad backend (`gamepad_connect`, `gamepad_disconnect`, `gamepad_button`,
// `gamepad_axis`): parks controller snapshots where the platform's backend does.
mod gamepad_ops;

mod runner;
pub use runner::{run_e2e_test, run_e2e_test_with_settings};

// Process-wide RSS assertions run exclusively; other scenarios stay parallel.
mod schedule;
pub use schedule::ProcessRssScenarioGate;

mod report;
#[cfg(feature = "std")]
pub use report::e2e_files;
pub use report::{load_e2e_tests, render_report, E2eVerdict};

// The AzBuilder server messages (drag and drop, convert, previews), driven
// through the real dispatcher on a headless window.
#[cfg(test)]
mod builder_tests;

// The assertion table the test writers read, held to what each evaluator
// accepts.
#[cfg(test)]
mod assertion_table_tests;

// AzBuilder projects: a folder on disk (tree, read / write / rename / delete
// confined to the root, save / load of the document, components and
// stylesheets, zip export / import), driven through the real dispatcher.
#[cfg(test)]
mod project_tests;

// The builder's quick exports and Export > Code, driven through the real
// dispatcher on a headless window.
#[cfg(test)]
mod export_tests;

// The app's light / dark mode and its theme over the debug server
// (`get_mode` / `set_mode`, `get_theme` / `set_theme`), driven through the
// real dispatcher on a headless window.
#[cfg(test)]
mod mode_ops_tests;

// The system's accessibility settings (`get_system_accessibility` / `set_system_accessibility`):
// the text size and the other options as steps of a scenario, through the real dispatcher.
#[cfg(test)]
mod accessibility_ops_tests;

// The language the system reports (`get_system_language` / `set_system_language`): "the person changed the
// phone's language" as a step of a scenario, through the real dispatcher.
#[cfg(test)]
mod system_language_ops_tests;

// The display preset a window simulates (`set_display_preset`) and what the window has of
// cutouts, bars and insets (`get_display_features`), through the real dispatcher.
#[cfg(test)]
mod display_ops_tests;

// Pointer capture in the runner: a node that captures the pointer in its press handler gets the moves and the release wherever
// the mouse goes, as in the shells.
#[cfg(test)]
mod pointer_capture_ops_tests;

// The data table under the real mouse and keyboard: a click, Shift / Ctrl click, a drag over rows, a right click and Ctrl+A reach its
// handlers and tell the app the next selection, through the real dispatcher on a headless window.
#[cfg(test)]
mod data_table_mouse_ops_tests;
// The data table's column of boxes under the real mouse, the real keyboard and a screen reader's default action.
#[cfg(test)]
mod data_table_check_ops_tests;
// The data table's copy under the real keyboard: the limit, the event that says rows copied of rows selected, the hint's note.
#[cfg(test)]
mod data_table_copy_ops_tests;
// The data table's drag over rows through the dispatcher: the autoscroll past both edges with a pointer that stands still, Ctrl+drag
// adding, Escape and the release ending it, and an order that changes while the pointer is down.
#[cfg(test)]
mod data_table_drag_ops_tests;
// The data table's right click through the dispatcher: the pointer in window px, the selected rows in shown order, the keys held, and the
// menu of examples/rust/src/data_table_menu.rs acting on every selected row.
#[cfg(test)]
mod data_table_menu_ops_tests;
// The data table's words in the language of the window: the names of a screen reader follow `set_system_language`.
#[cfg(test)]
mod data_table_words_ops_tests;
// The data table under a real drag of the pointer: the engine's own `DragStart` between the press and the release.
#[cfg(test)]
mod data_table_pointer_drag_ops_tests;

// The BottomSheet under a finger and under the keys: the touch ops, the sheet following the finger and settling on a detent, the
// app told what a phone's app would be told, the layout at rest, through the real dispatcher on a headless window.
#[cfg(test)]
mod bottom_sheet_ops_tests;

// The sidebar family under a pointer and a finger: the press in the rail's hit slop, the swipe inward that opens the drawer, the tap
// on what is left of a pushed view, the Preview's border and grip dragged by the mouse and by a finger, through the real dispatcher.
#[cfg(test)]
mod sidebar_family_ops_tests;

// An icon in a box stands in the middle of the box: the icon pill of a phone's ribbon, through the layout of a headless window.
#[cfg(test)]
mod icon_centering_tests;

// `assert_layout` with `center_x`, `center_y` and `within`: a box is centred in its container whatever the page around them does.
#[cfg(test)]
mod assert_layout_centre_tests;

// The size of a flex item with a `flex-basis` beside its width and height: the basis is the main size, in a row the width and in a
// column the height; the width of an item of a column stays.
#[cfg(test)]
mod flex_item_ops_tests;

// Widgets in the column of a card on a phone (411 dp): the pagination wraps, a dialog's minimum width gives way, no node crosses the
// right edge of its column.
#[cfg(test)]
mod phone_width_ops_tests;

// A vertical swipe on a tab panel (`TabContent::with_flip_of`): the touch ops, the flip told to the app as a tap
// on a pill is, the tab-change sound once per tab crossed, a fling's momentum (timers), through the real dispatcher.
#[cfg(test)]
mod tab_flip_ops_tests;

// The touch strip scrolls sideways without a scrollbar, and `scrollbar-width: none` as CSS text hides
// the bar like the typed property does.
#[cfg(test)]
mod tab_strip_ops_tests;

// The tab strip's chevron and the ops that flip and read the window's tab content flag.
#[cfg(test)]
mod tab_content_toggle_ops_tests;

// `list_popups`: the open popups, dialogs and popovers of the window, the same question on every host.
#[cfg(test)]
mod popup_ops_tests;

// A callback selects all the text of a field (`CallbackInfo::select_all_text`): typing then replaces it, through the real dispatcher.
#[cfg(test)]
mod select_all_ops_tests;

// A toolbar button formats the editor at its caret when it stops its press; a press that is not stopped ends the session.
#[cfg(test)]
mod toolbar_format_tests;
#[cfg(test)]
mod text_marks_tests;

// The value and the states an app declares on a node in place (`set_accessibility_value`, `set_accessibility_state`) are in the
// accessibility tree at once, through the real dispatcher.
#[cfg(all(test, feature = "a11y"))]
mod a11y_declaration_ops_tests;

// A callback that writes a layout property on the override channel is laid out by the pass the write asks for, on every
// write: the touch ops (no hover to ride on) and the mouse, through the real dispatcher.
#[cfg(test)]
mod override_dirt_tests;

// A click by text lands where the text is DRAWN in a scrolled page (the label inside a button has no
// hit-test area; its laid-out box is in content coordinates).
#[cfg(test)]
mod click_on_screen_tests;

// A scripted click on a window that sits on a phone is a tap: the pointer leaves with the finger, so the
// control it tapped is not left in its hover face.
#[cfg(test)]
mod click_tap_tests;

// A text target reads a no-break space as a space.
#[cfg(test)]
mod text_read_tests;

// A press and a release with no place are where the pointer is; a move can go a distance past a node.
#[cfg(test)]
mod pointer_place_tests;

// The key names `key_down` / `key_up` accept: punctuation and the numeric
// keypad, so a scenario can type an operator (`plus`, `numpad_multiply`).
#[cfg(test)]
mod key_names_tests;

// An application's own ops (`AppConfig::add_e2e_command`): unknown op names
// reach them, `success` / `pending` decide the step, `assert_response` reads
// a path of their answer.
#[cfg(test)]
mod app_commands_tests;

// The share sheet and the open requests: `share` is checked against the limits and recorded, `assert_shared`
// reads it back, `simulate_open` queues what the system would ask the app to open.
#[cfg(test)]
mod files_ops_tests;

// The system-sound ops: a callback asks for sounds, the window's SoundManager records them, `assert_sound`
// and `assert_no_sound` read the recording (run through the real dispatcher on a headless window).
#[cfg(test)]
mod sound_tests;

// The DOM-mutation ops and `mouse_move` name their target by CSS selector, or
// refuse loudly when it names none or several nodes.
#[cfg(test)]
mod selector_ops_tests;

// A string param with a closed set of values (`which`, `frame`, `block`,
// `inline`, `behavior`) refuses any other value by name.
#[cfg(test)]
mod closed_values_tests;

// `mounted_nodes`: which node each numeric id of a mounted document is, for
// `gen-e2e`'s gate - and the table is the engine's own.
#[cfg(test)]
mod mounted_nodes_tests;

// `assert_resource_counts` judges every counter it is given and reports each one
// that fails: a dead counter no longer hides a live one.
#[cfg(test)]
mod resource_counts_tests;

// The renderer-side counters (`fonts`, `images`, `font_hash_map`, `image_key_map`) of
// a host with no renderer count what the display lists draw: they move (E2E-R8).
#[cfg(test)]
mod virtual_renderer_tests;

// `assert_changed` says whose fault a missing repaint is: a fresh render that
// differs from the snapshot is a STALE SCREEN (engine), one that does not is a
// DEAD CONTROL (the test).
#[cfg(test)]
mod changed_attribution_tests;

// What a `set_node_css_override` costs in layout passes: one for a geometry
// property, none for a paint-only one or for the value the node already has.
#[cfg(test)]
mod css_override_cost_tests;

// A frame whose only change is a MOVE (every moved box translated by one delta,
// an empty damage list) is rendered, not skipped: the runner's presenter asks the
// same `cpurender::FrameChanges::is_idle` as the shells'.
#[cfg(test)]
mod moved_frame_tests;

// `assert_damage_sound` takes `which` ("paint" by default, "present" for a frame
// whose boxes a blit moved): the same closed set as `assert_damage_covers_changes`.
#[cfg(test)]
mod damage_which_tests;

// `wait_settled` in a scripted run moves the engine's clock until the window is at
// rest (a scrollbar still to fade out is not), or fails at its deadline naming what moves.
#[cfg(test)]
mod wait_settled_tests;

// A step that names its node by a selector, a text or an accessible name waits for the node
// (up to its `timeout_ms`, five seconds by default) and says what it waited for when it fails; the
// window's background work is waited for by `wait_settled`.
#[cfg(test)]
mod target_wait_tests;

// The user's text size and the boxes that hold text: a ribbon group's caption under the labels of its buttons, a tab
// pill and its row growing with their text.
#[cfg(test)]
mod text_scale_chrome_tests;
// The hint chip of a flipping tab panel through the real dispatcher: a finger that pulls shows it as one row (the arrow, then
// the name) at the edge the pull comes from.
#[cfg(test)]
mod tab_flip_chip_tests;

// A mounted virtual view: the rows it materializes follow the scroll offset, the document stays
// whole for the scroll bar, and a view that cannot land is refused at the `mount` (E2E-M1).
#[cfg(test)]
mod mount_views_tests;

// `assert_idle_frames` holds a window idle for N frames in one step: the engine clock
// moves a frame at a time, and every frame must be no damage, the same pixels, and rendered
// (E2E-M2).
#[cfg(test)]
mod idle_frames_tests;

// A box fades its overlay scrollbar by the `-azul-scrollbar-fade-delay` /
// `-azul-scrollbar-fade-duration` it declares (E2E-R9), not by the window's constants.
#[cfg(test)]
mod scrollbar_fade_css_tests;

// `set_node_classes` re-runs the cascade for the new classes (R-classes): the rules
// of the class a node has now apply, a colour-only swap changes a pixel, the
// classes a node already has cost nothing.
#[cfg(test)]
mod class_swap_tests;

// The scenarios of the e2e matrix (`tests/e2e/*.json`) that found a bug of the layout, run
// headless: an inline list item in a line, `:focus-within` that changes the padding.
#[cfg(test)]
mod matrix_scenarios_tests;

// A value written to a node inside a `VirtualView` (the editor's zoom: `translate() scale()` to
// the map's picture) is painted by the next CPU frame: the frame's values and damage are those
// of every DOM of the window, not the root's alone.
#[cfg(test)]
mod cpu_view_values_tests;

// A scroll step under half a pixel is held by the frame: the text painted after it is the text of
// a fresh paint, with and without hinting.
#[cfg(test)]
mod scroll_frames_whole_pixel_tests;

// A screenshot is copied to the folder its window's settings name (`AZ_E2E_SHOT_DIR`), by the
// thread that encodes it, and to none when the window has no folder.
#[cfg(test)]
mod shot_dir_tests;

// `assert_file`: what a file under the data folder must hold, the paths that could leave the folder, the read cap,
// and the step through the real dispatcher on a headless window.
#[cfg(test)]
mod file_assert_tests;

// `assert_layout` against the window, the parent, the font size, a container and other nodes: the values it reads, the constraints it
// refuses, and the steps through the real dispatcher on a laid-out page.
#[cfg(test)]
mod layout_assert_tests;

pub mod hooks {
    //! Dependency-injection seam for the three host-coupled call sites in
    //! [`super::full`]. See the module docs above.

    use std::sync::RwLock;

    use azul_layout::callbacks::CallbackInfo;

    /// Grabs a real window screenshot as a base64 data-URI (the second argument:
    /// with the window's shadow, or not; `None` follows the window).
    pub type NativeScreenshotFn = fn(&mut CallbackInfo, Option<bool>) -> Result<String, String>;

    /// Host-supplied implementations for the call sites the layout crate cannot
    /// satisfy on its own. Each is optional: `None` selects the headless
    /// default (error / no-op / `None`).
    #[derive(Clone, Copy, Debug)]
    pub struct E2eHostHooks {
        /// Grab a real window screenshot as a base64 data-URI. `None` (headless)
        /// makes the `screenshot` op return an error.
        pub take_native_screenshot_base64: Option<NativeScreenshotFn>,
    }

    impl E2eHostHooks {
        /// All-headless defaults.
        pub const NONE: Self = Self {
            take_native_screenshot_base64: None,
        };
    }

    impl Default for E2eHostHooks {
        fn default() -> Self {
            Self::NONE
        }
    }

    static HOST_HOOKS: RwLock<E2eHostHooks> = RwLock::new(E2eHostHooks::NONE);

    /// Install host hooks. Called once by the DLL at startup; a headless caller
    /// may call it to override individual seams (e.g. capture screenshots).
    pub fn set_host_hooks(hooks: E2eHostHooks) {
        if let Ok(mut h) = HOST_HOOKS.write() {
            *h = hooks;
        }
    }

    fn get() -> E2eHostHooks {
        HOST_HOOKS.read().map_or(E2eHostHooks::NONE, |h| *h)
    }

    /// Screenshot seam (`screenshot` op). Errors headlessly.
    pub(crate) fn take_native_screenshot_base64(
        ci: &mut CallbackInfo,
        render_shadow: Option<bool>,
    ) -> Result<String, String> {
        match get().take_native_screenshot_base64 {
            Some(f) => f(ci, render_shadow),
            None => Err("native screenshot unavailable (no e2e host hook installed)".to_string()),
        }
    }
}
