//! Cross-platform layout regeneration, incremental relayout, and WebRender frame submission
//! shared across desktop and mobile shells.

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

/// Publishes scrollable containers from `layout_results` into `ScrollManager`.
fn register_scroll_nodes(layout_window: &mut LayoutWindow) {
    let now: azul_core::task::Instant = std::time::Instant::now().into();
    azul_layout::managers::scroll_registration::register_scroll_nodes(layout_window, &now);
}

/// Updates `ScrollManager` containers and synchronizes scrollbar fade opacities with the GPU cache.
///
/// Every code path that executes layout must call this before returning so newly added scroll
/// containers receive geometry and non-zero opacity.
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

/// Outcome of [`regenerate_layout`] indicating whether the DOM required full layout or was reused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LayoutRegenerateResult {
    /// DOM structure changed; CSS cascade, flexbox, and display list were recomputed.
    LayoutChanged,
    /// DOM structure is unchanged; layout was reused (only image callbacks may still need re-invocation).
    LayoutUnchanged,
}

// E2E DOM mount override (`LayoutWindow::e2e_mount`, per-window so mounted DOMs stay isolated
// and survive `RefreshDom`).

/// Records per-phase wall-clock timings for a single `regenerate_layout` pass and emits one
/// summary line when `AZ_STARTUP` or debug `Window` logging is enabled.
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

    /// Logs phases >= 0.5 ms sorted slowest-first and sums shorter phases into `"rest"`.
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

/// Returns `true` when `regenerate_layout` should refresh the font snapshot from `FcFontRegistry`.
///
/// Requests fonts whenever the background scan is incomplete (`!build_complete`) or the current
/// cache is empty, avoiding layout against a partial startup cache that lacks system UI families.
pub fn should_request_fonts(build_complete: bool, cache_empty: bool) -> bool {
    !build_complete || cache_empty
}

/// [`SystemFontsGate`] implementation that defers blocking on `FcFontRegistry` until layout
/// actually encounters text not covered by in-memory bundled/app fonts.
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

