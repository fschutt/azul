//! Compositor backend abstraction and GPU driver selection (`AzBackend`, `CompositorMode`,
//! `Compositor` trait, `RenderContext`, and [`check_gpu_blacklist`]).

use azul_core::geom::PhysicalSizeU32;
use azul_layout::solver3::display_list::DisplayList;

use super::{debug_server::LogCategory, error::CompositorError};
use crate::log_warn;

/// Compositor mode selection.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum CompositorMode {
    /// Hardware GPU rendering (OpenGL/Metal/D3D/Vulkan)
    GPU,

    /// Software CPU rendering (like webrender sw_compositor)
    CPU,

    /// Automatic selection based on capabilities
    #[default]
    Auto,
}

impl CompositorMode {
    /// Parse compositor mode from environment variable string.
    pub fn from_env_str(s: &str) -> Option<Self> {
        match s.to_lowercase().as_str() {
            "cpu" => Some(CompositorMode::CPU),
            "gpu" => Some(CompositorMode::GPU),
            "auto" => Some(CompositorMode::Auto),
            _ => None,
        }
    }
}

// AZ_BACKEND unified backend selection

/// Rendering and windowing backend selection resolved from `AZ_BACKEND` and `HwAcceleration`.
///
/// - `AZ_BACKEND=cpu`: software rendering in a native window (desktop default, matching headless E2E output).
/// - `AZ_BACKEND=gpu`: force GPU rendering; fails if unavailable.
/// - `AZ_BACKEND=auto`: try GPU, fall back to CPU on failure or blacklisted driver.
/// - `AZ_BACKEND=headless`: CPU rendering without a native window (for headless/E2E tests).
#[derive(Debug, Clone, PartialEq, Eq, Hash, Default)]
#[allow(missing_copy_implementations)] // `Web(WebConfig)` carries non-Copy fields
pub enum AzBackend {
    /// Try GPU, fall back to CPU on GL init failure or blacklisted GPU.
    Auto,
    /// Force GPU rendering (OpenGL / Metal / D3D). Fails if unavailable.
    Gpu,
    /// CPU rendering inside a native window (no GL context).
    /// The default, but for the windows of macOS, which take [`Self::Auto`] (see [`AzBackend::resolve_or`]).
    #[default]
    Cpu,
    /// CPU rendering with no native window (headless / E2E testing).
    /// Implies `Cpu` for the compositor and `HeadlessWindow` for the
    /// window implementation.
    Headless,
    /// Web backend: serve the app over HTTP (`AZ_BACKEND=web://127.0.0.1:8080[?options]`).
    /// See `crate::web::config::WebConfig` for supported query parameters.
    #[cfg(feature = "web")]
    Web(crate::web::config::WebConfig),
}

/// Parses a render backend selector from `AZ_BACKEND` (`cpu`, `gpu`/`opengl`/`gl`, `auto`,
/// `headless`). Returns `None` for windowing selectors (`x11`, `wayland`) or unrecognized values
/// so resolution falls through to `HwAcceleration` and the `Cpu` default.
fn render_backend_from_env(val: &str) -> Option<AzBackend> {
    match val.to_lowercase().as_str() {
        "headless" => Some(AzBackend::Headless),
        "cpu" => Some(AzBackend::Cpu),
        "gpu" | "opengl" | "gl" => Some(AzBackend::Gpu),
        "auto" => Some(AzBackend::Auto),
        // Windowing selectors consumed by `LinuxWindow::select_backend`; do not select a renderer.
        "x11" | "wayland" => None,
        _ => None,
    }
}

/// The value of `AZ_BACKEND` for a log: a web address without its options, which may hold the token
/// of the server (`auth_token`).
#[must_use]
pub(crate) fn without_options(backend: &str) -> &str {
    backend.split(['?', '&']).next().unwrap_or("")
}

/// `AZ_BACKEND` as every log line shows it. The setting itself is never printed: see [`without_options`].
#[must_use]
pub(crate) fn shown_backend(shell: &crate::desktop::shell_settings::ShellSettings) -> Option<&str> {
    shell.backend.as_deref().map(without_options)
}

