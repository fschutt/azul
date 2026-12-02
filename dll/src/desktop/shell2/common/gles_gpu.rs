//! The GPU path of a phone window that draws with OpenGL ES over EGL (Android), and of its host test (Linux, Mesa): the
//! executor of the lifecycle reducer the iOS shell follows too (`gpu_lifecycle`). An EGL surface on the window, an
//! OpenGL ES 3 context, and the engine's WebRender on it, exactly as the desktop GL shells use it.
//!
//! # Who owns what
//!
//! The window owns one [`GlesGpu`]. It owns the reducer, the EGL session (display, config, context, window surface), the
//! GL function table and the cell WebRender reports the damage of a frame to; the renderer, its API and the document
//! stay where every GL window keeps them, in `CommonWindowState` (`gpu_renderer::install`). Nothing is global. Every call
//! is made on the thread that runs the window's loop: an EGL context is current on one thread at a time (on Android the
//! `android_main` thread, never the Java UI thread).
//!
//! # The loop
//!
//! The shell turns what Android says into events and hands them to [`GlesGpu::feed`] (or one of its named wrappers); the
//! reducer answers with actions, which [`GlesGpu::perform`] performs in order. A failed action is reported back as
//! `Event::ActionFailed`; the reducer answers with the teardown and `FallBackToCpu`, which ends the GPU path with ONE
//! diagnostic line. The window surface is destroyed before the native window is let go and before the CPU path may lock
//! the window (an `ANativeWindow` has one producer at a time).
//!
//! - `InitWindow` is `Event::SurfaceCreated`, before any CPU frame: a window the CPU path locked can never get an EGL
//!   surface.
//! - `TerminateWindow` is `Event::SurfaceDestroyed`: the EGL surface goes, the CONTEXT AND THE RENDERER STAY (current with
//!   no surface, `EGL_KHR_surfaceless_context`, or on a 1 x 1 pbuffer): a rotation or a home press costs one new window
//!   surface, not the glyph atlas and the compiled programs.
//! - `onTrimMemory` and `onLowMemory` are `Event::TrimMemory`.
//! - The destroying actions make the context current themselves: an answer that tears down holds no `MakeCurrent`.

use std::{
    cell::Cell,
    ffi::c_void,
    path::PathBuf,
    sync::{Arc, Condvar, Mutex},
    time::Instant,
};

use azul_core::gl::OptionGlContextPtr;
use azul_layout::{window::FrameDamage, window_state::WindowCreateOptions};

use super::{
    debug_server::LogCategory,
    egl_gles::{DisplayKind, EglApi, EglFailure, EglSession, GlesFunctions},
    egl_pure::{egl_error_name, EglInt, SwapError, EGL_PBUFFER_BIT, EGL_WINDOW_BIT},
    event::CommonWindowState,
    frame_stats::FrameStats,
    gles_control,
    gles_trace,
    gpu_lifecycle::{Action, Event, GpuLifecycle, Phase, Surface, TrimLevel},
    gpu_renderer::{self, GpuDevice, InitParams, GpuTextRendering},
    gpu_select::{decide, Decision, FailPlan, GpuFallback, GpuRequest, GpuStage, Ran},
};
use crate::{
    desktop::wr_translate2::{device_rects_to_present_rects, Notifier, PartialPresentDamage},
    log_info, log_warn,
};

#[cfg(target_os = "android")]
#[link(name = "android")]
extern "C" {
    /// `ANativeWindow_setBuffersGeometry` (`libandroid`): with `0, 0` and the config's
    /// `EGL_NATIVE_VISUAL_ID` the window keeps its own size and takes the pixel format its EGL surface draws in.
    fn ANativeWindow_setBuffersGeometry(
        window: *mut c_void,
        width: i32,
        height: i32,
        format: i32,
    ) -> i32;
}

/// Gives the native window the pixel format of the EGL config; the status of the platform call, 0 for success. Off
/// Android there is no native window.
#[allow(unused_variables)]
fn set_window_format(window: *mut c_void, format: EglInt) -> i32 {
    #[cfg(target_os = "android")]
    {
        // SAFETY: `window` is the live `ANativeWindow*` the shell lent for the length of the call.
        unsafe { ANativeWindow_setBuffersGeometry(window, 0, 0, format) }
    }
    #[cfg(not(target_os = "android"))]
    {
        0
    }
}

/// The first presents of a renderer that are described in the log.
const DESCRIBED_PRESENTS: u32 = 3;

/// EXPERIMENT (the Android GPU root-cause hunt, never for master): `AZ_GPU_CONTROL=1` runs the control ladder (`gles_control`: GL
/// without WebRender, every phase swapped to the window and held) before WebRender is made.
fn control_requested() -> bool {
    azul_css::env::EnvSource::var(&crate::env::ProcessEnv::new(), "AZ_GPU_CONTROL")
        .is_some_and(|value| !value.is_empty() && value != "0" && value != "after")
}

/// EXPERIMENT: `AZ_GPU_CONTROL=after` runs the ladder once, quickly (no holds, the first binding mode only), AFTER WebRender's third frame: the
/// same plain GL, in the process and the context WebRender has been using.
fn control_after_requested() -> bool {
    azul_css::env::EnvSource::var(&crate::env::ProcessEnv::new(), "AZ_GPU_CONTROL").is_some_and(|value| value == "after")
}

/// EXPERIMENT: `AZ_GL_TRACE=<level>[:<file>]` starts the loader crate's trace of every GL call (level 1: only the calls that left a GL
/// error, 2: every call) once the function table is loaded.
fn gl_trace_spec() -> Option<(u8, Option<String>)> {
    let value = azul_css::env::EnvSource::var(&crate::env::ProcessEnv::new(), "AZ_GL_TRACE")?;
    let (level, path) = match value.split_once(':') {
        Some((level, path)) => (level, Some(path.to_owned())),
        None => (value.as_str(), None),
    };
    let level: u8 = level.trim().parse().ok()?;
    (level > 0).then_some((level, path))
}

/// EXPERIMENT: `AZ_GPU_DRAWS=1` reads back, after every draw call of the first two frames, what the draw changed (`Device::set_draw_probe`).
fn draw_probe_requested() -> bool {
    azul_css::env::EnvSource::var(&crate::env::ProcessEnv::new(), "AZ_GPU_DRAWS")
        .is_some_and(|value| !value.is_empty() && value != "0")
}