/// Records whether this layout pass blocked on or skipped the font registry scan for `frame_report`
/// and `StartupTimeline`.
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
    // Stage profiling span for `AZ_PROFILE=cpu`.
    let span_preamble = azul_layout::probe::Probe::span("regen_preamble");

    // Adopt the current app theme and watched CSS (`rice`) generation; any mismatch forces a
    // full `ThemeChange` rebuild, then enters `ThemeScope` for all DOM/widget construction in this pass.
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
    // Theme and mode switches must take the full path because pre-cascade skips and equivalence
    // checks preserve the previous `StyledDom` without re-matching `@theme` rules.
    let theme_rebuild = matches!(
        relayout_reason,
        azul_core::callbacks::RelayoutReason::ModeChange
            | azul_core::callbacks::RelayoutReason::ThemeChange
    );

    // Register `OnceLock`-guarded platform capability backends before the layout callback runs so
    // widgets mounted on frame 0 observe them (and early-return exits do not skip registration).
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

    // Install `system_style` and `icon_provider` before the layout callback so `VirtualView`
    // callbacks and icon resolution during DOM construction see the current values.
    layout_window.set_system_style(system_style.clone());
    layout_window.set_icon_provider(icon_provider.clone());

    // Sync the window's font cache snapshot from the async registry when available.
    azul_layout::probe::emit_phase_heap("before_registry_check");
    phases.mark("before_registry_check");
    if let Some(registry) = font_registry.as_ref() {
        // Avoid replacing a complete cache with a partial snapshot while background builders run.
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
            // Prepend detected `SystemStyle` UI/title/monospace families so desktop theme fonts
            // resolve on the first frame even if absent from the static OS list.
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
            // Install `RegistryGate` without blocking upfront; layout blocks only if a DOM
            // requires a system face not already available in memory or the current snapshot.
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
            // Build complete: refresh the window snapshot when its font count differs from the
            // completed registry (catching cold starts that began with an empty default cache).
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

        // Once the scan finishes, verify once per app that `system-ui` resolves to the OS UI font
        // and warn if missing so theme/font misconfigurations surface clearly.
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

    // On Linux, prepend the detected desktop UI font to `system-ui` (no-op once applied).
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

    // Snapshot refcounted `ImageCache` handles to avoid borrowing `layout_window` mutably below.
    let image_cache_snapshot = ImageCache {
        image_id_map: layout_window.image_cache.image_id_map.clone(),
    };
    // What `get_locale()` / `is_rtl()` answer: the app's `set_locale` choice,
    // else the system language (the style was installed above).
    let active_language = layout_window.active_language();
    // Share app-registered fonts so callback `FontCacheSnapshot` queries see shipped faces.
    let registered_fonts: &(dyn core::any::Any + Send + Sync) =
        &layout_window.font_manager.registered_fonts;
    // Window-local Fluent localizer (thread-safe across Android init/loop threads).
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
        // Snapshot live monitor list; degrade to empty if the lock is poisoned or contended.
        monitors: layout_window
            .monitors
            .lock()
            .map(|g| g.clone())
            .unwrap_or_else(|_| azul_core::window::MonitorVec::from_const_slice(&[])),
        // Effective safe-area insets pushed by platform shells (notch, status bar, keyboard).
        safe_area: layout_window.effective_safe_area_insets(current_window_state),
        // The shapes the insets are made of (the simulation of `WindowFlags::display_preset`
        // included), for `LayoutCallbackInfo::get_display_features`.
        display_features: layout_window.effective_display_features(current_window_state),
        // Pre-pass global hotkey snapshot; any status changes triggered by this pass reschedule via the pump.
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
    // Enter window size/preset scope so `build_window_width_less_than` queries are recorded.
    let window_scope =
        azul_core::callbacks::WindowSizeScope::enter_for_window(
            current_window_state.size.dimensions,
            current_window_state.flags.tab_content_hidden,
            current_window_state.flags.display_preset != azul_core::display_features::DisplayPreset::Off,
        );
    // Use `.invoke()` so foreign-language/FFI callbacks receive their stored `ctx` via `info.get_ctx()`.
    let user_dom = current_window_state
        .layout_callback
        .invoke((*app_data_borrowed).clone(), callback_info);
    drop(window_scope);
    drop(_cb_span);

    drop(app_data_borrowed); // Release borrow

    // Drain recorded size queries for the resize fast path (`LayoutWindow::size_queries_would_flip`).
    layout_window.recorded_size_queries = azul_core::callbacks::take_recorded_size_queries();
    // Drain recorded system-style dependencies for theme-change fast paths.
    layout_window.recorded_style_dependencies =
        azul_core::callbacks::take_recorded_style_dependencies();
    // Sync global hotkeys declared during `layout()`; non-layout passes preserve prior declarations.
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

    // Inject software menubar on Linux before `create_from_dom` so its `.with_css` rules are
    // scoped in the main flatten pass (skipped when using native/global menus).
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

    // Resolve raw HTML form controls to widgets before fingerprinting so node indices match the
    // retained `StyledDom`; flat `DomBuilder` DOMs stay flat when no form controls are present.
    let mut user_dom = user_dom;
    let span_form_controls = azul_layout::probe::Probe::span("regen_form_controls");
    let _ = layout_window.resolve_form_controls_keeping_flat(&mut user_dom);
    drop(span_form_controls);
    phases.mark("after_form_controls");

    // 1.4. Pre-cascade DOM fingerprint check (two tiers: structure and style).
    // Matching on both tiers lets us skip `create_from_dom`, icon resolution, CSD injection,
    // and equivalence checks; disabled during E2E mount overrides or node-count mismatches (e.g. CSD).
    let span_fingerprint = azul_layout::probe::Probe::span("regen_fingerprint_dom");
    // Flat DOMs fingerprint from builder hashes and materialize into a full tree only on mismatch.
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
    // Safe-area changes (e.g. phone status bars or rotation) alter the root layout box even when
    // the app DOM fingerprint is unchanged.
    let safe_area_moved_precheck = layout_window.safe_area_moved_since_layout(current_window_state);
    // Theme mode changes require re-cascading `@theme` and UA defaults even if the DOM structure matches.
    let theme_changed_precheck =
        layout_window.current_window_state.mode != current_window_state.mode;
    // Decoration mode flips (e.g. compositor switching between SSD and CSD) add or remove titlebar
    // nodes in step 3 while leaving the app DOM identical, so they must bypass the skip.
    let csd_changed_precheck = csd::csd_injection_changed(
        layout_window.current_window_state.flags.has_decorations,
        layout_window.current_window_state.flags.decorations,
        current_window_state.flags.has_decorations,
        current_window_state.flags.decorations,
    );
    // Re-running `layout()` retires acked text/structural edits via `layout_new_generation`.
    let overlay_retires = layout_window.rebuild_must_lay_out();
    // Track whether callbacks mutated the retained DOM since its last layout pass.
    let written_since_its_pass =
        layout_window.dom_written_since_its_pass(azul_core::dom::DomId::ROOT_ID);
    // Clear prior incremental display-list hints before choosing an exit path below.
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

        // Transfer fresh `RefAny` callbacks, view payloads, and merged datasets onto the retained DOM.
        let repointing =
            azul_core::diff::adopt_fresh_payloads(retained.node_data.as_mut(), &transfers);
        // A carry can give a node a marker (carried, never compared): the lists the DOM
        // derives from its node data are made again (A6-18b).
        retained.rebuild_derived_node_lists();
        layout_window.repoint_merged_datasets(&repointing);

        // Re-apply runtime states (hover/focus/active) onto the retained DOM without a full cascade.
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
        // Only restyle if runtime states changed in this call or drag states were set without restyling.
        let drag_state_raised = retained.styled_nodes.as_ref().iter().any(|n| {
            n.styled_node_state.dragging || n.styled_node_state.drag_over
        });
        if states_changed || drag_state_raised {
            let _ = retained.restyle_for_raised_states();
        }
        drop(span_states);

        // Transient dock/undock changes require re-grafting the retained layout.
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
            // Queue `VirtualView` re-invocations whose backing `RefAny`/dataset may have changed
            // despite an identical DOM (views with matching version markers are skipped).
            layout_window.queue_virtual_view_reinvoke_after_rebuild();
            // Apply any pending caret placement requested during the rebuild before skipping layout.
            let _ = layout_window.place_pending_caret_without_layout();
            log_debug!(
                LogCategory::Layout,
                "[regenerate_layout] COMPLETE (pre-cascade skip, layout unchanged)"
            );
            azul_layout::probe::emit_phase_heap("end_precascade_unchanged");
            phases.mark("end_precascade_unchanged");
            phases.took("skip", || "an identical build: the kept layout stands".to_string());
            phases.report();
            // Reconcile transient popups because `set_transient_window_open` leaves the DOM unchanged.
            reconcile_transient_windows(layout_window, current_window_state);
            return Ok(LayoutRegenerateResult::LayoutUnchanged);
        }

        // Size, safe area, or runtime states changed: warm-relayout the retained `StyledDom` to
        // preserve solver3 caches without building a throwaway cascade.
        azul_layout::probe::emit_phase_heap("before_layout_dl");
        phases.mark("before_layout_dl_precascade");
        // Retire acked text edits via `layout_new_generation` even when reusing the retained DOM.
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

        // Publish scroll state after warm relayout in case CSS breakpoints added or removed scroll containers.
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
        // Reconcile transient popups before returning early so open/close state transitions propagate.
        reconcile_transient_windows(layout_window, current_window_state);
        return Ok(LayoutRegenerateResult::LayoutChanged);
    }
    // 1.45. Diff-first text fast path (`DiffFirstStep::Text`): when only plain text nodes changed
    // (no selectors, callbacks, localization, or `animation: move`), patch texts onto the retained
    // `StyledDom` and re-layout without re-running the CSS cascade (toggleable via `AZ_DIFF_FIRST`).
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
        // Drop the old layout result before relayout so the solver owns the layout tree exclusively.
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

        // Mark nodes clean for the solver only when neither runtime states changed nor callbacks
        // mutated the retained DOM (`set_css_property`, `set_node_style`) since the last pass.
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
    // 1.46. Diff-first node fast path (`DiffFirstStep::Nodes`): when the tree shape and sheets are
    // unchanged and only adoptable node properties changed under unchanged window context, patch
    // nodes onto the retained `StyledDom` and restyle in place via `restyle_rebuilt_nodes`.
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
        // Drop the old layout result before relayout so the solver owns the layout tree exclusively.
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

        // Re-apply runtime states; newly raised states require a full restyle rather than incremental reuse.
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

        // Pass clean-node mask to solver3 unless runtime states changed or callbacks mutated the retained DOM.
        if !states_changed && !written_since_its_pass {
            layout_window.layout_cache.dom_diff_clean =
                Some(reached.iter().map(|reached| !*reached).collect());
        }
        // Provide `CascadedSince` so display-list generation can patch affected subtrees around `WindowList`.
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

    // 1.5. Flatten and style the `Dom` (or apply E2E XML mount override via `style_xml_document`).

    // 1.47. Diff-first tree fast path (`DiffFirstStep::Tree`): reconcile the unstyled flattened DOM
    // against the previous tree before styling, then cascade once with runtime states applied.
    // Disabled on theme/rice rebuilds, CSD injection, or when reconciliation requires two cascades.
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
                // Preserve window form-control state across E2E XML re-mounts.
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
        // Style against `current_window_state` so dark/light mode applies on the initial cascade.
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
    // Log rice theme status and warnings once per reload under this window's selector context.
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

    // 3. Inject Client-Side Decorations (CSD) via `csd::csd_injection_for` before state migration
    // so old and new trees have matching titlebar node offsets, and update `drawn_titlebar` for `env(titlebar-area-*)`.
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
            // Auto-inject a standard Titlebar widget at the top of the DOM (macOS; custom chrome
            // uses `WindowDecorations::None` + `has_decorations`).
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

    // 3.4. Recompute inheritance and compact cache when subtrees were composed via `append_child()`
    // (including CSD titlebar prepends), which concatenates CSS caches without propagating inheritance.
    if !styled_by_one_cascade
        || decorations_appended
        || styled_dom.needs_recompute_after_append()
    {
        styled_dom.recompute_inheritance_and_compact_cache();
    }
    drop(span_csd);
    azul_layout::probe::emit_phase_heap("after_recompute_cache");
    phases.mark("after_recompute_cache");

    // 3.5. Reconcile against the previous layout (or an empty DOM on frame 0 so `InitialMount` /
    // `AfterMount` fires) to transfer heavy resources, remap manager NodeIds, and start transitions/exits.
    let span_reconcile = azul_layout::probe::Probe::span("regen_begin_reconciliation");
    // Pre-styling reconciliation runs on the unstyled tree; falls back to full styling + reconciliation if needed.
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

    // Log unmatched newly mounted nodes when `AZ_RECONCILE_DEBUG` is enabled.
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

    // 3.7. Queue lifecycle events; resolve `BeforeUnmount` callbacks against `old_node_data` now
    // because old NodeIds no longer exist once `layout_results` is replaced.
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

    // Emit `FocusLost` / `Blur` for any focused node removed by this rebuild while `old_node_data`
    // is still available.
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

    // If a popup loses its focused node on rebuild, focus the first `autofocus` node in its new
    // content before applying runtime states so keyboard navigation is not stranded.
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
    // Focus newly mounted `autofocus` nodes in non-popup windows before runtime states are applied
    // (popups run their own autofocus pass with opener modality).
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

    // `dirty_text_nodes` remain in `LayoutCache` and are patched by `update_text_cache_after_edit`
    // after layout rather than written to `StyledDom` here.

    log_debug!(
        LogCategory::Layout,
        "[regenerate_layout] StyledDom: {} nodes, {} hierarchy",
        styled_dom.styled_nodes.len(),
        styled_dom.node_hierarchy.len()
    );

    // 3.5. Apply runtime states (focus, hover, active, drag) before layout so CSS rules match them.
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

    // 3.7. Equivalence check: if `is_layout_equivalent` holds and viewport/safe-area/overlay did not
    // change, reuse the previous layout; if size changed, relayout the previous `StyledDom` instead.
    let window_size_changed = {
        let old_dims = layout_window.current_window_state.size.dimensions;
        let new_dims = current_window_state.size.dimensions;
        // Half a logical pixel — below this threshold, size differences are
        // subpixel rounding noise and do not warrant a full relayout.
        const SIZE_CHANGE_THRESHOLD: f32 = 0.5;
        (old_dims.width - new_dims.width).abs() > SIZE_CHANGE_THRESHOLD
            || (old_dims.height - new_dims.height).abs() > SIZE_CHANGE_THRESHOLD
    };

    // Check equivalence even on resize so pure resizes reuse the warm `StyledDom` caches below.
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

            // Carry fresh callbacks, view payloads, markers, and merged datasets onto the retained DOM.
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
                // Queue `VirtualView` re-invocations whose backing data changed despite equivalent DOM.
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

            // Size, safe area, or overlay changed with an equivalent DOM: drop the fresh `StyledDom`
            // and re-layout the previous `StyledDom` to preserve warm solver3 caches.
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

    // Granular diff hint (`dom_diff_clean`): mark nodes clean when self + ancestors are unchanged
    // (from pre-styling reconciliation or matching node-count fingerprints), unless callbacks mutated
    // the retained DOM since the last pass.
    if let Some(clean) = kept_rows.take().filter(|clean| {
        !written_since_its_pass && clean.len() == styled_dom.node_data.as_ref().len()
    }) {
        // Pass `CascadedSince` for dirty/new nodes so display-list patching can skip unchanged subtrees.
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

    // Update cached window state so the next pass accurately detects size and mode deltas.
    layout_window.current_window_state = current_window_state.clone();

    // Overlay text (in-flight edits) is re-applied by the layout funnel
    // itself (`LayoutWindow::layout_and_generate_display_list`), once, on
    // every path — not here.

    log_debug!(
        LogCategory::Layout,
        "[regenerate_layout] Layout completed, {} DOMs",
        layout_window.layout_results.len()
    );

    // 5b. Finish reconciliation using solved bounds (FLIP moves, enter animations, zombie rects).
    let span_finish = azul_layout::probe::Probe::span("regen_finish_reconciliation");
    layout_window.finish_reconciliation(azul_core::dom::DomId::ROOT_ID, &pending);
    drop(span_finish);

    // 5. + 6. Register scrollable nodes / scrollbar states, then sync the
    // scrollbar fade opacities that follow from them.
    publish_scroll_state(layout_window);

    // 7. Scan styled DOMs for permission-bearing nodes (`GeolocationProbe`) and event listeners
    // (`GamepadInput`, `SensorChanged`, `HidReport`) before updating managers.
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
                // Track active hardware listeners to gate capability pump polling and timer arming.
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
    // Dispatch only permissions permitted now (at most one per user gesture; never re-prompt denials).
    let permission_events = layout_window.permission_manager.take_dispatchable();
    if !permission_events.is_empty() {
        crate::desktop::extra::permission::apply_diff_events(
            &permission_events,
            &layout_window.app_services.permission,
        );
    }

    // 7b. Diff `GeolocationProbe` configs against `GeolocationManager` (Subscribe/Release/Reconfigure).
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

    // Async capability drains (`permission`, `geolocation`, `biometric`, `keyring`) run in
    // `shell2::common::capability_pump::pump()` so idle apps drain on timer ticks without layout.

    // 7g. (PDF export is now the standalone headless `Pdf::from_dom` API in
    // dll::desktop::extra::pdf — no window-coupled per-frame export drain.)

    // Sensor and gamepad polling moved to `capability_pump::pump()`, gated on the listener flags above.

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

    // Apply any deferred focus target from `create` immediately after the first layout pass.
    if layout_window.focus_manager.has_deferred_focus_target() {
        layout_window.finalize_pending_focus_changes();
    }

    // Reconcile `<transient-window>` subtrees against the laid-out parent DOM, moving unchanged
    // popups in place rather than closing and reopening them.
    reconcile_transient_windows(layout_window, current_window_state);

    Ok(LayoutRegenerateResult::LayoutChanged)
}

