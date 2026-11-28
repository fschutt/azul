//! Cross-platform layout regeneration logic
//!
//! This module contains the unified layout regeneration workflow that is shared across all
//! platforms. Previously, this logic was duplicated in every platform's window implementation.
//!
//! The regenerate_layout function takes direct field references instead of using trait methods
//! to avoid borrow checker issues (similar to invoke_callbacks pattern).

use std::{cell::RefCell, sync::Arc};

use azul_core::{
    callbacks::{LayoutCallback, LayoutCallbackInfo, LayoutCallbackInfoRefData},
    gl::OptionGlContextPtr,
    hit_test::DocumentId,
    icon::SharedIconProvider,
    refany::RefAny,
    resources::{ImageCache, RendererResources},
};
use azul_css::{system::SystemStyle, LayoutDebugMessage};
use azul_layout::{
    callbacks::ExternalSystemCallbacks,
    solver3::LayoutNodeId,
    text3::cache::{SystemFontsGate, SystemFontsWait},
    window::LayoutWindow,
    window_state::FullWindowState,
};
use rust_fontconfig::{registry::FcFontRegistry, FcFontCache};
use webrender::{RenderApi as WrRenderApi, Transaction as WrTransaction};

use super::debug_server::{self, LogCategory};
use crate::{
    desktop::{csd, wr_translate2},
    log_debug, log_info,
};

/// Delay in ms before scrollbar overlay starts fading out after scroll stops.
const SCROLLBAR_FADE_DELAY_MS: u64 = 500;
/// Duration in ms of the scrollbar fade-out animation.
const SCROLLBAR_FADE_DURATION_MS: u64 = 200;

/// After layout, publish every scrollable container into the ScrollManager.
///
/// The body moved to `azul_layout::managers::scroll_registration` so the e2e
/// runner and `layout/tests` run the SAME code instead of a hand-maintained
/// port and hand-seeded fixtures.
fn register_scroll_nodes(layout_window: &mut LayoutWindow) {
    let now: azul_core::task::Instant = std::time::Instant::now().into();
    azul_layout::managers::scroll_registration::register_scroll_nodes(layout_window, &now);
}

/// Publish what the layout pass just decided about scrolling into the
/// managers: which nodes are scroll containers (and how big they and their
/// content are), then the scrollbar fade opacities that follow from it.
///
/// EVERY code path that RAN A LAYOUT must call this before returning. A path
/// that lays out and skips it leaves the `ScrollManager` describing the
/// PREVIOUS tree: a scroll container that appeared in this pass (a CSS
/// breakpoint switching a widget to its compact form, content that just grew
/// past its box) has no scroll state at all, so it cannot be scrolled, its
/// thumb has no geometry, and `synchronize_scrollbar_opacity` reads a
/// last-activity time of `None` and paints the bar at opacity 0 — the bar is
/// in the display list and invisible on screen.
fn publish_scroll_state(layout_window: &mut LayoutWindow) {
    // Register scrollable nodes and calculate scrollbar states
    register_scroll_nodes(layout_window);

    // Synchronize scrollbar opacity with GPU cache.
    // Note: Display list translation happens in generate_frame(), not here —
    // this enables smooth fade-in/fade-out without display list rebuild.
    let system_callbacks = ExternalSystemCallbacks::rust_internal();
    for (dom_id, layout_result) in &layout_window.layout_results {
        LayoutWindow::synchronize_scrollbar_opacity(
            &mut layout_window.gpu_state_manager,
            &layout_window.scroll_manager,
            *dom_id,
            &layout_result.layout_tree,
            &layout_result.styled_dom,
            &system_callbacks,
            azul_core::task::Duration::System(azul_core::task::SystemTimeDiff::from_millis(
                SCROLLBAR_FADE_DELAY_MS,
            )),
            azul_core::task::Duration::System(azul_core::task::SystemTimeDiff::from_millis(
                SCROLLBAR_FADE_DURATION_MS,
            )),
        );
    }
}

/// Result of `regenerate_layout()` indicating whether the DOM structure changed.
///
/// When the DOM is structurally unchanged (same node types, hierarchy, classes,
/// IDs, inline styles, callback events), the expensive layout pipeline
/// (CSS cascade, flexbox, display list) can be skipped. Only image callbacks
/// need to be re-invoked since their content (e.g. GL textures) may have changed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LayoutRegenerateResult {
    /// DOM structure changed — full layout was performed
    /// (CSS cascade, flexbox, and display list were all recomputed).
    LayoutChanged,
    /// DOM structure is unchanged — layout was reused from previous frame.
    /// Image callbacks still need to be re-invoked since their content
    /// (e.g. GL textures) may have changed, but the expensive CSS cascade
    /// and flexbox passes were skipped.
    LayoutUnchanged,
}

// ---------------------------------------------------------------------------
// E2E DOM mount override
// ---------------------------------------------------------------------------
//
// The document installed by the debug-server `mount` op used to live in two
// process-global statics here. It now lives on the window it applies to
// (`LayoutWindow::e2e_mount`, written by `CallbackChange::RemountDom`), so two
// windows can no longer share one mounted DOM. `regenerate_layout` reads it
// below; see `azul_layout::window::E2eMountOverride` for the dirty-flag
// semantics (the mounted DOM is cloned forward, not re-parsed, so DOM-mutation
// ops applied to it survive a `RefreshDom`).

/// Regenerate layout after DOM changes.
///
/// This function implements the complete layout regeneration workflow:
/// 1. Invoke user's layout callback to get new DOM
/// 2. Conditionally inject Client-Side Decorations (CSD)
/// 3. Perform layout and generate display list
/// 4. Calculate scrollbar states
/// 5. Rebuild WebRender display list
/// 6. Synchronize scrollbar opacity with GPU cache
///
/// This workflow is identical across all platforms (macOS, Windows, X11, Wayland).
///
/// ## Parameters
///
/// Takes direct references to window fields to avoid borrow checker issues.
/// This is the same pattern used in `invoke_single_callback`.
///
/// ## Return Value
///
/// Returns `Ok(LayoutChanged)` if full layout was performed,
/// `Ok(LayoutUnchanged)` if the DOM was structurally unchanged and layout was reused,
/// or an error message on failure.
/// Per-phase wall-clock for one `regenerate_layout`, reported as ONE line.
///
/// `emit_phase_heap` marks the same boundaries but measures HEAP, needs the
/// `probe` feature, and says nothing about time. The 2026-08-07 mouse-resize
/// investigation needed the time split and had no way to get it: the only
/// timing was a single 654-942 ms total for the whole function.
///
/// One line per relayout rather than one per phase, because a drag produces
/// hundreds of relayouts and 20 lines each is unreadable. Costs an `Instant::now`
/// per boundary and nothing else when the gate is closed.
struct PhaseTimer<'a> {
    enabled: bool,
    start: std::time::Instant,
    last: std::time::Instant,
    marks: Vec<(&'static str, f64)>,
    /// The startup timeline (`AZ_STARTUP=1`): the pass's phases are marked on it as one line.
    startup: &'a crate::desktop::startup_timeline::StartupTimeline,
    /// The way out this pass took and how much of the page it redid (the timeline's
    /// `layout_exit` line, E78); `None` until the pass has left.
    exit: Option<String>,
    /// The ways out it turned down, each with the reason, in the order they are tried.
    refused: Vec<String>,
}

impl<'a> PhaseTimer<'a> {
    fn new(startup: &'a crate::desktop::startup_timeline::StartupTimeline) -> Self {
        let enabled = startup.enabled()
            || crate::desktop::shell2::common::log_gate::should_log(
                LogCategory::Window,
                azul_core::log_filter::Level::Debug,
            );
        let now = std::time::Instant::now();
        Self {
            enabled,
            start: now,
            last: now,
            marks: Vec::new(),
            startup,
            exit: None,
            refused: Vec::new(),
        }
    }

    /// This pass leaves by `exit`; `detail` says how much of the page it was asked to redo
    /// (built only when the pass is timed).
    fn took(&mut self, exit: &'static str, detail: impl FnOnce() -> String) {
        if !self.enabled {
            return;
        }
        let detail = detail();
        self.exit = Some(if detail.is_empty() {
            exit.to_string()
        } else {
            format!("{exit} ({detail})")
        });
    }

    /// This pass did not leave by `exit`, for the reason `why` gives (built only when the pass
    /// is timed): the lines that make a pass of 900 ms say why it was not one of 20.
    fn refused(&mut self, exit: &'static str, why: impl FnOnce() -> String) {
        if !self.enabled {
            return;
        }
        let why = why();
        self.refused.push(format!("{exit}: {why}"));
    }

    fn mark(&mut self, name: &'static str) {
        if !self.enabled {
            return;
        }
        let now = std::time::Instant::now();
        self.marks
            .push((name, (now - self.last).as_secs_f64() * 1000.0));
        self.last = now;
    }

    /// Log the phases that actually cost something, biggest first. Phases under
    /// 0.5 ms are summed into one "rest" entry — with ~20 boundaries the noise
    /// otherwise hides the two or three that matter.
    fn report(&self) {
        if !self.enabled {
            return;
        }
        let total = (self.last - self.start).as_secs_f64() * 1000.0;
        let mut sorted: Vec<_> = self.marks.iter().filter(|(_, ms)| *ms >= 0.5).collect();
        sorted.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(core::cmp::Ordering::Equal));
        let rest: f64 = self
            .marks
            .iter()
            .filter(|(_, ms)| *ms < 0.5)
            .map(|(_, ms)| ms)
            .sum();
        let mut line = format!("[phases] total {total:.1}ms |");
        for (name, ms) in sorted {
            line.push_str(&format!(" {name} {ms:.1}ms |"));
        }
        line.push_str(&format!(" rest {rest:.1}ms"));
        self.startup.mark_with("layout_phases", || line.clone());
        log_debug!(LogCategory::Window, "{}", line);
        if let Some(exit) = &self.exit {
            let mut said = format!("exit {exit}");
            for refused in &self.refused {
                said.push_str(" | refused ");
                said.push_str(refused);
            }
            self.startup.mark_with("layout_exit", || said.clone());
            log_debug!(LogCategory::Window, "{}", said);
        }
    }
}

/// Why a build is not the one before, in words: the reason the exit `skip` of
/// `regenerate_layout` was turned down (built only for a timed pass, `PhaseTimer::refused`).
fn why_the_build_is_not_the_one_before(
    build: Option<&azul_core::diff::DomFingerprints>,
    before: Option<&azul_core::diff::DomFingerprints>,
    theme_rebuild: bool,
    decorations_changed: bool,
    kept_nodes: Option<usize>,
) -> String {
    let Some(build) = build else {
        return "an e2e mount stands in for the app's DOM".to_string();
    };
    let Some(before) = before else {
        return "no build before this one".to_string();
    };
    if theme_rebuild {
        return "a theme or mode rebuild".to_string();
    }
    if decorations_changed {
        return "the decoration mode changed with the rebuild".to_string();
    }
    if build.structure_root != before.structure_root || build.style_root != before.style_root {
        return azul_core::diff::describe_difference(before, build);
    }
    format!(
        "the builds read alike, but the kept DOM holds {kept_nodes:?} nodes and the build {} (a window frame the engine draws, or an icon that resolves to several nodes, is added after the build)",
        build.structure.len()
    )
}

/// Should `regenerate_layout` block on `FcFontRegistry::request_fonts()` for
/// this pass?
///
/// Extracted from `regenerate_layout` so the decision has a truth table that
/// can be asserted directly; see `dll/tests/font_cache_regression.rs`. The
/// shipped bug was a one-line boolean mistake inside a function that needs a
/// window, a GL context and a live registry to reach, i.e. a bug in a place
/// no test could see.
///
/// - `build_complete`: the registry has finished parsing every font it found.
/// - `cache_empty`: the cache layout is about to run against holds no patterns.
///
/// The rule is **request while the build is INCOMPLETE**, not merely while the
/// cache is EMPTY. The original condition was `cache_empty || build_complete`,
/// and on macOS both disjuncts are false on the first layout: the cache
/// already holds 2 patterns (not "empty") while the scan of ~370 system fonts
/// is still running (not "complete"). It therefore never called
/// `request_fonts()` and laid out against a two-font cache holding none of
/// "Helvetica Neue", "Lucida Grande" or "System Font" — every macOS UI family
/// missed and all text fell through to LAST-RESORT. Linux happened to win the
/// race and looked fine, which is why this read as a macOS-only bug.
///
/// Requesting while incomplete is safe and is the entire point of the call:
/// `request_fonts()` BLOCKS until the requested families are parsed (measured
/// 186 ms cold on macOS), so the snapshot taken after it contains them. The
/// original worry — replacing a COMPLETE cache with an INCOMPLETE snapshot —
/// is addressed by skipping once the build is complete, not by treating any
/// non-empty cache as good enough.
pub fn should_request_fonts(build_complete: bool, cache_empty: bool) -> bool {
    !build_complete || cache_empty
}

/// The wait for the font registry's scan, as the layout asks for it ([`SystemFontsGate`]).
///
/// The first layout used to wait for the scan BEFORE it ran the app's layout callback, for the OS's common families, whatever
/// the app's text was set in. On a font cache MISS (the first start after an install, an OS update or a changed font) that
/// wait is the whole scan of the parts of the system the first frame needs, and the scan's threads take the CPUs of the
/// main thread meanwhile: the iOS Simulator's first start was 3148 ms against 1151 ms on a hit (QA, 2026-11-28). Now the
/// layout asks where it needs a face from the system - the stacks of a DOM that the faces registered in memory (azul's own,
/// the app's) do not draw, in this DOM or a child's or in text that comes later - and a DOM those faces draw never waits:
/// the scan goes on in the background.
///
/// The layout callback therefore runs BEFORE any wait, on a miss: what it reads of the system's fonts
/// (`LayoutCallbackInfo::get_font_cache`, `get_system_fonts`) is the live cache as far as the scan has come (the old wait
/// made the common families sure, and nothing else; a builder's additions were always visible meanwhile).
///
/// A wait asks for the stacks the layout names AND for the common ones (the families the OS's generic names come to, and the
/// fonts the desktop is set to), as the first layout always has.
struct RegistryGate {
    registry: Arc<FcFontRegistry>,
    common: Vec<Vec<String>>,
    waits: std::sync::Mutex<Vec<SystemFontsWait>>,
}

impl RegistryGate {
    fn new(registry: Arc<FcFontRegistry>, common: Vec<Vec<String>>) -> Self {
        Self {
            registry,
            common,
            waits: std::sync::Mutex::new(Vec::new()),
        }
    }
}

impl core::fmt::Debug for RegistryGate {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("RegistryGate").finish_non_exhaustive()
    }
}

impl SystemFontsGate for RegistryGate {
    fn pending(&self) -> bool {
        // A manifest was loaded, or the scan is over: a wait would return at once.
        !self.registry.is_cache_loaded() && !self.registry.is_build_complete()
    }

    fn wait_for(&self, stacks: &[Vec<String>], why: &str) {
        if !self.pending() {
            return;
        }
        let started = std::time::Instant::now();
        let mut asked = self.common.clone();
        asked.extend(stacks.iter().cloned());
        self.registry.wait_for_fonts(&asked);
        azul_layout::probe::emit_phase_heap_extra(
            "after_request_fonts",
            self.registry.chain_cache_len() as u64,
        );
        if let Ok(mut waits) = self.waits.lock() {
            waits.push(SystemFontsWait {
                millis: started.elapsed().as_secs_f64() * 1000.0,
                why: why.to_string(),
            });
        }
    }

    fn take_waits(&self) -> Vec<SystemFontsWait> {
        self.waits
            .lock()
            .map(|mut waits| core::mem::take(&mut *waits))
            .unwrap_or_default()
    }
}

/// What this pass did about the font scan, for the frame report and the startup timeline: it waited (the first thing it
/// needed from the system is the reason the mark prints) or went on (the faces in memory drew its text). Called after a
/// pass that began while the scan was pending.
fn report_font_waits(
    layout_window: &mut LayoutWindow,
    startup: &crate::desktop::startup_timeline::StartupTimeline,
) {
    let waits = layout_window
        .font_manager
        .system_fonts_gate
        .as_deref()
        .map(SystemFontsGate::take_waits)
        .unwrap_or_default();
    if let Some(first) = waits.first() {
        layout_window.frame_report.font_waits_blocked =
            layout_window.frame_report.font_waits_blocked.saturating_add(1);
        let millis: f64 = waits.iter().map(|wait| wait.millis).sum();
        // The reason is the first thing the DOM needs the system for: what an app that wants the skip changes.
        startup.mark_once_with("fonts:first_layout_wait", || format!("waited {millis:.1} ms: {}", first.why));
    } else {
        layout_window.frame_report.font_waits_skipped =
            layout_window.frame_report.font_waits_skipped.saturating_add(1);
        startup.mark_once_with("fonts:first_layout_wait", || {
            "skipped: the DOM's text is drawn by faces in memory".to_string()
        });
    }
}

