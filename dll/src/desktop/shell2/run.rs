//! Cross-platform `run()` entry points and native event loops for `shell2`.
//!
//! Desktop shells default to CPU rendering (`AZ_BACKEND=cpu`, matching headless e2e output),
//! blitting to native surfaces (`CPUView`, `StretchDIBits`, `XPutImage`, `wl_shm`).
//!
//! - `AZ_BACKEND=gpu|auto|cpu|headless|web://...`: select rendering/execution mode (or
//!   programmatically via `HwAcceleration`).
//! - `AZ_E2E=<file|dir>`: run E2E JSON test(s) headlessly (or directory in sorted batch order),
//!   supporting `"expect": "fail"` for xfail/xpass reporting.
//! - `AZ_DEBUG=<port>`: start HTTP debug inspection server.

use std::{
    ffi::c_void,
    sync::{Arc, Mutex},
};

use azul_core::{refany::RefAny, resources::AppConfig};
use azul_layout::window_state::WindowCreateOptions;
use rust_fontconfig::{registry::FcFontRegistry, FcFontCache};

use super::common::{
    app_shared::AppShared,
    debug_server,
    debug_server::LogCategory,
    event::{PlatformWindow, SharedUndoManager},
    WindowError,
};
#[cfg(target_os = "macos")]
use super::macos::MacOSWindow;
use crate::{log_debug, log_error, log_info, log_trace};

/// Resolve the rendering backend from `AZ_BACKEND` (as the app's environment asked, read once at
/// its start) and the window's config.
fn resolve_backend(
    options: &WindowCreateOptions,
    shell: &crate::desktop::shell_settings::ShellSettings,
) -> super::AzBackend {
    let hw_accel = options.renderer.as_option().map(|r| r.hw_accel);
    super::AzBackend::resolve(shell.backend.as_deref(), hw_accel)
}

/// Logs `AZ_*` environment variables set by the user whose features are compiled out of this binary,
/// using [`crate::desktop::shell_settings::ShellSettings::inert_knobs`].
pub(crate) fn warn_about_inert_env_knobs(shell: &crate::desktop::shell_settings::ShellSettings) {
    for knob in shell.inert_knobs() {
        eprintln!(
            "[azul] {} is set but this build has no `{}` feature, so it does NOTHING. Rebuild \
             with: {}",
            knob.name, knob.feature, knob.how
        );
    }
}

#[cfg(any(feature = "debug-server", feature = "e2e-scripting"))]
fn run_e2e_dispatcher(dir: &str) {
    // The folder's scenarios and its subfolders' (a catalogue kept beside them).
    let files: Vec<std::path::PathBuf> = match debug_server::e2e_files(std::path::Path::new(dir)) {
        Ok(files) => files,
        Err(e) => {
            eprintln!("error: {e}");
            exit_dumping_profile(1);
        }
    };
    if files.is_empty() {
        eprintln!("error: no *.json E2E files found in directory '{}'", dir);
        exit_dumping_profile(1);
    }

    let total = files.len();
    eprintln!("\n[E2E] Dispatching {} test{} in parallel processes...", total, if total == 1 { "" } else { "s" });

    // Number of concurrent jobs: max(1, CPU cores - 1)
    let max_jobs = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(2).saturating_sub(1).max(1);
    
    let files = std::sync::Arc::new(std::sync::Mutex::new(files.into_iter()));
    let (tx, rx) = std::sync::mpsc::channel();
    
    let current_exe = match std::env::current_exe() {
        Ok(exe) => exe,
        Err(e) => {
            eprintln!("error: cannot get current executable path for dispatcher: {}", e);
            exit_dumping_profile(1);
        }
    };

    use azlin_run_program::{Cap, End, Env, Output, Program, Run, Time};
    /// How long the tests of one file may take.
    const ONE_FILE: std::time::Duration = std::time::Duration::from_secs(30 * 60);
    /// The end of each log is kept: the summary is there.
    const MOST_LOG: usize = 64 << 20;

    for _ in 0..max_jobs {
        let files = files.clone();
        let tx = tx.clone();
        let current_exe = current_exe.clone();
        
        std::thread::spawn(move || {
            loop {
                let file = {
                    let mut lock = files.lock().unwrap();
                    match lock.next() {
                        Some(f) => f,
                        None => break,
                    }
                };
                
                let log = || Output::Kept(Cap::last(MOST_LOG));
                let env = Env::WholeOfThePerson { because: "it is this program again, with one test file" };
                let run = Run::new(Program::file(current_exe.clone()), [""; 0], env, Time::AtMost(ONE_FILE)).variable("AZ_E2E", &file).out(log()).err(log());
                let res = match run.run() {
                    Ok(mut ran) => {
                        if !matches!(ran.end, End::Code(_)) {
                            ran.err.bytes.extend_from_slice(format!("\nthe test program {}\n", ran.end).as_bytes());
                        }
                        (file, ran.went_well(), ran.out.bytes, ran.err.bytes)
                    },
                    Err(e) => {
                        (file, false, Vec::new(), e.to_string().into_bytes())
                    }
                };
                let _ = tx.send(res);
            }
        });
    }
    
    drop(tx); // Close the master sender so the receiver terminates when all workers finish
    
    // Sum child pass/fail/skip tallies from `render_report` per test (exit code alone misses all-skipped files).
    let mut tally = debug_server::E2eVerdict::default();
    let mut failures = Vec::new();

    let target_dir = std::path::Path::new("target/e2e/logs");
    let _ = std::fs::create_dir_all(target_dir);

    for (file, success, stdout, stderr) in rx {
        // Named by its path under the folder, so two subfolders' files of one name stay apart.
        let name = file
            .strip_prefix(dir)
            .unwrap_or(&file)
            .with_extension("")
            .to_string_lossy()
            .into_owned();
        let child_log = String::from_utf8_lossy(&stderr);
        let verdict = child_log
            .lines()
            .rev()
            .find_map(debug_server::E2eVerdict::parse_summary);
        match verdict {
            Some(v) => {
                tally.passed += v.passed;
                tally.failed += v.failed;
                tally.xfail += v.xfail;
                tally.xpass += v.xpass;
                tally.skipped += v.skipped;
                tally.pending += v.pending;
            }
            // A child that died before its report is one failure at least.
            None if !success => tally.failed += 1,
            None => {}
        }
        let ran_any = verdict.map_or(true, |v| v.passed + v.failed + v.xfail + v.xpass > 0);
        if success && !ran_any {
            // If no test executed, mark the file pending (waiting on a missing part) or skipped.
            let waits = verdict.map_or(0, |v| v.pending) > 0;
            eprintln!("test {} ... {}", name, if waits { "PENDING" } else { "SKIP" });
            for line in child_log
                .lines()
                .filter(|l| l.starts_with("test ") && (l.contains("SKIP") || l.contains("PENDING")))
            {
                eprintln!("    {line}");
            }
        } else if success {
            let (skipped, pending) = verdict.map_or((0, 0), |v| (v.skipped, v.pending));
            match (skipped, pending) {
                (0, 0) => eprintln!("test {} ... ok", name),
                (skipped, 0) => eprintln!("test {} ... ok ({} skipped)", name, skipped),
                (skipped, pending) => eprintln!(
                    "test {} ... ok ({} skipped, {} pending)",
                    name, skipped, pending
                ),
            }
        } else {
            eprintln!("test {} ... FAILED", name);

            let log_path = target_dir.join(format!("{}.log", name.replace(['/', '\\'], "-")));
            let mut log_content = String::new();
            log_content.push_str("--- STDOUT ---\n");
            log_content.push_str(&String::from_utf8_lossy(&stdout));
            log_content.push_str("\n--- STDERR ---\n");
            log_content.push_str(&child_log);
            let _ = std::fs::write(&log_path, log_content);

            failures.push((name, log_path));
        }
    }

    eprintln!(
        "\ntest result: {}. {} passed; {} failed; {} xfailed; {} xpassed; {} skipped; {} pending",
        if failures.is_empty() { "ok" } else { "FAILED" },
        tally.passed,
        tally.failed,
        tally.xfail,
        tally.xpass,
        tally.skipped,
        tally.pending
    );
    
    if !failures.is_empty() {
        eprintln!("\nfailures:");
        for (name, log_path) in failures {
            eprintln!("    {} (logs saved to {})", name, log_path.display());
        }
        exit_dumping_profile(1);
    }
    exit_dumping_profile(0);
}

/// Loads E2E test(s), queues `RunE2eTests`, and spawns a background thread to print `render_report`
/// and exit with its verdict code. Runs alongside the normal window/debug loop (`AZ_BACKEND=headless`,
/// `AZ_DEBUG`, `AZ_E2E` compose independently).
#[cfg(any(feature = "debug-server", feature = "e2e-scripting"))]
fn setup_e2e_runner(test_file: &str, headless: bool) {
    // A broken test file must be loud, never silently skipped.
    let tests = match debug_server::load_e2e_tests(std::path::Path::new(test_file)) {
        Ok(tests) => tests,
        Err(e) => {
            eprintln!("error: {e}");
            exit_dumping_profile(1);
        }
    };
    if tests.is_empty() {
        eprintln!("error: no E2E tests to run from '{}'", test_file);
        exit_dumping_profile(1);
    }

    // Clone before moving into the queue so the reporter can pair results with `expect` markers.
    let report_tests = tests.clone();
    let budget = debug_server::e2e_run_budget(&tests);

    let total = tests.len();
    eprintln!(
        "\nrunning {} test{}",
        total,
        if total == 1 { "" } else { "s" }
    );

    // Push the event onto the queue (this also sets E2E_ACTIVE so
    // is_debug_enabled() returns true and the timer gets registered).
    //
    // The headless shell runs the scenarios on the engine's frozen clock: no screen waits for
    // real time, and the same scenario then paints the same pictures on every run.
    let rx = debug_server::queue_e2e_tests(tests, headless);

    // Spawn a thread that blocks on the response, prints results, exits.
    std::thread::Builder::new()
        .name("e2e-result-printer".into())
        .spawn(move || {
            use debug_server::{DebugResponseData, ResponseData};

            // Distinguish `Timeout` from `Disconnected` (window closed/panicked and dropped the sender immediately).
            let response = match rx.recv_timeout(budget) {
                Ok(r) => r,
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                    eprintln!("\nerror: E2E test timeout ({} s)", budget.as_secs());
                    end_process_from_worker(1);
                }
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                    eprintln!(
                        "\nerror: E2E run ended before the tests reported — the window closed \
                         (lost display connection, protocol error, or a panic in the event loop). \
                         This is NOT a timeout; nothing waited."
                    );
                    end_process_from_worker(1);
                }
            };

            let results = match response {
                DebugResponseData::Ok {
                    data: Some(ResponseData::E2eResults(r)),
                    ..
                } => r.results,
                DebugResponseData::Ok { .. } => {
                    eprintln!("\nerror: unexpected response (no E2eResults)");
                    end_process_from_worker(1);
                }
                DebugResponseData::Err(msg) => {
                    eprintln!("\nerror: {}", msg);
                    end_process_from_worker(1);
                }
                DebugResponseData::PendingScreenshot(_) => {
                    eprintln!("\nerror: unexpected response (a screenshot, no E2eResults)");
                    end_process_from_worker(1);
                }
            };

            // Use shared `render_report` so pass/fail/xfail/xpass/skip tallies match `azul-doc e2e` and fixture tests.
            let (report, verdict) = debug_server::render_report(&report_tests, &results);
            eprintln!("{report}");
            end_process_from_worker(verdict.exit_code());
        })
        .expect("failed to spawn e2e-result-printer thread");
}

/// Creates a `HeadlessWindow` and runs its condvar-backed event loop without a GPU context
/// or native window, queuing any extra windows from `App::add_window`.
#[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
fn queue_extra_windows(window: &mut impl PlatformWindow, extra_windows: Vec<WindowCreateOptions>) {
    for options in extra_windows.into_iter().rev() {
        window.queue_window_create(options);
    }
}