/// Incremental relayout for resize-latch paths (`take_resize_relayout`), setting `resize_only_hint`
/// so solver3 reuses the unchanged `StyledDom` tree without re-walking fingerprints.
///
/// Restyle and scroll relayouts must call [`incremental_relayout`] directly for paint-dirty tracking.
/// Backends invoke this via [`CommonWindowState::incremental_relayout`](super::event::CommonWindowState::incremental_relayout).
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

/// Incremental relayout on the existing `StyledDom` without invoking `layout_callback()`.
///
/// Used for `ShouldIncrementalRelayout` (hover/focus restyles, `set_css_property`, `set_node_text`);
/// internal to `common` so backends run via [`CommonWindowState::incremental_relayout`](super::event::CommonWindowState::incremental_relayout),
/// which also rebuilds the CPU hit-tester.
pub(super) fn incremental_relayout(
    layout_window: &mut LayoutWindow,
    current_window_state: &FullWindowState,
    renderer_resources: &mut RendererResources,
    debug_messages: &mut Option<Vec<LayoutDebugMessage>>,
) -> Result<(), String> {
    log_debug!(LogCategory::Layout, "[incremental_relayout] START");

    // Logged under `Window` (even when `Layout` is silenced) to measure fast-path resize cost.
    let _span = crate::log_span!(LogCategory::Window, "incremental_relayout",);
    // The same pass as `app_phase_seconds{phase}` - one per frame of a
    // layout-property tween (the Switch knob's margin-left).
    let _probe = azul_layout::probe::Probe::span("shell_incremental_relayout");

    let system_callbacks = ExternalSystemCallbacks::rust_internal();

    // Move `StyledDom` out of `layout_results` to avoid cloning it across `layout_and_generate_display_list`.
    if let Some(layout_result) = layout_window
        .layout_results
        .remove(&azul_core::dom::DomId::ROOT_ID)
    {
        // Drop old positions/display list/tree before re-inserting the updated `DomLayoutResult`.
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

        // Keep cached window state in sync so subsequent full regenerations detect size changes.
        layout_window.current_window_state = current_window_state.clone();
    }
    // Scroll nodes are already registered by `layout_and_generate_display_list`.

    log_debug!(LogCategory::Layout, "[incremental_relayout] COMPLETE");

    Ok(())
}

