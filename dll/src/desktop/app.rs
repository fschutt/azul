//! Application lifecycle entry point.
//!
//! This module defines [`App`] and [`AppInternal`], which together manage
//! the top-level application state, font discovery, and the transition into
//! the platform event loop (`shell2::run`).

use alloc::sync::{Arc, Weak};

use azul_core::{refany::RefAny, resources::AppConfig, window::MonitorVec};
use azul_layout::window_state::{WindowCreateOptions, WindowCreateOptionsVec};
use rust_fontconfig::{registry::FcFontRegistry, FcFontCache};

use crate::desktop::{
    app_settings::AppSettings,
    shell2::common::{debug_server, log_gate},
    startup_timeline::StartupTimeline,
};

/// What the font cache did for this start: the verdict of its check, how many faces a hit put in the registry, and what
/// the check and the load cost (milliseconds).
#[cfg(all(not(miri), not(feature = "web")))]
struct FontCacheStart {
    verdict: crate::desktop::font_cache_guard::Verdict,
    /// Loaded font faces (`None` if cache was skipped or missed; read before scan threads start).
    loaded_faces: Option<usize>,
    check_ms: f64,
    load_ms: f64,
}

/// Checks the manifest at `manifest` (`font_cache_guard::check`) and, when it holds, loads it into `registry`.
/// A manifest the check vouches for and the library refuses is a rebuild like any other.
#[cfg(all(not(miri), not(feature = "web")))]
fn start_font_cache(
    registry: &FcFontRegistry,
    manifest: Option<&std::path::Path>,
    key: &crate::desktop::font_cache_guard::Key,
) -> FontCacheStart {
    use crate::desktop::font_cache_guard::{check, Reason, Verdict};
    let check_started = std::time::Instant::now();
    let verdict = match manifest {
        None => Verdict::NoDirectory,
        Some(path) => check(path, key),
    };
    let check_ms = check_started.elapsed().as_secs_f64() * 1000.0;
    let load_started = std::time::Instant::now();
    let (verdict, loaded) = match (verdict.is_hit(), manifest) {
        (true, Some(path)) => match registry.load_from_disk_cache_at(path) {
            Some(()) => (verdict, true),
            None => (Verdict::Rebuilt(Reason::ManifestRejected), false),
        },
        _ => (verdict, false),
    };
    let load_ms = load_started.elapsed().as_secs_f64() * 1000.0;
    FontCacheStart {
        verdict,
        // Fresh registry only contains faces loaded from the manifest.
        loaded_faces: loaded.then(|| registry.cache.len()),
        check_ms,
        load_ms,
    }
}

/// Persists the disk cache after a scan (`font_cache_guard::persist`) if the disk-face count changed.
///
/// Counts only disk-backed faces (excluding variable-font static instances such as `SFNS.ttf` and
/// memory-registered fonts) so cache hits without new disk fonts avoid rewriting the manifest.
#[cfg(all(not(miri), not(feature = "web")))]
fn persist_font_cache(
    registry: &FcFontRegistry,
    manifest: &std::path::Path,
    key: &crate::desktop::font_cache_guard::Key,
    loaded_faces: Option<usize>,
) -> (crate::desktop::font_cache_guard::Persisted, usize) {
    // The ids first, then the path of each: `list` clones the pattern of every face, the ranges of its coverage too (1943 faces
    // with the Noto fonts: 35 ms of a core at every start, while the first layout runs), for a path each.
    let mut ids = Vec::new();
    registry.cache.for_each_pattern(|_, id| ids.push(*id));
    let disk_paths: Vec<String> = ids
        .iter()
        .filter_map(|id| registry.get_disk_font_path(id).map(|font| font.path))
        .collect();
    let faces = disk_paths.len();
    let persisted = crate::desktop::font_cache_guard::persist(
        manifest,
        key,
        loaded_faces,
        faces,
        |path| registry.save_to_disk_cache_at(path).is_some(),
        || disk_paths,
    );
    (persisted, faces)
}

/// Spawns a background thread to wait for font scanning to finish and persist the manifest + key file.
///
/// Offloads I/O from the layout thread and skips writing incomplete scans (a partial manifest with
/// `cache_loaded == true` would hide system families on the next launch) or unchanged cache hits
/// matching `loaded_faces`.
#[cfg(all(not(miri), not(feature = "web")))]
fn spawn_font_cache_persist(
    registry: Weak<FcFontRegistry>,
    startup: Arc<StartupTimeline>,
    manifest: std::path::PathBuf,
    key: crate::desktop::font_cache_guard::Key,
    loaded_faces: Option<usize>,
) {
    use core::time::Duration;

    let spawned = std::thread::Builder::new()
        .name("azul-font-cache-persist".to_string())
        .spawn(move || {
            // Bounded poll rather than `wait_for_scout()`: that helper caps at
            // 5s and prints a warning on timeout, and we neither want the
            // warning nor a 5s ceiling on a cold machine.
            let deadline = std::time::Instant::now() + Duration::from_secs(60);
            loop {
                // A `Weak` handle: an `App` that is dropped before the scan
                // finishes must release its registry and this thread with it.
                // A strong handle kept the registry (and this thread's path and
                // key) alive for up to a minute after the App was gone, which
                // the conformance leak check counted as 48 bytes per App.
                let Some(registry) = registry.upgrade() else {
                    return;
                };
                if registry.is_build_complete() {
                    let started = std::time::Instant::now();
                    let (persisted, faces) =
                        persist_font_cache(&registry, &manifest, &key, loaded_faces);
                    startup.mark_with("fonts:cache_written", || {
                        format!("{persisted:?}, {faces} disk faces, {:.1} ms", started.elapsed().as_secs_f64() * 1000.0)
                    });
                    debug_server::log(
                        debug_server::LogLevel::Info,
                        debug_server::LogCategory::Resources,
                        match persisted {
                            crate::desktop::font_cache_guard::Persisted::Written => "Persisted font metadata to disk cache",
                            crate::desktop::font_cache_guard::Persisted::Failed => {
                                "Failed to persist font metadata to disk cache"
                            }
                            _ => "Font cache left as it was",
                        },
                        None,
                    );
                    return;
                }
                drop(registry);
                if std::time::Instant::now() >= deadline {
                    return;
                }
                std::thread::sleep(Duration::from_millis(50));
            }
        });

    // A machine that cannot spawn one more thread is not a reason to fail
    // startup; it just means this launch does not leave a cache behind.
    let _ = spawned;
}