/// EXPERIMENT: `AZ_GPU_PICTURES=1` writes, after each of the first two frames, pictures of the picture cache tiles and of the window's
/// framebuffer (shrunk by 8) into the log (`gles_trace::picture_lines`).
fn pictures_requested() -> bool {
    azul_css::env::EnvSource::var(&crate::env::ProcessEnv::new(), "AZ_GPU_PICTURES")
        .is_some_and(|value| !value.is_empty() && value != "0")
}

/// EXPERIMENT: `AZ_GPU_COMPOSITE=1` runs WebRender's own composite program on a synthetic tile after the first frame
/// (`Renderer::debug_composite_probe`).
fn composite_probe_requested() -> bool {
    azul_css::env::EnvSource::var(&crate::env::ProcessEnv::new(), "AZ_GPU_COMPOSITE")
        .is_some_and(|value| !value.is_empty() && value != "0")
}

/// How long the control ladder holds each picture on the window after a swap.
const CONTROL_HOLD: std::time::Duration = std::time::Duration::from_millis(700);

/// Where the path finds its libraries and what it makes its surfaces of.
#[derive(Debug, Clone)]
pub struct GlesGpuConfig {
    /// The EGL libraries, first that loads.
    pub egl_libraries: Vec<&'static str>,
    /// The OpenGL ES libraries whose symbols are the core functions, first that loads.
    pub gles_libraries: Vec<&'static str>,
    /// Which display.
    pub display: DisplayKind,
    /// The `EGL_SURFACE_TYPE` masks to try for the config, best first.
    pub surface_types: Vec<EglInt>,
    /// The window's surface is a pbuffer of the window's size (a host with no window system: the test), not a native
    /// window's.
    pub offscreen: bool,
}

impl GlesGpuConfig {
    /// A phone: `libEGL.so`, `libGLESv3.so` (all of ES 2 as well), the platform's display, a config that can make a
    /// window surface and a pbuffer (so the context can run without the window), else a window only.
    #[must_use]
    pub fn android() -> Self {
        Self {
            egl_libraries: vec!["libEGL.so"],
            gles_libraries: vec!["libGLESv3.so", "libGLESv2.so"],
            display: DisplayKind::Default,
            surface_types: vec![EGL_WINDOW_BIT | EGL_PBUFFER_BIT, EGL_WINDOW_BIT],
            offscreen: false,
        }
    }

    /// A Linux host with Mesa: no window system, a pbuffer where the window's surface would be.
    #[must_use]
    pub fn host_offscreen() -> Self {
        Self {
            egl_libraries: vec!["libEGL.so.1", "libEGL.so"],
            gles_libraries: vec!["libGLESv2.so.2", "libGLESv2.so"],
            display: DisplayKind::SurfacelessMesa,
            surface_types: vec![EGL_PBUFFER_BIT],
            offscreen: true,
        }
    }
}

/// What a window asks of the renderer: `AZ_BACKEND` as the app's environment typed it, then the window's `hw_accel`
/// (its own renderer options, else the window state's), then the CPU renderer (`GpuRequest::resolve`).
#[must_use]
pub fn request_for(
    shell: &crate::desktop::shell_settings::ShellSettings,
    options: &WindowCreateOptions,
) -> GpuRequest {
    let hw_accel = options
        .renderer
        .as_option()
        .map(|r| r.hw_accel)
        .or(Some(options.window_state.renderer_options.hw_accel));
    GpuRequest::resolve(shell.backend.as_deref(), hw_accel)
}

/// What the GPU path does for an Android `onTrimMemory` level (`ComponentCallbacks2`): nothing below
/// `TRIM_MEMORY_RUNNING_LOW` (10: `RUNNING_MODERATE` is 5), the renderer's caches from there (`RUNNING_LOW` 10,
/// `RUNNING_CRITICAL` 15, and `UI_HIDDEN` 20: the home button, the process is not yet on the LRU list and the user may be back in a
/// second: the compiled programs and the context stay), and from `TRIM_MEMORY_BACKGROUND` (40: the process is on the LRU list;
/// `MODERATE` 60, `COMPLETE` 80) the renderer and the context too when no surface needs them (the reducer makes a heavy trim with
/// a surface a light one).
#[must_use]
pub const fn trim_level_for_android(level: i32) -> Option<TrimLevel> {
    if level >= 40 {
        Some(TrimLevel::Heavy)
    } else if level >= 10 {
        Some(TrimLevel::Light)
    } else {
        None
    }
}

/// What the shell lends the GPU path for the length of one call.
pub struct GpuCtx<'a> {
    /// The window's common state: where the renderer, its API, the document and the GL context live.
    pub common: &'a mut CommonWindowState,
    /// The `ANativeWindow*` of the surface, while the window has one (`None` on a host with an offscreen surface).
    pub native_window: Option<*mut c_void>,
}

/// What a call did to the choice of renderer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// The GPU path runs (or nothing changed about it).
    Gpu,
    /// The GPU path ended in this call: the CPU renderer draws from now on, and why. The window's surface is destroyed;
    /// the shell re-arms its CPU present path and asks for a full frame.
    FellBack(GpuFallback),
}

/// What one action did.
enum Performed {
    Done,
    FellBack(GpuFallback),
}