impl AzBackend {
    /// Whether the `AZ_BACKEND` value `val` selects the headless backend.
    #[must_use]
    pub fn headless_selected_by(val: Option<&str>) -> bool {
        val.and_then(render_backend_from_env) == Some(AzBackend::Headless)
    }

    /// Whether the `AZ_BACKEND` value `val` asks for the GPU by name.
    #[must_use]
    pub(crate) fn gpu_selected_by(val: Option<&str>) -> bool {
        val.and_then(render_backend_from_env) == Some(AzBackend::Gpu)
    }

    /// Resolves the backend from `ShellSettings::backend` (`AZ_BACKEND`), then
    /// `WindowCreateOptions.renderer.hw_accel`, defaulting to `AzBackend::Cpu`.
    pub fn resolve(
        backend: Option<&str>,
        hw_accel: Option<azul_core::window::HwAcceleration>,
    ) -> Self {
        Self::resolve_or(backend, hw_accel, Self::Cpu)
    }

    /// [`Self::resolve`] with the `default` of a shell: what it takes when neither the environment nor
    /// the window asks for a renderer.
    pub fn resolve_or(
        backend: Option<&str>,
        hw_accel: Option<azul_core::window::HwAcceleration>,
        default: Self,
    ) -> Self {
        // 1. AZ_BACKEND
        if let Some(val) = backend {
            if let Some(explicit) = render_backend_from_env(val) {
                return explicit;
            }
            match val.to_lowercase().as_str() {
                // Windowing selectors (consumed by LinuxWindow::select_backend) are
                // NOT render modes: fall through to the programmatic setting and
                // then to the default, exactly as if AZ_BACKEND were unset.
                "x11" | "wayland" => {}
                _ => {
                    // Try parsing web://ip:port[?options]
                    #[cfg(feature = "web")]
                    let refused = match crate::web::config::parse_web_config(val) {
                        Ok(cfg) => return AzBackend::Web(cfg),
                        Err(e) => e,
                    };
                    let val = without_options(val);
                    #[cfg(feature = "web")]
                    if val.to_lowercase().starts_with("web") {
                        // A server has no window to look at: the reason goes to stderr too.
                        eprintln!(
                            "[azul] AZ_BACKEND={val} is not a web address ({refused}): no web \
                             server starts, the desktop shell does"
                        );
                        log_warn!(
                            LogCategory::Rendering,
                            "AZ_BACKEND={:?} rejected: {}",
                            val,
                            refused
                        );
                    }
                    // A file is asked for (`App.sdt`): a build with `web-package` never comes here, `App::run` packed the app.
                    #[cfg(not(feature = "web-package"))]
                    if val.to_lowercase().ends_with(".sdt") {
                        eprintln!(
                            "[azul] AZ_BACKEND={val} asks for a web app in one file, and this build of Azul cannot write \
                             one: the app opens a window instead. Rebuild with the feature `web-package`"
                        );
                    }
                    // Warn explicitly when `web://...` is requested without the `web` feature.
                    #[cfg(not(feature = "web"))]
                    if val.to_lowercase().starts_with("web") {
                        eprintln!(
                            "[azul] AZ_BACKEND={val} requests the web backend, but this build has \
                             no `web` feature, so it does NOTHING (falling back to the default \
                             backend). Rebuild with: cargo build -p azul-dll --features \
                             build-dll,web"
                        );
                    }
                    log_warn!(
                        LogCategory::Rendering,
                        "Unrecognized AZ_BACKEND value {:?}, falling back to default",
                        val
                    );
                }
            }
        }

        // 2. Programmatic: HwAcceleration from WindowCreateOptions
        if let Some(hw) = hw_accel {
            match hw {
                azul_core::window::HwAcceleration::Disabled => return AzBackend::Cpu,
                azul_core::window::HwAcceleration::Enabled => return AzBackend::Gpu,
                azul_core::window::HwAcceleration::DontCare => {} // fall through to default
            }
        }

        // 3. The default of the shell: CPU software rendering, to match headless output, but for the
        //    windows of macOS (`MacOSWindow::determine_backend`).
        default
    }
}

// GPU blacklist (skip GPU on known-broken drivers)