/// Returns an explicit manifest path when the platform lacks `dirs::cache_dir` (Android uses
/// `style_discovery::android_app_cache_dir`; returns `None` elsewhere to use the registry default).
#[cfg(all(not(miri), not(feature = "web")))]
fn font_cache_path_override() -> Option<std::path::PathBuf> {
    #[cfg(target_os = "android")]
    {
        extern "C" {
            fn getuid() -> u32;
        }
        let cmdline = std::fs::read("/proc/self/cmdline").ok()?;
        // SAFETY: getuid takes nothing and cannot fail.
        let uid = unsafe { getuid() };
        let dir = crate::desktop::shell2::common::style_discovery::android_app_cache_dir(&cmdline, uid)?;
        dir.is_dir().then(|| dir.join("rfc").join("fonts").join("manifest.bin"))
    }
    #[cfg(not(target_os = "android"))]
    {
        None
    }
}

/// `AZ_STARTUP=1`: polls every 1 ms (up to 60 s) to record `font_dirs_scanned` and `font_scan_complete` on the startup timeline.
#[cfg(all(not(miri), not(feature = "web")))]
fn spawn_font_scan_watch(
    registry: Weak<FcFontRegistry>,
    startup: Arc<StartupTimeline>,
    cache_loaded: bool,
) {
    use core::time::Duration;

    if !startup.enabled() {
        return;
    }
    let spawned = std::thread::Builder::new()
        .name("azul-startup-fonts".to_string())
        .spawn(move || {
            let deadline = std::time::Instant::now() + Duration::from_secs(60);
            let mut scan_marked = false;
            loop {
                let Some(registry) = registry.upgrade() else {
                    return;
                };
                if !scan_marked && registry.is_scan_complete() {
                    scan_marked = true;
                    startup.mark_once("font_dirs_scanned");
                }
                if registry.is_build_complete() {
                    startup.mark_once_with("font_scan_complete", || {
                        format!(
                            "fonts={} disk_cache_loaded={cache_loaded}",
                            registry.cache.len()
                        )
                    });
                    return;
                }
                drop(registry);
                if std::time::Instant::now() >= deadline {
                    return;
                }
                std::thread::sleep(Duration::from_millis(1));
            }
        });
    let _ = spawned;
}

/// `AZ_RICING=watch`: polls `~/.azul/css` every 500 ms and wakes the event loop when files change so windows restyle.
#[cfg(all(not(miri), not(feature = "web")))]
fn start_rice_watcher() {
    use core::time::Duration;

    static STARTED: std::sync::Once = std::sync::Once::new();
    if azul_css::rice::installed_mode() != Some(azul_css::system::RicingMode::Watch) {
        return;
    }
    STARTED.call_once(|| {
        let spawned = std::thread::Builder::new()
            .name("azul-rice-watch".to_string())
            .spawn(|| loop {
                std::thread::sleep(Duration::from_millis(500));
                if azul_css::rice::poll_watch() {
                    crate::desktop::loop_waker::wake();
                }
            });
        // No thread, no live reload: the rice still loaded at startup.
        let _ = spawned;
    });
}

#[cfg(any(miri, feature = "web"))]
fn start_rice_watcher() {}

/// Primary public handle for creating and running an Azul application.
///
/// Wraps `AppInternal` in a `Box` and is the type used by all Rust examples.
#[derive(Debug, Clone)]
#[repr(C)]
pub struct App {
    /// Owned pointer to the internal application runtime state (`AppInternal`).
    pub ptr: Box<AppInternal>,
    /// Whether dropping this handle destroys the owned allocation (managed internally across copies and FFI calls).
    pub run_destructor: bool,
}

/// `run_destructor` and this `Drop` impl exist for FFI compatibility:
/// C callers may need to prevent the automatic drop of the inner `Box`
/// (same pattern as `RefAny` and other `#[repr(C)]` handles).
impl Drop for App {
    fn drop(&mut self) {
        self.run_destructor = false;
    }
}

impl Default for App {
    fn default() -> Self {
        // The config of the C API's `AppConfig::create`: the default text anti-aliasing is the
        // one the environment asks for (`AZ_TEXT_AA`, ...), as it was when `AppConfig::default()`
        // read it itself.
        Self::create(RefAny::new(()), crate::env::app_config_create())
    }
}

/// Ignores `SIGPIPE` once per process so non-Rust `dlopen` hosts do not terminate on closed D-Bus/Wayland/X11 pipes.
#[cfg(unix)]
fn ignore_sigpipe_once() {
    use core::sync::atomic::{AtomicBool, Ordering};
    static DONE: AtomicBool = AtomicBool::new(false);
    if DONE.swap(true, Ordering::SeqCst) {
        return;
    }
    // SIGPIPE = 13 and SIG_IGN = 1 are ABI-stable across Linux/macOS/*BSD.
    // Declared inline (like `getuid` in system_style.rs) so this works whether
    // or not the optional `libc` feature is enabled.
    const SIGPIPE: i32 = 13;
    const SIG_IGN: usize = 1;
    extern "C" {
        fn signal(signum: i32, handler: usize) -> usize;
    }
    // SAFETY: installing SIG_IGN for SIGPIPE is async-signal-safe and has no
    // memory effects; the handler value 1 (SIG_IGN) is the documented constant.
    unsafe {
        signal(SIGPIPE, SIG_IGN);
    }
}

#[cfg(not(unix))]
fn ignore_sigpipe_once() {}

/// Whether the wall around the decoders of strangers' files stands ([`panic_hooks_are_set`]). One for the process, as
/// the panic hook is. On a phone the app and the engine share one `std`, and with it the wall, whatever features the
/// engine has.
#[cfg(any(feature = "storage", target_os = "android", target_os = "ios"))]
static DECODERS_ARE_CONTAINED: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);

/// Whether a panic hook may be set. Not once the wall stands: a decoder that stopped on a damaged file may sleep
/// inside the hook, `std` holds its lock then, and setting another one would wait for ever. The hooks of the first
/// app stay; Android makes its app a second time in the same process.
fn may_set_panic_hooks() -> bool {
    #[cfg(any(feature = "storage", target_os = "android", target_os = "ios"))]
    let may = !DECODERS_ARE_CONTAINED.load(core::sync::atomic::Ordering::SeqCst);
    #[cfg(not(any(feature = "storage", target_os = "android", target_os = "ios")))]
    let may = true;
    may
}

/// The engine sets no panic hook any more: from here on a decoder that panics on a stranger's file is an error
/// of that file, and not the end of the program.
fn panic_hooks_are_set() {
    #[cfg(any(feature = "storage", target_os = "android", target_os = "ios"))]
    {
        DECODERS_ARE_CONTAINED.store(true, core::sync::atomic::Ordering::SeqCst);
        azlin_contain::window_created();
    }
}