pub fn regenerate_layout(
    layout_window: &mut LayoutWindow,
    app_data: &Arc<RefCell<RefAny>>,
    current_window_state: &FullWindowState,
    renderer_resources: &mut RendererResources,
    gl_context_ptr: &OptionGlContextPtr,
    fc_cache: &Arc<FcFontCache>,
    font_registry: &Option<Arc<FcFontRegistry>>,
    system_style: &Arc<SystemStyle>,
    icon_provider: &SharedIconProvider,
    debug_messages: &mut Option<Vec<LayoutDebugMessage>>,
    relayout_reason: azul_core::callbacks::RelayoutReason,
    settings: &crate::desktop::app_settings::AppSettings,
    startup: &crate::desktop::startup_timeline::StartupTimeline,
) -> Result<LayoutRegenerateResult, String> {
    log_debug!(LogCategory::Layout, "[regenerate_layout] START");
    // Engine observability: the whole produce side (callback + solve + DL)
    // reports as scope "layout"; the probe spans inside land per-phase.
    #[cfg(feature = "telemetry")]
    let _frame_pump = azul_layout::telemetry::FramePump::begin("layout");
    azul_layout::probe::emit_phase_heap("start");
    let mut phases = PhaseTimer::new(startup);
    // One span per stage of a rebuild (`audit/A3-window.md`, "Why a full DOM rebuild is
    // slow"): what `AZ_PROFILE=cpu` prints between the app's callback and the solver.
    let span_preamble = azul_layout::probe::Probe::span("regen_preamble");

    // ── The APP THEME (`CallbackInfo::set_theme`) ─────────────────────────
    // THE place a window adopts the app's theme: a window whose DOM was
    // built under another theme than the app's current one rebuilds under
    // it NOW, and the pass says why (`ThemeChange`) whatever tag its
    // request carried - the switching window's fan-out asks the others with
    // a plain `RefreshDom`, and a backend that cannot reach a window at all
    // still has it adopt at its next rebuild. The theme is then entered for
    // this whole pass, so every DOM built in it - `layout()`, the widgets it
    // creates, the form controls resolved after it - is built for the theme
    // its cascade will match (`dynamic_selector_context` reads the same
    // `app_theme`).
    //
    // A rice reload (`AZ_RICING=watch`, `azul_css::rice::poll_watch`) takes
    // the same path: the window records the rice generation it was built
    // under, and one that lags the loader's rebuilds as for a theme switch.
    let app_theme = azul_core::app_theme::app_theme();
    let rice_generation = azul_css::rice::generation();
    let relayout_reason = if layout_window.app_theme == app_theme
        && layout_window.rice_generation == rice_generation
    {
        relayout_reason
    } else {
        layout_window.app_theme = app_theme;
        layout_window.rice_generation = rice_generation;
        azul_core::callbacks::RelayoutReason::ThemeChange
    };
    let _theme_scope = azul_core::app_theme::ThemeScope::enter(layout_window.app_theme.clone());
    // A theme switch takes the FULL path, like a mode rebuild: the
    // pre-cascade skip's unchanged exit and the layout-equivalence shortcut
    // below both keep the retained StyledDom without offering it the new
    // context, and a migrated widget's DOM is often IDENTICAL across themes
    // (it carries every theme's block; only the matcher differs).
    let theme_rebuild = matches!(
        relayout_reason,
        azul_core::callbacks::RelayoutReason::ModeChange
            | azul_core::callbacks::RelayoutReason::ThemeChange
    );

    // ── Platform backends, registered BEFORE the layout callback runs ──────
    // Each of these installs a backend that a widget reads AT BUILD TIME, and
    // they used to run at the very END of this function — after the app's
    // layout callback had already built the DOM, and not at all on the three
    // early-return paths in between. So the FIRST build of every such widget
    // saw no backend. The map showed it: it used to read the registered tile
    // fetcher when it built its cache, got none, and the map
    // never fetched a tile ("spawn_pending: ABORT — no fetch_callback"). X11 hid
    // it by chance — it performs a second full rebuild shortly after the first,
    // and the dataset merge copies the now-registered fetcher into the cache.
    // Native Wayland performs no such rebuild, so on Wayland the map stayed grey
    // forever. Every call is OnceLock-guarded; first is as cheap as last.
    // Register the platform microphone-capture backend once (ALSA on Linux) so
    // MicrophoneWidget captures real audio where available; OnceLock-guarded.
    crate::desktop::extra::audio::ensure_mic_backend();

    // Register the platform camera-capture backend once (v4l2 via rscam on
    // Linux) so CameraWidget shows the real camera where available; guarded.
    crate::desktop::extra::camera::ensure_camera_backend();
    crate::desktop::extra::screencap::ensure_screen_backend();
    // The platform frame scaler the capture fan-out uses (vImage on macOS;
    // the portable scaler elsewhere) — same seam, same guard.
    crate::desktop::extra::resample::ensure_frame_resampler();
    // Same seam for the async OS file picker: on iOS / Android
    // the resumable `FileDialog::open_file` dispatches to the dispatchers this
    // installs; the desktop answers the same call synchronously via tfd.
    crate::desktop::extra::file_picker::ensure_file_picker_backend();
    // Same seam for the map tile fetcher: a map installs whatever fetcher is
    // registered here when it mounts, and the worker lives in this crate.
    crate::desktop::extra::map::ensure_map_tile_fetcher();
    // And for the video widget's streaming decode worker.
    crate::desktop::extra::video_codec::ensure_video_decoder();

    // E2E observability: count DOM regenerations (sticky until
    // `reset_frame_counters`) so that a test can assert an interaction did not
    // trigger a DOM rebuild storm.
    layout_window.sync_frame_report();
    layout_window.frame_report.dom_regenerations = layout_window
        .frame_report
        .dom_regenerations
        .saturating_add(1);

    // Hand the window the two app-level things any DOM it styles needs: the
    // system style (system colour keywords) and the icon storage. Both used to
    // be set further down, just before layout — which was too late for the one
    // path that needs them EARLIEST. Icons resolve while the DOM is still a
    // tree, before the cascade, and a VirtualView callback (which runs during
    // layout, and only has `&mut LayoutWindow` to reach anything) had no way to
    // see a provider that the shell only held in this stack frame.
    layout_window.set_system_style(system_style.clone());
    layout_window.set_icon_provider(icon_provider.clone());

    // If the async font registry is available, request commonly-used fonts
    // and block until they are ready (eliminates FOUC). On cache hits this
    // is effectively free; on first run it blocks until the Scout + Builder
    // threads have parsed the needed fonts.
    azul_layout::probe::emit_phase_heap("before_registry_check");
    phases.mark("before_registry_check");
    if let Some(registry) = font_registry.as_ref() {
        // Avoid replacing a complete font cache (e.g. loaded from disk cache at
        // startup) with an incomplete snapshot while background builder threads
        // are still parsing fonts.  This prevents a race condition where only
        // some variants of a font family (e.g. only the Italic variant of
        // "System Font") are available when the snapshot is taken, causing
        // incorrect font selection on some launches.
        let current_cache_empty = layout_window.font_manager.fc_cache.is_empty();
        let build_complete = registry.is_build_complete();

        // The rule, and WHY it is not `cache_empty || build_complete`, lives on
        // `should_request_fonts` above — where it is covered by a truth table
        // in `dll/tests/font_cache_regression.rs`.
        if should_request_fonts(build_complete, current_cache_empty) {
            log_debug!(
                LogCategory::Layout,
                "[regenerate_layout] Requesting fonts from registry..."
            );
            let mut font_stacks = rust_fontconfig::config::tokenize_common_families(
                rust_fontconfig::OperatingSystem::current(),
            );
            // The DETECTED system fonts come first: the crate's list is a
            // static per-OS guess, and the one font the first frame will
            // definitely shape with is the DE's configured UI font (the DOM
            // styles resolve through SystemStyle). A desktop configured to
            // an off-list family (a riced Mint, a corporate theme) otherwise
            // pays the whole first layout in tofu for exactly that font.
            for f in [
                system_style.fonts.ui_font.as_ref(),
                system_style.fonts.title_font.as_ref(),
                system_style.fonts.monospace_font.as_ref(),
            ]
            .into_iter()
            .flatten()
            {
                let tokens = rust_fontconfig::config::tokenize_lowercase(f.as_str());
                if !tokens.is_empty() && !font_stacks.contains(&tokens) {
                    font_stacks.insert(0, tokens);
                }
            }
            azul_layout::probe::emit_phase_heap_extra(
                "after_tokenize",
                registry.chain_cache_len() as u64,
            );
            // Load them, resolve nothing: layout resolves the chains it needs,
            // for the scripts the page uses (a default-script chain per common
            // stack held megabytes each and was never asked for again).
            //
            // The wait is not made here: the layout asks for it where it needs a
            // face from the system (`RegistryGate`, the font manager's
            // `system_fonts_gate`): a DOM whose text is drawn entirely by faces
            // in memory - the ones azul bundles, the ones the app ships - needs
            // nothing the scan is still looking for, and on a font cache MISS
            // the first frame no longer waits for the scan of the system's
            // fonts. What is parsed so far is the snapshot the callback and the
            // style step see meanwhile.
            if layout_window.font_manager.system_fonts_gate.is_none() {
                layout_window.font_manager.system_fonts_gate =
                    Some(Arc::new(RegistryGate::new(Arc::clone(registry), font_stacks)));
            }
            // Snapshot the registry into an FcFontCache for use during layout
            layout_window
                .font_manager
                .replace_fc_cache(registry.shared_cache());
            azul_layout::probe::emit_phase_heap("after_shared_cache");
            phases.mark("after_shared_cache");
            log_debug!(
                LogCategory::Layout,
                "[regenerate_layout] Font registry snapshot complete"
            );
        } else {
            // Build complete: the registry snapshot is complete BY DEFINITION,
            // so replacing is always safe — and sometimes REQUIRED. The
            // window's own cache can still be the EMPTY pre-scan clone (cold
            // start: the app-level cache was `default()` and the window
            // cloned it before the builder drained), and keeping it shaped
            // the whole first frame against the two bundled memory fonts —
            // every family missed and the UI rendered .notdef end to end
            // (the measured Mint cold-start tofu, 2026-08-29; same class as
            // the macOS `should_request_fonts` bug, one seam deeper). The
            // length gate keeps the steady state free: once the caches
            // agree this branch costs one usize compare per pass.
            let registry_len = registry.cache.len();
            if layout_window.font_manager.fc_cache.len() != registry_len {
                layout_window
                    .font_manager
                    .replace_fc_cache(registry.shared_cache());
                log_debug!(
                    LogCategory::Layout,
                    "[regenerate_layout] Font build complete — refreshed the stale window \
                     snapshot ({} fonts)",
                    registry_len
                );
            } else {
                log_debug!(
                    LogCategory::Layout,
                    "[regenerate_layout] Font cache in sync with the completed build"
                );
            }
        }

        // VERIFY the system UI font resolved, once the scan is complete (an
        // earlier answer is only "not yet") and once per app (every window and
        // every regeneration asks; the first one claims the check). A UI font
        // the scan cannot locate must degrade to the fallback list with a LOUD
        // warning, never silently — a screen of .notdef is corrupted output,
        // and the warning is the only difference between "misconfigured theme"
        // and "font system broke". What is looked for is what the text
        // resolves: the `system-ui` generic family. The family the OS reports
        // for its UI font is no name to look up on every platform
        // (`.AppleSystemUIFont`, CoreText's alias of San Francisco, is in the
        // name table of no font file), see `check_system_ui_font`.
        if registry.is_build_complete()
            && layout_window
                .font_manager
                .registered_fonts
                .claim_system_ui_font_check()
        {
            if let Some(ui) = system_style.fonts.ui_font.as_ref() {
                use azul_layout::font::loading::{check_system_ui_font, SystemUiFontCheck};
                match check_system_ui_font(
                    &layout_window.font_manager.fc_cache,
                    ui.as_str(),
                    rust_fontconfig::OperatingSystem::current(),
                ) {
                    SystemUiFontCheck::Found => {}
                    SystemUiFontCheck::PrimaryMissing(family) => {
                        crate::plog_warn!(
                            "[fonts] the system UI font {:?} was NOT found by the font scan (the \
                             OS reports {:?}): text set in the system UI font falls back to the \
                             rest of the platform's list. Check the family name and the scanned \
                             font directories.",
                            family,
                            ui.as_str()
                        );
                    }
                }
            }
        }
    } else {
        azul_layout::probe::emit_phase_heap("before_fc_clone");
        phases.mark("before_fc_clone");
        // Fallback: use the provided fc_cache directly
        layout_window
            .font_manager
            .replace_fc_cache((**fc_cache).clone());
        azul_layout::probe::emit_phase_heap("after_fc_clone");
        phases.mark("after_fc_clone");
    }
    azul_layout::probe::emit_phase_heap("after_font_snapshot");
    phases.mark("after_font_snapshot");
    // Whether this pass begins while the registry's scan is under way and there is no cache from an earlier run: a wait may
    // be asked of the gate during it, and the pass reports what it did (`report_font_waits`).
    let font_gate_pending = layout_window
        .font_manager
        .system_fonts_gate
        .as_deref()
        .is_some_and(SystemFontsGate::pending);

    // The desktop's own UI font setting (Linux: GNOME's / KDE's font, the
    // detected `SystemStyle::fonts.ui_font`) is what `system-ui` and the
    // widgets' `system:ui` draw with: it goes first in the cache's
    // `system-ui` list (a no-op once it is). On macOS and Windows the
    // platform list already is the OS UI font (SYSUI8).
    if cfg!(target_os = "linux") {
        if let Some(ui) = system_style.fonts.ui_font.as_ref() {
            azul_layout::font::loading::use_system_ui_font(
                &layout_window.font_manager.fc_cache,
                ui.as_str(),
            );
        }
    }

    // 1. Call user's layout callback to get new DOM
    log_debug!(
        LogCategory::Layout,
        "[regenerate_layout] Calling layout_callback"
    );

    // Create reference data container (syntax sugar to reduce parameter count).
    // The image cache is the LayoutWindow's own (single authority); a snapshot
    // of the refcounted-handle map (shares pixels; ImageCache itself has no
    // Clone per the double-free audit) sidesteps the borrow against the
    // &mut layout_window used below.
    let image_cache_snapshot = ImageCache {
        image_id_map: layout_window.image_cache.image_id_map.clone(),
    };
    // What `get_locale()` / `is_rtl()` answer: the app's `set_locale` choice,
    // else the system language (the style was installed above).
    let active_language = layout_window.active_language();
    // The app's registered fonts as this window holds them (shared with the other windows of
    // the app): a layout callback that builds a `FontCacheSnapshot` measures with the faces the
    // window draws with, the app's shipped faces among them.
    let registered_fonts: &(dyn core::any::Any + Send + Sync) =
        &layout_window.font_manager.registered_fonts;
    // The window's own Fluent localizer (a borrow of the FIELD, like the two above: this pass
    // writes other fields of the window while the callback's info is read): the plain-text words
    // of the callback (a placeholder, an accessible name, a widget's label) are said with it, on
    // whatever thread this pass runs - Android runs the app's `start()` on the thread that loads
    // the library and the loop on another one.
    #[cfg(feature = "fluent")]
    let window_localizer: Option<&(dyn core::any::Any + Send + Sync)> = layout_window
        .fluent_localizer
        .as_ref()
        .map(|localizer| -> &(dyn core::any::Any + Send + Sync) { localizer });
    #[cfg(not(feature = "fluent"))]
    let window_localizer: Option<&(dyn core::any::Any + Send + Sync)> = None;
    let layout_ref_data = LayoutCallbackInfoRefData {
        image_cache: &image_cache_snapshot,
        gl_context: gl_context_ptr,
        system_fonts: &layout_window.font_manager.fc_cache,
        registered_fonts: Some(registered_fonts),
        localizer: window_localizer,
        system_style: system_style.clone(),
        active_route: current_window_state.active_route.as_ref(),
        locale: &active_language.id,
        accessed_locale: core::cell::Cell::new(false),
        accessed_text_direction: core::cell::Cell::new(false),
        text_direction: if active_language.is_rtl {
            azul_core::callbacks::TextDirection::RightToLeft
        } else {
            azul_core::callbacks::TextDirection::LeftToRight
        },
        // #28 (d): monitor snapshot for content-bounding in layout() — the
        // platforms write the live list into layout_window.monitors; a
        // poisoned/contended lock degrades to "no info" rather than blocking
        // the layout pass.
        monitors: layout_window
            .monitors
            .lock()
            .map(|g| g.clone())
            .unwrap_or_else(|_| azul_core::window::MonitorVec::from_const_slice(&[])),
        // The live insets, so `layout()` can avoid the status bar / notch /
        // keyboard. `layout_window` is the single authority; the shells write
        // it (Android from `WindowInsets`, iOS from `UIView.safeAreaInsets`,
        // macOS from `NSView`).
        safe_area: layout_window.effective_safe_area_insets(current_window_state),
        // The shapes the insets are made of (the simulation of `WindowFlags::display_preset`
        // included), for `LayoutCallbackInfo::get_display_features`.
        display_features: layout_window.effective_display_features(current_window_state),
        // Where each global hotkey stood BEFORE this pass (owner relative to
        // this window): what `get_global_hotkey_status` answers from. A
        // status that moves because of this pass's own declarations is seen
        // by the one extra pass the sync below asks for.
        global_hotkeys: layout_window.global_hotkeys.snapshot(),
        // Which window this layout builds: an app with several windows of
        // one kind tells them apart by it (`LayoutCallbackInfo::get_window_id`).
        window_id: &current_window_state.window_id,
    };

    let callback_info = LayoutCallbackInfo::new_with_reason(
        &layout_ref_data,
        current_window_state.size,
        current_window_state.mode,
        relayout_reason,
    );

    let app_data_borrowed = app_data.borrow_mut();
    azul_layout::probe::emit_phase_heap("before_callback");
    phases.mark("before_callback");
    drop(span_preamble);

    // Clear any stale recording from an earlier callback on this thread —
    // the drain below must see ONLY what this invocation queried.
    let _ = azul_core::callbacks::take_recorded_size_queries();
    let _ = azul_core::callbacks::take_recorded_style_dependencies();
    let _ = azul_core::global_hotkey::take_recorded_global_hotkeys();

    // The layout callback IS app code (DOM construction): give it a
    // cb:<name> span so "app builds the DOM" separates from engine solving.
    let _cb_span =
        azul_layout::probe::Probe::span_for_fn(current_window_state.layout_callback.cb as usize);
    // The window this DOM is built for, for the widgets the callback builds:
    // one whose structure depends on the window's width (the ribbon scales a
    // tab that does not fit down to it) asks through
    // `build_window_width_less_than`, which records its question with the
    // callback's own - drained below, replayed on every resize.
    let window_scope =
        azul_core::callbacks::WindowSizeScope::enter_for_window(
            current_window_state.size.dimensions,
            current_window_state.flags.tab_content_hidden,
            current_window_state.flags.display_preset != azul_core::display_features::DisplayPreset::Off,
        );
    // `invoke` hands the callback its stored ctx (host-handle for managed
    // FFIs, PyCallableWrapper for Python, None for native Rust) through
    // `info.get_ctx()`; calling `cb` directly, the host-invoker thunk would
    // return the kind's default (empty body) - the "default DOM" symptom.
    let user_dom = current_window_state
        .layout_callback
        .invoke((*app_data_borrowed).clone(), callback_info);
    drop(window_scope);
    drop(_cb_span);

    drop(app_data_borrowed); // Release borrow

    // Capture which window-size queries (`window_width_less_than` & co.) the callback
    // made, synchronously on this same thread. This recording is the resize
    // fast path's evidence: a size change that flips none of these answers
    // (and crosses no CSS breakpoint) skips this whole produce side and
    // re-flows the existing DOM. See LayoutWindow::size_queries_would_flip.
    layout_window.recorded_size_queries = azul_core::callbacks::take_recorded_size_queries();
    // ... and which facets of the OS style it declared it reads. This is the
    // theme switch's evidence, the way the size queries are the resize's: a
    // system-style change touching nothing declared here re-styles the
    // existing StyledDom instead of re-invoking this callback. See
    // LayoutWindow::system_style_change_needs_full_regeneration.
    layout_window.recorded_style_dependencies =
        azul_core::callbacks::take_recorded_style_dependencies();
    // ... and the global hotkeys the state it was built from wants. They go
    // to the App's manager, which brings the OS grabs in line NOW: new ones
    // grabbed, dropped ones released, kept ones untouched (a changed
    // callback or RefAny is swapped without an OS call). A status change
    // asks the passes that read one to run again, through the hotkey pump.
    // A pass that does not run `layout()` declares nothing new: the last
    // declaration stands.
    let recorded_hotkeys = azul_core::global_hotkey::take_recorded_global_hotkeys();
    if recorded_hotkeys.overflowed {
        crate::plog_warn!(
            "[global-hotkey] layout() declared more than {} global hotkeys; the rest were dropped",
            azul_core::global_hotkey::GLOBAL_HOTKEY_DECLARATION_CAP
        );
    }
    let _ = layout_window
        .global_hotkeys
        .declare_recorded(recorded_hotkeys);
    // A `RefreshDom` is the one "the app state may have changed" signal:
    // the `AppConfig`'s hotkeys callback re-derives its set at the next pump.
    if relayout_reason == azul_core::callbacks::RelayoutReason::RefreshDom {
        layout_window.global_hotkeys.shared().mark_app_dirty();
    }
    layout_window.depends_on_locale = layout_ref_data.accessed_locale.get();
    layout_window.depends_on_text_direction = layout_ref_data.accessed_text_direction.get();
    azul_layout::probe::emit_phase_heap("after_callback");
    phases.mark("after_callback");

    // Software menu bar — the Linux fallback. Injected at the *Dom* level (before
    // `create_from_dom`) so the bar's `with_css` rules are scoped by
    // `scope_inline_css` in the same flatten pass as the rest of the window (a
    // separately-flattened + appended StyledDom would never get scoped). Windows
    // and macOS use the native HMENU / app menu; GNOME/KDE export the menu to the
    // desktop panel — so we only build our own bar on Linux when none of those
    // apply (see `inject_software_menubar`).
    #[cfg(target_os = "linux")]
    let user_dom = inject_software_menubar(user_dom, settings);
    // X11 on a macOS host (`x11-macos`, `AZ_BACKEND=x11`): NSApplication never
    // starts, so there is no app menu to hand the bar to - the window carries
    // the software bar exactly as it does under an X11 session on Linux.
    #[cfg(all(az_x11, not(target_os = "linux")))]
    let user_dom = if crate::desktop::shell2::common::x11_host::active() {
        inject_software_menubar(user_dom, settings)
    } else {
        user_dom
    };

    // 1.35. RAW FORM CONTROLS -> WIDGETS (`azul_layout::form_controls`), and
    // BEFORE the fingerprint below. A raw `<input>` is one node and its widget
    // several: fingerprinting the raw DOM and then styling the resolved one
    // would make the pre-cascade transfers (callbacks and datasets, BY INDEX)
    // land on the wrong nodes of the retained StyledDom. Resolved here, the
    // fresh DOM IS the retained DOM's shape, exactly as if the app had built
    // the widgets itself; `style_user_dom_for` below then finds nothing left
    // to replace.
    //
    // A DOM its builder handed over FLAT (`azul_core::dom::DomBuilder`) stays flat
    // here when none of its nodes can be a raw form control (a scan of the node
    // kinds); any other DOM is resolved as before.
    let mut user_dom = user_dom;
    let span_form_controls = azul_layout::probe::Probe::span("regen_form_controls");
    let _ = layout_window.resolve_form_controls_keeping_flat(&mut user_dom);
    drop(span_form_controls);
    phases.mark("after_form_controls");

    // 1.4. PRE-CASCADE DIFF (user directive 2026-08-08: "the start should just
    // scan over the NodeHierarchy to discover anything that changed, which is
    // iterating over a minimal array, in no world should this ever take 93ms").
    //
    // Fingerprint the fresh callback DOM in flatten order, in two tiers —
    // STRUCTURE (hierarchy + node content, css excluded) and STYLE (inline
    // css + subtree-scoped .with_css sheets). Equal on both tiers ⇒ the
    // retained StyledDom, its CASCADE, its shaped text and its warm layout
    // caches are all still valid: skip create_from_dom (the 67 ms cascade),
    // icon resolution, CSD injection and the post-hoc equivalence walk
    // entirely. `is_layout_equivalent` (below) stays as the fallback for the
    // FULL arm — it catches value-equal DOMs whose fingerprints moved
    // (over-sensitivity costs a cascade, never correctness).
    //
    // The skip is disabled while an E2E mount override is active (the app
    // DOM is not what is on screen) and when the retained DOM's node count
    // differs from the fingerprint walk (CSD titlebar injection shifts
    // NodeIds — the transfer indices would mis-target; those windows keep
    // the full path until the offset mapping exists).
    let span_fingerprint = azul_layout::probe::Probe::span("regen_fingerprint_dom");
    // A flat DOM answers from the tiers its builder made node by node (its root is
    // hashed, no other node) and STAYS flat when it reads as the build before did:
    // the exit below then drops it without one of its nodes ever becoming a
    // `NodeData`. When anything differs it becomes its tree here, so every reader
    // below (`nodes_at`, the passes before styling) reads what it always read.
    let precascade = if layout_window.e2e_mount.xml().is_none() {
        Some(azul_core::dom::fingerprint_built_dom_against(
            &mut user_dom,
            layout_window.last_dom_fingerprints.as_ref(),
        ))
    } else {
        layout_window.last_dom_fingerprints = None;
        None
    };
    drop(span_fingerprint);
    phases.mark("after_fingerprint");
    let window_size_changed_precheck = {
        let old_dims = layout_window.current_window_state.size.dimensions;
        let new_dims = current_window_state.size.dimensions;
        const SIZE_CHANGE_THRESHOLD: f32 = 0.5;
        (old_dims.width - new_dims.width).abs() > SIZE_CHANGE_THRESHOLD
            || (old_dims.height - new_dims.height).abs() > SIZE_CHANGE_THRESHOLD
    };
    // The window's SAFE AREA moved since the retained layout was placed (the bars of a phone
    // arrive after its first frame, a rotation moves them). The app's DOM is the same under any
    // insets - its fingerprint says nothing of them - and its layout is not: the root's box is
    // the window minus them. The exits that keep the retained layout (the unchanged exit, the
    // diff-first nodes exit) took a static UI (a map, a canvas, a ribbon) for good at y = 0, under
    // the status bar, because they asked about the window's size and nothing else.
    let safe_area_moved_precheck = layout_window.safe_area_moved_since_layout(current_window_state);
    // The window's theme moved since the retained DOM was cascaded. The
    // unchanged exit below returns WITHOUT entering the layout funnel, and the
    // funnel is where the new context (and with it the themed UA defaults and
    // every `@theme` twin) reaches the DOM — so a theme write that arrived
    // without `RelayoutReason::ModeChange` (a shell poll whose rediscovered
    // style equalled the held one) used to keep the retained DOM's old theme
    // for as long as the app's DOM stayed structurally identical.
    let theme_changed_precheck =
        layout_window.current_window_state.mode != current_window_state.mode;
    // The window's DECORATION MODE moved since the retained DOM was built, so
    // the tree this pass owes is a DIFFERENT SHAPE from the retained one: a CSD
    // titlebar has to be prepended (or dropped). That injection lives on the
    // FULL path alone — step 3 below — and NOTHING downstream of the layout
    // callback can see the flip, because the app's DOM is identical either way:
    // the fingerprints match, the node counts match, and the skip fired. So a
    // compositor answering the xdg-decoration request with the mode the window
    // did NOT ask for (KWin granting client-side where we asked for
    // server-side) flipped the flags, asked for a regeneration — and got a
    // no-op. The titlebar then appeared at the next app-driven rebuild
    // instead, shifting every NodeId under the reconciler long after the
    // window was up. Unlike the theme, this cannot settle for the warm
    // relayout below: only the full path injects.
    let csd_changed_precheck = csd::csd_injection_changed(
        layout_window.current_window_state.flags.has_decorations,
        layout_window.current_window_state.flags.decorations,
        current_window_state.flags.has_decorations,
        current_window_state.flags.decorations,
    );
    // The layout callback ran, so this is the app's re-render: it retires the
    // overlay text the app acked, ends the structural previews and places an
    // acked structural edit's caret in the new generation
    // (`LayoutWindow::layout_new_generation`). Then neither "layout
    // unchanged" exit below may keep the retained layout; the pass lays out
    // as a new generation instead.
    let overlay_retires = layout_window.rebuild_must_lay_out();
    // Whether a callback wrote the window's kept DOM since its last layout pass (a style or
    // a property set on a node of the retained arena): read before any exit lays it out.
    // The exits that keep the DOM hand the solver no "this node is what it was" then.
    let written_since_its_pass =
        layout_window.dom_written_since_its_pass(azul_core::dom::DomId::ROOT_ID);
    // What an earlier rebuild named for its display list (`cascaded_since_list`, the step
    // `wlist`) and no pass took describes a DOM this rebuild may replace: void. The one
    // exit that names nodes sets it again right before its pass.
    layout_window.layout_cache.cascaded_since_list = None;
    let precascade_skip = match (&precascade, layout_window.last_dom_fingerprints.as_ref()) {
        (Some((fp, _)), Some(prev)) => {
            !theme_rebuild
                && !csd_changed_precheck
                && fp.structure_root == prev.structure_root
                && fp.style_root == prev.style_root
                && layout_window
                    .layout_results
                    .get(&azul_core::dom::DomId::ROOT_ID)
                    .is_some_and(|lr| lr.styled_dom.node_data.as_ref().len() == fp.structure.len())
        }
        _ => false,
    };
    if !precascade_skip {
        phases.refused("skip", || {
            why_the_build_is_not_the_one_before(
                precascade.as_ref().map(|(fp, _)| fp),
                layout_window.last_dom_fingerprints.as_ref(),
                theme_rebuild,
                csd_changed_precheck,
                layout_window
                    .layout_results
                    .get(&azul_core::dom::DomId::ROOT_ID)
                    .map(|lr| lr.styled_dom.node_data.as_ref().len()),
            )
        });
    }

    if precascade_skip {
        let _span_exit = azul_layout::probe::Probe::span("regen_precascade_exit");
        let (_fp, transfers) = precascade.expect("precascade_skip implies fingerprints");
        log_debug!(
            LogCategory::Layout,
            "[regenerate_layout] pre-cascade fingerprints equal (both tiers) — skipping              cascade/icons/CSD; carrying the fresh values of {} nodes",
            transfers.nodes.len()
        );
        phases.mark("precascade_skip");

        let mut old_result = layout_window
            .layout_results
            .remove(&azul_core::dom::DomId::ROOT_ID)
            .expect("checked by precascade_skip");
        // mem::take, not a field move — DomLayoutResult must stay whole so the
        // unchanged exit can put it back into the map.
        let mut retained = core::mem::take(&mut old_result.styled_dom);

        // Fresh RefAny payloads onto the retained DOM: the callbacks may
        // reference new app state even though the DOM shape is identical. The
        // views' payloads too (the fingerprint reads neither callback nor
        // refany; a retained view that kept last build's refany while its
        // handlers got the fresh one rendered a state nothing wrote any
        // more), and the datasets merged as the full path merges them (an
        // identical rebuild must not reset a slider's drag).
        let repointing =
            azul_core::diff::adopt_fresh_payloads(retained.node_data.as_mut(), &transfers);
        // A carry can give a node a marker (carried, never compared): the lists the DOM
        // derives from its node data are made again (A6-18b).
        retained.rebuild_derived_node_lists();
        layout_window.repoint_merged_datasets(&repointing);

        // Re-derive hover/focus/active flags from the managers. A state
        // delta concurrent with this RefreshDom must not be lost — but it
        // needs only a warm RELAYOUT of the retained DOM (states are
        // runtime overlays), never the cascade the full path would pay.
        let span_states = azul_layout::probe::Probe::span("regen_runtime_states");
        let states_before: Vec<_> = retained
            .styled_nodes
            .as_ref()
            .iter()
            .map(|n| n.styled_node_state.clone())
            .collect();
        let mut retained = raise_runtime_states(retained, layout_window, current_window_state);
        let states_changed = retained
            .styled_nodes
            .as_ref()
            .iter()
            .map(|n| &n.styled_node_state)
            .ne(states_before.iter());
        // The kept DOM was cascaded under the states it holds: the last pass applied them,
        // and every hover / focus / press since restyled what it flipped. A cascade is owed
        // only for a state that came with THIS call. `restyle_for_raised_states` asks whether
        // any state is raised, not whether one moved: with the pointer over any node and a
        // rule that names a state left of its subject (`.btn:hover .ink`) it ran the whole
        // cascade - every node matched, inherited and compacted again - on every identical
        // rebuild, to arrive at what the DOM held. The drag states are written without a
        // restyle (`SystemChange::InitDragVisualState`, `SetDragOverState`): while one is
        // raised the cascade runs as before.
        let drag_state_raised = retained.styled_nodes.as_ref().iter().any(|n| {
            n.styled_node_state.dragging || n.styled_node_state.drag_over
        });
        if states_changed || drag_state_raised {
            let _ = retained.restyle_for_raised_states();
        }
        drop(span_states);

        // An identical DOM whose inline docking changed (a panel dropped on
        // another zone, torn off, docked back) still has to re-graft: the
        // retained layout reflects the OLD docking.
        let docks_changed = layout_window.transient_docks_changed();
        if !window_size_changed_precheck
            && !safe_area_moved_precheck
            && !states_changed
            && !docks_changed
            && !theme_changed_precheck
            && !overlay_retires
        {
            // Put the retained result back untouched.
            old_result.styled_dom = retained;
            layout_window
                .layout_results
                .insert(azul_core::dom::DomId::ROOT_ID, old_result);
            // THE DOM DID NOT CHANGE — THE DATA BEHIND IT MAY HAVE. A VirtualView
            // renders from a RefAny the fingerprint cannot see (a map's tile
            // cache, a virtual list's rows); `merge_fresh_dataset` above just
            // handed it the app's new state. The full path re-invokes every
            // view (`reset_all_invocation_flags` inside
            // `layout_and_generate_display_list`); this exit used to re-invoke
            // none, so a `RefreshDom` whose only change lived inside a dataset
            // left the view showing last frame's data until some unrelated
            // event relaid out. Queue them all — the frame path drains the
            // queue (`drain_virtual_view_updates`) before it paints. All but a
            // view whose node states the version it was rendered for: the app
            // says its data did not change (`set_virtual_view_version`).
            layout_window.queue_virtual_view_reinvoke_after_rebuild();
            // A caret an app asked for with this rebuild (it reset an editor's
            // content - AzMail's reply puts it at the top - or acked a structural
            // edit) is placed by the tail of a full layout, which this exit never
            // reaches: place it on the retained layout, before the focus the app
            // gave the editor in the same callback seeds one at the end of the text.
            let _ = layout_window.place_pending_caret_without_layout();
            log_debug!(
                LogCategory::Layout,
                "[regenerate_layout] COMPLETE (pre-cascade skip, layout unchanged)"
            );
            azul_layout::probe::emit_phase_heap("end_precascade_unchanged");
            phases.mark("end_precascade_unchanged");
            phases.took("skip", || "an identical build: the kept layout stands".to_string());
            phases.report();
            // The DOM did not change, but the popup set may have: a callback's
            // `set_transient_window_open` changes NOTHING in the tree (that is
            // its point — no app flag), so this exit is exactly the one a
            // swatch click lands on. The reconcile is an empty diff when
            // nothing is open or forced.
            reconcile_transient_windows(layout_window, current_window_state);
            return Ok(LayoutRegenerateResult::LayoutUnchanged);
        }

        // Size and/or runtime states moved: warm-relayout the retained DOM
        // (solver3 reconcile sees the same StyledDom object → full cache
        // reuse; this is the R1 semantics without having built a throwaway
        // cascade first).
        azul_layout::probe::emit_phase_heap("before_layout_dl");
        phases.mark("before_layout_dl_precascade");
        // A NEW GENERATION even though the DOM object is the retained one: the
        // layout callback ran above and rebuilt this DOM from the app's model,
        // so text edits the app acked may retire here (`layout_new_generation`).
        layout_window
            .layout_new_generation(
                retained,
                current_window_state,
                renderer_resources,
                &ExternalSystemCallbacks::rust_internal(),
                debug_messages,
            )
            .map_err(|e| format!("Layout error: {:?}", e))?;
        azul_layout::probe::emit_phase_heap("after_layout_and_dl");
        phases.mark("after_layout_and_dl");
        if font_gate_pending {
            report_font_waits(layout_window, startup);
        }
        layout_window.current_window_state = current_window_state.clone();

        // Overlay text (in-flight edits) is re-applied by the layout funnel
        // itself (`LayoutWindow::layout_and_generate_display_list`), once, on
        // every path — not here.

        // The warm relayout is a REAL layout pass: it can add or remove scroll
        // containers (a CSS breakpoint swapping a widget to its compact form
        // does exactly that without changing the DOM, which is why this path
        // was taken at all). Publish the result like the full path does, or
        // the ScrollManager keeps describing the previous tree.
        publish_scroll_state(layout_window);

        log_debug!(
            LogCategory::Layout,
            "[regenerate_layout] COMPLETE (pre-cascade skip, warm relayout)"
        );
        phases.mark("end_precascade_relayout");
        phases.took("skip", || {
            "an identical build, laid out again: the size, a state, the theme or the safe area moved"
                .to_string()
        });
        phases.report();
        // The warm path returns BEFORE the tail of this function, so the
        // popup reconcile must run here too — or a rebuild that happens to be
        // structurally identical (every RefreshDom from a click handler that
        // only flips a bool) silently skips it. That is exactly how the
        // continuity test first failed: passes 3 and 4 took this exit, the
        // manager was never told the popup was still open / now closed, and
        // the diff the backend reads went stale.
        reconcile_transient_windows(layout_window, current_window_state);
        return Ok(LayoutRegenerateResult::LayoutChanged);
    }
    // 1.45. DIFF FIRST, step 1: A REBUILD THAT CHANGED NOTHING BUT TEXTS.
    //
    // The fingerprints of this build against the last one name the nodes that differ before
    // anything is styled. When every one of them is a text whose characters changed and nothing
    // else did (`azul_core::diff::texts_alone_changed`: the same tree, the same nodes, the same
    // styles), the retained StyledDom is still the styled DOM of this build but for those
    // characters: no selector reads them, so its cascade stands. The texts are written onto
    // it and it is laid out again, the solver told which nodes moved - instead of the cascade
    // of every node, the reconciliation with its copies and the equivalence walk, all to learn
    // that a counter went from 41 to 42.
    //
    // What a full rebuild would do beyond that, and this path does not, keeps it off: a text
    // with a handler (the reconciliation tells an `Update` handler), a localizable text (the
    // translation pass), a node that declares `animation: move` (the reconciliation slides
    // it). `AZ_DIFF_FIRST=0` turns the path off.
    let changed_texts: Option<Vec<usize>> = match (
        &precascade,
        layout_window.last_dom_fingerprints.as_ref(),
    ) {
        (Some((fp, _)), Some(prev))
            if layout_window.switches.diff_first_step(azul_layout::window::DiffFirstStep::Text)
                && !theme_rebuild
                && !csd_changed_precheck
                && !safe_area_moved_precheck
                && fp.style_root == prev.style_root =>
        {
            azul_core::diff::texts_alone_changed(prev, fp)
        }
        _ => None,
    };
    let texts_adoptable = changed_texts.as_ref().is_some_and(|changed| {
        layout_window
            .layout_results
            .get(&azul_core::dom::DomId::ROOT_ID)
            .is_some_and(|lr| {
                let retained = lr.styled_dom.node_data.as_ref();
                precascade
                    .as_ref()
                    .is_some_and(|(fp, _)| retained.len() == fp.structure.len())
                    && azul_core::diff::fresh_texts_are_adoptable(retained, &user_dom, changed)
                    && !azul_layout::window::styled_dom_declares_a_move(&lr.styled_dom)
            })
    });
    if !texts_adoptable {
        phases.refused("texts", || {
            let kept = layout_window
                .layout_results
                .get(&azul_core::dom::DomId::ROOT_ID)
                .map(|lr| lr.styled_dom.node_data.as_ref().len());
            let built = precascade.as_ref().map(|(fp, _)| fp.structure.len());
            match &changed_texts {
                None => match (&precascade, layout_window.last_dom_fingerprints.as_ref()) {
                    (Some((fp, _)), Some(before))
                        if fp.structure_root == before.structure_root
                            && fp.style_root == before.style_root =>
                    {
                        "the builds read alike".to_string()
                    }
                    _ => "more than texts changed, or the step is off, or the window's context moved with the rebuild"
                        .to_string(),
                },
                Some(_) if kept != built => format!(
                    "the kept DOM holds {kept:?} nodes against the build's {built:?} (a window frame the engine draws, or an icon that resolves to several nodes, is added after the build)"
                ),
                Some(changed) => format!(
                    "{} texts changed; one has a handler or is localizable, or a node declares a move",
                    changed.len()
                ),
            }
        });
    }
    if let (true, Some(changed)) = (texts_adoptable, changed_texts) {
        let _span_texts = azul_layout::probe::Probe::span("regen_texts_only");
        let (fp, transfers) = precascade.expect("a diff of two builds has this build's");
        log_debug!(
            LogCategory::Layout,
            "[regenerate_layout] only texts changed ({} nodes) - keeping the cascade",
            changed.len()
        );
        phases.mark("texts_only");

        let mut old_result = layout_window
            .layout_results
            .remove(&azul_core::dom::DomId::ROOT_ID)
            .expect("checked by texts_adoptable");
        let mut retained = core::mem::take(&mut old_result.styled_dom);
        // The rest of the old result goes before the pass: its hold on the layout tree would
        // make the solver copy the tree to write it.
        drop(old_result);

        // The values every build makes anew, as the pre-cascade skip carries them.
        let repointing =
            azul_core::diff::adopt_fresh_payloads(retained.node_data.as_mut(), &transfers);
        layout_window.repoint_merged_datasets(&repointing);
        azul_core::diff::adopt_fresh_texts(retained.node_data.as_mut(), &user_dom, &changed);
        // A carry can give a node a marker (carried, never compared): the lists the DOM
        // derives from its node data are made again (A6-18b).
        retained.rebuild_derived_node_lists();

        // The runtime states, as the pre-cascade skip writes them: a cascade only for a state
        // that came with this call.
        let states_before: Vec<_> = retained
            .styled_nodes
            .as_ref()
            .iter()
            .map(|n| n.styled_node_state.clone())
            .collect();
        let mut retained = raise_runtime_states(retained, layout_window, current_window_state);
        let states_changed = retained
            .styled_nodes
            .as_ref()
            .iter()
            .map(|n| &n.styled_node_state)
            .ne(states_before.iter());
        let drag_state_raised = retained.styled_nodes.as_ref().iter().any(|n| {
            n.styled_node_state.dragging || n.styled_node_state.drag_over
        });
        if states_changed || drag_state_raised {
            let _ = retained.restyle_for_raised_states();
        }

        // The diff, handed to the solver: a node is clean when it and its ancestors are what
        // they were. Not when a state came with the rebuild: the solver reads the states of
        // the nodes it fingerprints, and this diff does not know them. And not when a
        // callback WROTE the kept DOM since its last pass (`set_css_property`,
        // `set_node_style`: `dom_written_since_its_pass`): the diff compares the app's two
        // builds, the solver would take over a fingerprint from before the write for a node
        // the diff calls clean, and the written style was never laid out - a slider's thumb
        // stopped following the pointer.
        if !states_changed && !written_since_its_pass {
            let n = retained.node_data.as_ref().len();
            let hierarchy = retained.node_hierarchy.as_container();
            let mut clean = vec![true; n];
            for index in &changed {
                if let Some(flag) = clean.get_mut(*index) {
                    *flag = false;
                }
            }
            for i in 0..n {
                let parent_clean = hierarchy
                    .get(azul_core::id::NodeId::new(i))
                    .and_then(|h| h.parent_id())
                    .map_or(true, |p| clean.get(p.index()).copied().unwrap_or(false));
                clean[i] = clean[i] && parent_clean;
            }
            layout_window.layout_cache.dom_diff_clean = Some(clean);
        }
        layout_window.last_dom_fingerprints = Some(fp);

        azul_layout::probe::emit_phase_heap("before_layout_dl");
        phases.mark("before_layout_dl_texts_only");
        // A new generation, as on every path the layout callback ran on.
        layout_window
            .layout_new_generation(
                retained,
                current_window_state,
                renderer_resources,
                &ExternalSystemCallbacks::rust_internal(),
                debug_messages,
            )
            .map_err(|e| format!("Layout error: {:?}", e))?;
        azul_layout::probe::emit_phase_heap("after_layout_and_dl");
        phases.mark("after_layout_and_dl");
        if font_gate_pending {
            report_font_waits(layout_window, startup);
        }
        layout_window.current_window_state = current_window_state.clone();
        publish_scroll_state(layout_window);

        log_debug!(
            LogCategory::Layout,
            "[regenerate_layout] COMPLETE (texts only, the cascade kept)"
        );
        phases.mark("end_texts_only");
        phases.took("texts", || format!("{} nodes", changed.len()));
        phases.report();
        reconcile_transient_windows(layout_window, current_window_state);
        return Ok(LayoutRegenerateResult::LayoutChanged);
    }
    // 1.46. DIFF FIRST, step "nodes": A REBUILD THAT CHANGED NODES WHERE THEY STAND.
    //
    // The fingerprints say the tree is the tree it was and every attached sheet is what it was
    // (`azul_core::diff::same_tree_changes`), and name the nodes whose own data moved: a
    // class, an id, an attribute, an inline style, a flag, a text. When each of them is still
    // the node it was (`changed_nodes_are_adoptable`: the reconciliation of a full rebuild
    // would pair it with the node at its place and owe it nothing but a restyle), the retained
    // StyledDom is kept: the fresh payloads are carried as the pre-cascade skip carries them,
    // the changed nodes are written onto it, and it is styled again where it stands
    // (`LayoutWindow::restyle_rebuilt_nodes`), which stages the CSS diff the layout takes -
    // instead of flattening and cascading a new DOM, reconciling it against a copy of the old
    // one, cascading it a second time under its states and comparing the two node by node.
    //
    // Not when the window's context moved with the rebuild (its size, its theme): the fresh
    // DOM would be cascaded under the new one. `AZ_DIFF_FIRST` without `nodes` turns the path
    // off; without `style` the restyle is the whole cascade.
    let changed_nodes: Option<Vec<usize>> = match (
        &precascade,
        layout_window.last_dom_fingerprints.as_ref(),
    ) {
        (Some((fp, _)), Some(prev))
            if layout_window.switches.diff_first_step(azul_layout::window::DiffFirstStep::Nodes)
                && !theme_rebuild
                && !csd_changed_precheck
                && !theme_changed_precheck
                && !window_size_changed_precheck
                && !safe_area_moved_precheck
                // With the step `text` off, a rebuild of texts alone takes the full path.
                && (layout_window.switches.diff_first_step(
                    azul_layout::window::DiffFirstStep::Text,
                ) || azul_core::diff::texts_alone_changed(prev, fp).is_none()) =>
        {
            azul_core::diff::same_tree_changes(prev, fp)
        }
        _ => None,
    };
    let nodes_adoptable = changed_nodes.as_ref().is_some_and(|changed| {
        layout_window
            .layout_results
            .get(&azul_core::dom::DomId::ROOT_ID)
            .is_some_and(|lr| {
                let retained = lr.styled_dom.node_data.as_ref();
                precascade
                    .as_ref()
                    .is_some_and(|(fp, _)| retained.len() == fp.structure.len())
                    && azul_core::diff::changed_nodes_are_adoptable(
                        retained,
                        &user_dom,
                        changed,
                        layout_window.node_identity,
                    )
                    && layout_window.rebuild_can_restyle_in_place(&lr.styled_dom, changed)
            })
    });
    if !nodes_adoptable {
        phases.refused("nodes", || {
            if theme_rebuild
                || csd_changed_precheck
                || theme_changed_precheck
                || window_size_changed_precheck
                || safe_area_moved_precheck
            {
                return "the window's context moved with the rebuild (theme, decorations, size or safe area)"
                    .to_string();
            }
            let retained = layout_window
                .layout_results
                .get(&azul_core::dom::DomId::ROOT_ID)
                .map(|lr| lr.styled_dom.node_data.as_ref());
            let built = precascade.as_ref().map(|(fp, _)| fp.structure.len());
            match &changed_nodes {
                None => match (&precascade, layout_window.last_dom_fingerprints.as_ref()) {
                    (Some((fp, _)), Some(before)) => format!(
                        "not a change of nodes where they stand (or the step is off): {}",
                        azul_core::diff::describe_difference(before, fp)
                    ),
                    _ => "no build before this one".to_string(),
                },
                Some(_) if retained.map(<[_]>::len) != built => format!(
                    "the kept DOM holds {:?} nodes against the build's {built:?} (a window frame the engine draws, or an icon that resolves to several nodes, is added after the build)",
                    retained.map(<[_]>::len)
                ),
                Some(changed) => match retained.and_then(|retained| {
                    azul_core::diff::first_node_not_adoptable(
                        retained,
                        &user_dom,
                        changed,
                        layout_window.node_identity,
                    )
                }) {
                    Some((index, why)) => {
                        let node = layout_window
                            .layout_results
                            .get(&azul_core::dom::DomId::ROOT_ID)
                            .map_or_else(
                                || format!("node {index}"),
                                |lr| azul_layout::dom_lint::describe_node(
                                    &lr.styled_dom,
                                    azul_core::id::NodeId::new(index),
                                ),
                            );
                        format!(
                            "{} nodes changed where they stand, but {node} cannot be written there: {why}",
                            changed.len()
                        )
                    }
                    None => format!(
                        "{} nodes changed where they stand, but the kept DOM cannot be restyled in place (an animation or a declared move, generated content, a flora theme)",
                        changed.len()
                    ),
                },
            }
        });
    }
    if let (true, Some(changed)) = (nodes_adoptable, changed_nodes) {
        let _span_nodes = azul_layout::probe::Probe::span("regen_nodes_changed");
        let (fp, transfers) = precascade.expect("a diff of two builds has this build's");
        log_debug!(
            LogCategory::Layout,
            "[regenerate_layout] {} nodes changed where they stand - keeping the styled DOM",
            changed.len()
        );
        phases.mark("nodes_changed");

        let mut old_result = layout_window
            .layout_results
            .remove(&azul_core::dom::DomId::ROOT_ID)
            .expect("checked by nodes_adoptable");
        let mut retained = core::mem::take(&mut old_result.styled_dom);
        // The rest of the old result goes before the pass: its hold on the layout tree would
        // make the solver copy the tree to write it.
        drop(old_result);
        // Step `wlist`: the cascade epoch the kept DOM stands at before anything below
        // styles it - the state the window's display list has to be built from for the
        // nodes named further down to be all that moved since.
        let epoch_before_restyle = retained.get_css_property_cache().cascade_epoch;

        // The values every build makes anew, as the pre-cascade skip carries them, and then
        // the changed nodes themselves (each keeps what was just carried onto its place).
        let repointing =
            azul_core::diff::adopt_fresh_payloads(retained.node_data.as_mut(), &transfers);
        layout_window.repoint_merged_datasets(&repointing);
        let replaced =
            azul_core::diff::adopt_changed_nodes(retained.node_data.as_mut(), &user_dom, &changed);
        // The carry can give a node a marker, a written node another tab index: the lists the
        // DOM derives from its node data are made again (A6-18b's rule for a kept DOM).
        retained.rebuild_derived_node_lists();

        // The runtime states, as the pre-cascade skip writes them. The restyle below runs
        // under them; a state that came with this call needs the whole cascade (a rule may
        // name it left of its subject), which is also what the restyle is without `style`.
        let states_before: Vec<azul_core::styled_dom::StyledNodeState> = retained
            .styled_nodes
            .as_ref()
            .iter()
            .map(|n| n.styled_node_state)
            .collect();
        let mut retained = raise_runtime_states(retained, layout_window, current_window_state);
        let states_changed = retained
            .styled_nodes
            .as_ref()
            .iter()
            .map(|n| &n.styled_node_state)
            .ne(states_before.iter());
        let drag_state_raised = retained.styled_nodes.as_ref().iter().any(|n| {
            n.styled_node_state.dragging || n.styled_node_state.drag_over
        });
        let reuse_styles =
            layout_window.switches.diff_first_step(azul_layout::window::DiffFirstStep::Style)
                && !states_changed
                && !drag_state_raised;
        let (reached, over_the_nodes) = layout_window.restyle_rebuilt_nodes(
            &mut retained,
            &replaced,
            &states_before,
            reuse_styles,
        );

        // The diff, handed to the solver: a node the changes do not reach is what it was.
        // Not when a state came with the rebuild: the solver reads the states of the nodes it
        // fingerprints, and this diff does not know them. Nor when a callback wrote the kept
        // DOM since its last pass (see exit 1.45).
        if !states_changed && !written_since_its_pass {
            layout_window.layout_cache.dom_diff_clean =
                Some(reached.iter().map(|reached| !*reached).collect());
        }
        // Step `wlist`: ... and for the window's display list, the nodes the cascade ran
        // for (`solver3::cache::CascadedSince`: the pass patches its list around them where
        // the tree kept its shape, instead of emitting the whole list because the cascade
        // epoch moved). Under the conditions of the flags above, and only where the cascade
        // ran for the reached nodes alone; anything a pass that never ran left is void.
        let across_trees = layout_window
            .switches
            .diff_first_step(azul_layout::window::DiffFirstStep::TreeList);
        layout_window.layout_cache.cascaded_since_list = (over_the_nodes
            && !states_changed
            && !written_since_its_pass
            && layout_window.switches.diff_first_step(
                azul_layout::window::DiffFirstStep::WindowList,
            ))
        .then(|| azul_layout::solver3::cache::CascadedSince {
            from_epoch: epoch_before_restyle,
            to_epoch: retained.get_css_property_cache().cascade_epoch,
            nodes: reached
                .iter()
                .enumerate()
                .filter(|(_, reached)| **reached)
                .map(|(index, _)| azul_core::id::NodeId::new(index))
                .collect(),
            across_trees,
        });
        layout_window.last_dom_fingerprints = Some(fp);

        azul_layout::probe::emit_phase_heap("before_layout_dl");
        phases.mark("before_layout_dl_nodes_changed");
        // A new generation, as on every path the layout callback ran on.
        layout_window
            .layout_new_generation(
                retained,
                current_window_state,
                renderer_resources,
                &ExternalSystemCallbacks::rust_internal(),
                debug_messages,
            )
            .map_err(|e| format!("Layout error: {:?}", e))?;
        azul_layout::probe::emit_phase_heap("after_layout_and_dl");
        phases.mark("after_layout_and_dl");
        if font_gate_pending {
            report_font_waits(layout_window, startup);
        }
        layout_window.current_window_state = current_window_state.clone();
        publish_scroll_state(layout_window);

        log_debug!(
            LogCategory::Layout,
            "[regenerate_layout] COMPLETE (nodes changed, the styled DOM kept)"
        );
        phases.mark("end_nodes_changed");
        phases.took("nodes", || {
            format!(
                "{} nodes changed where they stand, {} reached by the restyle",
                changed.len(),
                reached.iter().filter(|reached| **reached).count()
            )
        });
        phases.report();
        reconcile_transient_windows(layout_window, current_window_state);
        return Ok(LayoutRegenerateResult::LayoutChanged);
    }
    let prev_dom_fingerprints = layout_window.last_dom_fingerprints.take();
    if let Some((fp, _)) = &precascade {
        // Full produce ahead — record what we are about to adopt.
        layout_window.last_dom_fingerprints = Some(fp.clone());
    }
    phases.mark("precascade_full");

    // 1.5. Flatten recursive Dom → StyledDom (single deferred cascade pass)
    //
    // The user callback now returns a recursive `Dom` with CSS attached via `.with_css()`
    // (@scope-like). We collect all CSS objects, flatten the tree, and run a single cascade
    // pass. E2E `mount` override: replace the app's DOM wholesale with the test's
    // inline XML+CSS document (reusing the existing XML→StyledDom parser).
    //
    // `style_user_dom` is the cascade AND the icon resolution that has to
    // precede it — see `LayoutWindow::style_user_dom`. It is a method on the
    // window rather than two calls here so that the OTHER producer of a user
    // DOM, a VirtualView callback deep inside layout, resolves icons too.

    // 1.47. DIFF FIRST, step "tree": A REBUILD THAT CHANGED THE TREE.
    //
    // A node came, went or moved, or a sheet hung on a node changed: the exits above do not
    // answer for it. Such a rebuild is RECONCILED BEFORE IT IS STYLED: the fresh `Dom` is
    // flattened without a cascade (`LayoutWindow::flatten_user_dom_for`), the engine's
    // reconciliation pairs its nodes with the tree before and moves the states over
    // (`begin_reconciliation_before_styling`), the runtime states are raised on the new
    // tree, and the cascade runs ONCE, under them, for the nodes that are not what they were
    // (`style_reconciled_dom`) - where the path below cascades every node at rest, reconciles
    // against a copy of the old arena, raises the states and cascades a second time when a
    // rule reads one.
    //
    // Decided here by what is known before anything is styled; the reconciliation itself
    // says no where it needs both cascades (an `animation`, an exit, another selector
    // context), and the tree is then styled in full and reconciled as below. Not for a
    // theme or rice rebuild (another sheet over the same nodes), nor where decorations are
    // injected into the styled tree. `AZ_DIFF_FIRST` without `tree` turns it off.
    let reconciles_first = layout_window.switches.diff_first_step(
        azul_layout::window::DiffFirstStep::Tree,
    ) && precascade.is_some()
        && prev_dom_fingerprints.is_some()
        && !theme_rebuild
        && !csd_changed_precheck
        && matches!(
            csd::csd_injection_for(
                current_window_state.flags.has_decorations,
                current_window_state.flags.decorations,
            ),
            csd::CsdInjection::None
        )
        && layout_window
            .layout_results
            .contains_key(&azul_core::dom::DomId::ROOT_ID);

    let e2e_mount_xml = layout_window.e2e_mount.xml().map(str::to_string);
    let e2e_mount_dirty = layout_window.e2e_mount.take_dirty();
    // Whether the tree comes out of ONE cascade over the app's `Dom` (not a mounted document,
    // not a tree kept from an earlier mount): see the recompute below.
    let mut styled_by_one_cascade = false;
    let span_style = azul_layout::probe::Probe::span("regen_style_user_dom");
    let mut user_styled_dom = match e2e_mount_xml {
        Some(xml) => {
            let must_reparse = e2e_mount_dirty;
            let existing = (!must_reparse)
                .then(|| {
                    layout_window
                        .layout_results
                        .get(&azul_core::dom::DomId { inner: 0 })
                        .map(|lr| lr.styled_dom.clone())
                })
                .flatten();
            match existing {
                // Keep the already-mounted DOM (with any debug DOM mutations
                // applied to it) instead of rebuilding it from the XML.
                Some(styled) => styled,
                // With THIS window's form-control memory: the document's
                // replaced controls report their values to its forms, and a
                // re-mount (a theme switch) keeps what the user gave them.
                None => match layout_window.style_xml_document(&xml, icon_provider, system_style) {
                    Ok(styled) => {
                        // The mount's virtual views (`mount`'s `virtual_views`), in
                        // this document as in every one the mount parses. (A build
                        // without the E2E engine has no `mount` and so no views.)
                        #[cfg(any(feature = "debug-server", feature = "e2e-scripting"))]
                        let styled = {
                            let mut styled = styled;
                            debug_server::apply_mount_views(layout_window, &mut styled);
                            styled
                        };
                        log_debug!(
                            LogCategory::Layout,
                            "[regenerate_layout] using E2E mount override ({} bytes of XML)",
                            xml.len()
                        );
                        styled
                    }
                    Err(e) => {
                        crate::log_error!(
                            LogCategory::Layout,
                            "[regenerate_layout] E2E mount XML failed to parse: {e:?} — falling \
                             back to the app DOM"
                        );
                        layout_window.style_user_dom_for(user_dom, current_window_state)
                    }
                },
            }
        }
        // `_for`: cascaded under the context THIS pass installs, so a DOM
        // built for a dark window is dark from its first cascade (the plain
        // `style_user_dom` styles for the previous pass's state).
        None => {
            styled_by_one_cascade = true;
            if reconciles_first {
                // Unstyled: the cascade follows the reconciliation (step "tree").
                layout_window.flatten_user_dom_for(user_dom, current_window_state)
            } else {
                layout_window.style_user_dom_for(user_dom, current_window_state)
            }
        }
    };
    // The rice listing, once per (re)load of the rice (`azul_css::rice`): the
    // theme chain, every file with its priority and version, live versus
    // inert rules under THIS window's context - at info level, so `AZ_DEBUG`
    // shows it. Its warnings (a file ignored by its `azul:` key, a dropped
    // remote url, a failed `requires`) are warnings.
    if let Some(status) = azul_css::rice::take_pending_status(
        &layout_window.dynamic_selector_context(current_window_state),
    ) {
        log_info!(LogCategory::Layout, "[rice] {}", status.to_report());
        for warning in status.warnings.iter() {
            crate::plog_warn!("[rice] {}", warning.as_str());
        }
    }
    drop(span_style);
    azul_layout::probe::emit_phase_heap("after_create_from_dom");
    phases.mark("after_create_from_dom");

    // 3. Conditionally inject Client-Side Decorations (CSD)
    //
    // IMPORTANT: CSD injection MUST happen BEFORE state migration (step 3.5)
    // and manager updates (step 3.6). The old layout_result.styled_dom contains
    // the full DOM *with* the titlebar from the previous frame. If we reconcile
    // old-DOM-with-titlebar vs new-DOM-without-titlebar, the node_moves will be
    // wrong (all user NodeIds would be off by the titlebar node count). By
    // injecting the titlebar first, both old and new DOMs have matching structure
    // and reconciliation produces correct node mappings.
    //
    // WHICH injection applies is `csd::csd_injection_for` and nothing else —
    // the same function the pre-cascade skip consults above, so the skip can
    // never disagree with what this match would have built.
    //
    // Each arm also says what the decorations azul draws leave the content
    // of the title bar (`LayoutWindow::drawn_titlebar`, read by
    // `env(titlebar-area-*)`): nothing under a bar drawn above the content,
    // the room the overlaid controls take, and nothing to say where azul
    // draws none - the frame's own measure or the desktop's metrics apply.
    let span_csd = azul_layout::probe::Probe::span("regen_csd");
    let injection = csd::csd_injection_for(
        current_window_state.flags.has_decorations,
        current_window_state.flags.decorations,
    );
    // Every injection appends a styled tree to the user's (`append_child`).
    let decorations_appended = !matches!(injection, csd::CsdInjection::None);
    let mut styled_dom = match injection {
        csd::CsdInjection::Titlebar => {
            layout_window.drawn_titlebar = azul_css::system::TitlebarReport::NoArea;
            log_debug!(
                LogCategory::Layout,
                "[regenerate_layout] Injecting CSD decorations"
            );
            csd::wrap_user_dom_with_decorations(
                user_styled_dom,
                &current_window_state.title,
                true,         // inject titlebar
                system_style, // pass SystemStyle for native look
                icon_provider,
            )
        }
        csd::CsdInjection::SoftwareTitleOnly => {
            // Auto-inject a Titlebar at the top of the user's DOM.
            // The titlebar is a regular layout widget with DragStart/Drag/DoubleClick
            // callbacks — no special event-system hooks required.
            //
            // The platform gate (macOS only) and why it is that way live on
            // `csd::auto_injects_software_titlebar`. (Apps wanting fully custom
            // chrome should use `WindowDecorations::None` + `has_decorations` →
            // full CSD with buttons.)
            log_debug!(
                LogCategory::Layout,
                "[regenerate_layout] Auto-injecting Titlebar (NoTitleAutoInject)"
            );
            layout_window.drawn_titlebar = azul_css::system::TitlebarReport::NoArea;
            inject_software_titlebar(
                layout_window,
                user_styled_dom,
                &current_window_state.title,
                system_style,
            )
        }
        csd::CsdInjection::ControlsOnly => {
            // `NoTitle` promised controls without a title, and this platform's
            // frame cannot give them: draw them over the app's own chrome
            // rather than leave the window with no way to close it.
            log_debug!(
                LogCategory::Layout,
                "[regenerate_layout] Overlaying window controls (NoTitle)"
            );
            let controls = csd::create_controls_only_styled_dom(system_style, icon_provider);
            let drawn = csd::drawn_controls_titlebar(
                layout_window,
                &controls,
                current_window_state.size.dimensions,
            );
            layout_window.drawn_titlebar = drawn;
            csd::overlay_window_controls(user_styled_dom, controls)
        }
        csd::CsdInjection::None => {
            layout_window.drawn_titlebar = azul_css::system::TitlebarReport::Unmeasured;
            user_styled_dom
        }
    };
    azul_layout::probe::emit_phase_heap("after_csd");
    phases.mark("after_csd");

    // 3.4. Re-compute inheritance and compact cache on the composed tree.
    //
    // The user's layout callback may have merged multiple StyledDom subtrees via
    // append_child(). Each subtree was independently styled (restyle → apply_ua_css
    // → compute_inherited_values → build_compact_cache), but append_child() only
    // concatenates the CSS caches — it does NOT re-run inheritance or rebuild the
    // compact cache. This causes two correctness bugs:
    //
    //   1. Inherited properties (color, font-size, direction) from parent nodes do not flow into
    //      appended child subtrees.
    //   2. The compact cache entries from child subtrees are stale — they reflect the child's
    //      isolated cascade, not the composed tree with parent overrides.
    //
    // Additionally, CSD injection (step 3) may have prepended titlebar nodes via
    // another append_child(), further invalidating the cache.
    //
    // Re-running inheritance + compact cache rebuild on the fully composed tree
    // fixes both issues. Cost: one extra O(n) pass — acceptable for correctness.
    //
    // Only for a COMPOSED tree. The app's `Dom`, styled by the one cascade above with
    // nothing appended to it, has its inheritance and its compact cache from that cascade:
    // building both a second time was a whole pass over every node of the window's DOM on
    // every rebuild, to arrive at what was there.
    // And for a tree that says so itself (`needs_recompute_after_append`: set by every
    // `append_child`, cleared by the recompute): an append the two facts above do not know.
    if !styled_by_one_cascade
        || decorations_appended
        || styled_dom.needs_recompute_after_append()
    {
        styled_dom.recompute_inheritance_and_compact_cache();
    }
    drop(span_csd);
    azul_layout::probe::emit_phase_heap("after_recompute_cache");
    phases.mark("after_recompute_cache");

    // 3.5. STATE MIGRATION: Transfer heavy resources from old DOM to new DOM
    // This allows components like video players to preserve their decoder handles
    // across frame updates without polluting the application data model.
    //
    // ALSO: Update FocusManager, ScrollManager, etc. with new NodeIds!
    // The node_moves tell us: old NodeId X is now new NodeId Y
    //
    // NOTE: This runs AFTER CSD injection so that both old and new DOMs have
    // matching structure (both include titlebar nodes). This ensures reconciliation
    // produces correct node mappings and manager NodeIds are not invalidated by
    // a subsequent titlebar injection shifting all indices.
    // Old DOM (previous frame). On the INITIAL render there is no previous
    // layout result yet — diff against an EMPTY old DOM so every node counts as
    // newly-mounted (InitialMount). That is what makes first-frame AfterMount
    // callbacks fire (e.g. the MapWidget's tile-fetch kickoff, camera/mic/video
    // capture threads). Previously the whole reconcile pass was gated on an
    // existing old layout, so frame 0 was skipped and AfterMount NEVER fired for
    // an app whose first DOM already contains the widget — only the synthetic
    // empty→full path (headless_lifecycle test) ever exercised it.
    // ONE reconciliation, the engine's (`LayoutWindow::begin_reconciliation`,
    // completed by `finish_reconciliation` after the solve): the diff, the
    // state transfer, the runtime-override migration, the NodeId remap, the
    // CSS transitions a changed property starts, and a departing node's exit
    // animation (kept as a zombie). This shell used to hand-roll its own
    // reconcile with the FLIP moves only, so in the real app nothing entered,
    // left or tweened on a rebuild - that only ever ran in the E2E runner.
    let span_reconcile = azul_layout::probe::Probe::span("regen_begin_reconciliation");
    // Step "tree": the half that reads no style, on the unstyled tree. `None` where the
    // reconciliation needs both cascades: the tree is then styled in full, at rest, exactly
    // as `style_user_dom_for` styles it, and reconciled as every rebuild was.
    let reconciled_before_styling = if reconciles_first && styled_by_one_cascade {
        layout_window.begin_reconciliation_before_styling(
            azul_core::dom::DomId::ROOT_ID,
            &mut styled_dom,
            azul_core::task::Instant::now(),
        )
    } else {
        None
    };
    let reconciled_first = reconciled_before_styling.is_some();
    if !reconciled_first {
        phases.refused("tree", || {
            if reconciles_first {
                return format!(
                    "the reconciliation needs both cascades: {}",
                    layout_window.why_not_reconciled_before_styling(
                        azul_core::dom::DomId::ROOT_ID,
                        &styled_dom
                    )
                );
            }
            let mut why: Vec<&str> = Vec::new();
            if !layout_window
                .switches
                .diff_first_step(azul_layout::window::DiffFirstStep::Tree)
            {
                why.push("the step is off");
            }
            if precascade.is_none() {
                why.push("an e2e mount stands in for the app's DOM");
            }
            if prev_dom_fingerprints.is_none() {
                why.push("no build before this one");
            }
            if theme_rebuild {
                why.push("a theme or mode rebuild");
            }
            if csd_changed_precheck
                || !matches!(
                    csd::csd_injection_for(
                        current_window_state.flags.has_decorations,
                        current_window_state.flags.decorations,
                    ),
                    csd::CsdInjection::None
                )
            {
                why.push("decorations are injected");
            }
            if !layout_window
                .layout_results
                .contains_key(&azul_core::dom::DomId::ROOT_ID)
            {
                why.push("no layout before this one");
            }
            format!("not tried: {}", why.join(", "))
        });
    }
    let mut pending = match reconciled_before_styling {
        Some(pending) => pending,
        None => {
            if reconciles_first && styled_by_one_cascade {
                styled_dom.cascade_at_rest();
            }
            layout_window.begin_reconciliation(
                azul_core::dom::DomId::ROOT_ID,
                &mut styled_dom,
                azul_core::task::Instant::now(),
            )
        }
    };
    drop(span_reconcile);
    // A resize, a mode or an app-theme rebuild is no state change:
    // what it moves reflows in place (`RelayoutReason::animates_moves`).
    pending.animate_moves = relayout_reason.animates_moves();

    // `AZ_RECONCILE_DEBUG=1`: name every NEW node the reconcile could not
    // match to an old one (it is a fresh mount: state, focus and scroll on
    // its old counterpart are dropped). Diagnostic only.
    if settings.shell.reconcile_debug {
        let describe = |nd: &azul_core::dom::NodeData| {
            let classes: Vec<String> = nd
                .get_ids_and_classes()
                .as_ref()
                .iter()
                .map(|c| format!("{c:?}"))
                .collect();
            format!("{:?} {}", nd.get_node_type(), classes.join(" "))
        };
        let nodes = styled_dom.node_data.as_container();
        let unmatched: Vec<String> = pending
            .entered
            .iter()
            .filter_map(|n| nodes.get(*n).map(|nd| (n, nd)))
            .map(|(n, nd)| format!("#{} {}", n.index(), describe(nd)))
            .collect();
        // Whether the restyle diff could skip unchanged subtrees: it compares
        // every matched node property by property while the two trees'
        // dynamic contexts or global declarations differ.
        let (same_context, same_globals) = layout_window
            .layout_results
            .get(&azul_core::dom::DomId::ROOT_ID)
            .map_or((false, false), |old| {
                let (a, b) = (
                    &old.styled_dom.css_property_cache.ptr,
                    &styled_dom.css_property_cache.ptr,
                );
                (
                    a.dynamic_context == b.dynamic_context,
                    a.global_css_props == b.global_css_props,
                )
            });
        eprintln!(
            "[reconcile] {} compared, {} restyled, same context {same_context}, same globals \
             {same_globals}",
            pending.compared,
            pending.restyled.len()
        );
        eprintln!(
            "[reconcile] {} old -> {} new, {} matched, {} unmatched: {}",
            pending.old_node_data.len(),
            pending.new_node_count,
            pending.node_moves.len(),
            unmatched.len(),
            unmatched
                .iter()
                .take(60)
                .map(|u| u.chars().take(90).collect::<String>())
                .collect::<Vec<_>>()
                .join(" | ")
        );
    }

    // 3.7. QUEUE LIFECYCLE EVENTS FOR DISPATCH
    //
    // Mount / Update / Resize events target NEW NodeIds — they resolve
    // cleanly against the freshly-installed `layout_results` later in
    // the dispatch path.
    //
    // Unmount events are different: their `target.node` is an OLD NodeId
    // that does NOT exist in the new tree. By the time
    // `dispatch_events_propagated` runs, `layout_results` has already
    // been replaced by the new layout, so a NodeId-based lookup will
    // miss the BeforeUnmount callback. To keep that callback firing we
    // resolve it RIGHT HERE — while the OLD `old_node_data` slice is
    // still in scope — and stash a `(CoreCallbackData, SyntheticEvent)`
    // pair on the layout window. The dispatcher drains this side queue
    // and invokes the callbacks directly, bypassing the DOM lookup.
    let span_lifecycle = azul_layout::probe::Probe::span("regen_lifecycle_queue");
    for event in core::mem::take(&mut pending.events) {
        use azul_core::events::{ComponentEventFilter, EventFilter, EventType};
        if event.event_type == EventType::Unmount {
            let old_node_id = event
                .target
                .node
                .into_crate_internal()
                .map(|nid| nid.index());
            if let Some(idx) = old_node_id {
                if let Some(nd) = pending.old_node_data.get(idx) {
                    for cb in nd.get_callbacks().as_ref().iter() {
                        if matches!(
                            cb.event,
                            EventFilter::Component(ComponentEventFilter::BeforeUnmount)
                        ) {
                            layout_window
                                .pending_unmount_invocations
                                .push((cb.clone(), event.clone()));
                        }
                    }
                }
            }
        } else {
            layout_window.pending_lifecycle_events.push(event);
        }
    }

    // A FOCUSED node that the rebuild did not carry over loses its focus -
    // the arena index now denotes a different element - and it used to
    // lose it silently: a plain field write in `remap_node_ids`, no Blur,
    // no FocusLost, no line in the log. An app that commits a text field,
    // closes a popup or validates when a field loses focus heard nothing
    // at all, and the next thing it heard was the focus arriving
    // somewhere else.
    //
    // The callback lives on the OLD node, which is gone from the new tree
    // but still in `old_node_data` right here - the same reason
    // BeforeUnmount is resolved at this exact spot, through the same side
    // queue.
    let focus_lost = layout_window.focus_manager.take_focus_lost_to_unmount();
    let lost_primary_focus = !focus_lost.is_empty()
        && layout_window.focus_manager.get_focused_node().is_none();
    for lost in focus_lost {
        use azul_core::events::{
            EventData, EventFilter, EventSource, EventType, FocusEventFilter,
            SyntheticEvent,
        };
        let Some(idx) = lost.node.into_crate_internal().map(|n| n.index()) else {
            continue;
        };
        let Some(nd) = pending.old_node_data.get(idx) else {
            continue;
        };
        let blur = SyntheticEvent::new(
            EventType::Blur,
            EventSource::Lifecycle,
            lost,
            azul_core::task::Instant::now(),
            EventData::None,
        );
        for cb in nd.get_callbacks().as_ref().iter() {
            if matches!(cb.event, EventFilter::Focus(FocusEventFilter::FocusLost)) {
                layout_window
                    .pending_unmount_invocations
                    .push((cb.clone(), blur.clone()));
            }
        }
    }

    // A POPUP whose focused node this rebuild took away - a date grid turned
    // to another month: the focused day is gone - gives focus to the node
    // its new content asks it for (`autofocus`: the grid's Tab-stop day).
    // A popup cannot be Tabbed into from its parent, so a focus lost there
    // strands a keyboard user. Set here, before the runtime states are
    // applied below, so the first frame of the new content already shows
    // it. Nothing is focused when the content names no node: it did not say
    // where. (The popup's first focus is its autofocus pass, not this.)
    if lost_primary_focus && super::transient::mailbox_of(current_window_state).is_some() {
        let asked = styled_dom
            .node_data
            .as_container()
            .linear_iter()
            .find(|n| {
                styled_dom
                    .node_data
                    .as_container()
                    .get(*n)
                    .is_some_and(azul_core::dom::NodeData::has_autofocus)
            });
        if let Some(n) = asked {
            let node = azul_core::dom::DomNodeId {
                dom: azul_core::dom::DomId::ROOT_ID,
                node: azul_core::styled_dom::NodeHierarchyItemId::from_crate_internal(Some(n)),
            };
            log_debug!(
                LogCategory::Layout,
                "[regenerate_layout] popup focus lost to the rebuild: focusing {:?}",
                node
            );
            layout_window.focus_manager.set_focused_node(Some(node));
        }
    }
    // A node with `autofocus` that mounted with this rebuild takes the focus; every node
    // mounts on the window's first layout, so this is also "focus it when the window
    // opens". Set before the runtime states below, so the first frame of the new tree is
    // styled with it. A popup runs its own autofocus pass instead, which also carries the
    // keyboard modality the popup was opened with (`process_window_events`).
    if let Some(n) = pending.autofocus {
        if super::transient::mailbox_of(current_window_state).is_none() {
            layout_window.focus_mounted_autofocus(azul_core::dom::DomNodeId {
                dom: azul_core::dom::DomId::ROOT_ID,
                node: azul_core::styled_dom::NodeHierarchyItemId::from_crate_internal(Some(n)),
            });
        }
    }
    drop(span_lifecycle);
    azul_layout::probe::emit_phase_heap("after_state_migrate");
    phases.mark("after_state_migrate");

    // NOTE: dirty_text_nodes is NOT applied to the StyledDom here.
    // The V3 architecture has two paths:
    //   - Initial Layout Path: reads from StyledDom (committed state from layout callback)
    //   - Relayout Path: reads from dirty_text_nodes (optimistic edits in LayoutCache)
    // The DOM text is intentionally stale. After layout_and_generate_display_list
    // runs on the new DOM, update_text_cache_after_edit will be called for each
    // dirty_text_node to patch the LayoutCache with the edited content.
    // dirty_text_nodes keys are remapped by the reconciliation's remap_node_ids.

    log_debug!(
        LogCategory::Layout,
        "[regenerate_layout] StyledDom: {} nodes, {} hierarchy",
        styled_dom.styled_nodes.len(),
        styled_dom.node_hierarchy.len()
    );

    // 3.5 CRITICAL: Apply focus/hover/active states BEFORE layout
    // The layout callback creates a fresh StyledDom with default states (focused=false, etc.)
    // We need to synchronize the StyledNodeState with the current runtime state
    // (FocusManager.focused_node, mouse hover position, etc.) BEFORE the display list is generated
    let span_states = azul_layout::probe::Probe::span("regen_runtime_states");
    // Step "tree": the nodes of the new tree that are what they were, under the id they
    // had, with every ancestor (`LayoutWindow::style_reconciled_dom`).
    let mut kept_rows: Option<Vec<bool>> = None;
    // Step "tlist": the cascade epoch of the tree before, as its display list was built
    // from it (`solver3::cache::CascadedSince::from_epoch`), read before the new tree is
    // styled against it.
    let mut epoch_before_reconciled: Option<u64> = None;
    let mut styled_dom = if reconciled_first {
        // Step "tree": the managers name the new tree's nodes since the reconciliation.
        // The states go onto the unstyled tree and the cascade runs once, under them.
        let mut styled_dom = raise_runtime_states(styled_dom, layout_window, current_window_state);
        // The sheets hung on the nodes of both builds, where each build's fingerprints
        // number the nodes as its arena does (no node generated, resolved or injected).
        let old_nodes = layout_window
            .layout_results
            .get(&azul_core::dom::DomId::ROOT_ID)
            .map(|lr| lr.styled_dom.node_data.as_ref().len());
        let sheets = match (&prev_dom_fingerprints, &precascade) {
            (Some(prev), Some((fp, _)))
                if Some(prev.structure.len()) == old_nodes
                    && fp.structure.len() == styled_dom.node_data.as_ref().len() =>
            {
                Some((prev.sheets.as_slice(), fp.sheets.as_slice()))
            }
            _ => None,
        };
        epoch_before_reconciled = layout_window
            .layout_results
            .get(&azul_core::dom::DomId::ROOT_ID)
            .map(|lr| lr.styled_dom.get_css_property_cache().cascade_epoch);
        kept_rows = layout_window.style_reconciled_dom(
            azul_core::dom::DomId::ROOT_ID,
            &mut styled_dom,
            &mut pending,
            sheets,
        );
        styled_dom
    } else {
        apply_runtime_states_before_layout(styled_dom, layout_window, current_window_state)
    };
    drop(span_states);
    azul_layout::probe::emit_phase_heap("after_runtime_states");
    phases.mark("after_runtime_states");

    // 3.7 OPTIMIZATION: Check if the new DOM is structurally identical to the old DOM.
    // If so, we can skip the expensive layout pipeline (CSS cascade, flexbox, display list)
    // and reuse the layout from the previous frame. Only image callbacks need re-invocation
    // since their content (e.g. GL textures) may have changed.
    //
    // IMPORTANT: We must NOT skip layout when the window size changed, even if the DOM
    // structure is identical. Flexbox positions/sizes depend on the viewport dimensions,
    // so a resize invalidates all computed positions. Without this check, image callbacks
    // would receive stale bounds after a window resize.
    let window_size_changed = {
        let old_dims = layout_window.current_window_state.size.dimensions;
        let new_dims = current_window_state.size.dimensions;
        // Half a logical pixel — below this threshold, size differences are
        // subpixel rounding noise and do not warrant a full relayout.
        const SIZE_CHANGE_THRESHOLD: f32 = 0.5;
        (old_dims.width - new_dims.width).abs() > SIZE_CHANGE_THRESHOLD
            || (old_dims.height - new_dims.height).abs() > SIZE_CHANGE_THRESHOLD
    };

    // The equivalence check runs REGARDLESS of whether the size changed — it
    // used to be gated on `!window_size_changed`, which meant the one case
    // where the DOM is most likely identical (a pure resize) bypassed the
    // check and threw the fresh-but-identical DOM into a from-scratch layout.
    // The size decides what happens WITH the equivalence result (below), not
    // whether it is worth knowing.
    let span_equivalent = azul_layout::probe::Probe::span("regen_layout_equivalent");
    if let Some(old_layout_result) = layout_window
        .layout_results
        .get(&azul_core::dom::DomId::ROOT_ID)
    {
        if !theme_rebuild
            && azul_core::styled_dom::is_layout_equivalent(
                &old_layout_result.styled_dom,
                &styled_dom,
            )
        {
            log_debug!(
                LogCategory::Layout,
                "[regenerate_layout] DOM structurally unchanged \
                 (size_changed={window_size_changed})"
            );

            // The values every build makes anew go onto the retained DOM, as
            // the table of a node's fields says (`NodeField`): an image's
            // callback, the handlers, a view's callback and data, the menus,
            // the marker, and the datasets. `transfer_states` above merged
            // the fresh build's datasets with last frame's and re-pointed the
            // fresh handlers at the result, so copying both keeps the retained
            // node the unified one (a released slider stays released).
            {
                let fresh = styled_dom.node_data.as_ref();
                let retained = layout_window
                    .layout_results
                    .get_mut(&azul_core::dom::DomId::ROOT_ID)
                    .expect("layout_result must exist after get() succeeded");
                azul_core::diff::carry_fresh_values(retained.styled_dom.node_data.as_mut(), fresh);
                // The marker is carried, never compared (A6-18b).
                retained.styled_dom.rebuild_derived_node_lists();
            }

            if !window_size_changed && !safe_area_moved_precheck && !overlay_retires {
                // Same rule as the pre-cascade exit above: the DOM is
                // equivalent, the transferred datasets / VirtualView refanys
                // are not necessarily — re-invoke every view in place (all but a
                // view that states the version it was rendered for).
                layout_window.queue_virtual_view_reinvoke_after_rebuild();
                // And the caret an app asked for with this rebuild (the pre-cascade
                // exit above says why).
                let _ = layout_window.place_pending_caret_without_layout();
                log_debug!(
                    LogCategory::Layout,
                    "[regenerate_layout] COMPLETE (layout unchanged)"
                );
                azul_layout::probe::emit_phase_heap("end_unchanged");
                phases.mark("end_unchanged");
                phases.took(if reconciled_first { "tree" } else { "full" }, || {
                    "styled in full, the styled DOM read alike: the kept layout stands".to_string()
                });
                phases.report();
                // Same reason as the pre-cascade exit above: the popup set can
                // change while the tree does not.
                reconcile_transient_windows(layout_window, current_window_state);
                return Ok(LayoutRegenerateResult::LayoutUnchanged);
            }

            // R1 — THE EQUIVALENCE RESULT IS USED, NOT THROWN AWAY. The size
            // (or the safe area) changed, or the overlay retires what the app
            // acked, but the DOM did not, so the freshly-produced StyledDom
            // is DROPPED and the PREVIOUS one — the exact object solver3's
            // warm caches (shaping, intrinsic widths) were built against — is
            // re-laid-out at the new size below. Same-object identity makes
            // cache reconciliation trivial instead of heuristic. The fresh
            // DOM lost nothing in the swap: state migration COPIES from the
            // old result (`.to_vec()` clones), it does not drain it, and the
            // callback/image updates above were applied to the OLD dom.
            //
            // (This branch is rare by design: the resize fast path skips this
            // whole function unless a breakpoint crossed. It catches full
            // regenerations — breakpoint crossings, RefreshDom — that produced
            // an identical DOM while the size also moved.)
            if let Some(old_result) = layout_window
                .layout_results
                .remove(&azul_core::dom::DomId::ROOT_ID)
            {
                log_debug!(
                    LogCategory::Layout,
                    "[regenerate_layout] size changed, DOM equivalent — relaying out the PREVIOUS \
                     StyledDom (warm caches) at the new size"
                );
                styled_dom = old_result.styled_dom;
                // The flags of step "tree" describe the tree that was just dropped.
                kept_rows = None;
            }
        }
    }
    drop(span_equivalent);
    azul_layout::probe::emit_phase_heap("after_equivalence_check");
    phases.mark("after_equivalence_check");

    // GRANULAR DIFF (task #15b): the pre-cascade fingerprints name exactly
    // which pre-order nodes changed. Reconcile can skip re-hashing every
    // node whose SELF + ANCESTORS are unchanged on BOTH tiers (ancestors
    // matter: style changes inherit downward). Only when the flattened
    // node count matches the walk (CSD injection shifts NodeIds — those
    // windows skip the hint) — the diff then feeds solver3 instead of
    // being thrown away.
    //
    // A rebuild that was reconciled before it was styled (step "tree") knows the same of
    // its nodes from the reconciliation itself, whatever the node count: the nodes that
    // are what they were under the id they had. The layout takes the fingerprint each of
    // them had; with the count changed it used to hash every node again.
    // Not when a callback wrote the kept DOM since its last pass (`written_since_its_pass`):
    // these flags compare the two ARENAS, and a node the app now builds exactly as the
    // callback had written it reads alike in both while the layout's fingerprint of it is
    // from before the write.
    if let Some(clean) = kept_rows.take().filter(|clean| {
        !written_since_its_pass && clean.len() == styled_dom.node_data.as_ref().len()
    }) {
        // Step "tlist": ... and for the window's display list, the nodes that are NOT
        // flagged - every node the cascade ran for, every node that came or was
        // renumbered - between the epoch the tree before stood at and the one this tree
        // stands at (`solver3::cache::CascadedSince`): the pass patches its list around
        // them, across the changed tree where a node came or went.
        if let (Some(from_epoch), true) = (
            epoch_before_reconciled,
            layout_window
                .switches
                .diff_first_step(azul_layout::window::DiffFirstStep::TreeList),
        ) {
            layout_window.layout_cache.cascaded_since_list =
                Some(azul_layout::solver3::cache::CascadedSince {
                    from_epoch,
                    to_epoch: styled_dom.get_css_property_cache().cascade_epoch,
                    nodes: clean
                        .iter()
                        .enumerate()
                        .filter(|(_, clean)| !**clean)
                        .map(|(index, _)| azul_core::id::NodeId::new(index))
                        .collect(),
                    // The step that got us here is the one that lets the pass patch across.
                    across_trees: true,
                });
        }
        layout_window.layout_cache.dom_diff_clean = Some(clean);
    } else if let (Some((new_fp, _)), Some(prev_fp)) = (&precascade, &prev_dom_fingerprints) {
        let n = styled_dom.node_data.as_ref().len();
        if new_fp.structure.len() == n
            && prev_fp.structure.len() == n
            && new_fp.style.len() == n
            && prev_fp.style.len() == n
        {
            let hierarchy = styled_dom.node_hierarchy.as_container();
            let mut clean = vec![false; n];
            for i in 0..n {
                let self_clean = new_fp.structure[i] == prev_fp.structure[i]
                    && new_fp.style[i] == prev_fp.style[i];
                let parent_clean = hierarchy
                    .get(azul_core::id::NodeId::new(i))
                    .and_then(|h| h.parent_id())
                    .map_or(true, |p| clean.get(p.index()).copied().unwrap_or(false));
                clean[i] = self_clean && parent_clean;
            }
            layout_window.layout_cache.dom_diff_clean = Some(clean);
        }
    }

    // 4. Perform layout with solver3
    log_debug!(
        LogCategory::Layout,
        "[regenerate_layout] Calling layout_new_generation"
    );

    azul_layout::probe::emit_phase_heap("before_layout_dl");
    phases.mark("before_layout_dl");

    // The layout callback built `styled_dom` from the app's model: the one
    // pass that may retire acked text edits and drop a notified-but-ignored
    // structural edit (see `LayoutWindow::layout_new_generation`).
    layout_window
        .layout_new_generation(
            styled_dom,
            current_window_state,
            renderer_resources,
            &ExternalSystemCallbacks::rust_internal(),
            debug_messages,
        )
        .map_err(|e| format!("Layout error: {:?}", e))?;
    azul_layout::probe::emit_phase_heap("after_layout_and_dl");
    phases.mark("after_layout_and_dl");
    if font_gate_pending {
        report_font_waits(layout_window, startup);
    }

    // CRITICAL: Update layout_window's cached window state so the next
    // regenerate_layout correctly detects size changes.  Without this,
    // resizing back to the original dimensions would be a no-op because
    // the stale layout_window.current_window_state still held the old size.
    layout_window.current_window_state = current_window_state.clone();

    // Overlay text (in-flight edits) is re-applied by the layout funnel
    // itself (`LayoutWindow::layout_and_generate_display_list`), once, on
    // every path — not here.

    log_debug!(
        LogCategory::Layout,
        "[regenerate_layout] Layout completed, {} DOMs",
        layout_window.layout_results.len()
    );

    // 5b. COMPLETE THE RECONCILIATION ("Last" is now solved): FLIP moves,
    // enter animations (every entering node that declares one, the first
    // frame included), and the zombies' rects.
    let span_finish = azul_layout::probe::Probe::span("regen_finish_reconciliation");
    layout_window.finish_reconciliation(azul_core::dom::DomId::ROOT_ID, &pending);
    drop(span_finish);

    // 5. + 6. Register scrollable nodes / scrollbar states, then sync the
    // scrollbar fade opacities that follow from them.
    publish_scroll_state(layout_window);

    // 7. Permission diff — scan the styled DOM for permission-bearing
    // NodeTypes (GeolocationProbe / CameraPreview / SensorProbe / …) and
    // refresh the refcount on PermissionManager. Subscribe / Release diff
    // events accumulate in the manager's queue; the platform shell drains
    // and dispatches them via `crate::desktop::extra::permission::apply_diff_events`.
    //
    // Today the only permission-bearing NodeType is GeolocationProbe (P3.1);
    // CameraPreview / SensorProbe land in P6 and just add arms here. A probe
    // in the tree subscribes Capability::Geolocation, so the platform backend
    // turns it into the OS location prompt. Snapshot the (capability, node)
    // pairs first so we don't hold a borrow on `layout_results` while the
    // diff mutates `permission_manager`.
    let span_capabilities = azul_layout::probe::Probe::span("regen_capability_walks");
    let mut wants_gamepad = false;
    let mut wants_sensors = false;
    let mut wants_hid = false;
    let permission_bearing: Vec<(
        azul_layout::managers::permission::Capability,
        azul_core::dom::DomNodeId,
    )> = {
        let mut pairs = Vec::new();
        for (dom_id, layout_result) in layout_window.layout_results.iter() {
            for (i, nd) in layout_result
                .styled_dom
                .node_data
                .as_ref()
                .iter()
                .enumerate()
            {
                if let azul_core::dom::NodeType::GeolocationProbe(_) = nd.get_node_type() {
                    pairs.push((
                        azul_layout::managers::permission::Capability::Geolocation,
                        azul_core::dom::DomNodeId {
                            dom: *dom_id,
                            node: Some(azul_core::dom::NodeId::new(i)).into(),
                        },
                    ));
                }
                // MWA-A1 arming signals: nodes listening for GamepadInput /
                // SensorChanged tell the capability pump which hardware
                // sources to poll — and whether its wake-up timer needs to
                // run at all (no listeners → no polling → no timer).
                for cb in nd.get_callbacks().as_ref().iter() {
                    use azul_core::events::{EventFilter, HoverEventFilter, WindowEventFilter};
                    match &cb.event {
                        EventFilter::Hover(HoverEventFilter::GamepadInput)
                        | EventFilter::Window(WindowEventFilter::GamepadInput) => {
                            wants_gamepad = true;
                        }
                        EventFilter::Hover(HoverEventFilter::SensorChanged)
                        | EventFilter::Window(WindowEventFilter::SensorChanged) => {
                            wants_sensors = true;
                        }
                        EventFilter::Window(WindowEventFilter::HidReport) => {
                            wants_hid = true;
                        }
                        _ => {}
                    }
                }
            }
        }
        pairs
    };
    layout_window
        .gamepad_manager
        .set_has_listeners(wants_gamepad);
    layout_window
        .sensor_manager
        .set_has_listeners(wants_sensors);
    layout_window.hid_manager.set_has_listeners(wants_hid);
    layout_window.permission_manager.diff_layout(|emit| {
        for (capability, node_id) in &permission_bearing {
            emit(*capability, *node_id);
        }
    });
    // Only what may ask the user now: a Subscribe waits for the user's next gesture (a probe in
    // the first DOM never asks at launch), one capability is asked per gesture, and a decided
    // capability (denied, restricted) is not asked again.
    let permission_events = layout_window.permission_manager.take_dispatchable();
    if !permission_events.is_empty() {
        crate::desktop::extra::permission::apply_diff_events(
            &permission_events,
            &layout_window.app_services.permission,
        );
    }

    // 7b. Geolocation diff — symmetric to the permission pass. Walks
    // every DOM in this window for `NodeType::GeolocationProbe` nodes
    // and feeds their configs to the manager. Subscribe / Release /
    // Reconfigure events emitted by the manager route through the
    // platform backend, which starts or stops the native
    // CLLocationManager / FusedLocationProviderClient / geoclue
    // subscription.
    {
        // Snapshot the configs first so we don't hold a borrow on
        // `layout_window.layout_results` while mutating
        // `layout_window.geolocation_manager`.
        let mut probe_configs: Vec<azul_core::geolocation::GeolocationProbeConfig> = Vec::new();
        for layout_result in layout_window.layout_results.values() {
            for nd in layout_result.styled_dom.node_data.as_ref().iter() {
                if let azul_core::dom::NodeType::GeolocationProbe(cfg) = nd.get_node_type() {
                    probe_configs.push(*cfg);
                }
            }
        }
        layout_window.geolocation_manager.diff_layout(|emit| {
            for cfg in &probe_configs {
                emit(*cfg);
            }
        });
    }
    // The same rule for the location prompt a Subscribe starts: after a user gesture, once.
    let geolocation_events = {
        let permissions = &mut layout_window.permission_manager;
        layout_window.geolocation_manager.take_admitted_events(|| {
            permissions.admit(azul_layout::managers::permission::Capability::Geolocation)
        })
    };
    if !geolocation_events.is_empty() {
        crate::desktop::extra::geolocation::apply_diff_events(
            &geolocation_events,
            &layout_window.app_services,
        );
    }
    drop(span_capabilities);

    // 7a / 7c–7f (async drains: permission results, geolocation fixes,
    // biometric availability + requests + results, keyring requests +
    // results) MOVED to shell2::common::capability_pump::pump() (MWA-A1).
    // They have nothing to do with layout — and living here meant an idle
    // app (blocked in WaitMessage / select / the NSApp loop) never drained
    // them at all. The pump runs at the top of every process_window_events
    // pass and on CAPABILITY_PUMP_TIMER_ID ticks; this function keeps only
    // the DOM-derived subscription diffs (steps 7 / 7b above + the
    // listener-flag walk), because subscriptions ARE a function of layout.

    // 7g. (PDF export is now the standalone headless `Pdf::from_dom` API in
    // dll::desktop::extra::pdf — no window-coupled per-frame export drain.)

    // (7h-pre sensor ensure/poll and 7i-pre gamepad ensure/poll moved into
    // capability_pump::pump(), gated on the listener flags computed above —
    // no listeners, no native subscription, no polling.)

    log_debug!(LogCategory::Layout, "[regenerate_layout] COMPLETE");
    azul_layout::probe::emit_phase_heap("end");
    phases.mark("end");
    phases.took(if reconciled_first { "tree" } else { "full" }, || {
        match &precascade {
            Some((fp, _)) => format!("{} nodes in the build", fp.structure.len()),
            None => String::new(),
        }
    });
    phases.report();

    // A focus parked before the FIRST layout (a create callback, most
    // commonly) is applied right after the layout that made it resolvable,
    // so the caret is seeded in this very frame instead of one event pass
    // later. The blink Timer lands in the engine's timer map; the OS blink
    // timer is armed by the next pass's FinalizePendingFocusChanges arm,
    // which on a desktop shell arrives with the window's first real event.
    // The e2e runner performs the same call at its layout tail (parity).
    if layout_window.focus_manager.has_deferred_focus_target() {
        layout_window.finalize_pending_focus_changes();
    }

    // <transient-window>: now that the parent is laid out, find every node
    // that says `open=true`, lay each one's subtree out as its own dom, and
    // bring the set of open popups in line. The manager matches windows to
    // their source node across rebuilds, so a popup that is still open after
    // this pass is MOVED (if its anchor shifted) rather than closed and
    // re-opened — the flicker class the screenshare fix chased out of image
    // nodes, and far worse on a window. The backend reads the diff after
    // this returns and creates/moves/destroys surfaces accordingly.
    reconcile_transient_windows(layout_window, current_window_state);

    Ok(LayoutRegenerateResult::LayoutChanged)
}