/// GPU information gathered from the GL driver.
#[derive(Debug, Clone, Default)]
pub struct GpuInfo {
    /// GL_VENDOR string (e.g. "NVIDIA Corporation")
    pub vendor: String,
    /// GL_RENDERER string (e.g. "GeForce GTX 1060/PCIe/SSE2")
    pub renderer: String,
    /// GL_VERSION string (e.g. "4.6.0 NVIDIA 535.183.01")
    pub version: String,
    /// GL_SHADING_LANGUAGE_VERSION (e.g. "4.60 NVIDIA")
    pub glsl_version: String,
}

/// Result of checking the GPU against the blacklist.
#[derive(Debug, Clone)]
pub enum GpuCheckResult {
    /// GPU is fine, proceed with GPU rendering.
    Ok(GpuInfo),
    /// GPU is blacklisted, reason given. Fall back to CPU.
    Blacklisted { info: GpuInfo, reason: String },
    /// Could not query GPU info (GL init failed). Fall back to CPU.
    QueryFailed(String),
}

/// What a window that was to draw on the GPU draws on: the GPU `Ok` names, or the CPU, and why. `tried` is what came of
/// the try: the check of the context that was made, or why there is none.
///
/// Whatever goes wrong there, the answer is a renderer: a machine without a usable GPU has a window.
#[cfg(any(target_os = "macos", test))]
pub(crate) fn gpu_or_why_the_cpu(tried: Result<GpuCheckResult, String>) -> Result<GpuInfo, String> {
    match tried {
        Ok(GpuCheckResult::Ok(info)) => Ok(info),
        Ok(GpuCheckResult::Blacklisted { info, reason }) => {
            Err(format!("{reason} (vendor {:?}, renderer {:?})", info.vendor, info.renderer))
        }
        Ok(GpuCheckResult::QueryFailed(reason)) => Err(format!("the GPU does not answer: {reason}")),
        Err(reason) => Err(format!("no OpenGL context: {reason}")),
    }
}

/// Queries GL vendor/renderer/version strings from the current GL context and checks [`check_gpu_blacklist`].
///
/// Returns [`GpuCheckResult::QueryFailed`] if all strings are empty (context not current or broken driver).
pub fn query_gpu_info(gl: &gl_context_loader::GenericGlContext) -> GpuCheckResult {
    const GL_VENDOR: u32 = 0x1F00;
    const GL_RENDERER: u32 = 0x1F01;
    const GL_VERSION: u32 = 0x1F02;
    const GL_SHADING_LANGUAGE_VERSION: u32 = 0x8B8C;

    // Strip trailing NUL bytes returned by the GL loader before logging or matching.
    let ask = |name: u32| super::gles_probe::clean_driver_string(&gl.get_string(name));
    let vendor = ask(GL_VENDOR);
    let renderer = ask(GL_RENDERER);
    let version = ask(GL_VERSION);
    let glsl_version = ask(GL_SHADING_LANGUAGE_VERSION);

    if vendor.is_empty() && renderer.is_empty() && version.is_empty() {
        return GpuCheckResult::QueryFailed(
            "glGetString returned no vendor/renderer/version — GL context not current or driver \
             broken"
                .into(),
        );
    }

    let info = GpuInfo {
        vendor,
        renderer,
        version,
        glsl_version,
    };
    let result = check_gpu_blacklist(&info);
    publish_gpu_status(&result);
    result
}

/// Publishes the probe outcome to `azul_layout::appenv` so the
/// `SysDialogType::GpuCheck` dialog can show the user what the engine
/// found (and why it fell back to CPU, if it did).
fn publish_gpu_status(result: &GpuCheckResult) {
    let status = match result {
        GpuCheckResult::Ok(info) => azul_layout::appenv::GpuStatus {
            vendor: info.vendor.clone(),
            renderer: info.renderer.clone(),
            version: info.version.clone(),
            glsl_version: info.glsl_version.clone(),
            verdict: "ok".to_owned(),
            ok: true,
        },
        GpuCheckResult::Blacklisted { info, reason } => azul_layout::appenv::GpuStatus {
            vendor: info.vendor.clone(),
            renderer: info.renderer.clone(),
            version: info.version.clone(),
            glsl_version: info.glsl_version.clone(),
            verdict: format!("blacklisted: {reason}"),
            ok: false,
        },
        GpuCheckResult::QueryFailed(reason) => azul_layout::appenv::GpuStatus {
            verdict: format!("query failed: {reason}"),
            ok: false,
            ..Default::default()
        },
    };
    azul_layout::appenv::set_gpu_status(status);
}