impl App {
    /// Creates a new `App` runtime initialized with application state `initial_data` and configuration `app_config`.
    ///
    /// # Arguments
    ///
    /// * `initial_data` - Initial application state wrapped in a `RefAny` and shared with layout and event callbacks (for example `RefAny::new(MyAppState::default())`).
    /// * `app_config` - Application-wide startup configuration (`AppConfig`) (for example `AppConfig::create()`).
    ///
    /// # Returns
    ///
    /// A newly constructed `App` instance ready for configuration or use.
    pub fn create(initial_data: RefAny, mut app_config: AppConfig) -> Self {
        // The time of each step of this function, logged at debug level once the logger is there (`AZ_LOG=debug`): the
        // next number of the start is read from a run and not guessed. (The steps before the logger are told with it.)
        let began = std::time::Instant::now();
        // The same instant for the startup timeline (`AZ_STARTUP=1`): its origin is the first line of the library, and the
        // wall clock beside it is what the process creation time of the OS is measured against.
        let entered_wall = std::time::SystemTime::now();
        let mut steps = crate::desktop::shell2::common::style_discovery::CreateSteps::at(0);
        let mut told: Vec<String> = Vec::new();
        let mut lap = |name: &str, told: &mut Vec<String>| {
            let now = u64::try_from(began.elapsed().as_micros()).unwrap_or(u64::MAX);
            told.push(steps.lap_at(name, now));
        };
        // C/C++/Python hosts never run Rust's runtime, so install our own
        // SIGPIPE -> SIG_IGN before any socket/pipe I/O happens (see fn docs).
        ignore_sigpipe_once();

        // Read process environment once and propagate via AppShared; lower crates do not read env vars.
        let env = crate::env::ProcessEnv::new();
        // The windows of this app are screens: they draw a variable face at the steps of its optical
        // sizes, not at every size (`AZ_OPTICAL_SIZE_STEPS=0` turns that off).
        let settings = AppSettings::from_lookup(&env).for_screens(&env);
        #[cfg(feature = "web-package")]
        let settings = crate::web_package::settings_for_packing(settings);
        // Per-App startup timeline (disabled unless AZ_STARTUP is enabled); starts from env read timing.
        let startup = Arc::new(
            StartupTimeline::for_process(settings.shell.startup_timeline, began, entered_wall)
                .with_sink(log_gate::startup_line),
        );
        startup.mark("app_create:env_and_settings");
        // Install library-level settings (theme/mode pins, log filter, profiling, test hooks) before logging or style discovery.
        settings.install_libraries();
        // Install user rice (`~/.azul/css`) before system style discovery (which queries ricing mode).
        azul_css::rice::install(
            azul_css::rice::RiceEnv::from_lookup(&env),
            settings.css.ricing,
        );
        lap("settings_and_rice", &mut told);
        startup.mark("app_create:settings_and_rice");

        // `AZ_BACKEND=headless` is known before `App::run` starts the headless loop, for what an
        // app asks while it builds its state (`PlatformCapability::notifications()`).
        if crate::desktop::shell2::common::compositor::AzBackend::headless_selected_by(
            settings.shell.backend.as_deref(),
        ) {
            crate::desktop::notifications::use_headless_backend();
        }

        // What the log gate is told (the stderr copy, the log file) before the first record.
        crate::desktop::shell2::common::log_gate::install(&settings.shell);

        // Install e2e and service overrides once before logging (`AZ_RECORD`, request mocks, file picker, profiler); azul-layout reads no env.
        settings.layout.e2e.install();
        settings.layout.services.install();
        // `AZ_DEBUG=<port>` names the port of the debug server where the app's own config names
        // none or asks for any free one (`RemoteControlConfig::debug_port` of 0): a developer's override.
        if matches!(
            app_config.remote_control.debug_port,
            azul_css::OptionU16::None | azul_css::OptionU16::Some(0)
        ) {
            if let Some(port) = settings.layout.e2e.debug_port {
                app_config.remote_control.debug_port = azul_css::OptionU16::Some(port);
            }
        }

        // Install built-in stderr logger (errors by default, AZ_LOG=off to silence) before window/font work; no-op if host set one.
        #[cfg(feature = "logging")]
        crate::desktop::logging::init_default_logger(
            settings.shell.no_color,
            settings.shell.rust_log.as_ref(),
        );
        lap("e2e_services_logger", &mut told);
        startup.mark("app_create:e2e_services_logger");
        // What was measured before the logger was there is said now.
        for line in told.drain(..) {
            crate::plog_debug!("{}", line);
        }

        // Register `AppConfig::app_id` after logger setup so bundle/Flatpak ID conflicts are logged.
        crate::desktop::app_identity::declare(app_config.app_id.as_str());

        // The app's trusted roots, before any connection: every HTTP request, database sync
        // and iroh endpoint whose config names no set of its own trusts what the app set.
        azul_core::tls::set_app_trust_roots(app_config.trust_roots.clone());

        // `AZ_DUMP_SYSTEM_STYLE=1`: print detected desktop style values because detection falls back silently on error.
        #[cfg(all(not(miri), target_os = "linux"))]
        if settings.shell.dump_system_style {
            eprint!(
                "{}",
                crate::desktop::shell2::linux::system_style::dump_discovered_style(&settings.platform)
            );
        }

        lap("identity_and_trust", &mut told);
        startup.mark("app_create:identity_and_trust");
        // Discover the real system style (replaces the hard-coded default from AppConfig::create)
        app_config.system_style = discover_system_style_timed(
            app_config.localization.known_languages.as_slice(),
            &settings.platform,
            &startup,
        );
        // What the environment pins of the user's accessibility settings (`AZ_A11Y_*`) is laid
        // over what the platform reported, so a run that asks for a text size or a contrast gets
        // it on every host; every later re-discovery meets the same pins in `adopt_system_style`.
        for note in &settings.css.accessibility_notes {
            told.push(note.clone());
        }
        app_config
            .system_style
            .overlay_preferences(&settings.css.accessibility);
        lap("system_style", &mut told);
        startup.mark("app_create:system_style");

        // Best-effort registration of desktop icon theme SVGs (arrows, chevrons, expanders) into the "system" pack.
        #[cfg(all(not(miri), target_os = "linux"))]
        {
            crate::desktop::shell2::linux::system_icons::register_system_icons(
                &mut app_config.icon_provider,
                &app_config.system_style,
                &settings.platform,
            );
            // About 13 ms on a Linux runner: the theme's SVGs read and turned into icons before the first frame.
            startup.mark("app_create:system_icons");
        }

        // Re-apply explicit AppConfig scroll physics overrides on top of discovered system style.
        // Remaining per-window config (tweens, mode, language, natural scrolling) flows via AppShared.
        if let azul_css::props::style::scrollbar::OptionScrollPhysics::Some(p) =
            app_config.system_animations.scroll_physics
        {
            app_config.system_style.scroll_physics = p;
        }
        // Set initial app theme (`@theme(<name>)`); CallbackInfo::set_theme triggers a full DOM rebuild.
        azul_core::app_theme::set_app_theme(app_config.theme.as_str());
        // The typeface the theme's widgets set their words in, where the app
        // names one.
        azul_core::app_theme::set_app_theme_font(app_config.theme_font.as_str());
        // The app's ONE light: every window's materials, their bevels and
        // sheen, and the shadows that follow the light are lit from it;
        // `CallbackInfo::set_app_light` moves it for all of them.
        azul_core::light::set_app_light(app_config.light);
        // The rice was installed at the top (above); the watcher is the one thread that
        // follows its files in `AZ_RICING=watch`.
        start_rice_watcher();

        // Defer global hotkey backend selection until run() so headless runs never touch OS hotkeys or Wayland portals.

        lap("theme_light_rice_watcher", &mut told);
        startup.mark("app_create:theme_light_rice_watcher");
        // Set the icon resolver from the layout crate (the default resolver in core is a no-op)
        app_config
            .icon_provider
            .set_resolver(azul_layout::icon::default_icon_resolver);

        // Register embedded Material Icons if the feature is enabled. The
        // font bytes are embedded in the dll (downstream of codegen), not
        // in azul-layout, so we pass them in.
        // The marks split the step: `app_create:icon_font_decompressed` (the brotli of 156 KB to a TTF of 357 KB),
        // then the parse of the font and the registration of its 2234 icons (`icons_font_parse` and `icons_register` in
        // `AZ_PROFILE=cpu`), `app_create:icons_registered` after them.
        if let Some(font_bytes) = crate::desktop::material_icons::get_material_icons_font_bytes() {
            startup.mark("app_create:icon_font_decompressed");
            azul_layout::icon::register_embedded_material_icons(
                &mut app_config.icon_provider,
                font_bytes,
            );
            startup.mark("app_create:icons_registered");
        }

        // Best-effort load of user icon remap rules (`~/.azul/icons/remap.json`) unless AZ_RICING=off.
        if azul_css::rice::installed_mode() != Some(azul_css::system::RicingMode::Off) {
            if let Some(root) = azul_layout::icon_remap::user_icons_root(&settings.layout.services.platform) {
                let report = azul_layout::icon_remap::load_user_icon_rules(
                    &mut app_config.icon_provider,
                    &root,
                    &azul_layout::icon_remap::current_app_name(),
                );
                for warning in &report.warnings {
                    eprintln!("[azul][icons] {warning}");
                }
            }
        }

        lap("icons", &mut told);
        startup.mark("app_create:icons");
        let app_internal = AppInternal::create_with_startup(
            initial_data,
            app_config,
            settings,
            Arc::clone(&startup),
        );
        lap("app_internal", &mut told);
        startup.mark("app_create:app_internal");
        let boxed = Box::new(app_internal);
        for line in told.drain(..) {
            crate::plog_debug!("{}", line);
        }
        crate::plog_debug!("[app] App::create: total {} us", steps.total_at(u64::try_from(began.elapsed().as_micros()).unwrap_or(u64::MAX)));
        startup.mark("app_create:done");

        Self {
            ptr: boxed,
            run_destructor: true,
        }
    }

