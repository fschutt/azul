//! Android GPU rendering path bridging `AndroidWindow` and `common::gles_gpu`.
//!
//! Windows configured for CPU rendering skip `GlesGpu` initialization entirely.
//! GPU-enabled windows (`AZ_BACKEND=gpu|auto`, `hw_accel`) acquire the `ANativeWindow`
//! at `InitWindow` before any `ANativeWindow_lock` CPU draw (since `ANativeWindow` permits
//! only one producer), submit frames via WebRender, and fall back to CPU on failure.

use std::{ffi::c_void, path::PathBuf, sync::Arc};

use azul_core::resources::TextAntialiasing;
use azul_layout::window_state::WindowCreateOptions;

#[cfg(feature = "ndk")]
use crate::desktop::shell2::common::gpu_lifecycle::Surface;

use super::{AndroidWindow, RenderBackend};
use crate::{
    desktop::shell2::common::{
        debug_server::LogCategory,
        gles_gpu::{
            request_for, trim_level_for_android, GlesGpu, GlesGpuConfig, GpuCtx, Outcome,
        },
        gpu_renderer,
        gpu_select::{decide, FailPlan, GpuRequest},
    },
    log_info,
};

impl AndroidWindow {
    /// Initializes the GPU executor if requested; CPU requests log the backend decision and return early.
    pub(super) fn init_gpu(&mut self, options: &WindowCreateOptions, text: TextAntialiasing) {
        let request = request_for(&self.common.app.settings().shell, options);
        if request == GpuRequest::Cpu {
            let decision = decide(GpuRequest::Cpu, None);
            log_info!(LogCategory::Rendering, "{}", decision.render_line());
            // The startup timeline (`AZ_STARTUP=1`) names the renderer the window got, whichever it is.
            self.common
                .app
                .startup()
                .mark_with("render_backend", || decision.timeline_detail());
            return;
        }
        let plan = FailPlan::parse(azul_core::run_mode::test_hooks().gpu_fail.as_deref());
        for note in plan.notes() {
            log_info!(LogCategory::Rendering, "[render] {}", note);
        }
        // WebRender's backend thread wakes the loop when a frame is built: the loop presents then.
        let bridge = Arc::clone(&self.bridge);
        let wake: Arc<dyn Fn() + Send + Sync> = Arc::new(move || bridge.wake());
        let mut gpu = GlesGpu::new(
            GlesGpuConfig::android(),
            request,
            plan,
            options.clone(),
            None,
            Some(wake),
        );
        // WebRender draws the text the app asked for, as the CPU renderer does (grayscale by default on a phone).
        gpu.set_text_antialiasing(text.mode);
        // The marks of the bring-up go to the startup timeline (`AZ_STARTUP=1`), under the names the Android window's other marks have;
        // `render_backend` keeps its own name, the timeline's headline reads it.
        let app = Arc::clone(&self.common.app);
        gpu.set_marker(Box::new(move |name, detail| {
            let name: &'static str = match name {
                "egl_ready" => "android:egl_ready",
                "gl_context_ready" => "android:gl_context_ready",
                "webrender_ready" => "android:webrender_ready",
                "first_gpu_frame_started" => "android:first_gpu_frame_started",
                "first_gpu_frame_done" => "android:first_gpu_frame_done",
                other => other,
            };
            app.startup().mark_with(name, || detail.to_owned());
        }));
        self.gpu = Some(gpu);
        self.backend = RenderBackend::Gpu;
    }

    /// Configures the shader cache directory (preferring the app's `cache` dir, falling back to `files`).
    pub(super) fn set_shader_cache_dir(&mut self, internal_data_path: Option<PathBuf>) {
        let Some(files) = internal_data_path else {
            return;
        };
        // The first candidate whose app directory exists (`cache` always does); the other is the fallback.
        let dir = crate::desktop::shader_cache::choose_android_cache_dir(&files, |dir| {
            std::fs::metadata(dir).is_ok_and(|m| m.is_dir())
        });
        if let (Some(gpu), Some(dir)) = (self.gpu.as_mut(), dir) {
            gpu.set_shader_cache_dir(Some(dir));
        }
    }

    /// Whether this window draws on the CPU (the CPU renderer was asked for, or the GPU path gave up): its retained frame is
    /// what the shell posts, and the surface has no other producer.
    pub(super) fn draws_on_cpu(&self) -> bool {
        self.backend != RenderBackend::Gpu
    }

    /// Attaches the GPU surface on `InitWindow` before any CPU frame is drawn onto `native_window`.
    #[cfg(feature = "ndk")]
    pub(super) fn gpu_surface_created(&mut self) {
        let Some(surface) = self.gpu_surface() else {
            return;
        };
        let outcome = self.with_gpu(|gpu, ctx| gpu.surface_created(ctx, surface));
        self.after_gpu(outcome);
        // A new surface wants its first frame.
        self.gpu_present_owed = true;
    }

    /// Destroys the EGL surface on `TerminateWindow` before `native_window` is dropped.
    pub(super) fn gpu_surface_destroyed(&mut self) {
        let outcome = self.with_gpu(GlesGpu::surface_destroyed);
        self.after_gpu(outcome);
    }

    /// A new size or density of the surface the window has.
    #[cfg(feature = "ndk")]
    pub(super) fn gpu_resized(&mut self) {
        let Some(surface) = self.gpu_surface() else {
            return;
        };
        let outcome = self.with_gpu(|gpu, ctx| gpu.resized(ctx, surface));
        self.after_gpu(outcome);
        self.gpu_present_owed = true;
    }

    /// `onTrimMemory(level)` / `onLowMemory`: the renderer's caches, and with no window on screen the renderer and the context.
    pub(super) fn gpu_trim(&mut self, level: i32) {
        if let Some(level) = trim_level_for_android(level) {
            let outcome = self.with_gpu(|gpu, ctx| gpu.trim(ctx, level));
            self.after_gpu(outcome);
        }
    }

    /// Submits either a full WebRender frame (after layout, display list changes, or virtual view updates)
    /// or a lightweight transaction when only scroll, property, or image state changed.
    pub(super) fn gpu_submit(&mut self, regenerated: bool) {
        if self.gpu.is_none() {
            return;
        }
        let owes_full = regenerated
            || self.common.display_list_dirty
            || self
                .common
                .layout_window
                .as_ref()
                .is_some_and(|lw| !lw.pending_virtual_view_updates.is_empty());
        if owes_full {
            self.common.display_list_dirty = false;
            gpu_renderer::submit_full_frame(&mut self.common);
            return;
        }
        // Advance easing-based scroll animations, as the desktop GL shells do before a lightweight frame.
        if let Some(lw) = self.common.layout_window.as_mut() {
            let now = azul_core::task::Instant::System(std::time::Instant::now().into());
            if lw.scroll_manager.tick(now).needs_repaint {
                lw.scroll_manager.calculate_scrollbar_states();
            }
        }
        let _ = gpu_renderer::submit_lightweight(&mut self.common, "Android");
    }

    /// Presents a built GPU frame or pending redraw; no-op when rendering on the CPU path.
    pub(super) fn gpu_present(&mut self) {
        if self.backend != RenderBackend::Gpu || self.gpu.is_none() {
            return;
        }
        let ready = self.gpu.as_ref().is_some_and(GlesGpu::take_frame_ready);
        // Present `RedrawNeeded` only once WebRender has a frame ready, avoiding an empty swap.
        let owed = self.gpu_present_owed && self.gpu.as_ref().is_some_and(GlesGpu::has_frame);
        if ready || owed {
            self.gpu_present_owed = false;
            if let Some(gpu) = self.gpu.as_mut() {
                gpu.set_present_reason(if ready { "frame" } else { "redraw" });
            }
            let outcome = self.with_gpu(GlesGpu::present);
            self.after_gpu(outcome);
            // A GPU window that is still a GPU window posted its picture (one that fell back to the CPU signals from the CPU path).
            if self.backend == RenderBackend::Gpu {
                self.first_frame_posted();
            }
        }
    }

    /// Records frame timing statistics after posting a CPU frame (raster time plus lock/copy/present).
    #[cfg(all(feature = "ndk", feature = "cpurender"))]
    pub(super) fn note_posted_frame(&mut self, present_started: std::time::Instant) {
        let present_us = u64::try_from(present_started.elapsed().as_micros()).unwrap_or(u64::MAX);
        let draw_us = std::mem::take(&mut self.raster_since_post_us).saturating_add(present_us);
        let at_us = u64::try_from(self.frame_clock.elapsed().as_micros()).unwrap_or(u64::MAX);
        if let Some(line) = self.frame_stats.record(at_us, Some(draw_us)) {
            log_info!(LogCategory::Rendering, "{}", line);
        }
    }

    /// `close()`: the GPU path goes (the surface, the renderer, the context, in that order) before the common state's renderer is
    /// asked to deinit.
    pub(super) fn gpu_shutdown(&mut self) {
        let outcome = self.with_gpu(GlesGpu::shutdown);
        self.after_gpu(outcome);
        self.gpu = None;
    }

    /// The surface the window has, in device pixels, and the engine's factor.
    #[cfg(feature = "ndk")]
    fn gpu_surface(&self) -> Option<Surface> {
        let window = self.native_window.as_ref()?;
        let scale = self.common.current_window_state().size.dpi as f32 / 96.0;
        Some(Surface::new(
            u32::try_from(window.width()).unwrap_or(0),
            u32::try_from(window.height()).unwrap_or(0),
            scale,
        ))
    }

    /// The `ANativeWindow*` of the surface the window has.
    fn native_window_ptr(&self) -> Option<*mut c_void> {
        #[cfg(feature = "ndk")]
        {
            self.native_window
                .as_ref()
                .map(|window| window.ptr().as_ptr().cast::<c_void>())
        }
        #[cfg(not(feature = "ndk"))]
        {
            None
        }
    }

    /// Runs `call` with the executor and the window's common state; `None` when there is no GPU path.
    fn with_gpu(
        &mut self,
        call: impl FnOnce(&mut GlesGpu, &mut GpuCtx<'_>) -> Outcome,
    ) -> Option<Outcome> {
        let mut gpu = self.gpu.take()?;
        let native_window = self.native_window_ptr();
        let outcome = {
            let mut ctx = GpuCtx {
                common: &mut self.common,
                native_window,
            };
            call(&mut gpu, &mut ctx)
        };
        self.gpu = Some(gpu);
        Some(outcome)
    }

    /// Handles a GPU fallback outcome by switching to the CPU backend and requesting a full repaint.
    fn after_gpu(&mut self, outcome: Option<Outcome>) {
        if let Some(Outcome::FellBack(_)) = outcome {
            self.backend = RenderBackend::Cpu;
            self.gpu = None;
            self.gpu_present_owed = false;
            self.cpu_backend.force_full_repaint = true;
            self.present.surface_changed();
            self.common
                .request_regeneration(azul_core::callbacks::RelayoutReason::RefreshDom);
        }
    }
}