/// Checks `info` against known-broken GPU driver configurations (Mesa software rasterizers,
/// NVIDIA drivers missing a GLSL compiler, and Intel HD GPUs with OpenGL < 3.0).
pub fn check_gpu_blacklist(info: &GpuInfo) -> GpuCheckResult {
    let vendor_lower = info.vendor.to_lowercase();
    let renderer_lower = info.renderer.to_lowercase();
    let version_lower = info.version.to_lowercase();

    // Mesa software rasterizers only support GLES-level GLSL, causing desktop GLSL-150 shaders
    // to fail; prefer CPU rendering instead.
    if renderer_lower.contains("llvmpipe")
        || renderer_lower.contains("softpipe")
        || renderer_lower.contains("swrast")
        || renderer_lower.contains("software rasterizer")
    {
        return GpuCheckResult::Blacklisted {
            info: info.clone(),
            reason: "Mesa software rasteriser (llvmpipe/softpipe/swrast) detected — cpurender is \
                     faster and avoids desktop-GLSL shader-compile errors"
                .into(),
        };
    }

    // NVIDIA shader compiler missing (azul#220)
    // Detected by GLSL version being empty or "0.0"
    if vendor_lower.contains("nvidia")
        && (info.glsl_version.is_empty()
            || info.glsl_version.starts_with("0.")
            || info.glsl_version == "0")
    {
        return GpuCheckResult::Blacklisted {
            info: info.clone(),
            reason: "NVIDIA driver without shader compiler (azul#220) — the GL driver loads but \
                     cannot compile shaders"
                .into(),
        };
    }

    // Intel HD with GL < 3.0 (too old for WebRender)
    if vendor_lower.contains("intel") {
        // Try to parse major GL version
        let major = version_lower
            .chars()
            .take_while(|c| c.is_ascii_digit())
            .collect::<String>()
            .parse::<u32>()
            .unwrap_or(0);
        if major > 0 && major < 3 {
            return GpuCheckResult::Blacklisted {
                info: info.clone(),
                reason: format!(
                    "Intel GPU with OpenGL {}.x — WebRender requires OpenGL 3.0+",
                    major
                ),
            };
        }
    }

    GpuCheckResult::Ok(info.clone())
}

/// Render context handle - platform-specific rendering context.
#[derive(Debug, Clone, Copy)]
pub enum RenderContext {
    /// OpenGL context (all platforms)
    OpenGL {
        /// Platform-specific GL context pointer
        context: *mut core::ffi::c_void,
    },

    /// Metal context (macOS)
    #[cfg(target_os = "macos")]
    Metal {
        /// MTLDevice pointer
        device: *mut core::ffi::c_void,
        /// MTLCommandQueue pointer
        command_queue: *mut core::ffi::c_void,
    },

    /// Direct3D 11 context (Windows)
    #[cfg(target_os = "windows")]
    D3D11 {
        /// ID3D11Device pointer
        device: *mut core::ffi::c_void,
        /// ID3D11DeviceContext pointer
        context: *mut core::ffi::c_void,
    },

    /// Vulkan context (Linux, Windows, future); handles use `u64` rather than `*mut c_void` for
    /// 32/64-bit dispatchable-handle portability.
    Vulkan {
        /// VkInstance handle
        instance: u64,
        /// VkPhysicalDevice handle
        physical_device: u64,
        /// VkDevice handle
        device: u64,
    },

    /// CPU-only rendering (no GPU context)
    CPU,
}

// SAFETY: `RenderContext` contains raw pointers that are owned by the
// platform window and must only be accessed from the thread that created
// the GL/Metal/D3D context.  The caller is responsible for ensuring that
// cross-thread access is properly synchronised (e.g. via
// `wglMakeCurrent` / `glXMakeCurrent` / `CGLSetCurrentContext`).
unsafe impl Send for RenderContext {}
unsafe impl Sync for RenderContext {}