fn run_headless(
    app_data: RefAny,
    undo_manager: SharedUndoManager,
    app_shared: Arc<AppShared>,
    mut config: AppConfig,
    fc_cache: Arc<FcFontCache>,
    font_registry: Option<Arc<FcFontRegistry>>,
    root_window: WindowCreateOptions,
    extra_windows: Vec<WindowCreateOptions>,
    // Tray requested via `App::set_tray()`, threaded rather than stashed in a
    // global: it is per-App state, and a global would silently pick the wrong
    // one if a process ever ran two Apps.
    tray: Option<azul_core::tray::TrayIconData>,
    // THE app-level font manager, so windows and the tray share one set of font
    // pools instead of each building a private universe. See `AppInternal`.
    font_manager: Option<
        Arc<azul_layout::font_traits::FontManager<azul_css::props::basic::FontRef>>,
    >,
    // App / Dock icon spec requested via `App::set_app_icon`.
    app_icon: Option<azul_css::AzString>,
    debug_request_rx: Option<spmc::Receiver<debug_server::DebugRequest>>,
    component_map: Option<Arc<Mutex<azul_core::xml::ComponentMap>>>,
) -> Result<(), WindowError> {
    use std::cell::RefCell;

    use azul_core::icon::SharedIconProvider;

    use super::headless::HeadlessWindow;

    log_info!(
        LogCategory::EventLoop,
        "[Headless] Creating StubWindow + entering blocking event loop"
    );

    // Record notifications instead of displaying them; install before creating any window.
    crate::desktop::notifications::use_headless_backend();

    // Install headless hotkey simulator before first layout so no OS grab or portal handshake occurs.
    crate::desktop::global_hotkey::install_simulated_backend();

    // Extract icon_provider from config (same as real platforms do)
    let icon_provider_handle = core::mem::take(&mut config.icon_provider);
    let shared_icon_provider = SharedIconProvider::from_handle(icon_provider_handle);

    let app_data_arc = Arc::new(RefCell::new(app_data));
    let mut window = HeadlessWindow::with_app_shared(
        root_window,
        app_data_arc,
        undo_manager,
        app_shared,
        config,
        shared_icon_provider,
        fc_cache,
        font_registry,
    )?;
    // The app's fonts, as every window of the other shells has them through the app's font
    // manager.
    if let Some(font_manager) = font_manager.as_ref() {
        window.share_registered_fonts(&font_manager.registered_fonts);
    }
    for options in extra_windows.into_iter().rev() {
        window.queue_window_create(options);
    }

    // Register debug timer if debug/E2E is active
    if let (Some(rx), Some(cm)) = (debug_request_rx, component_map) {
        debug_server::register_debug_timer(&mut window, rx, cm);
    }

    window.run()
}

/// Set up debug server and E2E test runner infrastructure.
///
/// Returns the debug request receiver and component map needed by the
/// debug timer, or `(None, None)` when neither debug nor E2E is active.
fn setup_debug_and_e2e(
    config: &AppConfig,
    settings: &crate::desktop::app_settings::AppSettings,
    startup: Arc<crate::desktop::startup_timeline::StartupTimeline>,
) -> (
    Option<spmc::Receiver<debug_server::DebugRequest>>,
    Option<Arc<Mutex<azul_core::xml::ComponentMap>>>,
) {
    // Lean build: no debug server, no E2E runner — AZ_DEBUG/AZ_E2E are no-ops.
    #[cfg(not(any(feature = "debug-server", feature = "e2e-scripting")))]
    {
        let _ = (config, settings, startup);
        (None, None)
    }

    #[cfg(any(feature = "debug-server", feature = "e2e-scripting"))]
    {
        // The op dispatcher lives in `azul_layout::e2e` and reaches back into
        // this crate for the native screenshot + the DOM mount override. Install
        // those before the first request can be dispatched.
        debug_server::install_e2e_host_hooks();

        // `AZ_DEBUG=<port>` was folded into the config's port at `App::create`.
        let mut debug_port = config.remote_control.debug_port.into_option();
        // `AZ_E2E` (on Android also the `debug.az.e2e` property, which the process reader
        // answers for it), as the app's environment asked at its start.
        let e2e_file = settings.shell.e2e_script.clone();

        let mut needs_debug = false;
        if debug_port.is_some() && config.remote_control.allow_remote_control {
            needs_debug = true;
        }
        if e2e_file.is_some() {
            if !config.remote_control.allow_e2e_tests {
                eprintln!("error: AZ_E2E is disabled in AppConfig::remote_control.allow_e2e_tests");
                exit_dumping_profile(1);
            }
            needs_debug = true;
            debug_port = None; // AZ_E2E overrides starting a localhost server
        }

        let (debug_request_rx, component_map) = if needs_debug {
            let cm = Arc::new(Mutex::new(azul_core::xml::ComponentMap::from_libraries(
                &config.component_libraries,
            )));
            // The HTTP transport only exists in a `debug-server` build. A
            // scripting build (`AZ_E2E=...`, no port) uses the same in-process
            // channel the server would have fed, so the op pipeline below is
            // identical either way.
            #[cfg(feature = "debug-server")]
            let rx = if let Some(port) = debug_port {
                let require_key = config.remote_control.require_key;
                let opener = if require_key { debug_server::guard::Opener::App } else { debug_server::guard::Opener::Terminal };
                match debug_server::start_debug_server_checked(port, &settings.layout.e2e.debug_key, opener, startup) {
                    Ok((_handle, rx)) => rx,
                    // `AZ_DEBUG` on a port that is taken ends the process, as it always did. An app
                    // that asked for a free port or a key reads the missing address
                    // (`RemoteControlConfig::running_address`) and says so itself.
                    Err(why) if require_key || port == 0 => {
                        eprintln!("{why}");
                        let (_handle, rx) = debug_server::create_debug_channel();
                        rx
                    }
                    Err(why) => {
                        eprintln!("{why}");
                        exit_dumping_profile(1);
                    }
                }
            } else {
                let (_handle, rx) = debug_server::create_debug_channel();
                rx
            };
            #[cfg(not(feature = "debug-server"))]
            let rx = {
                let _ = (debug_port, &startup);
                let (_handle, rx) = debug_server::create_debug_channel();
                rx
            };
            (Some(rx), Some(cm))
        } else {
            (None, None)
        };

        if let Some(ref test_file) = e2e_file {
            let meta = std::fs::metadata(test_file).unwrap_or_else(|e| {
                eprintln!("error: cannot stat E2E path '{}': {}", test_file, e);
                exit_dumping_profile(1);
            });
            if meta.is_dir() {
                run_e2e_dispatcher(test_file);
            } else {
                let headless = super::AzBackend::headless_selected_by(
                    settings.shell.backend.as_deref(),
                );
                setup_e2e_runner(test_file, headless);
            }
        }

        (debug_request_rx, component_map)
    }
}

/// How many of the first passes of the macOS event loop say (at debug level) that they park and wake.
#[cfg(target_os = "macos")]
const FIRST_PASSES_TOLD: u32 = 6;