    /// Queues an additional window to open when the application event loop runs.
    ///
    /// # Arguments
    ///
    /// * `create_options` - Window creation options specifying title, dimensions, flags, and layout callback (for example `WindowCreateOptions::create(my_layout_fn)`).
    pub fn add_window(&mut self, create_options: WindowCreateOptions) {
        self.ptr.windows.push(create_options);
    }

    /// Queries all currently connected physical displays and their geometries.
    ///
    /// # Returns
    ///
    /// The requested monitors as `MonitorVec` (passed as `MonitorVec`).
    pub fn get_monitors(&self) -> MonitorVec {
        crate::desktop::display::get_monitors()
    }

    /// Configures a system-tray icon applied when `run()` starts (best-effort; check `is_tray_available` to detect desktop tray support).
    ///
    /// # Arguments
    ///
    /// * `tray` - System-tray configuration (`TrayIconData`) (for example icon image + context menu).
    pub fn set_tray(&mut self, tray: azul_core::tray::TrayIconData) {
        self.ptr.tray = Some(tray);
    }

    /// Sets the application icon (macOS Dock tile or default window icon) from an icon spec when `run()` starts.
    /// Accepts an icon name, `pack:name`, or comma-separated fallback list. Runtime changes are temporary on macOS and unsupported on Windows.
    ///
    /// # Arguments
    ///
    /// * `spec` - Spec string (for example `"Hello"`).
    pub fn set_app_icon(&mut self, spec: azul_css::AzString) {
        self.ptr.app_icon = Some(spec);
    }

    /// Returns whether the current desktop session can display system-tray icons (`org.kde.StatusNotifierWatcher` with an active host on Linux).
    ///
    /// # Returns
    ///
    /// `true` if the condition holds, or `false` otherwise.
    pub fn is_tray_available(&self) -> bool {
        crate::desktop::tray::TrayIcon::is_available()
    }

    /// Registers this app's services globally ([`crate::desktop::process_app`]), selects the hotkey backend, and configures declarations.
    fn start_app_services(&self) {
        crate::desktop::process_app::register(self.ptr.undo_manager.services());
        // The platform's share sheet (`CallbackInfo::share`): Android's chooser, iOS's activity view, "unsupported" on a desktop.
        crate::desktop::extra::share::install(self.ptr.undo_manager.services());
        // The files and folders the user owns (`CallbackInfo::documents`): Android's storage framework; a desktop keeps its paths.
        crate::desktop::extra::documents::install(self.ptr.undo_manager.services());
        // Every platform backend the widgets and dialogs look for (the phones' file picker, the capture sources, the map and video
        // workers): installed with the services, before the first window, because a callback of the very first tick (the window's create
        // callback, a timer) comes before the first layout pass, where they used to be installed, and found none of them (a folder
        // request was answered "cancelled" with nobody asked).
        crate::desktop::extra::ensure_platform_backends();
        crate::desktop::global_hotkey::choose_platform_backend();
        // The AppConfig's own set: the static list is declared now, the
        // derived callback runs at the loop's first hotkey pump - after the
        // run chose its backend, before anything waits for a press.
        let config = &self.ptr.config;
        self.ptr.global_hotkeys.set_app_declarations(
            config.global_hotkeys.clone().into_library_owned_vec(),
            config.global_hotkeys_callback.to_option(),
            self.ptr.data.clone(),
        );
    }