/// Incremental relayout: re-run layout on the existing StyledDom without
/// calling the user's `layout_callback()`.
///
/// This is the fast path for restyle-driven changes (hover/focus CSS changes,
/// runtime `set_css_property()`, `set_node_text()`) where the DOM structure
/// hasn't changed — only styles or text content.
///
/// The StyledDom already has updated `styled_node_state` (from `restyle_on_state_change`)
/// or updated node data (from runtime edits). We just need to re-run layout
/// and regenerate the display list.
///
/// ## When to use
///
/// - `ProcessEventResult::ShouldIncrementalRelayout`
/// - After `apply_focus_restyle` detects layout-affecting CSS changes
/// - After `words_changed` / `css_properties_changed` from callbacks
///
/// ## What it skips
///
/// - User's `layout_callback()` (DOM is unchanged)
/// - CSD injection (already done)
/// - State migration / reconciliation (NodeIds haven't changed)
/// - Manager remapping (NodeIds haven't changed)
///
/// ## Per-backend wiring status — DONE (all desktop backends)
///
/// Every desktop backend now routes `ProcessEventResult::ShouldIncrementalRelayout`
/// to this fast path instead of collapsing it into the `ShouldRegenerateDomCurrentWindow`
/// arm (which triggers a *full* `regenerate_layout()` — re-invoking the user's
/// `layout_callback()` and rebuilding the StyledDom — when re-running layout on the
/// existing StyledDom would suffice for a restyle/runtime-edit: hover/focus CSS,
/// `set_css_property`, `set_node_text`).
///
/// In every backend the `ShouldIncrementalRelayout` event arm calls
/// `incremental_relayout(layout_window, &current_window_state, &mut renderer_resources,
/// &mut debug_messages)` immediately. Backends differ in how their frame-generation
/// path then presents:
///
/// - **Transaction-only generate path** (macOS, linux/x11): `generate_frame_if_needed` already
///   rebuilds the WebRender transaction from the current StyledDom WITHOUT re-running layout (it
///   calls `generate_frame()`), so the event arm just calls `request_regeneration(reason)` and the
///   existing path presents.
///     - DONE: macos/mod.rs (`process_close_event` etc., the reference arm).
///     - DONE: linux/x11/mod.rs (its `generate_frame_if_needed` is transaction-only).
///
/// - **Full-regen generate path** (windows, linux/wayland): the frame path runs the FULL
///   `regenerate_layout()` when a regeneration is pending, which would OVERRIDE the incremental
///   pass. These use `request_relayout_only()` on `CommonWindowState` (`event.rs`), which raises
///   the relayout-only request AND the ordinary one (so the frame gates see that work is owed). The
///   frame path then branches: `relayout_only_pending()` ⇒ SKIP the full `regenerate_layout()`
///   (layout is already up to date) but STILL build + send the WebRender transaction + present;
///   else `regeneration_pending()` ⇒ full `regenerate_layout()`. Both requests are retired after
///   the frame is sent.
///     - DONE: windows/mod.rs — `ShouldIncrementalRelayout` event arm +
///       `send_frame_after_incremental_relayout()` helper called from the WM_PAINT relayout-only
///       branch (GPU `generate_frame` + flush / CPU hit-tester rebuild — `regenerate_layout()`'s
///       finalize tail — then `render_and_present(true)`).
///     - DONE: linux/wayland/mod.rs — both `ShouldIncrementalRelayout` event arms split;
///       `generate_frame_if_needed` runs `regenerate_layout()` only in the true full case and still
///       rebuilds the hit-tester + sends the transaction (via `generate_frame()`) in both.
/// [`incremental_relayout`] + the solver3 reconcile-skip hint. ONLY for the
/// resize-latch call sites (`take_resize_relayout()` branches): there the
/// StyledDom is by construction the same object with zero DOM/style dirt, so
/// solver3 may take the retained tree as-is instead of re-walking 1209 nodes
/// to rediscover full reuse (~9.6 ms/pass) and re-mapping per-node caches to
/// an identity mapping. Restyle/scroll-driven incremental relayouts MUST keep
/// calling [`incremental_relayout`] — they need reconcile's fingerprint diff
/// for paint-dirty classification.
/// PRIVATE TO `common` — backends call
/// [`CommonWindowState::incremental_relayout`](super::event::CommonWindowState::incremental_relayout)
/// with `IncrementalRelayout::Resize`, which runs this AND the finalize tail
/// (the CPU hit-tester rebuild) that the macOS/X11 resize fast path forgot.
pub(super) fn incremental_relayout_for_resize(
    layout_window: &mut LayoutWindow,
    current_window_state: &FullWindowState,
    renderer_resources: &mut RendererResources,
    debug_messages: &mut Option<Vec<LayoutDebugMessage>>,
) -> Result<(), String> {
    layout_window.layout_cache.resize_only_hint = true;
    incremental_relayout(
        layout_window,
        current_window_state,
        renderer_resources,
        debug_messages,
    )
}