/// Run the application with the given root window configuration
///
/// This function:
/// 1. Creates the root window using the platform-specific implementation
/// 2. Shows the window
/// 3. Enters the main event loop
/// 4. Processes events until the window is closed
///
/// # Platform-specific behavior
///
/// - **macOS**: Uses NSApplication.run() which blocks until app terminates, OR uses a manual event
///   loop if config.termination_behavior == ReturnToMain
/// - **Windows**: Manual event loop with GetMessage/TranslateMessage/DispatchMessage
/// - **Linux**: X11/Wayland event loop with appropriate polling
///
/// # Termination behavior
///
/// The behavior when all windows are closed is controlled by `config.termination_behavior`:
/// - `ReturnToMain`: Returns control to main() (if platform supports it)
/// - `RunForever`: Keeps app running until explicitly quit (macOS standard behavior)
/// - `EndProcess`: Calls exit_dumping_profile(0) when last window closes (default)
#[cfg(target_os = "macos")]
pub fn run(
    app_data: RefAny,
    undo_manager: SharedUndoManager,
    app_shared: Arc<AppShared>,
    config: AppConfig,
    fc_cache: Arc<FcFontCache>,
    font_registry: Option<Arc<FcFontRegistry>>,
    root_window: WindowCreateOptions,
    extra_windows: Vec<WindowCreateOptions>,
    // Tray requested via `App::set_tray()`, threaded rather than stashed in a
    // global: it is per-App state, and a global would silently pick the wrong
    // one if a process ever ran two Apps.
    tray: Option<azul_core::tray::TrayIconData>,
    // THE app-level font manager, so windows and the tray share one set of font
    // pools instead of each building a private universe. See `AppInternal`.
    font_manager: Option<
        Arc<azul_layout::font_traits::FontManager<azul_css::props::basic::FontRef>>,
    >,
    // App / Dock icon spec requested via `App::set_app_icon`.
    app_icon: Option<azul_css::AzString>,
) -> Result<(), WindowError> {
    app_shared.startup().mark("run:entered");
    crate::plog_info!(
        "[macOS] run() entry — AZ_BACKEND={:?} (errors only unless AZ_LOG says more: AZ_LOG=debug, \
         AZ_LOG=trace for everything, AZ_LOG=off to silence)",
        super::common::compositor::shown_backend(&app_shared.settings().shell)
    );

    let (debug_request_rx, component_map) =
        setup_debug_and_e2e(&config, app_shared.settings(), app_shared.startup_handle());
    app_shared.startup().mark("run:debug_and_e2e_ready");

    // AZ_E2E_TEST: deterministic resize/tick scenario runner. Takes over the
    // main loop entirely (bypasses NSApplication) and exits the process after
    // the scenario completes.
    #[cfg(feature = "e2e-test")]
    if let Some(path) = app_shared.settings().shell.e2e_scenario.clone() {
        return super::common::e2e_test::run_e2e_scenario(
            &path,
            app_data,
            app_shared,
            config,
            fc_cache,
            font_registry,
            root_window,
        );
    }

    // Resolve rendering backend from AZ_BACKEND env / config
    let backend = resolve_backend(&root_window, &app_shared.settings().shell);

    // Web mode — serve as HTTP server, no native window. Match by
    // reference so `backend` survives for the Headless check below;
    // `WebConfig` isn't `Copy`.
    #[cfg(feature = "web")]
    if let super::AzBackend::Web(web_cfg) = &backend {
        let web_cfg = web_cfg.clone();
        return crate::web::run_web(
            app_data,
            config,
            fc_cache,
            font_registry,
            root_window,
            web_cfg,
        );
    }

    // Warn early about compiled-out `AZ_*` environment variables before platform setup.
    warn_about_inert_env_knobs(&app_shared.settings().shell);

    // Headless mode — no native window, CPU rendering only
    if backend == super::AzBackend::Headless {
        return run_headless(
            app_data,
            undo_manager,
            app_shared,
            config,
            fc_cache,
            font_registry,
            root_window,
            extra_windows,
            tray,
            font_manager,
            app_icon,
            debug_request_rx,
            component_map,
        );
    }

    // Under `x11-macos`, `AZ_BACKEND=x11` / `AZ_WINDOW=x11` runs the Linux X11 loop without touching AppKit.
    match super::common::x11_host::host_windowing(
        app_shared.settings().shell.window.as_deref(),
        app_shared.settings().shell.backend.as_deref(),
    ) {
        super::common::x11_host::HostWindowing::Native => {}
        super::common::x11_host::HostWindowing::X11 => {
            #[cfg(az_x11)]
            {
                crate::plog_info!(
                    "[macOS] X11 requested - running the X11 backend against DISPLAY={:?}",
                    app_shared.settings().platform.display
                );
                super::common::x11_host::activate();
                // Must run before any AppKit screen query so X11 windows read the X server's monitor list.
                crate::desktop::display::invalidate_display_cache();
                return run_linux_windows(
                    app_data,
                    undo_manager,
                    app_shared,
                    config,
                    fc_cache,
                    font_registry,
                    root_window,
                    extra_windows,
                    tray,
                    font_manager,
                    app_icon,
                    debug_request_rx,
                    component_map,
                );
            }
            #[cfg(not(az_x11))]
            eprintln!(
                "[azul] AZ_BACKEND=x11 / AZ_WINDOW=x11 asks for the X11 backend, but this build \
                 has no `x11-macos` feature, so it does NOTHING (opening an AppKit window). \
                 build-dll includes it; a link-static app adds `--features x11-macos`."
            );
        }
        super::common::x11_host::HostWindowing::Unsupported(value) => {
            eprintln!(
                "[azul] AZ_WINDOW / AZ_BACKEND asks for the {value:?} windowing backend, which \
                 macOS does not have - opening an AppKit window"
            );
        }
    }

    use azul_core::{icon::SharedIconProvider, resources::AppTerminationBehavior};
    use objc2::{rc::autoreleasepool, MainThreadMarker};
    use objc2_app_kit::{NSApplication, NSApplicationActivationPolicy, NSEvent, NSEventMask};

    debug_server::log(
        debug_server::LogLevel::Info,
        LogCategory::EventLoop,
        "Starting macOS event loop setup",
        None,
    );

    // Extract the icon_provider from config, replacing it with an empty one.
    // This allows us to move icon_provider into SharedIconProvider while still
    // being able to use the rest of config.
    let mut config = config;
    let icon_provider_handle = core::mem::take(&mut config.icon_provider);

    // Convert IconProviderHandle to SharedIconProvider once - this will be cloned to all windows
    let shared_icon_provider = SharedIconProvider::from_handle(icon_provider_handle);

    autoreleasepool(|_| {
        let mtm = MainThreadMarker::new()
            .ok_or_else(|| WindowError::PlatformError("Not on main thread".into()))?;

        debug_server::log(
            debug_server::LogLevel::Debug,
            LogCategory::EventLoop,
            "Got MainThreadMarker",
            None,
        );

        // Configure `NSApplication` and install the launch-time fallback menu bar before creating the
        // root window so the DOM's `apply_menu_bar_from_dom` overrides it rather than vice versa.
        let app = NSApplication::sharedApplication(mtm);
        unsafe {
            app.setActivationPolicy(NSApplicationActivationPolicy::Regular);
            crate::desktop::shell2::macos::setup_main_menu(&app, mtm);
        }
        app_shared.startup().mark("run:nsapp_and_menu");
        // Application delegate: activation + dock-reopen bring the registered
        // windows to the front. Leaked on purpose - one per process, lives as
        // long as NSApp itself (releasing it would leave NSApp with a dangling
        // delegate).
        {
            let delegate = crate::desktop::shell2::macos::AppDelegate::new(mtm);
            app.setDelegate(Some(objc2::runtime::ProtocolObject::from_ref(&*delegate)));
            core::mem::forget(delegate);
        }
        // Install the `UNUserNotificationCenter` delegate before `finishLaunching` so launch-from-notification
        // responses are delivered (no-op for unbundled binaries).
        crate::desktop::notifications::install_launch_hooks();
        app_shared.startup().mark("run:launch_hooks");

        // Create the root window with fc_cache and app_data
        // The window is automatically made visible after the first frame is ready
        debug_server::log(
            debug_server::LogLevel::Info,
            LogCategory::Window,
            "Creating MacOSWindow...",
            None,
        );
        let mut window = MacOSWindow::new_with_fc_cache(
            root_window,
            app_data.clone(),
            undo_manager.clone(),
            app_shared.clone(),
            config.clone(),
            shared_icon_provider.clone(),
            fc_cache.clone(),
            font_registry.clone(),
            font_manager.clone(),
            None,
            mtm,
        )?;
        queue_extra_windows(&mut window, extra_windows);
        app_shared.startup().mark("run:window_created");
        debug_server::log(
            debug_server::LogLevel::Info,
            LogCategory::Window,
            "MacOSWindow created successfully",
            None,
        );

        // Install tray and app/Dock icon after the first window layout so `FontManager` and its
        // background-scanned `fc_cache` / `embedded_fonts` pool are warm (avoiding `.notdef` tofu boxes).
        if let Some(spec) = app_icon.as_ref() {
            let fm_for_icon = font_manager.as_ref().map(|fm| fm.clone_shared());
            if let Some(fm) = fm_for_icon.as_ref().or_else(|| {
                window
                    .common
                    .layout_window
                    .as_ref()
                    .map(|lw| &lw.font_manager)
            }) {
                let outcome = crate::desktop::app_icon::set_app_icon(
                    spec.as_str(),
                    &shared_icon_provider,
                    fm,
                );
                log_debug!(
                    LogCategory::Resources,
                    "[app-icon] {:?} -> {:?}",
                    spec.as_str(),
                    outcome
                );
            }
        }

        if let Some(tray) = tray {
            // Share the app-level `font_manager` pools via `clone_shared()`. The tray's picture waits for
            // the scan only where it needs a face from the system (its manager's gate), not before the
            // event loop.
            let own = font_manager.as_ref().map(|fm| {
                let mut fm = fm.clone_shared();
                if let Some(reg) = font_registry.as_ref() {
                    fm.replace_fc_cache(reg.shared_cache());
                    fm.system_fonts_gate = Some(crate::desktop::shell2::common::layout::registry_gate(reg));
                }
                fm
            });

            match own.as_ref().or_else(|| {
                window
                    .common
                    .layout_window
                    .as_ref()
                    .map(|lw| &lw.font_manager)
            }) {
                Some(fm) => {
                    crate::desktop::tray::install_tray(tray, &shared_icon_provider, fm);
                }
                None => {
                    log_debug!(
                        LogCategory::Resources,
                        "[tray] no font manager available; tray not installed"
                    );
                }
            }
        }

        // Register debug timer with explicit channel + component map (no globals)
        if let (Some(rx), Some(cm)) = (debug_request_rx, component_map) {
            debug_server::register_debug_timer(&mut window, rx, cm);
        }

        // Box and leak the window to get a stable pointer for the registry
        // SAFETY: We manage the lifetime through the registry
        let window_ptr = Box::into_raw(Box::new(window));
        let ns_window = unsafe { (*window_ptr).get_ns_window_ptr() };

        // Set up back-pointers so the view and delegate can call into `MacOSWindow`.
        // SAFETY: window lives in the registry for the entire duration
        unsafe {
            (*window_ptr).setup_gl_view_back_pointer();
            (*window_ptr).finalize_delegate_pointer();
        }

        // Register window in global registry for multi-window support
        unsafe {
            super::macos::registry::register_window(ns_window, window_ptr);
        }

        // Request the first drawRect: call to display the pre-rendered frame
        unsafe {
            (*window_ptr).request_redraw();
        }
        app_shared.startup().mark("run:window_registered");

        unsafe {
            // finishLaunching posts NSApplicationDidFinishLaunchingNotification,
            // which is required for the Window Server to fully register the app.
            // Without this, accessibility queries return kAXErrorCannotComplete
            // because macOS considers the app "not yet launched".
            let launching = std::time::Instant::now();
            app.finishLaunching();
            log_debug!(
                LogCategory::EventLoop,
                "[macOS] finishLaunching took {} us",
                launching.elapsed().as_micros()
            );
            app_shared.startup().mark("run:finish_launching");
            let activating = std::time::Instant::now();
            #[allow(deprecated)]
            app.activateIgnoringOtherApps(true);
            log_debug!(
                LogCategory::EventLoop,
                "[macOS] activateIgnoringOtherApps took {} us",
                activating.elapsed().as_micros()
            );
            app_shared.startup().mark("run:activated");
        }

        // Choose event loop based on termination behavior
        app_shared.startup().mark("run:event_loop_entered");
        match config.termination_behavior {
            AppTerminationBehavior::RunForever => {
                // Standard macOS behavior: Use NSApplication.run()
                // This blocks until the app is explicitly terminated (Cmd+Q or quit menu)
                debug_server::log(
                    debug_server::LogLevel::Info,
                    LogCategory::EventLoop,
                    "Using NSApplication.run() - app will stay in dock when windows close",
                    None,
                );

                // `NSApplication.run()` owns the loop, so register a `kCFRunLoopBeforeWaiting` observer
                // (common modes, covering menu tracking and live resize) to run per-turn work (menu actions,
                // closes, WebRender presents, queued window creates) when woken, without an idle polling timer.
                {
                    let app_data = app_data.clone();
                    let undo_manager = undo_manager.clone();
                    let config_c = config.clone();
                    let shared_icon_provider = shared_icon_provider.clone();
                    let fc_cache = fc_cache.clone();
                    let font_registry = font_registry.clone();
                    let font_manager_c = font_manager.clone();
                    let drain = move || {
                        // Drain tray and notification events against the focused (or oldest) window when queued.
                        crate::desktop::app_events::deliver_to_macos_windows();
                        // Global hotkeys the Carbon handler parked, run
                        // against the window that owns each (its declarer,
                        // or for an app-level one the last focused window).
                        crate::desktop::global_hotkey::pump_macos_windows();

                        let window_ptrs = super::macos::registry::get_all_window_ptrs();

                        for wptr in window_ptrs {
                            let window = unsafe { &mut *wptr };
                            window.drain_loop_work();
                            // Closed by its loop work (or earlier in this turn): parked for
                            // the free below, it opens no more windows.
                            if !window.is_open() {
                                continue;
                            }

                            #[cfg(feature = "a11y")]
                            window.process_accessibility_actions();

                            while let Some(pending_create) = window.pending_window_creates.pop() {
                                match MacOSWindow::new_with_fc_cache(
                                    pending_create,
                                    app_data.clone(),
                                    undo_manager.clone(),
                                    // The child shares its parent's app: a mode or a
                                    // language the app chose reaches it.
                                    window.common.app.clone(),
                                    config_c.clone(),
                                    shared_icon_provider.clone(),
                                    fc_cache.clone(),
                                    font_registry.clone(),
                                    font_manager_c.clone(),
                                    // Share the parent window's warmed font pool with child popups/panels.
                                    window.common.layout_window.as_ref(),
                                    mtm,
                                ) {
                                    Ok(new_window) => unsafe {
                                        let new_window_ptr = Box::into_raw(Box::new(new_window));
                                        let new_ns_window = (*new_window_ptr).get_ns_window_ptr();
                                        (*new_window_ptr).setup_gl_view_back_pointer();
                                        (*new_window_ptr).finalize_delegate_pointer();
                                        super::macos::registry::register_window(
                                            new_ns_window,
                                            new_window_ptr,
                                        );
                                        // The debug server reaches it like the first window.
                                        debug_server::register_debug_timer_on_new_window(
                                            &mut *new_window_ptr,
                                        );
                                        (*new_window_ptr).request_redraw();
                                    },
                                    Err(e) => {
                                        log_error!(
                                            LogCategory::Window,
                                            "[macOS] Failed to create window: {:?}",
                                            e
                                        );
                                    }
                                }
                            }
                        }
                        super::macos::drain_closed_windows();
                        // Frames owed and not asked for: the display link
                        // runs only while frames are wanted (`FramePacer`).
                        for wptr in super::macos::registry::get_all_window_ptrs() {
                            unsafe { (*wptr).request_frame_if_pending() };
                        }
                    };
                    run_before_main_loop_waits(Box::new(drain));
                }

                unsafe {
                    app.run();
                }
            }
            AppTerminationBehavior::ReturnToMain | AppTerminationBehavior::EndProcess => {
                // Manual event loop with multi-window support
                // Checks if all windows are closed and takes appropriate action
                let action = if config.termination_behavior == AppTerminationBehavior::ReturnToMain
                {
                    debug_server::log(
                        debug_server::LogLevel::Info,
                        LogCategory::EventLoop,
                        "Using manual event loop - will return to main() when all windows close",
                        None,
                    );
                    "return to main()"
                } else {
                    debug_server::log(
                        debug_server::LogLevel::Info,
                        LogCategory::EventLoop,
                        "Using manual event loop - will exit process when all windows close",
                        None,
                    );
                    "exit process"
                };

                // From here the loop runs and takes every wake on its next
                // turn: a wake posts its event only while the loop blocks.
                crate::desktop::loop_waker::loop_awake();
                // The first passes of the loop are told (AZ_LOG=debug): when it parks and when it wakes, so that a start
                // in which the window's first timer comes late shows where the time went.
                let mut passes: u32 = 0;
                loop {
                    autoreleasepool(|_| {
                        // Drain app-level events (tray, Carbon hotkeys, notifications) from the previous wake before
                        // native events in `EndProcess` (default) mode.
                        crate::desktop::app_events::deliver_to_macos_windows();

                        // --- Drain pending native events (non-blocking) ---
                        // We need to dispatch events BOTH to the system (sendEvent) and to our
                        // handlers
                        loop {
                            let event = unsafe {
                                app.nextEventMatchingMask_untilDate_inMode_dequeue(
                                    NSEventMask::Any,
                                    None, // Don't wait - process immediately
                                    objc2_foundation::ns_string!("kCFRunLoopDefaultMode"),
                                    true,
                                )
                            };

                            if let Some(event) = event {
                                // First, dispatch to our window handlers for scroll wheel,
                                // gestures, etc. Find the target
                                // window and dispatch the event
                                let window_ptrs = super::macos::registry::get_all_window_ptrs();
                                for wptr in &window_ptrs {
                                    unsafe {
                                        let window = &mut **wptr;
                                        // Create MacOSEvent and dispatch to our handler
                                        let macos_event =
                                            super::macos::MacOSEvent::from_nsevent(&event);
                                        window.process_event(&event, &macos_event);
                                    }
                                }

                                // Then forward to system for default handling
                                unsafe {
                                    app.sendEvent(&event);
                                }
                            } else {
                                // No more events to process
                                break;
                            }
                        }

                        // Free windows closed during dispatch (unregistered and parked to avoid dropping inside their own delegate).
                        super::macos::drain_closed_windows();

                        // --- Check if all windows are closed ---
                        if super::macos::registry::is_empty() {
                            match config.termination_behavior {
                                AppTerminationBehavior::ReturnToMain => {
                                    log_info!(
                                        LogCategory::EventLoop,
                                        "[macOS] All windows closed, returning to main()"
                                    );
                                    crate::desktop::loop_waker::loop_stopped();
                                    return;
                                }
                                AppTerminationBehavior::EndProcess => {
                                    log_info!(
                                        LogCategory::EventLoop,
                                        "[macOS] All windows closed, terminating process"
                                    );
                                    exit_after_workers(
                                        0,
                                        &undo_manager.services().stopping_workers,
                                    );
                                }
                                AppTerminationBehavior::RunForever => unreachable!(),
                            }
                        }

                        // --- Process state diffing and rendering for all windows ---
                        // (Optional - most V2 processing already happens in event handlers)
                        // This is where we process pending window creates for popup menus
                        let window_ptrs = super::macos::registry::get_all_window_ptrs();
                        for wptr in window_ptrs {
                            unsafe {
                                let window = &mut *wptr;

                                // Process events for this window using poll_event
                                // This handles scroll wheel, touch events, etc.
                                while window.poll_event().is_some() {
                                    // Event handling is done inside poll_event
                                }
                                // Closed by its loop work (or earlier in this turn):
                                // parked for the next turn's free, it opens no more
                                // windows.
                                if !window.is_open() {
                                    continue;
                                }

                                // Process accessibility actions from VoiceOver.
                                // These arrive asynchronously via accesskit's channel
                                // and must be polled outside of NSEvent processing.
                                #[cfg(feature = "a11y")]
                                window.process_accessibility_actions();

                                // Process pending window creates (for popup menus, dialogs, etc.)
                                while let Some(pending_create) = window.pending_window_creates.pop()
                                {
                                    log_debug!(
                                        LogCategory::Window,
                                        "[macOS] Creating new window from queue (type: {:?})",
                                        pending_create.window_state.flags.window_type
                                    );

                                    match MacOSWindow::new_with_fc_cache(
                                        pending_create,
                                        app_data.clone(),
                                        undo_manager.clone(),
                                        // The child shares its parent's app: a mode or a
                                        // language the app chose reaches it.
                                        window.common.app.clone(),
                                        config.clone(),
                                        shared_icon_provider.clone(),
                                        fc_cache.clone(),
                                        font_registry.clone(),
                                        font_manager.clone(),
                                        // Share the parent window's warmed font pool with child windows.
                                        window.common.layout_window.as_ref(),
                                        mtm,
                                    ) {
                                        Ok(new_window) => {
                                            // Box and leak for stable pointer
                                            let new_window_ptr =
                                                Box::into_raw(Box::new(new_window));
                                            let new_ns_window =
                                                (*new_window_ptr).get_ns_window_ptr();

                                            // Setup back-pointers for new window
                                            (*new_window_ptr).setup_gl_view_back_pointer();
                                            (*new_window_ptr).finalize_delegate_pointer();

                                            // Register in global registry
                                            super::macos::registry::register_window(
                                                new_ns_window,
                                                new_window_ptr,
                                            );
                                            // The debug server reaches it like the first window.
                                            debug_server::register_debug_timer_on_new_window(
                                                &mut *new_window_ptr,
                                            );

                                            // Request initial redraw
                                            (*new_window_ptr).request_redraw();

                                            log_debug!(
                                                LogCategory::Window,
                                                "[macOS] Successfully created and registered new \
                                                 window"
                                            );
                                        }
                                        Err(e) => {
                                            log_error!(
                                                LogCategory::Window,
                                                "[macOS] Failed to create window: {:?}",
                                                e
                                            );
                                        }
                                    }
                                }
                            }
                        }

                        // Drain app-level events (hotkeys, status-item/tray clicks, queued notifications) before parking.
                        crate::desktop::app_events::deliver_to_macos_windows();
                        crate::desktop::global_hotkey::pump_macos_windows();

                        // Request frames owed by the preceding pass before parking, since `FramePacer` only ticks when requested.
                        for wptr in super::macos::registry::get_all_window_ptrs() {
                            unsafe { (*wptr).request_frame_if_pending() };
                        }

                        // Block via `NSRunLoop.runMode:beforeDate:` rather than `nextEventMatchingMask` so Mach ports
                        // (VoiceOver / accessibility queries) are serviced; skip parking if `loop_may_park` reports owed wakes.
                        if crate::desktop::loop_waker::loop_may_park() {
                            if passes < FIRST_PASSES_TOLD {
                                log_debug!(LogCategory::EventLoop, "[macOS] loop pass {}: parks", passes);
                                app_shared.startup().mark_with("run:loop_parks", || format!("pass {passes}"));
                            }
                            let distant_future = objc2_foundation::NSDate::distantFuture();
                            let run_loop = objc2_foundation::NSRunLoop::currentRunLoop();
                            unsafe {
                                run_loop.runMode_beforeDate(
                                    objc2_foundation::NSDefaultRunLoopMode,
                                    &distant_future,
                                );
                            }
                            if passes < FIRST_PASSES_TOLD {
                                log_debug!(LogCategory::EventLoop, "[macOS] loop pass {}: woke", passes);
                                app_shared.startup().mark_with("run:loop_woke", || format!("pass {passes}"));
                            }
                        } else if passes < FIRST_PASSES_TOLD {
                            log_debug!(LogCategory::EventLoop, "[macOS] loop pass {}: owed a wake, does not park", passes);
                        }
                        passes = passes.saturating_add(1);
                        crate::desktop::loop_waker::loop_awake();

                        // Drain pending NSEvents after wakeup using the full handler + `process_event` tail
                        // (preserving pending relayout redraws and a11y action polls during event bursts).
                        loop {
                            let event = unsafe {
                                app.nextEventMatchingMask_untilDate_inMode_dequeue(
                                    NSEventMask::Any,
                                    None, // Non-blocking
                                    objc2_foundation::ns_string!("kCFRunLoopDefaultMode"),
                                    true,
                                )
                            };
                            if let Some(event) = event {
                                let window_ptrs = super::macos::registry::get_all_window_ptrs();
                                for wptr in &window_ptrs {
                                    unsafe {
                                        let window = &mut **wptr;
                                        let macos_event =
                                            super::macos::MacOSEvent::from_nsevent(&event);
                                        window.process_event(&event, &macos_event);
                                    }
                                }
                                unsafe {
                                    app.sendEvent(&event);
                                }
                            } else {
                                break;
                            }
                        }
                    });
                }
            }
        }

        // Event loop has exited (e.g. NSApplication.run() returned after the app
        // was terminated while windows were still open). Free every window still
        // registered, plus any parked for deferred drop, so MacOSWindow
        // destructors (CVDisplayLink stop, timer invalidation, GL/NSWindow
        // teardown) run before we hand control back to the caller. Mirrors the
        // Windows/Linux end-of-loop cleanup.
        for window_ptr in super::macos::registry::get_all_window_ptrs() {
            unsafe {
                let ns_window = (*window_ptr).get_ns_window_ptr();
                if let Some(freed) = super::macos::registry::unregister_window(ns_window) {
                    drop(Box::from_raw(freed));
                }
            }
        }
        super::macos::drain_closed_windows();

        Ok(())
    })
}