/// Compositor abstraction - renders DisplayList to window.
pub trait Compositor {
    /// Initialize compositor with window context and mode.
    fn new(context: RenderContext, mode: CompositorMode) -> Result<Self, CompositorError>
    where
        Self: Sized;

    /// Render a display list to the window.
    fn render(&mut self, display_list: &DisplayList) -> Result<(), CompositorError>;

    /// Resize framebuffer to new size.
    fn resize(&mut self, new_size: PhysicalSizeU32) -> Result<(), CompositorError>;

    /// Get current compositor mode.
    fn get_mode(&self) -> CompositorMode;

    /// Try to switch compositor mode at runtime.
    /// Returns Ok(()) if switch successful, Err if not possible.
    fn try_switch_mode(&mut self, mode: CompositorMode) -> Result<(), CompositorError>;

    /// Flush pending rendering commands.
    fn flush(&mut self);

    /// Present rendered frame to window (swap buffers).
    fn present(&mut self) -> Result<(), CompositorError>;
}

#[cfg(test)]
mod render_selector_tests {
    use super::{render_backend_from_env, AzBackend};

    /// A Mac without a usable GPU falls back to the CPU by itself, whatever is wrong with it: no context at all, a
    /// driver that answers nothing, one that is known not to work. Only a GPU that passes the check draws the window.
    #[test]
    fn a_window_that_was_to_draw_on_the_gpu_draws_on_the_cpu_where_there_is_none() {
        use super::{check_gpu_blacklist, gpu_or_why_the_cpu, GpuCheckResult, GpuInfo};
        let gpu = |vendor: &str, renderer: &str, version: &str, glsl: &str| GpuInfo {
            vendor: vendor.into(),
            renderer: renderer.into(),
            version: version.into(),
            glsl_version: glsl.into(),
        };
        let apple = gpu("Apple", "Apple M2", "4.1 Metal - 89.3", "4.10");
        assert_eq!(gpu_or_why_the_cpu(Ok(check_gpu_blacklist(&apple))).map(|info| info.renderer), Ok("Apple M2".into()));

        let because = |tried| gpu_or_why_the_cpu(tried).expect_err("the CPU draws the window");
        assert!(because(Err("no pixel format".into())).contains("no pixel format"));
        assert!(because(Ok(GpuCheckResult::QueryFailed("silent".into()))).contains("silent"));
        let software = check_gpu_blacklist(&gpu("Mesa", "llvmpipe (LLVM 15)", "4.5 Mesa", "4.50"));
        assert!(because(Ok(software)).contains("llvmpipe"));
        let old = check_gpu_blacklist(&gpu("Intel Inc.", "Intel GMA 950", "1.4 APPLE", "1.20"));
        assert!(because(Ok(old)).contains("OpenGL"));
    }

    /// Windowing selectors (`x11`, `wayland`) must return `None` from `render_backend_from_env`
    /// rather than promoting the renderer from `Cpu` to `Auto`/GPU.
    #[test]
    fn a_windowing_selector_does_not_choose_a_renderer() {
        // Windowing selectors: no opinion on the renderer, so resolution
        // continues to the programmatic/default steps.
        assert_eq!(render_backend_from_env("x11"), None);
        assert_eq!(render_backend_from_env("wayland"), None);
        assert_eq!(render_backend_from_env("X11"), None);

        // Render selectors keep answering.
        assert_eq!(render_backend_from_env("cpu"), Some(AzBackend::Cpu));
        assert_eq!(render_backend_from_env("gpu"), Some(AzBackend::Gpu));
        assert_eq!(render_backend_from_env("opengl"), Some(AzBackend::Gpu));
        assert_eq!(render_backend_from_env("gl"), Some(AzBackend::Gpu));
        assert_eq!(render_backend_from_env("auto"), Some(AzBackend::Auto));
        assert_eq!(
            render_backend_from_env("headless"),
            Some(AzBackend::Headless)
        );

        // Unrecognized values do not select a renderer either.
        assert_eq!(render_backend_from_env("nonsense"), None);
    }

    /// The documented desktop default. A windowing selector must land here.
    #[test]
    fn the_default_desktop_renderer_is_cpu() {
        assert_eq!(AzBackend::default(), AzBackend::Cpu);
    }