    /// Runs a tray-only application without opening an initial main window (requires `set_tray()`; currently macOS only).
    pub fn run_tray_only(&self) {
        // This thread runs the event loop: a blocking request here is refused.
        azul_layout::http::mark_event_loop_thread();
        let Some(tray) = self.ptr.tray.clone() else {
            crate::plog_error!("[azul] run_tray_only() called without set_tray(); nothing to run");
            return;
        };
        let data = self.ptr.data.clone();
        let config = self.ptr.config.clone();
        let fc_cache = (*self.ptr.fc_cache).clone();
        let font_registry = self.ptr.font_registry.clone();
        let undo_manager = self.ptr.undo_manager.clone();
        // A tray utility's summon key is exactly what global hotkeys are for:
        // the stub window and the tray timer act on this App's manager.
        self.start_app_services();
        // A tray utility is exactly the app that notifies - and whose
        // notifications get clicked after it restarted.
        crate::desktop::notifications::set_app_handler(
            self.ptr.undo_manager.services(),
            config.notification_handler.clone(),
        );
        panic_hooks_are_set();

        #[cfg(target_os = "macos")]
        {
            if let Err(e) = crate::desktop::shell2::run_tray_only(
                data,
                undo_manager,
                self.ptr.app_shared.clone(),
                config,
                fc_cache,
                font_registry,
                tray,
                self.ptr.font_manager.clone(),
            ) {
                crate::plog_error!("[azul] run_tray_only failed: {:?}", e);
            }
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = (data, config, fc_cache, font_registry, undo_manager, tray);
            crate::plog_error!("[azul] run_tray_only() is macOS-only for now");
        }
    }

    /// Starts the native platform event loop, opening `root_window` and any queued windows until all windows close.
    ///
    /// # Arguments
    ///
    /// * `root_window` - Configuration for the initial window opened when the event loop starts (for example `WindowCreateOptions::create(my_layout_fn)`).
    pub fn run(&self, root_window: WindowCreateOptions) {
        // The marks of the app's start (`AZ_STARTUP=1`): everything between `App::create` returning and the
        // first window being made is the app's own code and `run`'s preparations.
        let startup = self.ptr.app_shared.startup_handle();
        startup.mark("app_run:entered");
        // This thread runs the event loop (and the callbacks): a blocking
        // request here would stop the frames that deliver every other answer.
        azul_layout::http::mark_event_loop_thread();
        debug_server::log(
            debug_server::LogLevel::Info,
            debug_server::LogCategory::EventLoop,
            "Starting App::run",
            None,
        );
        // What the environment asked of this app, read once by `App::create`.
        let settings = self.ptr.app_shared.settings();
        crate::plog_info!(
            "[azul] App::run starting (AZ_BACKEND={:?})",
            crate::desktop::shell2::common::compositor::shown_backend(&settings.shell)
        );
        // Embedded web-e2e executor when AZ_BACKEND is an http(s) URL and AZ_E2E is set; exits with harness status.
        #[cfg(feature = "web-e2e-runner")]
        crate::e2e_web_runner::maybe_run_and_exit(&settings.shell);
        // `AZ_BACKEND=target/App.sdt`: the program writes itself as a web app and ends, with no window and no service started.
        #[cfg(feature = "web-package")]
        if crate::web_package::run_if_asked(settings.shell.backend.as_deref(), &settings.package, || {
            crate::web_package::frames::Stage {
                app_data: self.ptr.data.clone(),
                undo_manager: self.ptr.undo_manager.clone(),
                app_shared: self.ptr.app_shared.clone(),
                config: self.ptr.config.clone(),
                fc_cache: (*self.ptr.fc_cache).clone(),
                font_registry: self.ptr.font_registry.clone(),
                font_manager: self.ptr.font_manager.clone(),
                window: root_window.clone(),
                app_icon: self.ptr.app_icon.clone(),
            }
        }) {
            return;
        }
        let data = self.ptr.data.clone();
        let config = self.ptr.config.clone();
        let fc_cache = (*self.ptr.fc_cache).clone();
        let font_registry = self.ptr.font_registry.clone();
        let undo_manager = self.ptr.undo_manager.clone();
        // This App's services (global hotkeys included), for the whole run: every window the loop
        // builds joins them and declares its hotkeys into this manager, and the loop's pumps
        // sync it.
        self.start_app_services();

        // Register app-level notification handler before run() so launch-tap notifications are routed.
        crate::desktop::notifications::set_app_handler(
            self.ptr.undo_manager.services(),
            config.notification_handler.clone(),
        );

        // Enable the action journal breadcrumb trail only when `report_problem` is configured.
        if !matches!(
            config.report_problem,
            azul_core::resources::OptionEmailAddress::None
        ) {
            azul_layout::journal::set_enabled(true);
        }

        // Initialize telemetry (feature "telemetry"); stays off unless opted in via AZ_TELEMETRY or config.
        #[cfg(feature = "telemetry")]
        {
            let channel = settings.shell.telemetry_channel.clone();
            let _telemetry_config = azul_layout::telemetry::init(
                config.updates.app_name.as_str(),
                azul_layout::telemetry::AppMeta::new(
                    config.updates.current_version.as_str(),
                    channel,
                ),
                &settings.layout.telemetry,
            );
            if may_set_panic_hooks() {
                azul_layout::telemetry::install_panic_hook();
            }
            azul_layout::telemetry::record_session_start();
            let _ = azul_layout::telemetry::spawn_uploader();

            // Configure crash-mail contact from `report_problem` when the `crash-mail` transport is enabled.
            #[cfg(feature = "crash-mail")]
            if let azul_core::resources::OptionEmailAddress::Some(ref addr) = config.report_problem
            {
                if azul_layout::telemetry::crash_mail::crash_contact().is_none() {
                    if let Some(mail) =
                        azul_layout::telemetry::crash_mail::config_from_report_address(
                            addr.address.as_str(),
                        )
                    {
                        azul_layout::telemetry::crash_mail::set_crash_contact(mail);
                    }
                }
            }

            // Respawn the crash reporter dialog alongside the app if an unsent dump exists from a prior crash.
            if azul_layout::telemetry::respawn_reporter_for_pending_crash() {
                crate::plog_info!(
                    "[azul] a crash dump from a previous launch is pending - opened the crash \
                     reporter"
                );
            }
        }
        // (The hook of the log was set when the app was made, the one of the telemetry just now.)
        panic_hooks_are_set();

        // Crash-reporter takeover mode (`AZ_CRASH_DUMP`): show the dump in a CPU-rendered dialog instead of the app.
        #[cfg(feature = "telemetry")]
        if let Some(dump) = azul_layout::telemetry::crash_dump_from_env() {
            crate::plog_info!(
                "[azul] AZ_CRASH_DUMP set — running the crash-reporter dialog for {:?}",
                dump.path
            );
            let dialog = azul_layout::dialogs::crash_reporter::window(dump);
            let err = crate::desktop::shell2::run(
                data,
                undo_manager,
                self.ptr.app_shared.clone(),
                config,
                fc_cache,
                font_registry,
                dialog,
                Vec::new(),
                // Crash reporter dialog runs standalone without inheriting app tray, font manager, or icon.
                None,
                None,
                None,
            );
            if let Err(e) = err {
                eprintln!("[azul] crash-reporter dialog failed: {e:?}");
            }
            return;
        }

        // A callback reads the clipboard outside a paste through the shells'
        // own transports.
        self.ptr.undo_manager.services().clipboard.install(Some(
            crate::desktop::shell2::common::clipboard::read_clipboard_for_callbacks,
        ));
        // How much text that read (and a paste) takes of the clipboard: `AZ_MAX_CLIPBOARD_TEXT`, 16 MiB by default.
        self.ptr
            .undo_manager
            .services()
            .clipboard
            .set_max_text(settings.shell.max_clipboard_text);
        startup.mark("app_run:services_ready");

        // Use shell2 for the actual run loop
        let err = crate::desktop::shell2::run(
            data,
            undo_manager,
            self.ptr.app_shared.clone(),
            config,
            fc_cache,
            font_registry,
            root_window,
            self.ptr.windows.as_ref().to_vec(),
            self.ptr.tray.clone(),
            self.ptr.font_manager.clone(),
            self.ptr.app_icon.clone(),
        );

        // The last window's workers were told to stop when it closed, without
        // the window waiting for them; the process gives them their grace now,
        // before it ends.
        self.ptr.undo_manager.services().stopping_workers.join_all();

        // Flush remaining telemetry spans before exit (required for short headless/e2e runs).
        #[cfg(feature = "telemetry")]
        {
            let _ = azul_layout::telemetry::drain_probe_events();
            let _outcome = azul_layout::telemetry::flush();
        }

        if let Err(e) = err {
            // Log and print errors to stderr on all platforms before msg_box (which no-ops on Linux without zenity/kdialog).
            crate::plog_error!("[azul] application exited with error: {:?}", e);
            eprintln!("[azul] application error: {:?}", e);
            // Best-effort GUI dialog on desktop (only shows if a dialog backend
            // like zenity/kdialog is present; the stderr line above is the
            // guaranteed channel).
            #[cfg(not(any(target_os = "android", target_os = "ios")))]
            crate::desktop::dialogs::msg_box(&format!("Error: {:?}", e));
            debug_server::log(
                debug_server::LogLevel::Error,
                debug_server::LogCategory::EventLoop,
                format!("Application error: {:?}", e),
                None,
            );
        } else {
            crate::plog_info!("[azul] App::run returned cleanly (event loop ended)");
        }
    }
}