/// Registers a persistent `kCFRunLoopBeforeWaiting` observer in common modes to invoke `work`
/// before sleeping (skipping re-entrant nested run loops such as modal dialogs).
#[cfg(target_os = "macos")]
fn run_before_main_loop_waits(work: Box<dyn FnMut()>) {
    use core::ffi::c_void;

    #[repr(C)]
    struct CFRunLoopObserverContext {
        version: isize,
        info: *mut c_void,
        retain: *const c_void,
        release: *const c_void,
        copy_description: *const c_void,
    }

    #[link(name = "CoreFoundation", kind = "framework")]
    extern "C" {
        fn CFRunLoopGetMain() -> *mut c_void;
        fn CFRunLoopObserverCreate(
            allocator: *const c_void,
            activities: usize,
            repeats: u8,
            order: isize,
            callout: extern "C" fn(*mut c_void, usize, *mut c_void),
            context: *mut CFRunLoopObserverContext,
        ) -> *mut c_void;
        fn CFRunLoopAddObserver(run_loop: *mut c_void, observer: *mut c_void, mode: *const c_void);
        static kCFRunLoopCommonModes: *const c_void;
    }

    /// `kCFRunLoopBeforeWaiting`.
    const BEFORE_WAITING: usize = 1 << 5;

    thread_local! {
        static RUNNING: core::cell::Cell<bool> = const { core::cell::Cell::new(false) };
    }

    extern "C" fn callout(_observer: *mut c_void, _activity: usize, info: *mut c_void) {
        if info.is_null() || RUNNING.with(core::cell::Cell::get) {
            return;
        }
        RUNNING.with(|r| r.set(true));
        // SAFETY: `info` is the leaked `Box<Box<dyn FnMut()>>` below, only
        // ever touched here, on the main thread, never re-entrantly.
        let work = unsafe { &mut *info.cast::<Box<dyn FnMut()>>() };
        work();
        RUNNING.with(|r| r.set(false));
    }

    let info: *mut Box<dyn FnMut()> = Box::into_raw(Box::new(work));
    let mut context = CFRunLoopObserverContext {
        version: 0,
        info: info.cast(),
        retain: core::ptr::null(),
        release: core::ptr::null(),
        copy_description: core::ptr::null(),
    };
    unsafe {
        let observer = CFRunLoopObserverCreate(
            core::ptr::null(),
            BEFORE_WAITING,
            1,
            0,
            callout,
            &mut context,
        );
        if !observer.is_null() {
            CFRunLoopAddObserver(CFRunLoopGetMain(), observer, kCFRunLoopCommonModes);
        }
    }
}

/// Startup payload passed from `run()` to `application:didFinishLaunching:` via a static stash.
#[cfg(target_os = "ios")]
pub(super) struct IosLaunch {
    pub(super) app_data: RefAny,
    pub(super) undo_manager: SharedUndoManager,
    pub(super) app_shared: Arc<AppShared>,
    pub(super) config: AppConfig,
    pub(super) fc_cache: Arc<FcFontCache>,
    pub(super) font_registry: Option<Arc<FcFontRegistry>>,
    pub(super) root_window: WindowCreateOptions,
    /// Debug/E2E request channel transferred to the iOS delegate's display-tick timer.
    #[cfg(any(feature = "debug-server", feature = "e2e-scripting"))]
    pub(super) debug_channel: Option<(
        spmc::Receiver<debug_server::DebugRequest>,
        Arc<Mutex<azul_core::xml::ComponentMap>>,
    )>,
}

// Store initial options globally for the AppDelegate to retrieve.
// Unsafe, but simple for this minimal example.
#[cfg(target_os = "ios")]
pub(super) static mut INITIAL_OPTIONS: Option<IosLaunch> = None;

// On iOS, the `run` function doesn't manage an event loop.
// Instead, it calls a bootstrap function that sets up the native
// UIKit application and hands control over to the OS. This call never returns.
#[cfg(target_os = "ios")]
pub fn run(
    app_data: RefAny,
    undo_manager: SharedUndoManager,
    app_shared: Arc<AppShared>,
    config: AppConfig,
    fc_cache: Arc<FcFontCache>,
    font_registry: Option<Arc<FcFontRegistry>>,
    root_window: WindowCreateOptions,
    extra_windows: Vec<WindowCreateOptions>,
    // Tray requested via `App::set_tray()`, threaded rather than stashed in a
    // global: it is per-App state, and a global would silently pick the wrong
    // one if a process ever ran two Apps.
    tray: Option<azul_core::tray::TrayIconData>,
    // THE app-level font manager, so windows and the tray share one set of font
    // pools instead of each building a private universe. See `AppInternal`.
    font_manager: Option<
        std::sync::Arc<azul_layout::font_traits::FontManager<azul_css::props::basic::FontRef>>,
    >,
    // App / Dock icon spec requested via `App::set_app_icon`.
    app_icon: Option<azul_css::AzString>,
) -> Result<(), WindowError> {
    let (_debug_request_rx, _component_map) =
        setup_debug_and_e2e(&config, app_shared.settings(), app_shared.startup_handle());
    #[cfg(feature = "web")]
    if let super::AzBackend::Web(web_cfg) = resolve_backend(&root_window, &app_shared.settings().shell) {
        return crate::web::run_web(
            app_data,
            config,
            fc_cache,
            font_registry,
            root_window,
            web_cfg,
        );
    }
    if resolve_backend(&root_window, &app_shared.settings().shell) == super::AzBackend::Headless {
        return run_headless(
            app_data,
            undo_manager,
            app_shared,
            config,
            fc_cache,
            font_registry,
            root_window,
            extra_windows,
            // Pass tray, font manager, and app icon through so headless runs match desktop behavior.
            tray,
            font_manager,
            app_icon,
            _debug_request_rx,
            _component_map,
        );
    }
    unsafe {
        INITIAL_OPTIONS = Some(IosLaunch {
            app_data,
            undo_manager,
            app_shared,
            config,
            fc_cache,
            font_registry,
            root_window,
            // The debug channel goes to the delegate, not to the floor.
            #[cfg(any(feature = "debug-server", feature = "e2e-scripting"))]
            debug_channel: _debug_request_rx.zip(_component_map),
        });
        crate::desktop::shell2::ios::launch_app();
        Ok(()) // Unreachable
    }
}