/// PRIVATE TO `common` — backends call
/// [`CommonWindowState::incremental_relayout`](super::event::CommonWindowState::incremental_relayout),
/// which runs this AND the finalize tail (the CPU hit-tester rebuild). A
/// relayout whose results the hit-tester never sees sends every click over a
/// moved node to whatever used to be there; that is why the bare function is
/// not reachable from a backend any more.
pub(super) fn incremental_relayout(
    layout_window: &mut LayoutWindow,
    current_window_state: &FullWindowState,
    renderer_resources: &mut RendererResources,
    debug_messages: &mut Option<Vec<LayoutDebugMessage>>,
) -> Result<(), String> {
    log_debug!(LogCategory::Layout, "[incremental_relayout] START");

    // Window category, same reasoning as regenerate_layout's span: Layout is
    // the category everyone silences (AZ_LOG=debug,-layout), and the fast
    // resize path's cost — solver3 re-flow + display list on the EXISTING
    // StyledDom — is the number the <8ms interactivity target is measured
    // against. Without this span the fast path was invisible in the log.
    let _span = crate::log_span!(LogCategory::Window, "incremental_relayout",);
    // The same pass as `app_phase_seconds{phase}` - one per frame of a
    // layout-property tween (the Switch knob's margin-left).
    let _probe = azul_layout::probe::Probe::span("shell_incremental_relayout");

    let system_callbacks = ExternalSystemCallbacks::rust_internal();

    // Re-run layout on the existing StyledDom with dirty flags already set.
    // The StyledDom in the layout_result already has updated styles/states.
    //
    // Ownership transfer: pull the existing DomLayoutResult out of the map
    // (`.remove()` instead of `.get()`), take its `styled_dom` by value, and
    // hand it to `layout_and_generate_display_list`, which will move it into
    // the freshly-inserted result. This eliminates the double clone that used
    // to happen on every resize (once here, once again inside the layout fn).
    if let Some(layout_result) = layout_window
        .layout_results
        .remove(&azul_core::dom::DomId::ROOT_ID)
    {
        // Move the StyledDom out of the old DomLayoutResult; the remaining
        // fields (positions, display list, tree) drop when `layout_result`
        // goes out of scope. `layout_and_generate_display_list` then inserts
        // a fresh DomLayoutResult built around this very StyledDom without
        // cloning it.
        let styled_dom = layout_result.styled_dom;

        layout_window
            .layout_and_generate_display_list(
                styled_dom,
                current_window_state,
                renderer_resources,
                &system_callbacks,
                debug_messages,
            )
            .map_err(|e| format!("Incremental layout error: {:?}", e))?;

        // Same CRITICAL update as regenerate_layout's tail: the cached window
        // state is what the next pass diffs against to detect size changes.
        // The resize fast path lands HERE (not in regenerate_layout), so
        // without this line every fast resize left the cached size stale —
        // and the next full regeneration would mis-detect what changed.
        layout_window.current_window_state = current_window_state.clone();
    }
    // The scroll nodes of this pass are registered: the layout funnel
    // (`layout_and_generate_display_list`) does it before it returns, and a
    // second registration here ran on every frame of a tween for nothing.

    log_debug!(LogCategory::Layout, "[incremental_relayout] COMPLETE");

    Ok(())
}