/// Synchronizes runtime pseudo-states (`:focus`, `:hover`, `:active`, `:dragging`, `:drag-over`)
/// onto a freshly cascaded `StyledDom` before display-list generation and restyles affected selectors.
fn apply_runtime_states_before_layout(
    styled_dom: azul_core::styled_dom::StyledDom,
    layout_window: &LayoutWindow,
    current_window_state: &FullWindowState,
) -> azul_core::styled_dom::StyledDom {
    let mut styled_dom = raise_runtime_states(styled_dom, layout_window, current_window_state);

    // Re-match rules with stateful ancestors (e.g. `.btn:hover .ink`) and propagate inherited
    // properties from stateful parents onto children (`let_raised_states_in`).
    styled_dom.let_raised_states_in();

    styled_dom
}

/// Raises runtime pseudo-states from managers onto `styled_dom` without running a CSS cascade
/// (used when reusing an already-cascaded retained DOM).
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

    // 4. Re-apply `:dragging` from `gesture_drag_manager` across DOM rebuilds.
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

/// Generates and submits a full WebRender transaction after layout regeneration.
pub fn generate_frame(
    layout_window: &mut LayoutWindow,
    render_api: &mut WrRenderApi,
    document_id: DocumentId,
    gl_context: &OptionGlContextPtr,
) {
    // Advance layout animations before display-list translation so this frame samples current transforms.
    let _still_animating = layout_window.tick_animations_now();

    // Sample keyframed tracks for this frame; emitted changes queue on `pending_track_changes`
    // and drain at the start of the next event pass.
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
        // Single frame step for track sampling (independent of `tick_animations_now` above).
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

    // Re-invoke queued `VirtualView`s before `wr_translate2::generate_frame` (GPU path updates the
    // WebRender hit-tester via the transaction itself).
    drain_virtual_view_updates(layout_window, None);

    let mut txn = WrTransaction::new();

    // Display list was rebuilt
    wr_translate2::generate_frame(&mut txn, layout_window, render_api, true, gl_context);

    wr_translate2::count_transaction(&txn);
    render_api.send_transaction(wr_translate2::wr_translate_document_id(document_id), txn);
}