// Android: `android-activity` spawns a UI thread calling `android_main` (`shell2/android/mod.rs`),
// so `run()` stashes initial app options into a global static and returns.

#[cfg(target_os = "android")]
pub(super) static mut ANDROID_INITIAL_OPTIONS: Option<(
    RefAny,
    SharedUndoManager,
    Arc<AppShared>,
    AppConfig,
    Arc<FcFontCache>,
    Option<Arc<FcFontRegistry>>,
    WindowCreateOptions,
)> = None;

/// Debug/E2E request channel transferred from `run()` to `android_main`'s timer loop
/// (kept separate from `ANDROID_INITIAL_OPTIONS` to avoid feature-gated tuple fields).
#[cfg(all(
    target_os = "android",
    any(feature = "debug-server", feature = "e2e-scripting")
))]
pub(super) static mut ANDROID_DEBUG_CHANNEL: Option<(
    spmc::Receiver<debug_server::DebugRequest>,
    Arc<Mutex<azul_core::xml::ComponentMap>>,
)> = None;

#[cfg(target_os = "android")]
pub fn run(
    app_data: RefAny,
    undo_manager: SharedUndoManager,
    app_shared: Arc<AppShared>,
    config: AppConfig,
    fc_cache: Arc<FcFontCache>,
    font_registry: Option<Arc<FcFontRegistry>>,
    root_window: WindowCreateOptions,
    extra_windows: Vec<WindowCreateOptions>,
    // Tray requested via `App::set_tray()`, threaded rather than stashed in a
    // global: it is per-App state, and a global would silently pick the wrong
    // one if a process ever ran two Apps.
    tray: Option<azul_core::tray::TrayIconData>,
    // THE app-level font manager, so windows and the tray share one set of font
    // pools instead of each building a private universe. See `AppInternal`.
    font_manager: Option<
        std::sync::Arc<azul_layout::font_traits::FontManager<azul_css::props::basic::FontRef>>,
    >,
    // App / Dock icon spec requested via `App::set_app_icon`.
    app_icon: Option<azul_css::AzString>,
) -> Result<(), WindowError> {
    let (_debug_request_rx, _component_map) =
        setup_debug_and_e2e(&config, app_shared.settings(), app_shared.startup_handle());
    if resolve_backend(&root_window, &app_shared.settings().shell) == super::AzBackend::Headless {
        return run_headless(
            app_data,
            undo_manager,
            app_shared,
            config,
            fc_cache,
            font_registry,
            root_window,
            extra_windows,
            // Pass tray, font manager, and app icon through so headless runs match desktop behavior.
            tray,
            font_manager,
            app_icon,
            _debug_request_rx,
            _component_map,
        );
    }
    // Hand the debug channel to `android_main` instead of dropping it here.
    // Without this the E2E runner queues its tests and then waits forever on a
    // receiver nobody reads.
    #[cfg(any(feature = "debug-server", feature = "e2e-scripting"))]
    unsafe {
        if let (Some(rx), Some(cm)) = (_debug_request_rx, _component_map) {
            ANDROID_DEBUG_CHANNEL = Some((rx, cm));
        }
    }
    unsafe {
        ANDROID_INITIAL_OPTIONS = Some((
            app_data,
            undo_manager,
            app_shared,
            config,
            fc_cache,
            font_registry,
            root_window,
        ));
    }
    Ok(())
}

/// WM_PAINT and WM_TIMER are synthesized whenever a window is invalid or a timer is due, so a
/// window that repaints from a timer never drains; after one of them the next window gets a turn.
#[cfg(target_os = "windows")]
fn is_synthesized_message(message: u32) -> bool {
    const WM_PAINT: u32 = 0x000F;
    const WM_TIMER: u32 = 0x0113;
    matches!(message, WM_PAINT | WM_TIMER)
}

#[cfg(target_os = "windows")]
pub fn run(
    app_data: RefAny,
    undo_manager: SharedUndoManager,
    app_shared: Arc<AppShared>,
    config: AppConfig,
    fc_cache: Arc<FcFontCache>,
    font_registry: Option<Arc<FcFontRegistry>>,
    root_window: WindowCreateOptions,
    extra_windows: Vec<WindowCreateOptions>,
    // Tray requested via `App::set_tray()`, threaded rather than stashed in a
    // global: it is per-App state, and a global would silently pick the wrong
    // one if a process ever ran two Apps.
    tray: Option<azul_core::tray::TrayIconData>,
    // THE app-level font manager, so windows and the tray share one set of font
    // pools instead of each building a private universe. See `AppInternal`.
    font_manager: Option<
        std::sync::Arc<azul_layout::font_traits::FontManager<azul_css::props::basic::FontRef>>,
    >,
    // App / Dock icon spec requested via `App::set_app_icon`.
    app_icon: Option<azul_css::AzString>,
) -> Result<(), WindowError> {
    let (debug_request_rx, component_map) =
        setup_debug_and_e2e(&config, app_shared.settings(), app_shared.startup_handle());
    #[cfg(feature = "web")]
    if let super::AzBackend::Web(web_cfg) = resolve_backend(&root_window, &app_shared.settings().shell) {
        return crate::web::run_web(
            app_data,
            config,
            fc_cache,
            font_registry,
            root_window,
            web_cfg,
        );
    }
    if resolve_backend(&root_window, &app_shared.settings().shell) == super::AzBackend::Headless {
        return run_headless(
            app_data,
            undo_manager,
            app_shared,
            config,
            fc_cache,
            font_registry,
            root_window,
            extra_windows,
            tray,
            font_manager,
            app_icon,
            debug_request_rx,
            component_map,
        );
    }
    log_trace!(LogCategory::Window, "[shell2::run] Windows run() called");
    crate::plog_info!(
        "[Windows] run() entry — AZ_BACKEND={:?} (errors only unless AZ_LOG says more: AZ_LOG=debug, \
         AZ_LOG=trace for everything, AZ_LOG=off to silence)",
        super::common::compositor::shown_backend(&app_shared.settings().shell)
    );
    // Before the first window: when COM started this process for a click on
    // one of its toasts (`-ToastActivated`), the toast activator must be
    // registered at once to receive that click (notifications/windows.rs).
    crate::desktop::notifications::install_launch_hooks();
    use std::cell::RefCell;

    use azul_core::resources::AppTerminationBehavior;

    use super::windows::{dlopen::MSG, registry, Win32Window};

    log_trace!(LogCategory::Window, "[shell2::run] imports done");
    // Wrap app_data in Arc<RefCell<>> for shared access
    log_trace!(
        LogCategory::Window,
        "[shell2::run] wrapping app_data in Arc<RefCell<>>"
    );
    let app_data_arc = Arc::new(RefCell::new(app_data));
    log_trace!(LogCategory::Window, "[shell2::run] app_data wrapped");

    // Create the root window
    log_trace!(
        LogCategory::Window,
        "[shell2::run] calling Win32Window::new"
    );
    let mut window = Win32Window::new(
        root_window,
        config.clone(),
        fc_cache.clone(),
        font_registry.clone(),
        app_data_arc.clone(),
        undo_manager.clone(),
        app_shared.clone(),
        font_manager.clone(),
    )?;
    queue_extra_windows(&mut window, extra_windows);
    log_trace!(
        LogCategory::Window,
        "[shell2::run] Win32Window::new returned successfully"
    );

    // Register debug timer with explicit channel + component map (no globals)
    if let (Some(rx), Some(cm)) = (debug_request_rx, component_map) {
        debug_server::register_debug_timer(&mut window, rx, cm);
    }

    // Store the window pointer in the user data field for the window procedure
    // and register in global registry for multi-window support
    // SAFETY: We are boxing the window and then leaking it. This is necessary
    // so that the pointer remains valid for the lifetime of the window.
    log_trace!(LogCategory::Window, "[shell2::run] boxing window");
    let window_ptr = Box::into_raw(Box::new(window));
    log_trace!(LogCategory::Window, "[shell2::run] getting hwnd");
    let hwnd = unsafe { (*window_ptr).hwnd };
    log_trace!(LogCategory::Window, "[shell2::run] got hwnd: {:?}", hwnd);

    unsafe {
        use super::windows::dlopen::constants::GWLP_USERDATA;
        log_trace!(
            LogCategory::Window,
            "[shell2::run] calling SetWindowLongPtrW"
        );
        ((*window_ptr).win32.user32.SetWindowLongPtrW)(hwnd, GWLP_USERDATA, window_ptr as isize);
        log_trace!(LogCategory::Window, "[shell2::run] SetWindowLongPtrW done");

        // Register in global window registry
        log_trace!(
            LogCategory::Window,
            "[shell2::run] registering window in global registry"
        );
        registry::register_window(hwnd, window_ptr);
        log_trace!(LogCategory::Window, "[shell2::run] window registered");

        // A frameless window's frame could only be computed once
        // GWLP_USERDATA reached window_proc — i.e. now.
        (*window_ptr).finish_frameless_frame();

        // The first frame's repaint and size also needed window_proc.
        (*window_ptr).finish_first_frame();

        // Register the OLE drop target now that the window pointer is in the
        // registry (the COM callbacks resolve the Win32Window from the HWND).
        (*window_ptr).register_drag_drop();

        // Note: window stays hidden until `render_and_present()` finishes the first `SwapBuffers` to avoid flashing.
        log_trace!(
            LogCategory::Window,
            "[shell2::run] window will be shown after first frame renders"
        );
    }

    // The icon of `App::set_app_icon`, now that the window is in the registry and before it shows.
    if let (Some(spec), Some(fm)) = (app_icon.as_ref(), font_manager.as_ref()) {
        let provider = azul_core::icon::SharedIconProvider::from_handle(config.icon_provider.clone());
        let outcome = crate::desktop::app_icon::set_app_icon(spec.as_str(), &provider, &fm.clone_shared());
        log_trace!(LogCategory::Resources, "[app-icon] {:?} -> {:?}", spec.as_str(), outcome);
    }

    log_trace!(
        LogCategory::Window,
        "[shell2::run] entering main event loop"
    );
    // Multi-window event loop blocking in `WaitMessage()` when idle.
    // Labelled `'event_loop` so nested `WM_QUIT` breaks jump to full window cleanup below.
    'event_loop: loop {
        // Check if all windows are closed
        if registry::is_empty() {
            break;
        }

        // Get all active window handles from registry
        let window_handles = registry::get_all_window_handles();

        // --- Drain pending native events (non-blocking) ---
        // This updates current_window_state for each window
        let mut had_messages = false;

        for hwnd in &window_handles {
            unsafe {
                let mut msg: MSG = std::mem::zeroed();
                loop {
                    // Re-fetch the window each iteration and copy `user32` function pointers instead of holding
                    // `&mut Win32Window` across `DispatchMessageW`, since `WM_CLOSE -> WM_DESTROY` can unregister
                    // and defer-free the window synchronously.
                    let Some(wptr) = registry::get_window(*hwnd) else {
                        break;
                    };
                    let (peek_message, translate_message, dispatch_message) = {
                        let window = &*wptr;
                        (
                            window.win32.user32.PeekMessageW,
                            window.win32.user32.TranslateMessage,
                            window.win32.user32.DispatchMessageW,
                        )
                    };

                    // PeekMessage with PM_REMOVE to process all pending messages for this window
                    if (peek_message)(&mut msg, *hwnd, 0, 0, 1 /* PM_REMOVE */) <= 0 {
                        break;
                    }

                    had_messages = true;

                    // Check for WM_QUIT
                    if msg.message == 0x0012 {
                        // WM_QUIT - exit event loop via the shared cleanup below
                        break 'event_loop;
                    }

                    (translate_message)(&msg);
                    (dispatch_message)(&msg);
                    if is_synthesized_message(msg.message) {
                        break;
                    }
                }
            }
        }

        // Drain the thread message queue (`hwnd = NULL`) for `WM_QUIT` (`PostQuitMessage`) and
        // `PostThreadMessage` messages missed by per-hwnd peeks (which would otherwise defeat `WaitMessage`).
        // Entry points are copied upfront so no window borrow spans dispatch.
        let thread_pump = registry::get_all_window_handles()
            .first()
            .and_then(|h| registry::get_window(*h))
            .map(|wptr| unsafe {
                let window = &*wptr;
                (
                    window.win32.user32.PeekMessageW,
                    window.win32.user32.TranslateMessage,
                    window.win32.user32.DispatchMessageW,
                )
            });
        if let Some((peek_message, translate_message, dispatch_message)) = thread_pump {
            unsafe {
                let mut msg: MSG = std::mem::zeroed();
                while (peek_message)(
                    &mut msg,
                    std::ptr::null_mut(),
                    0,
                    0,
                    1, // PM_REMOVE
                ) > 0
                {
                    had_messages = true;

                    // Check for WM_QUIT
                    if msg.message == 0x0012 {
                        // WM_QUIT - exit event loop via the shared cleanup below
                        break 'event_loop;
                    }

                    (translate_message)(&msg);
                    (dispatch_message)(&msg);
                    if is_synthesized_message(msg.message) {
                        break;
                    }
                }
            }
        }

        // Drop windows queued for deferred free during `WM_DESTROY` (cannot drop inside nested `DispatchMessageW`).
        registry::drain_closed_windows();

        // Process queued notifications (`NIN_BALLOON*`) and tray actions against the focused (or oldest) window.
        crate::desktop::app_events::deliver_to_win32_windows();

        // Dispatch queued `WM_HOTKEY` presses to their owning windows.
        crate::desktop::global_hotkey::pump_win32_windows();

        // Diff window state and dispatch callbacks (catches non-`window_proc` changes and pending creates).
        for hwnd in &window_handles {
            if let Some(window_ptr_from_registry) = registry::get_window(*hwnd) {
                unsafe {
                    let window = &mut *window_ptr_from_registry;

                    // Save previous state if not already done
                    if window.common.previous_window_state.is_none() {
                        window.seed_window_state_baseline("windows.run.seed_baseline");
                    }
                    // Keep the OS-sync baseline separate from event determination so OS-driven resizes remain detectable.
                    if window.common.os_synced_state.is_none() {
                        window.common.mark_os_synced();
                    }

                    // `<webview>`s: what WebView2 reported (its events ran
                    // during the dispatch above) and the ops of the last
                    // frames.
                    window.pump_webviews_if_any();

                    // Execute menu picks posted by closed child menu windows in this owner window's context.
                    window.run_menu_picks_from_loop();

                    // A close a pass confirmed (a popup its parent closed or that
                    // dismissed itself) is carried out here, outside the window
                    // procedure; the closed window opens no more windows.
                    if window.finish_confirmed_close() {
                        continue;
                    }

                    // Process pending window creates (for popup menus, dialogs, etc.)
                    while let Some(pending_create) = window.pending_window_creates.pop() {
                        log_debug!(
                            debug_server::LogCategory::Window,
                            "[Windows] Creating new window from queue (type: {:?})",
                            pending_create.window_state.flags.window_type
                        );

                        match Win32Window::new(
                            pending_create,
                            config.clone(),
                            window.common.fc_cache.clone(),
                            window.font_registry.clone(),
                            window.common.app_data.clone(),
                            window.common.undo_manager.clone(),
                            // The child shares its parent's app.
                            window.common.app.clone(),
                            // The app-level manager: the parent derived from it
                            // too, so parent and child share the same font pools
                            // and only the fc_cache snapshot differs (warmed at
                            // this window's first layout).
                            font_manager.clone(),
                        ) {
                            Ok(new_window) => {
                                // Box and leak for stable pointer
                                let new_window_ptr = Box::into_raw(Box::new(new_window));
                                let new_hwnd = unsafe { (*new_window_ptr).hwnd };

                                // Set window user data for window_proc
                                use super::windows::dlopen::constants::GWLP_USERDATA;
                                ((*new_window_ptr).win32.user32.SetWindowLongPtrW)(
                                    new_hwnd,
                                    GWLP_USERDATA,
                                    new_window_ptr as isize,
                                );

                                // Register in global registry
                                registry::register_window(new_hwnd, new_window_ptr);
                                // The debug server reaches it like the first window.
                                debug_server::register_debug_timer_on_new_window(
                                    &mut *new_window_ptr,
                                );

                                // Register the OLE drop target (after registry).
                                (*new_window_ptr).register_drag_drop();
                                (*new_window_ptr).finish_frameless_frame();
                                (*new_window_ptr).finish_first_frame();

                                log_debug!(
                                    debug_server::LogCategory::Window,
                                    "[Windows] Successfully created and registered new window"
                                );
                            }
                            Err(e) => {
                                log_error!(
                                    debug_server::LogCategory::Window,
                                    "[Windows] Failed to create window: {:?}",
                                    e
                                );
                            }
                        }
                    }
                }
            }
        }

        // --- Process accessibility actions from screen readers (e.g. Narrator) ---
        for hwnd in &window_handles {
            if let Some(window_ptr_from_registry) = registry::get_window(*hwnd) {
                unsafe {
                    let window = &mut *window_ptr_from_registry;
                    #[cfg(feature = "a11y")]
                    window.process_accessibility_actions();
                }
            }
        }

        // --- Render all windows that need updates ---
        for hwnd in &window_handles {
            if let Some(window_ptr_from_registry) = registry::get_window(*hwnd) {
                unsafe {
                    let window = &mut *window_ptr_from_registry;

                    if window.common.regeneration_pending() {
                        // Snapshot before rendering so new regeneration requests raised by render callbacks are preserved.
                        let regen_epoch_seen = window.common.regen_epoch();
                        if let Err(e) = window.regenerate_layout() {
                            log_error!(
                                debug_server::LogCategory::Layout,
                                "[Windows] Layout regeneration error: {}",
                                e
                            );
                        }
                        // Retire ONLY the request this frame observed: a lifecycle callback
                        // running inside the render above can raise a new one, and a bare
                        // `= false` here would erase it.
                        window
                            .common
                            .clear_regeneration_unless_reraised(regen_epoch_seen);

                        // Request WM_PAINT
                        use std::ptr;
                        (window.win32.user32.InvalidateRect)(*hwnd, ptr::null(), 0);
                    }
                }
            }
        }

        // Block in `WaitMessage()` until a thread-queue message arrives (zero CPU when idle).
        if !had_messages {
            // Idle until the next message: what the layouts freed goes back
            // to the system first.
            azul_layout::probe::return_freed_memory();
            unsafe {
                // Get any window to access Win32 libraries
                if let Some(first_hwnd) = window_handles.first() {
                    if let Some(wptr) = registry::get_window(*first_hwnd) {
                        let window = &*wptr;
                        // WaitMessage() blocks until ANY message is available in the thread's
                        // message queue It doesn't matter which window we
                        // call it from - all windows share the same thread
                        (window.win32.user32.WaitMessage)();
                    }
                }
            }
        }
    }

    // Unregister and release GPU resources for any windows still open on `WM_QUIT` exit
    // (must activate each window's WGL context before `release_gpu_resources()`).
    let window_handles = registry::get_all_window_handles();
    for hwnd in window_handles {
        if let Some(win_ptr) = registry::unregister_window(hwnd) {
            // SAFETY: We created this pointer with Box::into_raw
            unsafe {
                (*win_ptr).release_gpu_resources();
                drop(Box::from_raw(win_ptr));
            }
        }
    }
    // Drain any boxes queued by `WM_DESTROY` on the final loop iteration.
    registry::drain_closed_windows();

    // Stop haptic/controller rumble motors before `std::process::exit` skips destructors.
    crate::desktop::extra::gamepad::stop_all_rumble();

    // The notification balloon's notify icon, likewise: the shell keeps a dead
    // process's icon in the notification area until the mouse passes over it.
    crate::desktop::notifications::shutdown();

    // Handle termination behavior
    match config.termination_behavior {
        AppTerminationBehavior::EndProcess => {
            exit_after_workers(0, &undo_manager.services().stopping_workers);
        }
        AppTerminationBehavior::ReturnToMain => {
            // Return normally to allow cleanup
        }
        AppTerminationBehavior::RunForever => {
            // Should not exit - but all windows are closed, so return
        }
    }

    Ok(())
}