/// Apply runtime states (focus, hover, active) to the StyledDom BEFORE layout
///
/// The layout callback creates a fresh StyledDom where all StyledNodeState fields
/// are set to their defaults (focused=false, hover=false, active=false).
/// This function synchronizes those states with the current runtime state from
/// the various managers (FocusManager, mouse state, etc.) BEFORE the display list
/// is generated.
///
/// This is critical for `:focus`, `:hover`, `:active` CSS pseudo-class styling
/// to work correctly - the display list generation reads these states to determine
/// which CSS properties to apply.
fn apply_runtime_states_before_layout(
    styled_dom: azul_core::styled_dom::StyledDom,
    layout_window: &LayoutWindow,
    current_window_state: &FullWindowState,
) -> azul_core::styled_dom::StyledDom {
    let mut styled_dom = raise_runtime_states(styled_dom, layout_window, current_window_state);

    // Rules that name a state left of their subject (`.btn:hover .ink`,
    // `.frame:focus-within .hint`) were matched while every node was at rest;
    // match them again now that the runtime states are back. And a node in a state hands
    // its children the inheritable values the state declares (`.row:hover { color: .. }`):
    // in a DOM cascaded at rest the children hold the resting value - the hovered row
    // showed its hover colour and the text in it the resting one, until the pointer left
    // and came back - so where no whole cascade ran, the inheritance passes run for the
    // states (`StyledDom::let_raised_states_in` is both).
    styled_dom.let_raised_states_in();

    styled_dom
}