/// Graphical application that maintains some kind of application state
#[derive(Debug, Clone)]
#[repr(C)]
pub struct AppInternal {
    /// Your data (the global struct which all callbacks will have access to)
    pub data: RefAny,
    /// Application configuration, whether to enable logging, etc.
    pub config: AppConfig,
    /// The window create options (only set at startup), get moved into the `.run_inner()` method
    /// No window is actually shown until the `.run_inner()` method is called.
    pub windows: WindowCreateOptionsVec,
    /// Font configuration cache (shared across all windows)
    /// Initially empty  -  populated from the registry at first layout time
    pub fc_cache: Box<Arc<FcFontCache>>,
    /// Async font registry: background threads race to discover and parse fonts.
    /// At layout time, `request_fonts()` blocks until the needed fonts are ready,
    /// then snapshots into `fc_cache`. This eliminates the ~700ms startup block.
    pub font_registry: Option<Arc<FcFontRegistry>>,
    /// Shared font manager built once per app and cloned (`clone_shared()`) by every window and tray.
    ///
    /// Shares `parsed_fonts`, `embedded_fonts` (used by `StyleFontFamily::Ref` icon packs), and
    /// `registered_fonts` while giving each window its own `fc_cache` snapshot (`replace_fc_cache`).
    /// `Option<Arc<...>>` preserves a thin C-ABI pointer and falls back gracefully if creation fails.
    pub font_manager:
        Option<Arc<azul_layout::font_traits::FontManager<azul_css::props::basic::FontRef>>>,
    /// App-global undo/redo manager. Owned by the App; a shared clone is threaded
    /// to every window so a callback's `undo_app_state` / `redo_app_state` /
    /// `commit_undo_snapshot` operates on one shared history.
    pub undo_manager: crate::desktop::shell2::common::event::SharedUndoManager,
    /// Per-app shared settings (mode, language, natural scrolling, platform flags, GPU hooks) cloned into every window.
    pub app_shared: Arc<crate::desktop::shell2::common::app_shared::AppShared>,
    /// Per-app global-hotkey manager shared across windows and tray; dropping the last `App` handle releases OS grabs.
    pub global_hotkeys: azul_layout::managers::global_hotkey::SharedGlobalHotkeys,
    /// Tray configuration set via [`App::set_tray`], scoped per `App` and applied on `run()`.
    pub tray: Option<azul_core::tray::TrayIconData>,
    /// App icon requested via `set_app_icon()`, applied once `run()` has a font
    /// manager to render the spec with. `None` means leave the platform default.
    pub app_icon: Option<azul_css::AzString>,
}

impl AppInternal {
    /// Creates an `AppInternal` with [`AppSettings::default`] (does not read env vars or open windows).
    pub fn create(initial_data: RefAny, app_config: AppConfig) -> Self {
        Self::create_with_settings(initial_data, app_config, AppSettings::default())
    }