#[cfg(target_os = "linux")]
pub fn run(
    app_data: RefAny,
    undo_manager: SharedUndoManager,
    app_shared: Arc<AppShared>,
    config: AppConfig,
    fc_cache: Arc<FcFontCache>,
    font_registry: Option<Arc<FcFontRegistry>>,
    root_window: WindowCreateOptions,
    extra_windows: Vec<WindowCreateOptions>,
    // Tray requested via `App::set_tray()`, threaded rather than stashed in a
    // global: it is per-App state, and a global would silently pick the wrong
    // one if a process ever ran two Apps.
    tray: Option<azul_core::tray::TrayIconData>,
    // THE app-level font manager, so windows and the tray share one set of font
    // pools instead of each building a private universe. See `AppInternal`.
    font_manager: Option<
        std::sync::Arc<azul_layout::font_traits::FontManager<azul_css::props::basic::FontRef>>,
    >,
    // App / Dock icon spec requested via `App::set_app_icon`.
    app_icon: Option<azul_css::AzString>,
) -> Result<(), WindowError> {
    // Same reasoning as the environment dump below, for the knobs this build
    // cannot honor at all.
    warn_about_inert_env_knobs(&app_shared.settings().shell);

    // Startup environment dump — the first thing to check when a Linux app
    // "just exits": which display server we'll try, and whether the session
    // env even points at one. Routes to stderr via the default logger.
    crate::plog_info!(
        "[Linux] run() entry — AZ_BACKEND={:?} WAYLAND_DISPLAY={:?} DISPLAY={:?} \
         XDG_SESSION_TYPE={:?}",
        super::common::compositor::shown_backend(&app_shared.settings().shell),
        app_shared.settings().platform.wayland_display,
        app_shared.settings().platform.display,
        app_shared.settings().platform.xdg_session_type,
    );
    let (debug_request_rx, component_map) =
        setup_debug_and_e2e(&config, app_shared.settings(), app_shared.startup_handle());

    // `AZ_E2E_TEST`: run deterministic headless scenario and exit.
    #[cfg(feature = "e2e-test")]
    if let Some(path) = app_shared.settings().shell.e2e_scenario.clone() {
        return super::common::e2e_test::run_e2e_scenario(
            &path,
            app_data,
            app_shared,
            config,
            fc_cache,
            font_registry,
            root_window,
        );
    }

    #[cfg(feature = "web")]
    if let super::AzBackend::Web(web_cfg) = resolve_backend(&root_window, &app_shared.settings().shell) {
        crate::plog_info!("[Linux] backend resolved to Web");
        return crate::web::run_web(
            app_data,
            config,
            fc_cache,
            font_registry,
            root_window,
            web_cfg,
        );
    }
    if resolve_backend(&root_window, &app_shared.settings().shell) == super::AzBackend::Headless {
        crate::plog_info!("[Linux] backend resolved to Headless (AZ_BACKEND=headless)");
        return run_headless(
            app_data,
            undo_manager,
            app_shared,
            config,
            fc_cache,
            font_registry,
            root_window,
            extra_windows,
            tray,
            font_manager,
            app_icon,
            debug_request_rx,
            component_map,
        );
    }
    run_linux_windows(
        app_data,
        undo_manager,
        app_shared,
        config,
        fc_cache,
        font_registry,
        root_window,
        extra_windows,
        tray,
        font_manager,
        app_icon,
        debug_request_rx,
        component_map,
    )
}