/// The flags of [`apply_runtime_states_before_layout`] without its cascade: every state the
/// managers hold is raised on `styled_dom`, none is lowered, no rule is matched. For a DOM
/// that was cascaded under its states already (the one the pre-cascade skip keeps): its
/// caller runs the cascade only when a state came with this call.
fn raise_runtime_states(
    mut styled_dom: azul_core::styled_dom::StyledDom,
    layout_window: &LayoutWindow,
    current_window_state: &FullWindowState,
) -> azul_core::styled_dom::StyledDom {
    use azul_core::dom::DomId;

    // The styled_dom is the ROOT_ID DOM (after CSD injection)
    let dom_id = DomId::ROOT_ID;

    // 1. Apply focus state
    if let Some(focused_node) = layout_window.focus_manager.get_focused_node() {
        // Only apply if the focused node is in the same DOM we're processing
        if focused_node.dom == dom_id {
            if let Some(node_id) = focused_node.node.into_crate_internal() {
                let mut styled_nodes = styled_dom.styled_nodes.as_container_mut();
                if let Some(styled_node) = styled_nodes.get_mut(node_id) {
                    styled_node.styled_node_state.focused = true;
                    // `:focus-visible`: rung only when the focus came from
                    // the keyboard or assistive technology, not a click.
                    styled_node.styled_node_state.focus_visible =
                        layout_window.focus_manager.focus_is_visible;
                    log_debug!(
                        LogCategory::Layout,
                        "[apply_runtime_states_before_layout] Set focused=true for node {:?}",
                        node_id
                    );
                }
                drop(styled_nodes);
                // The rebuilt DOM lost `:focus-within` on the focused node's
                // ancestors too; raise it along the chain again.
                styled_dom.raise_focus_within(node_id);
            }
        } else if let Some(anchor) = layout_window
            .focus_change_per_dom(None, Some(*focused_node))
            .get(&dom_id)
            .and_then(|change| change.gained_within)
        {
            // The focus is inside a `VirtualView`'s content: the rebuilt page
            // holds it within the view's host and every node above it.
            if anchor.index() < styled_dom.node_data.len() {
                styled_dom.raise_focus_within(anchor);
            }
        }
    }

    // 1b. A control the keyboard holds pressed (Space / Enter, until the key
    // comes up) stays `:active` in a DOM its own click asked to rebuild -
    // the focused node and its ancestors, as a pointer's press.
    if layout_window.focus_manager.pressed_by_key {
        if let Some(focused) = layout_window
            .focus_manager
            .get_focused_node()
            .filter(|n| n.dom == dom_id)
            .and_then(|n| n.node.into_crate_internal())
        {
            let chain: Vec<azul_core::id::NodeId> = {
                let hierarchy = styled_dom.node_hierarchy.as_container();
                core::iter::successors(Some(focused), |n| {
                    hierarchy
                        .get(*n)
                        .and_then(azul_core::styled_dom::NodeHierarchyItem::parent_id)
                })
                .collect()
            };
            let mut styled_nodes = styled_dom.styled_nodes.as_container_mut();
            for node in chain {
                if let Some(styled_node) = styled_nodes.get_mut(node) {
                    styled_node.styled_node_state.active = true;
                }
            }
        }
    }

    // 2. Apply hover state based on hover manager
    if let Some(last_hit_test) = layout_window.hover_manager.get_current_mouse() {
        if let Some(hit_test) = last_hit_test.hovered_nodes.get(&dom_id) {
            let mut styled_nodes = styled_dom.styled_nodes.as_container_mut();
            for (node_id, _hit_item) in hit_test.regular_hit_test_nodes.iter() {
                if let Some(styled_node) = styled_nodes.get_mut(*node_id) {
                    styled_node.styled_node_state.hover = true;
                }
            }
        }
    }

    // 3. Apply active state (mouse button down on a hovered element)
    if current_window_state.mouse_state.left_down {
        if let Some(last_hit_test) = layout_window.hover_manager.get_current_mouse() {
            if let Some(hit_test) = last_hit_test.hovered_nodes.get(&dom_id) {
                let mut styled_nodes = styled_dom.styled_nodes.as_container_mut();
                for (node_id, _hit_item) in hit_test.regular_hit_test_nodes.iter() {
                    if let Some(styled_node) = styled_nodes.get_mut(*node_id) {
                        styled_node.styled_node_state.active = true;
                    }
                }
            }
        }
    }

    // 4. Apply :dragging pseudo-state from gesture_drag_manager
    // When the layout callback returns RefreshDom, the DOM is rebuilt from scratch
    // and the :dragging state that was set in event.rs on DragStart is lost.
    // Re-apply it here from the authoritative drag manager state.
    if let Some(drag_ctx) = layout_window.gesture_drag_manager.get_drag_context() {
        if let Some(node_drag) = drag_ctx.as_node_drag() {
            if node_drag.dom_id == dom_id {
                let mut styled_nodes = styled_dom.styled_nodes.as_container_mut();
                if let Some(styled_node) = styled_nodes.get_mut(node_drag.node_id) {
                    styled_node.styled_node_state.dragging = true;
                    log_debug!(
                        LogCategory::Layout,
                        "[apply_runtime_states_before_layout] Set dragging=true for node {:?}",
                        node_drag.node_id
                    );
                }

                // 5. Apply :drag-over pseudo-state on current drop target
                if let Some(drop_target) = node_drag.current_drop_target.into_option() {
                    if drop_target.dom == dom_id {
                        if let Some(target_node_id) = drop_target.node.into_crate_internal() {
                            if let Some(styled_node) = styled_nodes.get_mut(target_node_id) {
                                styled_node.styled_node_state.drag_over = true;
                                log_debug!(
                                    LogCategory::Layout,
                                    "[apply_runtime_states_before_layout] Set drag_over=true for \
                                     node {:?}",
                                    target_node_id
                                );
                            }
                        }
                    }
                }
            }
        }
    }

    styled_dom
}