/// Builds and submits a lightweight image/scroll-only WebRender transaction when layout did not
/// regenerate; returns `false` and drops empty transactions to avoid idle repaint loops.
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
            // Send partial transaction even on error so registered image keys reach WebRender.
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

/// Re-invokes queued `VirtualView` callbacks in place and rebuilds the CPU hit-tester if provided,
/// preventing stale `NodeId` lookups on updated child subtrees. Returns `true` if any view rebuilt.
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

/// Wraps `user_dom` with a standard [`Titlebar`] widget whose drag/click callbacks move and
/// maximize the window via `CallbackInfo`.
fn inject_software_titlebar(
    layout_window: &LayoutWindow,
    user_dom: azul_core::styled_dom::StyledDom,
    window_title: &str,
    system_style: &SystemStyle,
) -> azul_core::styled_dom::StyledDom {
    use azul_layout::widgets::titlebar::Titlebar;

    let titlebar = Titlebar::from_system_style(window_title.into(), system_style);
    let titlebar_dom = titlebar.dom();

    // Style through `layout_window.style_user_dom` so titlebar control icons resolve.
    let titlebar_styled = layout_window.style_user_dom(titlebar_dom);

    // Wrap in an `Html` root rather than `Body` to avoid nested `body > body` 8px UA margins.
    let mut container_dom = azul_core::dom::Dom::create_html();
    let mut container =
        azul_core::styled_dom::StyledDom::create(&mut container_dom, azul_css::css::Css::empty());
    container.append_child(titlebar_styled);
    container.append_child(user_dom);
    container
}