    /// Creates an `AppInternal` with explicit `settings` stored in [`AppShared`] (does not open windows).
    pub fn create_with_settings(
        initial_data: RefAny,
        app_config: AppConfig,
        settings: AppSettings,
    ) -> Self {
        let startup = Arc::new(
            StartupTimeline::new(
                settings.shell.startup_timeline,
                std::time::Instant::now(),
                None,
            )
            .with_sink(log_gate::startup_line),
        );
        Self::create_with_startup(initial_data, app_config, settings, startup)
    }

    /// [`Self::create_with_settings`] for an app whose start is timed: `startup` is the timeline
    /// `App::create` made at its first line, kept by the app's `AppShared` and marked by every
    /// window and worker thread after it.
    pub fn create_with_startup(
        initial_data: RefAny,
        app_config: AppConfig,
        settings: AppSettings,
        startup: Arc<StartupTimeline>,
    ) -> Self {
        debug_server::log(
            debug_server::LogLevel::Info,
            debug_server::LogCategory::General,
            "Starting App creation",
            None,
        );

        // Web builds inject fonts via `with_memory_fonts` (eventloop.rs) and use single-threaded
        // `StLock`, so skip spawning `FcFontRegistry` background threads (same as miri).
        #[cfg(all(not(miri), not(feature = "web")))]
        let (fc_cache, font_registry) = {
            // Create the async font registry (returns immediately); rust-fontconfig >= 5.0 merges
            // OS scan dirs, fonts.conf `<alias><prefer>` lists, and `FONTCONFIG_FILE`/`PATH`.
            let registry = FcFontRegistry::new();
            startup.mark("fonts:registry_created");
            // Configure browser-compatible generic family defaults (e.g., macOS sans-serif = Helvetica)
            // on the shared cache so all registry snapshots inherit them.
            azul_layout::font::loading::use_browser_generic_families(&registry.cache);

            // Validate and load the on-disk font manifest (~5 ms hit when the key file and all listed
            // font files match); Android uses its app cache dir because `HOME`/`dirs::cache_dir` is unset.
            let manifest_path = font_cache_path_override()
                .or_else(rust_fontconfig::disk_cache::get_font_cache_path);
            // azul writes the manifest and its key file together (the persist thread below); the registry's own
            // write at the end of every scan, a hit's included, would leave a manifest the key file does not describe.
            registry.set_persist_on_complete(false);
            // TODO(rust-fontconfig#35 and the scan pull requests of 2026-12-02): do NOT limit the builders to one thread on a phone: a
            // cold scan with one builder takes 2.5 times as long as with three (Linux 1.1 s against 0.43 s, 1943 faces) and uses the
            // same processor time, the builders mostly wait for the disk. Run them at a lower priority instead
            // (`registry.set_builder_low_priority(true)`, the scheduler then gives the processor to the first frame first); see the
            // ledger E73b of the engine for the measurements. Not called before the release that has it.
            let cache_key = crate::desktop::font_cache_guard::Key::current(
                rust_fontconfig::disk_cache::FontManifest::CURRENT_VERSION,
                registry.scan_dirs(),
            );
            let FontCacheStart {
                verdict: cache_verdict,
                loaded_faces,
                check_ms,
                load_ms,
            } = start_font_cache(&registry, manifest_path.as_deref(), &cache_key);
            let had_cache = loaded_faces.map(|_| ());
            startup.mark_with("fonts:disk_cache_read", || {
                format!("loaded={}", had_cache.is_some())
            });
            // `fonts:cache hit|miss|rebuilt (why), N faces, check X ms, load Y ms`: what the cache did for this
            // start and what the check of it cost (the scan of a miss is `font_dirs_scanned` / `font_scan_complete`).
            startup.mark_with("fonts:cache", || {
                format!(
                    "{}, {} faces, check {check_ms:.1} ms, load {load_ms:.1} ms",
                    cache_verdict.describe(),
                    loaded_faces.unwrap_or(0),
                )
            });
            if had_cache.is_some() {
                debug_server::log(
                    debug_server::LogLevel::Info,
                    debug_server::LogCategory::Resources,
                    "Loaded font metadata from disk cache",
                    None,
                );
            } else if let crate::desktop::font_cache_guard::Verdict::Rebuilt(why) = &cache_verdict {
                debug_server::log(
                    debug_server::LogLevel::Info,
                    debug_server::LogCategory::Resources,
                    &format!("Font cache not used: {why}"),
                    None,
                );
            }

            // Spawn Scout + Builder threads (returns immediately)
            registry.spawn_scout_and_builders();
            startup.mark("fonts:scan_threads_spawned");
            spawn_font_scan_watch(Arc::downgrade(&registry), Arc::clone(&startup), had_cache.is_some());

            // Persist the completed scan (~190 ms cold on macOS) for fast next-launch loading; unchanged hits skip writing.
            if let Some(path) = manifest_path {
                spawn_font_cache_persist(
                    Arc::downgrade(&registry),
                    Arc::clone(&startup),
                    path,
                    cache_key,
                    loaded_faces,
                );
            }

            // Start with an empty FcFontCache; it will be populated at first layout
            // from the registry via request_fonts() + into_fc_font_cache()
            let cache = if had_cache.is_some() {
                // If we had a disk cache, snapshot the registry now so the fc_cache
                // is immediately usable (contains cached fonts from last run)
                Arc::new(registry.shared_cache())
            } else {
                Arc::new(FcFontCache::default())
            };

            (cache, Some(registry))
        };
        #[cfg(any(miri, feature = "web"))]
        let (fc_cache, font_registry) = (Arc::new(FcFontCache::default()), None);

        // Per-app font registry holding bundled fonts (`AppConfig::add_font`) and runtime-registered fonts shared across windows.
        let registered_fonts = Arc::new(azul_layout::text3::fontreg::RegisteredFonts::default());
        registered_fonts.set_app_fonts(app_config.bundled_fonts.as_ref());
        startup.mark("app_internal:fonts_registered");

        #[cfg(all(
            feature = "logging",
            feature = "fern_logger",
            not(feature = "pyo3_logger")
        ))]
        {
            crate::desktop::logging::set_up_logging(translate_log_level(app_config.log_level));
        }

        #[cfg(feature = "logging")]
        {
            if app_config.enable_logging_on_panic && may_set_panic_hooks() {
                crate::desktop::logging::set_up_panic_hooks(settings.shell.unattended());
            }

            if app_config.enable_visual_panic_hook {
                use std::sync::atomic::Ordering;
                crate::desktop::logging::SHOULD_ENABLE_PANIC_HOOK.store(true, Ordering::SeqCst);
            }
        }

        debug_server::log(
            debug_server::LogLevel::Info,
            debug_server::LogCategory::General,
            "App created successfully",
            None,
        );

        // Propagate env text settings to the app font manager; remaining layout settings apply per window (`AppShared::seed_window`).
        let text_settings = settings.layout.text;

        // The App's undo history and services come as one handle (see `SharedUndoManager`); the
        // hotkey manager the App exposes is the one its windows join.
        let undo_manager = crate::desktop::shell2::common::event::SharedUndoManager::new();
        let global_hotkeys = undo_manager.services().hotkeys.clone();
        // The app's mode, its language and the platform's natural-scrolling preference (read once
        // here, for `NaturalScroll::System`), from the config before it moves into the app.
        let app_shared = Arc::new(
            crate::desktop::shell2::common::app_shared::AppShared::for_app_with_startup(
                &app_config,
                settings,
                Arc::clone(&startup),
            ),
        );
        startup.mark("app_internal:app_shared");

        Self {
            windows: WindowCreateOptionsVec::from_const_slice(&[]),
            data: initial_data,
            config: app_config,
            tray: None,
            app_icon: None,
            // ONE manager, built here rather than per-window. `FcFontCache` is
            // internally Arc-shared, so the clone tracks whatever the scout
            // threads discover later.
            font_manager: azul_layout::font_traits::FontManager::with_registered_fonts(
                (*fc_cache).clone(),
                registered_fonts,
            )
            .ok()
            .map(|manager| Arc::new(manager.with_settings(text_settings))),
            fc_cache: Box::new(fc_cache),
            font_registry,
            undo_manager,
            app_shared,
            global_hotkeys,
        }
    }
}