/// Helper function to generate WebRender frame
///
/// This should be called after regenerate_layout to submit the frame to WebRender.
/// Usually called once at the end of event processing.
pub fn generate_frame(
    layout_window: &mut LayoutWindow,
    render_api: &mut WrRenderApi,
    document_id: DocumentId,
    gl_context: &OptionGlContextPtr,
) {
    // Advance layout animations before the display list is translated, so this
    // frame shows the transform sampled for THIS frame rather than the previous
    // one. Cheap and self-gating: with nothing animating it is one `is_empty`
    // check and no clock read.
    let _still_animating = layout_window.tick_animations_now();

    // Sample the keyframed tracks for THIS frame — may invoke COMPONENT
    // animation functions with a full TimerCallbackInfo. This path has no
    // change dispatcher, so their queued changes are parked on the window
    // and the event pass drains them at its next start (one frame of
    // latency, same order guarantees as timer changes).
    if layout_window.has_track_work() {
        let system_callbacks = ExternalSystemCallbacks::rust_internal();
        let frame_start = (system_callbacks.get_system_time_fn.cb)();
        let cur = layout_window.current_window_state.clone();
        let prev = layout_window.previous_window_state.clone();
        let style = layout_window
            .system_style
            .clone()
            .unwrap_or_else(|| Arc::new(SystemStyle::default()));
        let rr = std::mem::take(&mut layout_window.renderer_resources);
        // One frame of THIS window (the step `tick_animations_now` just took
        // is not kept; the zombie velocities only need the frame length).
        let frame_step = layout_window.frame_step_s();
        let changes = layout_window.run_track_frames(
            frame_step,
            frame_start,
            &azul_core::window::RawWindowHandle::Unsupported,
            gl_context,
            style,
            &system_callbacks,
            &prev,
            &cur,
            &rr,
        );
        layout_window.renderer_resources = rr;
        layout_window.pending_track_changes.extend(changes);
    }

    // Process any pending VirtualView updates requested by callbacks
    // This must happen BEFORE wr_translate2::generate_frame() so that the VirtualView
    // callbacks can be re-invoked and their layout results are available.
    // (GPU path: the WebRender hit-tester is refreshed by the transaction
    // itself, so there is no CPU hit-tester to hand in.)
    drain_virtual_view_updates(layout_window, None);

    let mut txn = WrTransaction::new();

    // Display list was rebuilt
    wr_translate2::generate_frame(&mut txn, layout_window, render_api, true, gl_context);

    wr_translate2::count_transaction(&txn);
    render_api.send_transaction(wr_translate2::wr_translate_document_id(document_id), txn);
}