/// Runs the X11 / Wayland window event loop until all windows close (also used on macOS under `x11-macos`).
#[cfg(az_x11)]
// With the one `LinuxWindow` variant a non-Linux host has, the loop's
// `if let LinuxWindow::X11(..)` are irrefutable there.
#[cfg_attr(not(target_os = "linux"), allow(irrefutable_let_patterns))]
fn run_linux_windows(
    app_data: RefAny,
    undo_manager: SharedUndoManager,
    app_shared: Arc<AppShared>,
    config: AppConfig,
    fc_cache: Arc<FcFontCache>,
    font_registry: Option<Arc<FcFontRegistry>>,
    root_window: WindowCreateOptions,
    extra_windows: Vec<WindowCreateOptions>,
    tray: Option<azul_core::tray::TrayIconData>,
    font_manager: Option<
        Arc<azul_layout::font_traits::FontManager<azul_css::props::basic::FontRef>>,
    >,
    app_icon: Option<azul_css::AzString>,
    debug_request_rx: Option<spmc::Receiver<debug_server::DebugRequest>>,
    component_map: Option<Arc<Mutex<azul_core::xml::ComponentMap>>>,
) -> Result<(), WindowError> {
    use std::cell::RefCell;

    use azul_core::resources::AppTerminationBehavior;

    use super::linux::{registry, AppResources, LinuxWindow};

    // Global hotkeys: the portal's listener wakes this loop through the
    // shared waker, and the X11 grab connection's fd is in every park's wait
    // set (`loop_waker::wait_fds`, re-read before each park), so a grabbed
    // hotkey never caps the park.
    crate::desktop::global_hotkey::attach_loop_waker(
        Arc::new(crate::desktop::loop_waker::wake),
        true,
    );

    // Initialize shared resources once at startup
    let resources = Arc::new(AppResources::new_with_font_manager(
        config.clone(),
        fc_cache,
        font_registry,
        // Adopt the app-level manager so every window on this connection
        // shares one set of font pools.
        font_manager,
        // And the app's own choices (mode, language, natural scroll), shared the same way.
        app_shared,
    ));

    log_debug!(
        debug_server::LogCategory::EventLoop,
        "[Linux] Creating root window with shared resources"
    );

    // Wrap app_data in Arc<RefCell<>> for shared access
    let app_data_arc = Arc::new(RefCell::new(app_data));

    // Log window creation failure explicitly before propagating.
    let mut window = match LinuxWindow::new_with_resources(
        root_window,
        app_data_arc,
        undo_manager.clone(),
        resources.clone(),
    ) {
        Ok(w) => {
            crate::plog_info!("[Linux] root window created successfully");
            w
        }
        Err(e) => {
            crate::plog_error!(
                "[Linux] FAILED to create root window: {:?} — app cannot start",
                e
            );
            return Err(e);
        }
    };
    match &mut window {
        LinuxWindow::X11(w) => queue_extra_windows(w, extra_windows),
        #[cfg(target_os = "linux")]
        LinuxWindow::Wayland(w) => queue_extra_windows(w, extra_windows),
    }

    // Register debug timer with explicit channel + component map (no globals)
    if let (Some(rx), Some(cm)) = (debug_request_rx, component_map) {
        match &mut window {
            LinuxWindow::X11(w) => debug_server::register_debug_timer(w, rx, cm),
            #[cfg(target_os = "linux")]
            LinuxWindow::Wayland(w) => debug_server::register_debug_timer(w, rx, cm),
        }
    }

    // Box and register window in global registry
    let window_ptr = Box::into_raw(Box::new(window));

    // Get window ID for registration
    let (window_id, _display_ptr) = unsafe {
        match &*window_ptr {
            LinuxWindow::X11(x11_window) => (x11_window.window as u64, x11_window.display),
            #[cfg(target_os = "linux")]
            LinuxWindow::Wayland(wayland_window) => {
                // Use wl_surface pointer as window ID (unique per window).
                // wl_display is a process-global singleton and would collide.
                (
                    wayland_window.surface as u64,
                    wayland_window.display as *mut c_void,
                )
            }
        }
    };

    // Register the window
    unsafe {
        registry::register_window(window_id, window_ptr);
    }

    log_debug!(
        debug_server::LogCategory::EventLoop,
        "[Linux] Window registered (ID: {}), entering event loop",
        window_id
    );

    // Install app icon and tray after first window layout so the shared font manager is warm.
    #[cfg(target_os = "linux")]
    if tray.is_some() || app_icon.is_some() {
        let own = resources.font_manager.as_ref().map(|fm| {
            let mut fm = fm.clone_shared();
            if let Some(reg) = resources.font_registry.as_ref() {
                fm.replace_fc_cache(reg.shared_cache());
                fm.system_fonts_gate = Some(crate::desktop::shell2::common::layout::registry_gate(reg));
            }
            fm
        });
        match own.as_ref() {
            Some(fm) => {
                if let Some(spec) = app_icon.as_ref() {
                    let outcome = crate::desktop::app_icon::set_app_icon(
                        spec.as_str(),
                        &resources.icon_provider,
                        fm,
                    );
                    crate::plog_info!(
                        "[app-icon] set_app_icon({:?}) -> {:?}",
                        spec.as_str(),
                        outcome
                    );
                }
                if let Some(tray) = tray {
                    crate::desktop::tray::install_tray(tray, &resources.icon_provider, fm);
                }
            }
            None => {
                crate::plog_warn!(
                    "[tray] no app-level font manager; tray / app icon not installed"
                );
            }
        }
    }

    // On macOS with `x11-macos`, native NSStatusItem/Dock icons require `NSApplication` and are skipped.
    #[cfg(not(target_os = "linux"))]
    if tray.is_some() || app_icon.is_some() {
        crate::plog_warn!(
            "[X11] App::set_tray / App::set_app_icon are not applied while the X11 backend \
             draws this macOS process's windows"
        );
    }

    // A logout or a shutdown (SIGTERM, SIGHUP) asks every window to close, as macOS's quit
    // and Windows' WM_QUERYENDSESSION do (`common::session_end`).
    super::common::session_end::install_quit_signal_handlers();

    // Main event loop with multi-window support
    loop {
        // Get all active window IDs
        let window_ids = registry::get_all_window_ids();

        if window_ids.is_empty() {
            log_info!(
                debug_server::LogCategory::EventLoop,
                "[Linux] All windows closed, exiting event loop"
            );
            break;
        }

        // The session ends: every window is asked; the ones that agree close in this turn's
        // close check below, the others stay with their question.
        if super::common::session_end::take_quit_request() {
            log_info!(
                debug_server::LogCategory::EventLoop,
                "[Linux] quit signal: asking every window to close"
            );
            for wid in &window_ids {
                if let Some(win_ptr) = unsafe { registry::get_window(*wid) } {
                    unsafe { (*win_ptr).ask_to_close_for_session_end() };
                }
            }
        }

        // Drain D-Bus app-level events (SNI tray property/menu calls and freedesktop notifications)
        // against the focused (or oldest) window; `wait_fds()` wakes the loop when D-Bus is readable.
        crate::desktop::app_events::deliver_to_linux_windows();

        // Global hotkeys: read the X grab connection (its fd is in the wait
        // set; the portal's listener wakes the loop through the waker
        // attached to the App's sink), then run each press against the
        // window that owns it.
        crate::desktop::global_hotkey::pump_linux_windows();

        // Process events for all windows
        for wid in &window_ids {
            if let Some(win_ptr) = unsafe { registry::get_window(*wid) } {
                let window = unsafe { &mut *win_ptr };

                // Poll all pending events (non-blocking)
                while window.poll_event().is_some() {
                    // Event handling is done inside poll_event
                }

                // `<webview>`s: what the `azul-webview` thread reported
                // (it wakes this loop) and the frames it drew.
                window.pump_webviews();

                // Handle `flags.close_requested` (from menu selections or CSD close buttons); user-initiated
                // closes invoke the `CloseRequested` callback first so it can veto.
                window.confirm_app_close();
                if window.close_requested() {
                    // Dismiss the entire menu chain when a menu window requests close.
                    window.dismiss_chain_if_menu();
                    window.close();
                }

                // Process accessibility actions from screen readers (e.g. Orca).
                // These arrive asynchronously via accesskit's action handler
                // and must be polled outside of X11/Wayland event processing.
                #[cfg(feature = "a11y")]
                window.process_accessibility_actions();
            }
        }

        // Run `MenuPicks` posted by closed child menu windows in their owner window's context.
        for wid in &window_ids {
            if let Some(win_ptr) = unsafe { registry::get_window(*wid) } {
                let window = unsafe { &mut *win_ptr };
                window.run_menu_picks();
            }
        }

        // --- Check for closed windows and unregister them ---
        for wid in &window_ids {
            if let Some(win_ptr) = unsafe { registry::get_window(*wid) } {
                let window = unsafe { &mut *win_ptr };

                if !window.is_open() {
                    log_info!(
                        debug_server::LogCategory::Window,
                        "[Linux] Window {} closed, unregistering",
                        wid
                    );
                    // Unregister and drop the window; the app's threads go on in
                    // a window that stays open, not stopped with this one.
                    if let Some(win_ptr) = registry::unregister_window(*wid) {
                        unsafe {
                            super::linux::hand_over_background_work(&mut *win_ptr);
                            drop(Box::from_raw(win_ptr));
                        }
                    }
                }
            }
        }

        // --- Process pending window creates for all windows ---
        // This processes the queue populated by callbacks (context menus, dialogs, etc.)
        for wid in &window_ids {
            if let Some(win_ptr) = unsafe { registry::get_window(*wid) } {
                let window = unsafe { &mut *win_ptr };

                match window {
                    LinuxWindow::X11(x11_window) => {
                        while let Some(pending_create) = x11_window.pending_window_creates.pop() {
                            log_debug!(
                                debug_server::LogCategory::Window,
                                "[Linux] Creating new X11 window from queue (type: {:?})",
                                pending_create.window_state.flags.window_type
                            );

                            match super::linux::x11::X11Window::new_with_resources(
                                pending_create,
                                x11_window.resources.clone(),
                            ) {
                                Ok(new_window) => {
                                    let new_x11_window = LinuxWindow::X11(new_window);
                                    let new_window_ptr = Box::into_raw(Box::new(new_x11_window));

                                    // Get the X11 window ID for registration
                                    let new_window_id = unsafe {
                                        if let LinuxWindow::X11(ref w) = *new_window_ptr {
                                            w.window as u64
                                        } else {
                                            unreachable!()
                                        }
                                    };

                                    // Register in global registry
                                    unsafe {
                                        registry::register_window(new_window_id, new_window_ptr);
                                        // The debug server reaches it like the first window.
                                        match &mut *new_window_ptr {
                                            LinuxWindow::X11(w) => {
                                                debug_server::register_debug_timer_on_new_window(w)
                                            }
                                            #[cfg(target_os = "linux")]
                                            LinuxWindow::Wayland(w) => {
                                                debug_server::register_debug_timer_on_new_window(w)
                                            }
                                        }
                                    }

                                    log_debug!(
                                        debug_server::LogCategory::Window,
                                        "[Linux] Successfully created and registered new X11 \
                                         window (ID: {})",
                                        new_window_id
                                    );

                                    // Request initial redraw
                                    unsafe {
                                        if let LinuxWindow::X11(ref mut w) = *new_window_ptr {
                                            w.request_redraw();
                                        }
                                    }
                                }
                                Err(e) => {
                                    log_error!(
                                        debug_server::LogCategory::Window,
                                        "[Linux] Failed to create X11 window: {:?}",
                                        e
                                    );
                                }
                            }
                        }
                    }
                    #[cfg(target_os = "linux")]
                    LinuxWindow::Wayland(wayland_window) => {
                        while let Some(pending_create) = wayland_window.pending_window_creates.pop()
                        {
                            log_debug!(
                                debug_server::LogCategory::Window,
                                "[Linux] Creating new Wayland window from queue (type: {:?})",
                                pending_create.window_state.flags.window_type
                            );

                            // On Wayland, route `WindowType::Menu` creations to a parent-anchored `WaylandPopup` (`xdg_popup`
                            // with seat grab) while keeping dialogs as `xdg_toplevel` surfaces.
                            if pending_create.window_state.flags.window_type
                                == azul_core::window::WindowType::Menu
                            {
                                if let Err(e) = wayland_window.open_menu_popup(pending_create) {
                                    log_error!(
                                        debug_server::LogCategory::Window,
                                        "[Linux] Failed to open Wayland menu popup: {}",
                                        e
                                    );
                                }
                                continue;
                            }

                            // Dismiss open menus before mapping a new toplevel, except during eyedropper color picks
                            // where the color-picker popup stays alive for the result.
                            if !wayland_window
                                .common
                                .layout_window
                                .as_ref()
                                .is_some_and(|lw| lw.app_services.eyedropper.in_flight_anywhere())
                            {
                                wayland_window.dismiss_active_popup();
                            }

                            match super::linux::wayland::WaylandWindow::new(
                                pending_create,
                                wayland_window.resources.clone(),
                            ) {
                                Ok(new_window) => {
                                    let new_wayland_window = LinuxWindow::Wayland(new_window);
                                    let new_window_ptr =
                                        Box::into_raw(Box::new(new_wayland_window));

                                    // Use wl_surface pointer as unique window ID
                                    let new_window_id = unsafe {
                                        if let LinuxWindow::Wayland(ref w) = *new_window_ptr {
                                            w.surface as u64
                                        } else {
                                            unreachable!()
                                        }
                                    };

                                    // Register in global registry
                                    unsafe {
                                        registry::register_window(new_window_id, new_window_ptr);
                                        // The debug server reaches it like the first window.
                                        match &mut *new_window_ptr {
                                            LinuxWindow::X11(w) => {
                                                debug_server::register_debug_timer_on_new_window(w)
                                            }
                                            #[cfg(target_os = "linux")]
                                            LinuxWindow::Wayland(w) => {
                                                debug_server::register_debug_timer_on_new_window(w)
                                            }
                                        }
                                    }

                                    log_debug!(
                                        debug_server::LogCategory::Window,
                                        "[Linux] Successfully created and registered new Wayland \
                                         window (ID: {})",
                                        new_window_id
                                    );

                                    // Request initial redraw
                                    unsafe {
                                        if let LinuxWindow::Wayland(ref mut w) = *new_window_ptr {
                                            w.request_redraw();
                                        }
                                    }
                                }
                                Err(e) => {
                                    log_error!(
                                        debug_server::LogCategory::Window,
                                        "[Linux] Failed to create Wayland window: {:?}",
                                        e
                                    );
                                }
                            }
                        }
                    }
                }
            }
        }

        // Choose wait strategy from the current window count (after closes and pending creates)
        // so newly spawned windows are polled immediately.
        let live_window_ids = registry::get_all_window_ids();
        match live_window_ids.len() {
            // Everything closed this iteration: skip the wait so the loop-top
            // emptiness check exits instead of blocking on a dead set.
            0 => {}
            1 => {
                // Idle until the next event: what the layouts freed goes back
                // to the system first.
                azul_layout::probe::return_freed_memory();
                // Single window: Block on XNextEvent (efficient)
                if let Some(win_ptr) = unsafe { registry::get_window(live_window_ids[0]) } {
                    let window = unsafe { &mut *win_ptr };
                    window.wait_for_events()?;
                }
            }
            _ => {
                // Multi-window: poll connection fds for all registered X11/Wayland windows so events on any
                // display connection wake the loop.
                wait_for_linux_window_activity()?;
            }
        }
    }

    // Clean up: Unregister and drop all windows
    log_debug!(
        debug_server::LogCategory::EventLoop,
        "[Linux] Cleaning up windows"
    );
    let window_ids = registry::get_all_window_ids();
    for wid in window_ids {
        if let Some(win_ptr) = registry::unregister_window(wid) {
            unsafe {
                drop(Box::from_raw(win_ptr));
            }
        }
    }

    // Handle termination behavior
    match config.termination_behavior {
        AppTerminationBehavior::EndProcess => {
            log_info!(
                debug_server::LogCategory::EventLoop,
                "[Linux] Terminating process"
            );
            exit_after_workers(0, &undo_manager.services().stopping_workers);
        }
        AppTerminationBehavior::ReturnToMain => {
            log_info!(
                debug_server::LogCategory::EventLoop,
                "[Linux] Returning to main()"
            );
            // Return normally
        }
        AppTerminationBehavior::RunForever => {
            log_debug!(
                debug_server::LogCategory::EventLoop,
                "[Linux] RunForever mode - but all windows closed"
            );
            // Should not exit, but all windows are closed
        }
    }

    Ok(())
}