#[cfg(all(feature = "fern_logger", not(feature = "pyo3_logger")))]
use azul_core::resources::AppLogLevel;

#[cfg(all(feature = "fern_logger", not(feature = "pyo3_logger")))]
const fn translate_log_level(log_level: AppLogLevel) -> log::LevelFilter {
    match log_level {
        AppLogLevel::Off => log::LevelFilter::Off,
        AppLogLevel::Error => log::LevelFilter::Error,
        AppLogLevel::Warn => log::LevelFilter::Warn,
        AppLogLevel::Info => log::LevelFilter::Info,
        AppLogLevel::Debug => log::LevelFilter::Debug,
        AppLogLevel::Trace => log::LevelFilter::Trace,
    }
}

/// Discover the system style using platform-specific native APIs.
///
/// Dispatches to the appropriate platform's discovery module:
/// - macOS: `shell2/macos/system_style.rs` (dlopen + AppKit)
/// - Windows: `shell2/windows/system_style.rs` (LoadLibrary + User32/Dwmapi)
/// - Linux: `shell2/linux/system_style.rs` (D-Bus + gsettings)
pub(crate) fn discover_system_style(
    known_languages: &[azul_css::system::SystemLanguage],
    env: &crate::desktop::platform_settings::PlatformEnv,
) -> azul_css::system::SystemStyle {
    discover_system_style_timed(known_languages, env, &StartupTimeline::disabled())
}

/// The language the platform reports now, before an app exists, with no known languages to
/// resolve it against: what `AppConfig::create` puts in `system_style.language`, so the words an
/// app says in `start()` (the title of a blank document) are in the language of the system.
/// `App::create` discovers the whole style later, from the same source, and replaces it.
///
/// Android has no window or activity to ask here: its Java shell puts the phone's first language in
/// the environment before the library loads (`AZ_SYSTEM_LANGUAGE`). iOS reads
/// `NSLocale.preferredLanguages`, which needs no window. `None` where the platform tells nothing
/// (a Java-less Android app, a phone that lists no language): the first window tells it then.
pub(crate) fn system_language_at_start(
    env: &dyn azul_css::env::EnvSource,
) -> Option<azul_css::system::SystemLanguage> {
    #[cfg(miri)]
    {
        let _ = env;
        None
    }
    #[cfg(all(not(miri), target_os = "macos"))]
    {
        let _ = env;
        crate::desktop::shell2::macos::system_style::probe_language(&[])
    }
    #[cfg(all(not(miri), target_os = "windows"))]
    {
        let _ = env;
        crate::desktop::shell2::windows::system_style::reported_language(&[])
    }
    #[cfg(all(not(miri), target_os = "linux"))]
    {
        Some(crate::desktop::shell2::linux::system_style::language_at_start(
            &crate::desktop::platform_settings::PlatformEnv::from_lookup(env),
        ))
    }
    #[cfg(all(not(miri), target_os = "android"))]
    {
        crate::env::language_from_shell(env)
    }
    #[cfg(all(not(miri), target_os = "ios"))]
    {
        let _ = env;
        crate::desktop::shell2::ios::locale::language_at_start()
    }
    #[cfg(all(
        not(miri),
        not(any(
            target_os = "macos",
            target_os = "windows",
            target_os = "linux",
            target_os = "android",
            target_os = "ios"
        ))
    ))]
    {
        let _ = env;
        None
    }
}

/// [`discover_system_style`] for the discovery of the app's start, which marks its steps on the
/// app's startup timeline (`AZ_STARTUP=1`).
pub(crate) fn discover_system_style_timed(
    known_languages: &[azul_css::system::SystemLanguage],
    env: &crate::desktop::platform_settings::PlatformEnv,
    startup: &StartupTimeline,
) -> azul_css::system::SystemStyle {
    // `known_languages`, `env`, and `startup` are only consumed by specific desktop platform branches.
    let _ = (known_languages, env, startup);
    // Under Miri, platform discovery spawns tools or FFI calls that Miri cannot emulate; use pure-Rust defaults.
    #[cfg(miri)]
    {
        azul_css::system::SystemStyle::detect()
    }
    #[cfg(all(not(miri), target_os = "macos"))]
    {
        crate::desktop::shell2::macos::system_style::discover_timed(known_languages, startup)
    }
    #[cfg(all(not(miri), target_os = "windows"))]
    {
        crate::desktop::shell2::windows::system_style::discover_timed(known_languages, startup)
    }
    #[cfg(all(not(miri), target_os = "linux"))]
    {
        crate::desktop::shell2::linux::system_style::discover(known_languages, env)
    }
    #[cfg(all(
        not(miri),
        not(any(target_os = "macos", target_os = "windows", target_os = "linux"))
    ))]
    {
        azul_css::system::SystemStyle::detect()
    }
}

#[cfg(test)]
#[path = "app_font_cache_test.rs"]
mod app_font_cache_test;