/// Build and send the LIGHTWEIGHT transaction — the "layout was not
/// regenerated" path — and report whether it actually asked for a frame.
///
/// One copy of what X11, Wayland and Win32 each open-coded: build the image-only
/// transaction, send it, flush the scene builder. The behavioural difference is
/// the reason it is shared now: a transaction that changes NOTHING is dropped
/// instead of sent.
///
/// Sending it was how an idle GPU window kept itself awake. The lightweight pass
/// asked WebRender for a frame unconditionally, WebRender built it and signalled
/// `new_frame_ready`, the notifier's wake hook fired, the backend presented, and
/// the present ran this pass again — 58.6 fps of full render+present on an X11
/// window nobody was touching. With the frame request gated on real change
/// (see `wr_translate2::build_image_only_transaction`), an idle pass produces an
/// empty transaction, and an empty transaction is not worth a round trip.
///
/// Returns `true` if a transaction was sent (and therefore a present is worth
/// doing), `false` if nothing had changed.
pub fn submit_lightweight_frame(
    layout_window: &mut LayoutWindow,
    render_api: &mut WrRenderApi,
    document_id: DocumentId,
    gl_context: &OptionGlContextPtr,
    flush_scene_builder: bool,
    who: &str,
) -> bool {
    let mut txn = WrTransaction::new();

    let frame = match wr_translate2::build_image_only_transaction(
        &mut txn,
        layout_window,
        render_api,
        gl_context,
    ) {
        Ok(frame) => frame,
        Err(e) => {
            crate::log_error!(
                LogCategory::Rendering,
                "[{}] Failed to build lightweight transaction: {}",
                who,
                e
            );
            // The build bailed part-way: whatever it managed to put in the
            // transaction (image registrations in particular) still has to
            // reach WebRender, or the display list references keys the
            // renderer never received.
            wr_translate2::LightweightFrame { changed: true }
        }
    };

    if !frame.changed {
        crate::log_trace!(
            LogCategory::Rendering,
            "[{}] Lightweight pass: nothing changed, transaction dropped",
            who
        );
        return false;
    }

    wr_translate2::count_transaction(&txn);
    render_api.send_transaction(wr_translate2::wr_translate_document_id(document_id), txn);
    if flush_scene_builder {
        render_api.flush_scene_builder();
    }
    true
}

/// Drain the queued `VirtualView` re-invocations — `trigger_virtual_view_rerender`
/// from a callback or a background writeback, a scroll past an edge, or an
/// unchanged `RefreshDom` (both `LayoutUnchanged` exits of [`regenerate_layout`]
/// queue every view) — by re-invoking each view's callback IN PLACE on the
/// existing DOM, and keep the CPU hit-tester honest about it.
///
/// Returns whether any view was rebuilt.
///
/// THE REBUILD IS PART OF THE DRAIN. An in-place re-invoke gives the view's
/// child DOM fresh `NodeId`s, so a CPU hit-tester built before it indexes a
/// generation of nodes that no longer exists: the next pointer move resolves
/// to a stale id (cursor panic while panning the map, events on the wrong
/// node). X11, Wayland and Windows each rebuilt the tester by hand after
/// their own copy of this drain; macOS and headless did not. There is one
/// drain now, and it cannot forget.
pub fn drain_virtual_view_updates(
    layout_window: &mut LayoutWindow,
    cpu_hit_tester: Option<&mut azul_layout::headless::CpuHitTester>,
) -> bool {
    if layout_window.pending_virtual_view_updates.is_empty() {
        return false;
    }
    let system_callbacks = ExternalSystemCallbacks::rust_internal();
    let current_window_state = layout_window.current_window_state.clone();
    let renderer_resources = std::mem::take(&mut layout_window.renderer_resources);
    let updated = layout_window.process_pending_virtual_view_updates(
        &current_window_state,
        &renderer_resources,
        &system_callbacks,
    );
    layout_window.renderer_resources = renderer_resources;
    let rebuilt = !updated.is_empty();
    if rebuilt {
        if let Some(cpu_ht) = cpu_hit_tester {
            cpu_ht.set_trace(layout_window.settings.window.trace_hit);
            cpu_ht.rebuild_from_layout_with_gpu(
                &layout_window.layout_results,
                Some(&layout_window.gpu_state_manager),
            );
        }
    }
    rebuilt
}

/// Wrap the user's `StyledDom` with a `Titlebar` at the top.
///
/// The titlebar carries DragStart / Drag / DoubleClick callbacks so that the
/// window can be moved and maximized through regular `CallbackInfo` APIs
/// (gesture manager + `modify_window_state`).  No special event-system hooks
/// are needed.
fn inject_software_titlebar(
    layout_window: &LayoutWindow,
    user_dom: azul_core::styled_dom::StyledDom,
    window_title: &str,
    system_style: &SystemStyle,
) -> azul_core::styled_dom::StyledDom {
    use azul_layout::widgets::titlebar::Titlebar;

    let titlebar = Titlebar::from_system_style(window_title.into(), system_style);
    let titlebar_dom = titlebar.dom();

    // Through the window's chokepoint, like every other user DOM: the bar's
    // three window controls ARE icon nodes (`system:titlebar-close,…`), and
    // styling this subtree on its own with `StyledDom::create` skipped icon
    // resolution entirely — so the auto-injected bar drew three empty boxes.
    let titlebar_styled = layout_window.style_user_dom(titlebar_dom);

    // Use an Html root (not Body!) so we don't get double <body> nesting.
    // StyledDom::default() creates a Body root, and the user's DOM also starts
    // with Body — nesting body>body causes double 8px UA margin.
    // Html has display:block but no margin in the UA stylesheet.
    let mut container_dom = azul_core::dom::Dom::create_html();
    let mut container =
        azul_core::styled_dom::StyledDom::create(&mut container_dom, azul_css::css::Css::empty());
    container.append_child(titlebar_styled);
    container.append_child(user_dom);
    container
}

/// Wrap a user `Dom` with a software menu bar (the Linux fallback) at the top of
/// its content — but only if the root declares a `Menu` (`Dom::with_menu_bar`)
/// and no native global menu applies (GNOME/KDE export to the panel). Operates on
/// the raw `Dom` *before* `create_from_dom` so the bar's `with_css` rules are
/// scoped in the main flatten pass. No-op (returns `user_dom` unchanged) when
/// there is no menu bar or a native global menu is in use.
#[cfg(az_x11)]
fn inject_software_menubar(
    user_dom: azul_core::dom::Dom,
    settings: &crate::desktop::app_settings::AppSettings,
) -> azul_core::dom::Dom {
    use azul_core::dom::{Dom, DomVec};

    if crate::desktop::shell2::linux::gnome_menu::should_use_gnome_menus(
        &settings.linux,
        &settings.platform,
    ) {
        return user_dom;
    }
    let menu = match user_dom.root.get_menu_bar() {
        Some(boxed_menu) => boxed_menu.clone(),
        None => return user_dom,
    };
    let menubar =
        azul_layout::widgets::menubar::build_menubar_dom(&menu).with_css("flex-shrink: 0;");

    // Html root (not Body) so we don't double-nest <body> / double the UA margin.
    // Order: menu bar first, then the user's content below it.
    //
    // A COLUMN, not a block stack. Stacked, the bar was simply added on top of
    // a `height: 100%` body that still resolved to the whole window, so the
    // document came out taller than the window by the bar plus the UA margins
    // - measured live at 640x480 as a 640x522 root, with the last 42px of the
    // page below the bottom edge. Chrome the shell injects has to take its
    // space FROM the user's content, and a column flex container is what makes
    // the body shrink by exactly the bar's height without anyone doing the
    // arithmetic.
    Dom::create_html()
        .with_css("display: flex; flex-direction: column; height: 100%;")
        .with_children(DomVec::from_vec(vec![menubar, user_dom]))
}

/// `LayoutRect` (integer origin, used by the layout query API) → `LogicalRect`
/// (float, what the FLIP maths wants).
///
/// The layout query rounds positions to whole pixels on the way out; a FLIP
/// computed from those is at worst half a pixel off at the START of a
/// transition, which is invisible and converges to the exact solved rect
/// because the animation's endpoint is the layout, not this rect.
fn layout_rect_to_logical(r: azul_css::props::basic::LayoutRect) -> azul_core::geom::LogicalRect {
    azul_core::geom::LogicalRect {
        origin: azul_core::geom::LogicalPosition::new(r.origin.x as f32, r.origin.y as f32),
        size: azul_core::geom::LogicalSize::new(r.size.width as f32, r.size.height as f32),
    }
}

/// Find the open `<transient-window>`s in the root dom, lay their content out,
/// and reconcile the manager. Stores the resulting diff on the window so the
/// backend can act on it after layout.
///
/// Split out of `regenerate_layout` because it needs `&mut layout_window`
/// twice in ways the borrow checker will not allow inline: once to read the
/// root layout (for anchor rects) and once to lay out each popup's content.
pub(crate) fn reconcile_transient_windows(
    layout_window: &mut LayoutWindow,
    current_window_state: &FullWindowState,
) {
    use azul_core::dom::DomId;
    use azul_layout::transient::collect_open_transient_windows;

    // Whether a popup held the keyboard when this pass's display list was
    // built: the list rings the invoker only if none did.
    let keyboard_owned_before = layout_window.transient_keyboard_owner().is_some();

    // 1. What does the parent layout say is open, and where is each anchor?
    let wanted = {
        let Some(root) = layout_window.layout_results.get(&DomId::ROOT_ID) else {
            return;
        };
        let styled = &root.styled_dom;
        // Anchor rects come from the ROOT dom's layout. Borrow the result
        // immutably for the whole collection, then drop it before laying out.
        let forced: Vec<_> = layout_window.transient_windows.forced_open_nodes().to_vec();
        // A window the user docked onto a drop zone anchors to the zone.
        let overrides = layout_window.transient_windows.anchor_overrides();
        // Anchors are VIEWPORT rects (scroll taken off): the popup must open
        // where the anchor is on screen, not where the unscrolled layout has it.
        let rects: Vec<_> = collect_open_transient_windows(styled, &forced, &overrides, |node| {
            layout_window.get_node_rect_in_viewport(azul_core::dom::DomNodeId {
                dom: DomId::ROOT_ID,
                node: azul_core::styled_dom::NodeHierarchyItemId::from_crate_internal(Some(node)),
            })
        });
        rects
    };
    // `anchor="viewport"` (a modal dialog's top layer) covers the whole
    // window instead of hanging off its anchor node: anchored to the
    // viewport and laid out at its size, so a resize of this window resizes
    // the cover on the next pass.
    let viewport = current_window_state.size.dimensions;
    let wanted: Vec<_> = wanted
        .into_iter()
        .map(|p| p.cover_viewport(viewport))
        .collect();

    // 2. Reconcile, measuring each popup's content on demand (on scratch caches — the popup window
    //    lays the content out itself).
    let diff = {
        // `reconcile` wants a closure that reads layout_window while the
        // manager is borrowed mutably — split the borrow by taking the
        // manager out, reconciling, and putting it back.
        let mut manager = core::mem::take(&mut layout_window.transient_windows);
        // Where focus is as popups open: owed back on close, whichever way
        // they opened (see `remember_focus_for_opened` below).
        let focus_at_open = layout_window
            .focus_manager
            .get_focused_node()
            .copied()
            .map(|n| (n, layout_window.focus_manager.focus_is_visible));
        // The screens around this window in its logical px, read once a pass and
        // only when a popup is measured; each popup gets the room of the screen
        // its anchor is on.
        let window = layout_window.screen_mapping;
        let mut screens = None;
        let diff = manager.reconcile(&wanted, |content_dom, placement| {
            let screens =
                screens.get_or_insert_with(|| super::transient::screens_seen_from(window));
            let room = super::transient::popup_room(
                current_window_state.size.dimensions,
                screens,
                placement.anchor_rect,
            );
            // A window with a title bar has that much less room for its content.
            let titled = layout_window
                .layout_results
                .get(&DomId::ROOT_ID)
                .is_some_and(|r| {
                    super::transient::transient_has_titlebar(
                        &r.styled_dom,
                        placement.node,
                        placement.anchor,
                    )
                });
            let room = super::transient::content_room(room, titled);
            let measured = layout_window.layout_transient_content(
                placement.node,
                content_dom,
                placement.size,
                current_window_state,
                room,
            )?;
            // A DROP-DOWN IS AT LEAST AS WIDE AS THE CONTROL IT DROPS OUT OF.
            // A popup on the top or bottom edge is the `<select>` shape - a
            // combo box's option list, a date field's calendar - and one
            // narrower than its own field reads as a stray context menu
            // (2026-09-01 request, alongside the same rule for native menus).
            // A MINIMUM only: wider content still wins, and an app that gave
            // an explicit `size` has already been handed it back above, so
            // this cannot override it. Left/right anchors are side panels,
            // where the anchor's width means nothing.
            let widened = if matches!(
                placement.anchor,
                azul_core::transient::TransientAnchor::Bottom
                    | azul_core::transient::TransientAnchor::Top
            ) {
                azul_core::geom::LogicalSize::new(
                    measured
                        .width
                        .max(placement.anchor_rect.size.width)
                        .min(room.width.max(measured.width)),
                    measured.height,
                )
            } else {
                measured
            };
            Some(widened)
        });
        // A window opened by its `open` ATTRIBUTE reached no callback seam
        // that could have recorded the focus it owes back.
        manager.remember_focus_for_opened(&diff, focus_at_open);
        layout_window.transient_windows = manager;
        diff
    };

    // The app's `torn` attribute tore a window off / docked it: the node
    // hears about it like it hears about a drag.
    for (node, torn, bounds) in &diff.torn_changes {
        let now = std::time::Instant::now().into();
        layout_window
            .pending_lifecycle_events
            .push(azul_core::diff::create_tearoff_event(
                *node,
                DomId::ROOT_ID,
                &now,
                *torn,
                *bounds,
            ));
    }
    if !diff.opened.is_empty() || !diff.closed.is_empty() || !diff.moved.is_empty() {
        log_debug!(
            LogCategory::Layout,
            "[transient] opened={} moved={} closed={}",
            diff.opened.len(),
            diff.moved.len(),
            diff.closed.len()
        );
    }
    // Accumulate, never assign: a layout call may run several passes before
    // the backend takes the diff, and an exit that reaches no reconcile (the
    // fingerprint-equal "layout unchanged" path) must not replay an older
    // pass's opened/closed list either — the continuity test caught a popup
    // about to be re-created that way. `merge` also cancels an open+close
    // pair the backend never saw, so nothing flashes.
    layout_window.pending_transient_diff.merge(diff);

    // A popup took the keyboard (its invoker stops being ringed) or handed
    // it back (the ring returns). The list was built BEFORE this reconcile,
    // with the old answer, so rebuild it now.
    if layout_window.transient_keyboard_owner().is_some() != keyboard_owned_before {
        layout_window.refresh_focus_ring();
    }
}

/// Build a `LayoutWindow` that SHARES the app-level font manager.
///
/// This is the single decision point for "where does a window's `FontManager`
/// come from", and it exists because there are four window backends that each
/// used to answer it independently with `LayoutWindow::new(fc_cache)` - i.e.
/// a brand-new `FontManager` per window.
///
/// That is not merely wasteful. A `FontManager` owns the `embedded_fonts` pool,
/// which is the ONLY place a face handed over as `StyleFontFamily::Ref`
/// (Material Icons, and anything a font-backed icon pack resolves to) is ever
/// named. Two windows with two managers therefore disagree about which faces
/// exist, and a face registered while laying out one window is invisible to the
/// next - which surfaces as a `.notdef` tofu box, with every intermediate step
/// reporting success.
///
/// `clone_shared()` shares the `parsed_fonts` and `embedded_fonts` pools while
/// giving the window a private `fc_cache` field, so it can still swap in its own
/// registry snapshot at layout time (`replace_fc_cache`) without disturbing
/// anyone else.
///
/// Falls back to a private manager when there is no app-level one, which is the
/// old behaviour and keeps this infallible to adopt.
///
/// The window also gets the platform's wallpaper reader (`wallpaper::install`):
/// what its metals reflect is its own, read the first time one is drawn.
pub fn layout_window_sharing_fonts(
    app_font_manager: Option<
        &Arc<azul_layout::font_traits::FontManager<azul_css::props::basic::FontRef>>,
    >,
    fc_cache: &FcFontCache,
) -> Result<LayoutWindow, azul_layout::solver3::LayoutError> {
    let window = match app_font_manager {
        Some(fm) => LayoutWindow::from_font_manager(fm.clone_shared()),
        None => LayoutWindow::new(fc_cache.clone())?,
    };
    crate::desktop::wallpaper::install(&window);
    Ok(window)
}

#[cfg(test)]
#[path = "layout_font_wait_test.rs"]
mod layout_font_wait_test;