/// Wait for activity on registered Linux display connections using `poll()` with a frame-interval timeout.
#[cfg(az_x11)]
fn wait_for_linux_window_activity() -> Result<(), WindowError> {
    use super::linux::{registry, LinuxWindow};

    // Collect connection fds (`XConnectionNumber` for X11, `wl_display_get_fd` for Wayland) across all windows.
    let mut pollfds: Vec<libc::pollfd> = Vec::new();
    // The poll cap below: the shortest frame of any window (each paces at
    // its own monitor's refresh rate).
    let mut frame_ms: Option<u128> = None;
    for wid in registry::get_all_window_ids() {
        let Some(wptr) = (unsafe { registry::get_window(wid) }) else {
            continue;
        };
        let (fd, frame) = match unsafe { &*wptr } {
            LinuxWindow::X11(w) => (
                unsafe { (w.xlib.XConnectionNumber)(w.display) },
                w.common.frame_interval(),
            ),
            #[cfg(target_os = "linux")]
            LinuxWindow::Wayland(w) => (w.display_fd(), w.common.frame_interval()),
        };
        frame_ms = Some(frame_ms.map_or(frame.as_millis(), |m| m.min(frame.as_millis())));
        if fd >= 0 {
            pollfds.push(libc::pollfd {
                fd,
                events: libc::POLLIN,
                revents: 0,
            });
        }
    }
    if pollfds.is_empty() {
        return Ok(());
    }

    // The app-level sources (D-Bus, the hotkey grab connection, the loop
    // waker) wake this wait too, and work they already buffered - which no
    // descriptor announces any more - is served before parking.
    if crate::desktop::loop_waker::must_not_park() {
        return Ok(());
    }
    for fd in crate::desktop::loop_waker::wait_fds() {
        pollfds.push(libc::pollfd {
            fd,
            events: libc::POLLIN,
            revents: 0,
        });
    }

    // Cap `poll()` timeout to the fastest window's frame interval because per-window timer fds are not in this set.
    let cap_ms = i32::try_from(frame_ms.unwrap_or(16)).unwrap_or(16).max(1);
    // Idle until the next event: what the layouts freed goes back to the
    // system first.
    azul_layout::probe::return_freed_memory();
    unsafe {
        let result = libc::poll(pollfds.as_mut_ptr(), pollfds.len() as libc::nfds_t, cap_ms);

        if result < 0 {
            let err = std::io::Error::last_os_error();
            let errno = err.raw_os_error().unwrap_or(0);
            // EINTR is okay - just means a signal interrupted us
            if errno != libc::EINTR {
                return Err(WindowError::PlatformError(format!(
                    "poll() failed while waiting for window events: {}",
                    err
                )));
            }
        }
        // result == 0 means timeout - that's fine, we'll check timers
        // result > 0 means events are ready
    }

    Ok(())
}

// All macOS loop branches invoke `desktop::app_events` so tray, notification, and hotkey
// callbacks run uniformly via `invoke_menu_callback` against the focused (or oldest) window.

/// Runs a windowless tray-only macOS app (`NSApplicationActivationPolicy::Accessory`).
///
/// Uses an internal `HeadlessWindow` (sharing the app's font pools) as the `CallbackInfo`
/// context and drains tray/app events on a repeating timer inside `NSApplication::run`.
#[cfg(target_os = "macos")]
pub fn run_tray_only(
    app_data: RefAny,
    undo_manager: SharedUndoManager,
    app_shared: Arc<AppShared>,
    mut config: AppConfig,
    fc_cache: Arc<FcFontCache>,
    font_registry: Option<Arc<FcFontRegistry>>,
    tray: azul_core::tray::TrayIconData,
    font_manager: Option<
        Arc<azul_layout::font_traits::FontManager<azul_css::props::basic::FontRef>>,
    >,
) -> Result<(), WindowError> {
    use std::cell::RefCell;

    use objc2::MainThreadMarker;
    use objc2_app_kit::{NSApplication, NSApplicationActivationPolicy};

    use super::headless::HeadlessWindow;

    let mtm = MainThreadMarker::new()
        .ok_or_else(|| WindowError::PlatformError("Not on main thread".into()))?;

    let icon_provider_handle = core::mem::take(&mut config.icon_provider);
    let shared_icon_provider =
        azul_core::icon::SharedIconProvider::from_handle(icon_provider_handle);

    let app = NSApplication::sharedApplication(mtm);
    unsafe {
        // Accessory, NOT Regular: see the note above.
        app.setActivationPolicy(NSApplicationActivationPolicy::Accessory);
    }
    // Before `app.run()` finishes launching: see `run()` - the response of a
    // notification click that launched the app needs the delegate by then.
    crate::desktop::notifications::install_launch_hooks();

    // The callback context. `WindowCreateOptions::default()` is never shown -
    // HeadlessWindow creates no OS window - it only shapes the stub's state.
    let app_data_arc = Arc::new(RefCell::new(app_data));
    let mut headless = HeadlessWindow::with_app_shared(
        WindowCreateOptions::default(),
        app_data_arc,
        undo_manager,
        app_shared,
        config,
        shared_icon_provider.clone(),
        fc_cache,
        font_registry.clone(),
    )?;
    if let Some(font_manager) = font_manager.as_ref() {
        headless.share_registered_fonts(&font_manager.registered_fonts);
    }

    // Same as the windowed path: the registry scans on background threads, and the icon's picture waits
    // for it where it needs a face from the system, through its manager's gate, rather than shaping
    // against a half-built cache and drawing a tofu box.
    let own = font_manager.as_ref().map(|fm| {
        let mut fm = fm.clone_shared();
        if let Some(reg) = font_registry.as_ref() {
            fm.replace_fc_cache(reg.shared_cache());
            fm.system_fonts_gate = Some(crate::desktop::shell2::common::layout::registry_gate(reg));
        }
        fm
    });
    match own.as_ref().or(headless
        .common
        .layout_window
        .as_ref()
        .map(|lw| &lw.font_manager))
    {
        Some(fm) => crate::desktop::tray::install_tray(tray, &shared_icon_provider, fm),
        None => {
            return Err(WindowError::PlatformError(
                "tray-only app has no font manager to render its icon".into(),
            ))
        }
    }

    // Drain the app-level sources into the headless window: tray clicks, the
    // notifications a tray utility posts, its summon hotkey. The stub is the
    // only window such an app has, so no target has to be picked. 33ms
    // matches the windowed path's timer.
    let headless_ptr: *mut HeadlessWindow = &mut headless;
    let drain = block2::RcBlock::new(
        move |_timer: core::ptr::NonNull<objc2_foundation::NSTimer>| {
            // Safe: single-threaded main-loop timer, and `headless` outlives the
            // run loop below (it is dropped only after `app.run()` returns).
            let window = unsafe { &mut *headless_ptr };
            // No visible window to repaint.
            let _ = crate::desktop::app_events::deliver_to(window);
            // A tray utility's summon hotkey: same stub window, same reason.
            let _ = crate::desktop::global_hotkey::pump_headless(window);
        },
    );
    let _timer: objc2::rc::Retained<objc2_foundation::NSTimer> = unsafe {
        objc2::msg_send![
            objc2::class!(NSTimer),
            scheduledTimerWithTimeInterval: 0.033f64,
            repeats: true,
            block: &*drain
        ]
    };

    log_info!(
        LogCategory::EventLoop,
        "[tray-only] no window; entering NSApplication run loop"
    );
    unsafe { app.run() };
    Ok(())
}

/// `std::process::exit`, with an instrumented build's PGO counters written
/// first (`azul_layout::pgo`): written by the exit handler they race the
/// threads still running, and came out truncated.
pub(crate) fn exit_dumping_profile(code: i32) -> ! {
    let _ = azul_layout::pgo::dump_profile();
    std::process::exit(code)
}

/// Ends the process once the workers of its closed windows have finished. Every worker was told
/// to stop when its window closed (`StoppingWorkers::stop_all`, which waits for none); each one
/// gets up to `EXIT_WORKER_GRACE` since then to take down what it holds (a video decoder destroys
/// its Vulkan session, a capture closes its device) before `exit` runs the destructors of the
/// libraries it calls into. One that never finishes is named on stderr and the process ends
/// without it. Every shell ends the process through here, with the app's list
/// (`SharedUndoManager::services().stopping_workers`).
pub(crate) fn exit_after_workers(
    code: i32,
    workers: &azul_layout::managers::thread_owner::StoppingWorkers,
) -> ! {
    workers.join_all();
    exit_dumping_profile(code)
}

/// How long the debug server's thread gets to see its shutdown signal (it
/// polls every 10 ms) before the process exits without it - it may be blocked
/// on a client that never reads.
#[cfg(feature = "debug-server")]
const DEBUG_SERVER_STOP_GRACE: std::time::Duration = std::time::Duration::from_secs(1);

/// How long a worker that asked a run loop to end the process waits for it
/// before ending it itself (a loop that died, or one stuck in a callback).
#[cfg(any(feature = "debug-server", feature = "e2e-scripting"))]
const EXIT_REQUEST_GRACE: std::time::Duration = std::time::Duration::from_secs(10);

/// Stops the debug server, dumps profiling data, and exits from the UI thread once all
/// window worker threads have been joined (so `atexit` handlers do not race live threads).
pub(crate) fn exit_from_ui_thread(
    code: i32,
    workers: &azul_layout::managers::thread_owner::StoppingWorkers,
) -> ! {
    #[cfg(feature = "debug-server")]
    if let Some(server) = debug_server::get_debug_server() {
        let _ = server.shutdown_tx.send(());
        let handle = server
            .thread_handle
            .lock()
            .ok()
            .and_then(|mut slot| slot.take());
        if let Some(handle) = handle {
            let deadline = std::time::Instant::now() + DEBUG_SERVER_STOP_GRACE;
            while !handle.is_finished() && std::time::Instant::now() < deadline {
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            if handle.is_finished() {
                let _ = handle.join();
            }
        }
    }
    exit_after_workers(code, workers)
}

/// Requests process exit from a worker thread via the UI run loop (`common::process_exit`),
/// falling back to a direct exit after a grace period if no loop services the request.
#[cfg(any(feature = "debug-server", feature = "e2e-scripting"))]
fn end_process_from_worker(code: i32) -> ! {
    use super::common::process_exit::EXIT_REQUEST;
    if EXIT_REQUEST.worker_must_exit_itself() {
        exit_dumping_profile(code);
    }
    EXIT_REQUEST.request(code);
    // Wake the loop now instead of at its next poll.
    azul_layout::e2e::announce_debug_request();
    std::thread::sleep(EXIT_REQUEST_GRACE);
    eprintln!(
        "[azul] the run loop did not end the process within {} s of the exit request - \
         exiting from the worker thread",
        EXIT_REQUEST_GRACE.as_secs()
    );
    exit_dumping_profile(code)
}