/// Prepends a software menu bar above `user_dom` before `create_from_dom` on Linux/X11 when the
/// DOM declares a menu bar and no native GNOME/KDE global menu is active.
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

    // Use a column-flex `Html` root so the menu bar shrinks the `height: 100%` body rather than
    // overflowing the viewport.
    Dom::create_html()
        .with_css("display: flex; flex-direction: column; height: 100%;")
        .with_children(DomVec::from_vec(vec![menubar, user_dom]))
}

/// Converts an integer [`LayoutRect`] to a floating-point [`LogicalRect`] for FLIP transitions.
fn layout_rect_to_logical(r: azul_css::props::basic::LayoutRect) -> azul_core::geom::LogicalRect {
    azul_core::geom::LogicalRect {
        origin: azul_core::geom::LogicalPosition::new(r.origin.x as f32, r.origin.y as f32),
        size: azul_core::geom::LogicalSize::new(r.size.width as f32, r.size.height as f32),
    }
}

/// Collects open `<transient-window>` nodes, measures their subtrees, and records the diff on
/// `pending_transient_diff` (split out of `regenerate_layout` to separate root/popup borrows).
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
        // Read anchor rects from the root DOM before laying out popups.
        let forced: Vec<_> = layout_window.transient_windows.forced_open_nodes().to_vec();
        // A window the user docked onto a drop zone anchors to the zone.
        let overrides = layout_window.transient_windows.anchor_overrides();
        // Use viewport-relative anchor rects so scroll offsets are accounted for.
        let rects: Vec<_> = collect_open_transient_windows(styled, &forced, &overrides, |node| {
            layout_window.get_node_rect_in_viewport(azul_core::dom::DomNodeId {
                dom: DomId::ROOT_ID,
                node: azul_core::styled_dom::NodeHierarchyItemId::from_crate_internal(Some(node)),
            })
        });
        rects
    };
    // `anchor="viewport"` overlays cover the entire current window viewport.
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
            // Top/bottom popups (e.g. dropdowns and date pickers) are at least as wide as their
            // anchor unless constrained by screen space; left/right side panels keep measured width.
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
        // Preserve opener focus for popups opened declaratively via the `open` attribute.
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
    // Merge diffs across passes so unconsumed open/close pairs cancel and avoid flicker.
    layout_window.pending_transient_diff.merge(diff);

    // Rebuild the focus ring if popup keyboard ownership changed during this reconcile.
    if layout_window.transient_keyboard_owner().is_some() != keyboard_owned_before {
        layout_window.refresh_focus_ring();
    }
}

/// Creates a [`LayoutWindow`] sharing `app_font_manager`'s `parsed_fonts` and `embedded_fonts`
/// pools (falling back to a private manager if `None`) and installs the platform wallpaper reader.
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