/// Reports a named point of the start (`egl_ready`, `gl_context_ready`, ...) with a detail: the shell's startup timeline.
pub type Marker = Box<dyn Fn(&'static str, &str)>;

/// The GPU path of one window.
pub struct GlesGpu {
    config: GlesGpuConfig,
    lifecycle: GpuLifecycle,
    request: GpuRequest,
    plan: FailPlan,
    options: WindowCreateOptions,
    /// The cache directory of compiled programs (`None`: not kept).
    shader_cache_dir: Option<PathBuf>,
    /// How WebRender draws text (what `AppConfig::text_antialiasing` asks for; the platform's default until told).
    text: GpuTextRendering,
    /// Wakes the loop from WebRender's backend thread when a frame is built.
    wake: Option<Arc<dyn Fn() + Send + Sync>>,
    mark: Option<Marker>,
    /// Set by WebRender's notifier (on its backend thread) when it has built a frame; the loop presents when it finds it set.
    frame_ready: Arc<(Mutex<bool>, Condvar)>,
    /// The current renderer has built at least one frame (what [`Self::has_frame`] says): a present before that would swap an
    /// empty buffer (WebRender renders nothing when it holds no document), a black flash before the first picture.
    frame_seen: Cell<bool>,
    session: Option<EglSession>,
    functions: Option<GlesFunctions>,
    /// The cell WebRender reports the damaged region of a frame to (buffer age).
    damage: PartialPresentDamage,
    /// The driver, once a renderer was made on it.
    device: Option<GpuDevice>,
    /// The frame size of the surface in device pixels.
    size_px: (u32, u32),
    /// The next swap is a full one: a new surface, a new size, a renderer that was just made.
    full_swap_owed: bool,
    /// How many renderers were made: from the second on, the registries of the first one's keys are cleared first.
    renderers_made: u32,
    /// The first frame of the current renderer is timed (WebRender compiles its programs lazily, in that frame).
    first_frame_pending: bool,
    /// A swap that found the surface gone was reported for the current surface (one line, not one per frame).
    swap_loss_reported: bool,
    /// The window's new surface has shown nothing yet: it is cleared to the window's colour and swapped once (`prime_surface`), so that
    /// the window is not black for the seconds WebRender needs to compile its programs on a cold start.
    prime_owed: bool,
    /// How many frames the current renderer presented (the first few are described in the log: what WebRender drew and what the
    /// framebuffer held before the swap).
    presents: u32,
    /// Why the next present was asked for (`frame`: WebRender built one, `redraw`: the system wants the content again).
    present_reason: &'static str,
    /// What the window decided about its renderer.
    decision: Option<Decision>,
    /// The frames this path presents, measured inside the engine: one `[render] frames n=..` line a second while they come
    /// one after another (`common::frame_stats`), which is how the phone QA tells the frame times of the two renderers.
    frame_stats: FrameStats,
    /// The clock of `frame_stats`: microseconds since the path was made.
    clock: Instant,
}

impl std::fmt::Debug for GlesGpu {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GlesGpu")
            .field("phase", &self.lifecycle.phase())
            .field("request", &self.request)
            .finish()
    }
}

fn fallback_of_egl(failure: &EglFailure, default: GpuStage) -> GpuFallback {
    let stage = GpuStage::parse(failure.stage).unwrap_or(default);
    GpuFallback::new(stage, &failure.to_string())
}

impl GlesGpu {
    /// The GPU path of a window that asked for `request` (never [`GpuRequest::Cpu`]: the shell makes none then).
    /// `plan` is what a test run made fail on purpose (`AZ_GPU_FAIL`), empty in a shipped app. `options` are the window's
    /// creation options (the renderer's clear colour and debug flags come from them). `shader_cache_dir` is where the
    /// compiled programs are kept between runs. `wake` wakes the loop from WebRender's backend thread.
    #[must_use]
    pub fn new(
        config: GlesGpuConfig,
        request: GpuRequest,
        plan: FailPlan,
        options: WindowCreateOptions,
        shader_cache_dir: Option<PathBuf>,
        wake: Option<Arc<dyn Fn() + Send + Sync>>,
    ) -> Self {
        Self {
            config,
            lifecycle: GpuLifecycle::new(),
            request,
            plan,
            options,
            shader_cache_dir,
            text: GpuTextRendering::default(),
            wake,
            mark: None,
            frame_ready: Arc::new((Mutex::new(false), Condvar::new())),
            frame_seen: Cell::new(false),
            session: None,
            functions: None,
            damage: PartialPresentDamage::default(),
            device: None,
            size_px: (0, 0),
            full_swap_owed: true,
            renderers_made: 0,
            first_frame_pending: false,
            swap_loss_reported: false,
            prime_owed: false,
            presents: 0,
            present_reason: "frame",
            decision: None,
            frame_stats: FrameStats::new(),
            clock: Instant::now(),
        }
    }

    /// Reports the named points of the start to `mark` (the startup timeline).
    pub fn set_marker(&mut self, mark: Marker) {
        self.mark = Some(mark);
    }

    /// Where the compiled programs are kept between runs; takes effect when the next renderer is made (the app's directory is known
    /// once the activity is, which is after the window).
    pub fn set_shader_cache_dir(&mut self, dir: Option<PathBuf>) {
        self.shader_cache_dir = dir;
    }

    /// How WebRender draws text: what the app's `AppConfig::text_antialiasing` asks for, decided as the CPU renderer decides it
    /// (`gpu_renderer::webrender_text_aa`). Takes effect when the next renderer is made, so it is called before the first surface.
    pub fn set_text_antialiasing(&mut self, mode: azul_core::resources::TextAntialiasMode) {
        self.text = gpu_renderer::webrender_text_aa(mode, gpu_renderer::PHONE);
    }

    fn note(&self, name: &'static str, detail: &str) {
        if let Some(mark) = &self.mark {
            mark(name, detail);
        }
    }

    /// What the window decided about its renderer, once it did (the lines of the QA contract were written for it).
    #[must_use]
    pub const fn decision(&self) -> Option<&Decision> {
        self.decision.as_ref()
    }

    /// The driver the renderer runs on, while one does.
    #[must_use]
    pub const fn device(&self) -> Option<&GpuDevice> {
        self.device.as_ref()
    }

    /// Whether WebRender has built a frame since the last call, and clears the flag. WebRender builds a frame on its own
    /// thread after a transaction (`submit_full_frame`) and wakes the loop when it is done: the loop presents then, not
    /// at once (a render right after the transaction draws the frame before it).
    #[must_use]
    pub fn take_frame_ready(&self) -> bool {
        let ready = match self.frame_ready.0.lock() {
            Ok(mut ready) => std::mem::take(&mut *ready),
            Err(poisoned) => std::mem::take(&mut *poisoned.into_inner()),
        };
        if ready {
            self.frame_seen.set(true);
        }
        ready
    }

    /// Whether the current renderer has built a frame (and so has something to show): the shell presents a surface's content
    /// again (`RedrawNeeded`, a new surface) only then, and the first picture is the frame WebRender announces.
    #[must_use]
    pub fn has_frame(&self) -> bool {
        self.frame_seen.get()
    }