    /// Explicit `AZ_BACKEND` values override `HwAcceleration`, while windowing or unknown values
    /// defer to `HwAcceleration` and then the `Cpu` default.
    #[test]
    fn the_backend_the_environment_asked_for_decides_before_the_config() {
        use azul_core::window::HwAcceleration::{Disabled, Enabled};

        assert_eq!(AzBackend::resolve(None, None), AzBackend::Cpu);
        // a shell with another default, only where neither asks for a renderer
        let auto = |env, hw| AzBackend::resolve_or(env, hw, AzBackend::Auto);
        assert_eq!(auto(None, None), AzBackend::Auto);
        assert_eq!(auto(None, Some(Disabled)), AzBackend::Cpu);
        assert_eq!(auto(Some("cpu"), None), AzBackend::Cpu);
        assert_eq!(auto(Some("headless"), None), AzBackend::Headless);
        assert_eq!(AzBackend::resolve(None, Some(Enabled)), AzBackend::Gpu);
        assert_eq!(AzBackend::resolve(None, Some(Disabled)), AzBackend::Cpu);
        // the environment wins over the config, in any case
        assert_eq!(AzBackend::resolve(Some("headless"), Some(Enabled)), AzBackend::Headless);
        assert_eq!(AzBackend::resolve(Some("GPU"), Some(Disabled)), AzBackend::Gpu);
        assert_eq!(AzBackend::resolve(Some("auto"), Some(Disabled)), AzBackend::Auto);
        assert_eq!(AzBackend::resolve(Some("cpu"), Some(Enabled)), AzBackend::Cpu);
        // a windowing selector is no render mode: the config decides
        assert_eq!(AzBackend::resolve(Some("x11"), Some(Enabled)), AzBackend::Gpu);
        assert_eq!(AzBackend::resolve(Some("wayland"), None), AzBackend::Cpu);
        // and so is a word nobody knows
        assert_eq!(AzBackend::resolve(Some("quantum"), Some(Enabled)), AzBackend::Gpu);
    }

    /// `headless_selected_by` detects `AZ_BACKEND=headless` before `App::run` initializes the loop,
    /// allowing early capability probes (such as notifications) to observe headless mode.
    #[test]
    fn headless_is_known_from_az_backend_before_the_run_loop() {
        assert!(AzBackend::headless_selected_by(Some("headless")));
        assert!(AzBackend::headless_selected_by(Some("Headless")));
        assert!(!AzBackend::headless_selected_by(Some("cpu")));
        assert!(!AzBackend::headless_selected_by(Some("x11")));
        assert!(!AzBackend::headless_selected_by(None));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_options_of_a_web_address_stay_out_of_the_log() {
        assert_eq!(without_options("headless"), "headless");
        assert_eq!(without_options("web://1.2.3.4:80"), "web://1.2.3.4:80");
        for address in ["web://1.2.3.4:80?auth_token=s3cr3t", "web://1.2.3.4:80&auth_token=s3?cr3t"] {
            assert_eq!(without_options(address), "web://1.2.3.4:80");
        }
    }

    /// Every place that logs the setting takes `shown_backend`: a `{:?}` of the setting itself would print the token.
    #[test]
    fn no_shell_logs_the_setting_itself() {
        for (file, source) in [
            ("run.rs", include_str!("../run.rs")),
            ("app.rs", include_str!("../../app.rs")),
        ] {
            let lines: Vec<&str> = source.lines().map(str::trim).collect();
            for (at, line) in lines.iter().enumerate() {
                let alone = line.trim_end_matches(',');
                assert!(
                    !alone.ends_with("shell.backend") || alone.contains(' '),
                    "{file}:{} hands the setting to a log line: {line}",
                    at + 1
                );
            }
            assert!(source.contains("shown_backend("), "{file}");
        }
    }

    #[test]
    fn test_compositor_mode_parsing() {
        assert_eq!(
            CompositorMode::from_env_str("cpu"),
            Some(CompositorMode::CPU)
        );
        assert_eq!(
            CompositorMode::from_env_str("GPU"),
            Some(CompositorMode::GPU)
        );
        assert_eq!(
            CompositorMode::from_env_str("Auto"),
            Some(CompositorMode::Auto)
        );
        assert_eq!(CompositorMode::from_env_str("invalid"), None);
    }
}