    /// Waits up to `timeout` for WebRender to build a frame, and clears the flag: `true` when it did. For a host test; a
    /// shell sleeps in its own loop and calls [`Self::take_frame_ready`] when it wakes.
    #[must_use]
    pub fn wait_frame_ready(&self, timeout: std::time::Duration) -> bool {
        let (lock, signal) = &*self.frame_ready;
        let Ok(mut ready) = lock.lock() else {
            return false;
        };
        let deadline = Instant::now() + timeout;
        while !*ready {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return false;
            }
            match signal.wait_timeout(ready, left) {
                Ok((next, _)) => ready = next,
                Err(_) => return false,
            }
        }
        *ready = false;
        self.frame_seen.set(true);
        true
    }

    /// The GL function table of the context, while there is one (a host test reads the picture back through it).
    #[must_use]
    pub fn gl(&self) -> Option<std::rc::Rc<gl_context_loader::GenericGlContext>> {
        self.functions.as_ref().map(|f| f.context.clone())
    }

    /// How many renderers this window made (a lost context makes a second one).
    #[must_use]
    pub const fn renderers_made(&self) -> u32 {
        self.renderers_made
    }

    /// Where the reducer stands.
    #[must_use]
    pub fn phase(&self) -> Phase {
        self.lifecycle.phase()
    }

    /// Whether a context exists (it outlives the surface until a heavy trim).
    #[must_use]
    pub const fn has_context(&self) -> bool {
        self.session.is_some()
    }

    /// Whether the GPU path still runs: it has not ended with a fallback and was not shut down.
    #[must_use]
    pub fn is_running(&self) -> bool {
        self.lifecycle.fallback().is_none() && self.lifecycle.phase() != Phase::Closed
    }

    /// The window has a surface: `InitWindow`.
    pub fn surface_created(&mut self, ctx: &mut GpuCtx<'_>, surface: Surface) -> Outcome {
        let outcome = self.feed(ctx, Event::SurfaceCreated(surface));
        // The contract line again for the surface that came (the first one wrote it with the renderer): the log of a long
        // run has rolled the first one away, and "which renderer draws this window now" must stay answerable.
        if outcome == Outcome::Gpu {
            if let Some(decision) = self.decision.as_ref().filter(|d| d.ran == Ran::Gpu) {
                log_info!(LogCategory::Rendering, "{}", decision.render_line());
            }
        }
        outcome
    }

    /// The window's surface is going: `TerminateWindow`. Call it BEFORE the native window is released.
    pub fn surface_destroyed(&mut self, ctx: &mut GpuCtx<'_>) -> Outcome {
        self.feed(ctx, Event::SurfaceDestroyed)
    }

    /// The window has another size or density.
    pub fn resized(&mut self, ctx: &mut GpuCtx<'_>, surface: Surface) -> Outcome {
        self.feed(ctx, Event::Resized(surface))
    }

    /// The system wants memory back.
    pub fn trim(&mut self, ctx: &mut GpuCtx<'_>, level: TrimLevel) -> Outcome {
        self.feed(ctx, Event::TrimMemory(level))
    }

    /// Why the next present is asked for (`frame`: WebRender announced one, `redraw`: the system wants the content again): said
    /// in the log line that describes the first presents.
    pub fn set_present_reason(&mut self, reason: &'static str) {
        self.present_reason = reason;
    }

    /// A frame is wanted: renders what WebRender has built and swaps it. The frame may be dropped (no surface), or the
    /// path may end (a context that cannot be rebuilt).
    pub fn present(&mut self, ctx: &mut GpuCtx<'_>) -> Outcome {
        self.feed(ctx, Event::Frame)
    }

    /// The context was reported lost.
    pub fn context_lost(&mut self, ctx: &mut GpuCtx<'_>) -> Outcome {
        self.feed(ctx, Event::ContextLost)
    }

    /// The window is closing.
    pub fn shutdown(&mut self, ctx: &mut GpuCtx<'_>) -> Outcome {
        self.feed(ctx, Event::Shutdown)
    }

    /// One event in; its actions performed; what a failed action asks for performed too. Returns the choice of renderer
    /// that stands at the end.
    pub fn feed(&mut self, ctx: &mut GpuCtx<'_>, event: Event) -> Outcome {
        let mut outcome = Outcome::Gpu;
        let mut actions = self.lifecycle.step(event);
        // The answer to a failure holds teardown actions and the fall-back, which cannot fail again; a rebuild that fails
        // answers with the fall-back at the second round. The bound is a guard, not a rule.
        for _ in 0..4 {
            let mut failure = None;
            for action in actions.drain(..) {
                match self.perform(action, ctx) {
                    Ok(Performed::Done) => {}
                    Ok(Performed::FellBack(fallback)) => outcome = Outcome::FellBack(fallback),
                    Err(fallback) => {
                        failure = Some(fallback);
                        break;
                    }
                }
            }
            match failure {
                Some(fallback) => actions = self.lifecycle.step(Event::ActionFailed(fallback)),
                None => break,
            }
        }
        outcome
    }

    /// Performs one action on this thread's EGL. `Err` is the failure the reducer is told about.
    fn perform(&mut self, action: Action, ctx: &mut GpuCtx<'_>) -> Result<Performed, GpuFallback> {
        match action {
            Action::CreateContext => self.create_context().map(|()| Performed::Done),
            Action::CreateSurface(surface) => {
                self.create_surface(surface, ctx).map(|()| Performed::Done)
            }
            Action::ResizeSurface(surface) => {
                self.size_px = (surface.width, surface.height);
                // The old damage says nothing about a surface of another size.
                self.full_swap_owed = true;
                let _ = self.damage.take();
                Ok(Performed::Done)
            }
            Action::MakeCurrent => {
                self.make_current()?;
                // A surface that comes while the renderer is kept (a rotation, the app coming back) is shown at once; the first
                // surface is shown after the function table is loaded (`build_renderer`).
                self.prime_surface(ctx);
                Ok(Performed::Done)
            }
            Action::BuildRenderer => self.build_renderer(ctx).map(|()| Performed::Done),
            Action::Present => self.render_and_swap(ctx).map(|()| Performed::Done),
            Action::ReleaseCaches => {
                if let Some(api) = ctx.common.render_api.as_ref() {
                    api.notify_memory_pressure();
                }
                Ok(Performed::Done)
            }
            Action::Finish => {
                if let Some(functions) = &self.functions {
                    functions.context.finish();
                }
                Ok(Performed::Done)
            }
            // The loop polls at the frame interval while there is a surface and the swap waits for the display's vertical
            // blank (`eglSwapInterval(1)`): no frame clock of this path's own to start or stop.
            Action::StartFrames | Action::StopFrames => Ok(Performed::Done),
            Action::DestroySurface => {
                if let Some(session) = self.session.as_mut() {
                    session.destroy_window_surface();
                }
                self.full_swap_owed = true;
                Ok(Performed::Done)
            }
            Action::DestroyRenderer => {
                self.destroy_renderer(ctx);
                Ok(Performed::Done)
            }
            Action::DestroyContext => {
                // The renderer's objects are gone (`DestroyRenderer` came first); dropping the session unbinds the context
                // and destroys it. The display is the process's and stays.
                self.functions = None;
                self.session = None;
                self.device = None;
                Ok(Performed::Done)
            }
            Action::AbandonGl => {
                self.abandon(ctx);
                Ok(Performed::Done)
            }
            Action::FallBackToCpu(fallback) => {
                self.ended(ctx, &fallback);
                Ok(Performed::FellBack(fallback))
            }
        }
    }

    /// `eglGetDisplay`, `eglInitialize`, a config, an OpenGL ES 3 context.
    fn create_context(&mut self) -> Result<(), GpuFallback> {
        if self.plan.fails(GpuStage::Library) {
            return Err(GpuFallback::injected(GpuStage::Library));
        }
        let api = EglApi::load(&self.config.egl_libraries)
            .map_err(|e| fallback_of_egl(&e, GpuStage::Library))?;
        if self.plan.fails(GpuStage::Context) {
            return Err(GpuFallback::injected(GpuStage::Context));
        }
        let session = EglSession::open(api, self.config.display, &self.config.surface_types)
            .map_err(|e| fallback_of_egl(&e, GpuStage::Context))?;
        let info = session.info();
        let summary = format!(
            "EGL {}.{} {}: surfaceless context {}, buffer age {}, swap with damage {}, pbuffer {}, depth {} stencil {}",
            info.version.0,
            info.version.1,
            info.vendor,
            info.caps.surfaceless_context,
            info.caps.buffer_age,
            info.caps.swap_with_damage_symbol().is_some(),
            info.pbuffer_capable,
            info.depth_stencil.0,
            info.depth_stencil.1
        );
        log_info!(LogCategory::Rendering, "[render] {}", summary);
        self.note("egl_ready", &summary);
        self.session = Some(session);
        Ok(())
    }

    /// The EGL surface of the native window (or, off a phone, an offscreen one of the window's size).
    fn create_surface(&mut self, surface: Surface, ctx: &GpuCtx<'_>) -> Result<(), GpuFallback> {
        if self.plan.fails(GpuStage::Surface) {
            return Err(GpuFallback::injected(GpuStage::Surface));
        }
        let offscreen = self.config.offscreen;
        let Some(session) = self.session.as_mut() else {
            return Err(GpuFallback::new(GpuStage::Surface, "there is no EGL session"));
        };
        if offscreen {
            session
                .create_offscreen_surface(surface.width, surface.height)
                .map_err(|e| fallback_of_egl(&e, GpuStage::Surface))?;
        } else {
            let Some(window) = ctx.native_window else {
                return Err(GpuFallback::new(GpuStage::Surface, "the window has no native window"));
            };
            // The window takes the pixel format of the config, at its own size, before the surface is made.
            let status = set_window_format(window, session.info().native_visual_id);
            if status != 0 {
                return Err(GpuFallback::new(
                    GpuStage::Surface,
                    &format!("ANativeWindow_setBuffersGeometry returned {status}"),
                ));
            }
            session
                .create_window_surface(window)
                .map_err(|e| fallback_of_egl(&e, GpuStage::Surface))?;
            self.prime_owed = true;
        }
        self.size_px = (surface.width, surface.height);
        self.full_swap_owed = true;
        self.swap_loss_reported = false;
        let _ = self.damage.take();
        Ok(())
    }

    /// The context current on this thread, with the surface it has.
    fn make_current(&mut self) -> Result<(), GpuFallback> {
        if self.plan.fails(GpuStage::MakeCurrent) {
            return Err(GpuFallback::injected(GpuStage::MakeCurrent));
        }
        let Some(session) = self.session.as_mut() else {
            return Err(GpuFallback::new(GpuStage::MakeCurrent, "there is no EGL session"));
        };
        session
            .bind()
            .map_err(|e| fallback_of_egl(&e, GpuStage::MakeCurrent))?;
        if session.has_window_surface() {
            // Paces the frame loop: a swap waits for the display's vertical blank.
            let _ = session.set_swap_interval(1);
        }
        Ok(())
    }

    /// A window surface that has shown nothing yet is cleared to the window's colour and swapped once: the window shows its own background
    /// while WebRender compiles its programs (black until then otherwise: the system has nothing of the app to show), and the log says
    /// whether a swap reaches the screen at all. Once per surface; nothing without a window surface and a function table.
    fn prime_surface(&mut self, ctx: &mut GpuCtx<'_>) {
        if !self.prime_owed || self.config.offscreen {
            return;
        }
        let (Some(session), Some(functions)) = (self.session.as_ref(), self.functions.as_ref()) else {
            return;
        };
        if !session.has_window_surface() {
            return;
        }
        let colour = ctx.common.clear_color();
        let unit = |channel: u8| f32::from(channel) / 255.0;
        functions
            .context
            .clear_color(unit(colour.r), unit(colour.g), unit(colour.b), unit(colour.a));
        functions.context.clear(azul_core::glconst::COLOR_BUFFER_BIT);
        let size = session.surface_size().unwrap_or(self.size_px);
        // What the clear left, read back before the swap: the window's framebuffer must hold the colour it was cleared to.
        functions.context.bind_framebuffer(azul_core::glconst::FRAMEBUFFER, 0);
        functions.context.finish();
        let held = gles_trace::read_pixel(&functions.context, size.0 / 2, size.1 / 2);
        match session.swap(None, size.1) {
            Ok(()) => log_info!(
                LogCategory::Rendering,
                "[render] the window surface ({}x{} px) is cleared to #{:02x}{:02x}{:02x}{:02x} (reads back {}) and shown while the first frame is made",
                size.0,
                size.1,
                colour.r,
                colour.g,
                colour.b,
                colour.a,
                held
            ),
            Err(error) => log_warn!(
                LogCategory::Rendering,
                "[render] the first swap of the window surface failed: {:?}",
                error
            ),
        }
        self.prime_owed = false;
    }

    /// The function table, the probe, WebRender and its document on the current context.
    fn build_renderer(&mut self, ctx: &mut GpuCtx<'_>) -> Result<(), GpuFallback> {
        let Some(session) = self.session.as_ref() else {
            return Err(GpuFallback::new(GpuStage::Renderer, "there is no EGL session"));
        };
        if self.functions.is_none() {
            if self.plan.fails(GpuStage::Functions) {
                return Err(GpuFallback::injected(GpuStage::Functions));
            }
            let functions = GlesFunctions::load(session, &self.config.gles_libraries)
                .map_err(|cause| GpuFallback::new(GpuStage::Functions, &cause))?;
            self.functions = Some(functions);
        }
        let Some(gl) = self.functions.as_ref().map(|f| f.context.clone()) else {
            return Err(GpuFallback::new(GpuStage::Functions, "no function table"));
        };
        let reports_damage = session.info().caps.buffer_age;
        log_info!(LogCategory::Rendering, "[render] {}", gles_trace::extensions_line(&gl));
        log_info!(LogCategory::Rendering, "[render] limits: {}", gles_trace::limits_line(&gl));
        if let Some((level, path)) = gl_trace_spec() {
            gl_context_loader::trace::start(level, path.as_deref());
        }
        if let Some(functions) = self.functions.as_ref() {
            self.log_function_table(functions);
        }
        // The first surface is shown before WebRender is made (its programs compile in the first frame, seconds on a cold start).
        self.prime_surface(ctx);
        gl_context_loader::trace::mark("the control ladder, if asked for, begins");
        if control_requested() {
            self.run_control(&gl, false);
        }
        gl_context_loader::trace::mark("WebRender's bring-up begins");
        // A renderer made before had keys of its own: the window's registries are cleared for the new one.
        if self.renderers_made > 0 {
            gpu_renderer::forget_renderer_state(ctx.common);
        }

        // A frame the renderer before announced is no frame of this one.
        let _ = self.take_frame_ready();
        self.frame_seen.set(false);
        self.presents = 0;
        let notifier = Notifier {
            new_frame_ready: self.frame_ready.clone(),
            wake: self.wake.clone(),
        };
        let damage = reports_damage.then(|| self.damage.clone());
        let parts = gpu_renderer::init_webrender(
            &gl,
            &self.options,
            InitParams {
                notifier,
                damage,
                framebuffer_px: self.size_px,
                shader_cache_dir: self.shader_cache_dir.as_deref(),
                text: self.text,
            },
            &mut self.plan,
        )?;
        let device = gpu_renderer::install(ctx.common, parts);
        self.renderers_made += 1;

        // The decision, with what the context says about itself: OpenGL ES 3 whatever was asked, and `auto` does not take
        // a software renderer. A veto takes the renderer back before it reports, so the teardown has nothing left of it.
        let decision = decide(self.request, Some(Ok(device.device_info())));
        if decision.ran == Ran::Cpu {
            gpu_renderer::release(ctx.common);
            return Err(decision.fallback.clone().unwrap_or_else(|| {
                GpuFallback::new(GpuStage::Probe, "the probe refused the context")
            }));
        }
        self.full_swap_owed = true;
        self.first_frame_pending = true;
        self.note(
            "gl_context_ready",
            &format!("device={} gles={}.{}", device.info.renderer, device.gles.major, device.gles.minor),
        );
        self.note(
            "webrender_ready",
            &format!(
                "shaders=lazy cached_programs={} cache_dir={:?}",
                device.shader_cache.loaded, device.shader_cache.dir
            ),
        );
        self.note("render_backend", &decision.timeline_detail());
        log_info!(LogCategory::Rendering, "{}", decision.render_line());
        log_info!(
            LogCategory::Rendering,
            "[render] OpenGL ES {}.{} {} / {} (software: {}, emulated: {}); {} programs read from {:?}{}",
            device.gles.major,
            device.gles.minor,
            device.info.vendor,
            device.info.version,
            device.class.software,
            device.class.emulated,
            device.shader_cache.loaded,
            device.shader_cache.dir,
            device
                .shader_cache
                .problem
                .as_ref()
                .map(|p| format!(" (no program cache: {p})"))
                .unwrap_or_default()
        );
        self.decision = Some(decision);
        self.device = Some(device);
        Ok(())
    }

    /// EXPERIMENT: where the function table's pointers came from, and which names it has no pointer for.
    fn log_function_table(&self, functions: &GlesFunctions) {
        log_info!(
            LogCategory::Rendering,
            "[render] function table: {} names have no pointer",
            functions.unresolved.len()
        );
        // A log line is cut at about 4 KB: the lists go out in pieces.
        for (what, items) in [("unresolved", &functions.unresolved), ("sources of the device layer's calls", &functions.used_sources)] {
            let mut line = String::new();
            for item in items {
                if line.len() + item.len() + 1 > 2500 {
                    log_info!(LogCategory::Rendering, "[render] {}: {}", what, line);
                    line.clear();
                }
                line.push_str(item);
                line.push(' ');
            }
            if !line.is_empty() {
                log_info!(LogCategory::Rendering, "[render] {}: {}", what, line);
            }
        }
    }

    /// EXPERIMENT: the control ladder on the window's surface: GL with no WebRender, each phase swapped and held (`gles_control`), once
    /// binding the framebuffers as `GL_FRAMEBUFFER` and once the way WebRender's device binds them.
    fn run_control(&self, gl: &gl_context_loader::GenericGlContext, quick: bool) {
        let Some(session) = self.session.as_ref() else {
            return;
        };
        if !session.has_window_surface() {
            log_warn!(LogCategory::Rendering, "[render] control: the window has no surface to show the ladder on");
            return;
        }
        let size = session.surface_size().unwrap_or(self.size_px);
        let binding_modes: &[(bool, bool)] = if quick {
            &[(false, false)]
        } else {
            &[(false, false), (true, false), (true, true)]
        };
        for &(split, external_unbind) in binding_modes {
            let target = gles_control::Target { size, window: 0, split, external_unbind };
            log_info!(
                LogCategory::Rendering,
                "[render] control (split {}, external unbind {}): the ladder starts on {}x{} px, {} phases twice, {} ms each",
                split,
                external_unbind,
                size.0,
                size.1,
                gles_control::PHASES.len(),
                CONTROL_HOLD.as_millis()
            );
            let ladder = gles_control::run_ladder(gl, target, &mut |name| {
                if quick {
                    return;
                }
                match session.swap(None, size.1) {
                    Ok(()) => log_info!(LogCategory::Rendering, "[render] control (split {}): presented {}", split, name),
                    Err(error) => log_warn!(
                        LogCategory::Rendering,
                        "[render] control (split {}): the swap of {} failed: {:?}",
                        split,
                        name,
                        error
                    ),
                }
                std::thread::sleep(CONTROL_HOLD);
            });
            for problem in &ladder.program_problems {
                log_warn!(LogCategory::Rendering, "[render] control (split {}): {}", split, problem);
            }
            for row in &ladder.rows {
                log_info!(
                    LogCategory::Rendering,
                    "[render] control (split {}) {}: {} ({})",
                    split,
                    row.name,
                    if row.ok { "ok" } else { "WRONG" },
                    row.detail
                );
            }
        }
        log_info!(LogCategory::Rendering, "[render] control: the ladders are done");
    }

    /// Renders the frame WebRender built and swaps it to the window.
    fn render_and_swap(&mut self, ctx: &mut GpuCtx<'_>) -> Result<(), GpuFallback> {
        if self.plan.fails(GpuStage::Frame) {
            return Err(GpuFallback::injected(GpuStage::Frame));
        }
        // A simulated loss of the context at the swap.
        if self.plan.fails(GpuStage::Lost) {
            return Err(GpuFallback::injected(GpuStage::Lost));
        }
        let Some(session) = self.session.as_ref() else {
            return Err(GpuFallback::new(GpuStage::Frame, "there is no EGL session"));
        };
        let started = Instant::now();
        // What the window surface is, as EGL says it (it follows the native window at the next swap).
        let size = session.surface_size().unwrap_or(self.size_px);
        let age = session.buffer_age();
        if self.first_frame_pending {
            // The loop's thread is inside this frame until WebRender has compiled the programs it needs: a phone's GPU takes a
            // fraction of a second, a software GL (the emulator's) a minute or two, and the window stays empty until then.
            log_info!(
                LogCategory::Rendering,
                "[render] drawing the first frame at {}x{} px: WebRender compiles the programs it needs in it",
                size.0,
                size.1
            );
            self.note("first_gpu_frame_started", &format!("{}x{}", size.0, size.1));
        }
        // WebRender takes the framebuffer that is bound when it begins a frame as its default (`Device::begin_frame`): the window's, and
        // nothing may be bound for pixel reads.
        if let Some(functions) = self.functions.as_ref() {
            functions.context.bind_buffer(azul_core::glconst::PIXEL_PACK_BUFFER, 0);
            functions.context.bind_framebuffer(azul_core::glconst::FRAMEBUFFER, 0);
            if self.presents < DESCRIBED_PRESENTS {
                log_info!(
                    LogCategory::Rendering,
                    "[render] before present {}: {}",
                    self.presents + 1,
                    gles_trace::state_line(&functions.context)
                );
            }
        }
        let probe_draws = self.presents < 2 && draw_probe_requested();
        if probe_draws {
            if let Some(renderer) = ctx.common.renderer.as_mut() {
                renderer.debug_set_draw_probe(true);
            }
        }
        gl_context_loader::trace::mark(&format!("frame {} begins", self.presents + 1));
        let outcome = gpu_renderer::render_frame(ctx.common, size, age)?;
        gl_context_loader::trace::mark(&format!("frame {} drawn", self.presents + 1));
        if probe_draws {
            if let Some(renderer) = ctx.common.renderer.as_mut() {
                let lines = renderer.debug_take_draw_probe();
                renderer.debug_set_draw_probe(false);
                for line in lines {
                    log_info!(LogCategory::Rendering, "[render] frame {}: {}", self.presents + 1, line);
                }
            }
        }
        if self.presents >= DESCRIBED_PRESENTS {
            // After the first frames only the calls that left a GL error are kept.
            gl_context_loader::trace::set_level(gl_context_loader::trace::level().min(1));
        }
        if self.presents < 2 && pictures_requested() {
            if let Some(functions) = self.functions.as_ref() {
                functions.context.bind_buffer(azul_core::glconst::PIXEL_PACK_BUFFER, 0);
                functions.context.bind_framebuffer(azul_core::glconst::FRAMEBUFFER, 0);
                let (w, h) = (size.0 as usize, size.1 as usize);
                let pixels = gles_trace::read_framebuffer(&functions.context, size.0, size.1);
                let (sw, sh, small) = gles_trace::shrink_rgba(w, h, &pixels, 8);
                for line in gles_trace::picture_lines(&format!("frame{}-window", self.presents + 1), sw, sh, &small) {
                    log_info!(LogCategory::Rendering, "[render] {}", line);
                }
            }
            if let Some(renderer) = ctx.common.renderer.as_mut() {
                for (name, w, h, pixels) in renderer.debug_tile_pictures(24) {
                    let (sw, sh, small) = gles_trace::shrink_rgba(w as usize, h as usize, &pixels, 8);
                    for line in gles_trace::picture_lines(&format!("frame{}-{}", self.presents + 1, name), sw, sh, &small) {
                        log_info!(LogCategory::Rendering, "[render] {}", line);
                    }
                }
            }
        }
        if self.presents == 0 && pictures_requested() {
            if let Some(renderer) = ctx.common.renderer.as_mut() {
                log_info!(LogCategory::Rendering, "[render] {}", renderer.debug_gpu_cache_probe());
                for line in renderer.debug_target_probe() {
                    log_info!(LogCategory::Rendering, "[render] target: {}", line);
                }
            }
        }
        if self.presents == 0 && composite_probe_requested() {
            if let Some(renderer) = ctx.common.renderer.as_mut() {
                log_info!(LogCategory::Rendering, "[render] {}", renderer.debug_composite_probe());
                for line in renderer.debug_texture_matrix() {
                    log_info!(LogCategory::Rendering, "[render] texture matrix: {}", line);
                }
            }
        }
        if self.presents < DESCRIBED_PRESENTS {
            if let Some(renderer) = ctx.common.renderer.as_mut() {
                log_info!(
                    LogCategory::Rendering,
                    "[render] after present {}: {}",
                    self.presents + 1,
                    renderer.debug_probe_textures()
                );
            }
        }
        // What the draw cost the loop's thread: WebRender's commands for the frame, before the swap that may wait for the display.
        let draw_us = u64::try_from(started.elapsed().as_micros()).ok();
        self.presents += 1;
        if self.presents <= DESCRIBED_PRESENTS {
            // What WebRender drew and what the framebuffer holds before the swap: a window that stays empty shows here whether the
            // frame was empty, drawn black, or lost after the swap.
            let (pixels, gl_error) = self.functions.as_ref().map_or((String::new(), 0), |f| {
                (gles_trace::sample_pixels(&f.context, size), f.context.get_error())
            });
            log_info!(
                LogCategory::Rendering,
                "[render] present {} ({}): {}x{} px, WebRender drew {} calls in {} colour and {} alpha targets; pixels before the swap: {}; glGetError 0x{:x}",
                self.presents,
                self.present_reason,
                size.0,
                size.1,
                outcome.draw_calls,
                outcome.color_targets,
                outcome.alpha_targets,
                pixels,
                gl_error
            );
        }

        // The damage of the frame, from WebRender, unless the swap must be a full one.
        let damage = if self.full_swap_owed {
            let _ = self.damage.take();
            None
        } else {
            self.damage
                .take()
                .map(|rects| device_rects_to_present_rects(&rects, size.0, size.1))
        };
        match session.swap(damage.as_deref(), size.1) {
            Ok(()) => {
                self.full_swap_owed = false;
                gpu_renderer::finish_frame(ctx.common);
                // The frame report (the e2e assertions read it) and the timings an app reads (`get_frame_timings`), as the macOS GPU
                // path records a frame: WebRender composited the whole framebuffer (this path gives it no partial-present budget) and the
                // swap presents the whole surface.
                if let Some(layout_window) = ctx.common.layout_window.as_mut() {
                    crate::desktop::wr_translate2::publish_gpu_frame(
                        layout_window,
                        0,
                        draw_us.unwrap_or(0),
                        u64::try_from(outcome.draw_calls).unwrap_or(u64::MAX),
                    );
                    layout_window.record_frame(FrameDamage::Full, FrameDamage::Full);
                }
                if self.first_frame_pending {
                    self.first_frame_pending = false;
                    let ms = started.elapsed().as_secs_f64() * 1000.0;
                    log_info!(
                        LogCategory::Rendering,
                        "[render] first GPU frame: {:.1} ms (WebRender compiles its programs in it)",
                        ms
                    );
                    self.note("first_gpu_frame_done", &format!("ms={ms:.1}"));
                }
                if self.presents == DESCRIBED_PRESENTS && control_after_requested() {
                    if let Some(functions) = self.functions.as_ref() {
                        log_info!(LogCategory::Rendering, "[render] the control ladder runs after WebRender's frames (quick)");
                        self.run_control(&functions.context, true);
                    }
                }
                // A good frame forgives the losses before it.
                let _ = self.lifecycle.step(Event::FramePresented);
                let at_us = u64::try_from(self.clock.elapsed().as_micros()).unwrap_or(u64::MAX);
                if let Some(line) = self.frame_stats.record(at_us, draw_us) {
                    log_info!(LogCategory::Rendering, "{}", line);
                }
                Ok(())
            }
            // The system took the window; `TerminateWindow` is on its way and the next surface gets the next frame.
            Err(SwapError::SurfaceLost) => {
                if !self.swap_loss_reported {
                    self.swap_loss_reported = true;
                    log_warn!(
                        LogCategory::Rendering,
                        "[render] eglSwapBuffers: the window surface is gone; frames are dropped until the next surface"
                    );
                }
                Ok(())
            }
            Err(SwapError::ContextLost) => Err(GpuFallback::new(
                GpuStage::Lost,
                "eglSwapBuffers: the context was lost",
            )),
            Err(SwapError::Failed(code)) => Err(GpuFallback::new(
                GpuStage::Frame,
                &format!("eglSwapBuffers failed ({} 0x{code:04x})", egl_error_name(code)),
            )),
        }
    }

    /// `Renderer::deinit` and what only the renderer knew, with the context made current first (the reducer's destroying
    /// answers make no `MakeCurrent`).
    fn destroy_renderer(&mut self, ctx: &mut GpuCtx<'_>) {
        if let Some(session) = self.session.as_mut() {
            if let Err(e) = session.bind() {
                // A context that cannot be made current (a config with no pbuffer and no surfaceless support, after the
                // window's surface went) cannot run the renderer's deletions: they are not attempted, what the renderer holds
                // goes with the context.
                log_warn!(
                    LogCategory::Rendering,
                    "[render] the renderer cannot be released in a current context ({}): left to the context's destruction",
                    e
                );
                self.abandon_renderer(ctx);
                return;
            }
        }
        gpu_renderer::release(ctx.common);
        self.device = None;
    }

    /// The renderer and what talks to it are dropped without any GL command (`mem::forget` for what would run one).
    fn abandon_renderer(&mut self, ctx: &mut GpuCtx<'_>) {
        if let Some(renderer) = ctx.common.renderer.take() {
            std::mem::forget(renderer);
        }
        std::mem::forget(std::mem::replace(
            &mut ctx.common.gl_context_ptr,
            OptionGlContextPtr::None,
        ));
        ctx.common.hit_tester = None;
        ctx.common.render_api = None;
        ctx.common.document_id = None;
        ctx.common.id_namespace = None;
        self.device = None;
    }

    /// The context is lost, or GL is not allowed: nothing is deleted with a GL command; what cannot be released is leaked.
    fn abandon(&mut self, ctx: &mut GpuCtx<'_>) {
        self.abandon_renderer(ctx);
        // The EGL objects of a lost context are destroyed with EGL calls, which a lost context allows; the table of
        // functions pointed into it.
        self.functions = None;
        self.session = None;
    }

    /// The GPU path ended: what is still there goes, the one diagnostic is written, and the CPU renderer takes over.
    fn ended(&mut self, ctx: &mut GpuCtx<'_>, fallback: &GpuFallback) {
        if ctx.common.renderer.is_some() {
            // The reducer's teardown released it; a renderer still here is released now so that nothing outlives the path.
            self.destroy_renderer(ctx);
        }
        let decision = decide(self.request, Some(Err(fallback.clone())));
        if let Some(line) = decision.fallback_line() {
            log_warn!(LogCategory::Rendering, "{}", line);
        }
        log_info!(LogCategory::Rendering, "{}", decision.render_line());
        self.note("render_backend", &decision.timeline_detail());
        self.decision = Some(decision);
    }
}

#[cfg(test)]
#[path = "gles_gpu_test.rs"]
mod tests;
