//! Environment variable configuration for shells and app startup.
//!
//! [`ShellSettings::from_lookup`] reads exclusively from an injected `&dyn EnvSource` (constructed
//! once from [`crate::env::ProcessEnv`] in [`super::app_settings::AppSettings`]). [`ShellSettings::default`]
//! reflects an empty environment for tests and embedders.

use azul_css::env::EnvSource;

/// `AZ_BACKEND`: the windowing or render backend, as typed.
const BACKEND: &str = "AZ_BACKEND";
/// `AZUL_HEADLESS`: `1` is another way to write `AZ_BACKEND=headless` ([`WithAliases`]).
const HEADLESS_ALIAS: &str = "AZUL_HEADLESS";
/// `AZ_WINDOW`: the windowing system (`x11`, `wayland`, `auto`), as typed.
const WINDOW: &str = "AZ_WINDOW";
/// `AZ_E2E`: the script (a file or a directory) of an end-to-end run.
const E2E: &str = "AZ_E2E";
/// `CI`: every build server sets it (GitHub, GitLab and others). Nobody sits at such a machine ([`ShellSettings::unattended`]).
const CI: &str = "CI";
/// `AZ_LOG_STDERR`: `0`, `off`, `false`, `no` or `none` switch the stderr copy of the log off.
const LOG_STDERR: &str = "AZ_LOG_STDERR";
/// `AZ_LOG_FILE`: the file the log is written to.
const LOG_FILE: &str = "AZ_LOG_FILE";
/// `NO_COLOR` (https://no-color.org/): disable ANSI colors in the built-in stderr logger.
const NO_COLOR: &str = "NO_COLOR";
/// `AZ_E2E_RUNTIME`: the JavaScript runtime of the embedded web end-to-end runner.
const E2E_RUNTIME: &str = "AZ_E2E_RUNTIME";
/// `AZ_E2E_TEST`: the scenario file of a scripted resize / tick test run.
const E2E_TEST: &str = "AZ_E2E_TEST";
/// `AZ_EXIT_SUCCESS_AFTER_FRAME_RENDER`: exit 0 after the first rendered frame.
const EXIT_AFTER_FIRST_FRAME: &str = "AZ_EXIT_SUCCESS_AFTER_FRAME_RENDER";
/// `AZ_HEADLESS_SNAPSHOT_PATH`: write the first rendered frame of a headless run as a PNG.
const HEADLESS_SNAPSHOT_PATH: &str = "AZ_HEADLESS_SNAPSHOT_PATH";
/// `AZ_HIT_DEBUG`: trace the hit tests and the focus-out button clears.
const HIT_DEBUG: &str = "AZ_HIT_DEBUG";
/// `AZ_FOCUS_TRACE`: one line per focus or popup decision.
const FOCUS_TRACE: &str = "AZ_FOCUS_TRACE";
/// `AZ_RECONCILE_DEBUG`: name the nodes a reconcile could not match.
const RECONCILE_DEBUG: &str = "AZ_RECONCILE_DEBUG";
/// `AZ_LAYOUT_TRACE`: with the debug server, a line per node of a layout pass.
const LAYOUT_TRACE: &str = "AZ_LAYOUT_TRACE";
/// `AZ_VALIDATE`: the window-state validation gate (always on in debug builds).
const VALIDATE: &str = "AZ_VALIDATE";
/// `AZ_NATIVE_BACKBUFFER`: `0` selects the legacy pixmap-and-copy present.
const NATIVE_BACKBUFFER: &str = "AZ_NATIVE_BACKBUFFER";
/// `AZ_DUMP_PRESENT`: report whether the Android present is partial or full.
const DUMP_PRESENT: &str = "AZ_DUMP_PRESENT";
/// `AZ_PRESENT`: the variable `adb shell setprop debug.az.present 1` is on Android (the property
/// is older than the variable's name): set to anything that is not empty, `0` or `false`, it asks
/// for [`DUMP_PRESENT`] too.
const PRESENT: &str = "AZ_PRESENT";
/// `AZ_PACE_TRACE`: the frame-pacing timeline of the macOS shell.
const PACE_TRACE: &str = "AZ_PACE_TRACE";
/// `AZ_CPU_PRESENT`: how the macOS CPU view presents (`bitmap`, `twice`, `layer`).
const CPU_PRESENT: &str = "AZ_CPU_PRESENT";
/// `AZ_KEEP_CACHES_MINIMIZED`: a window nobody sees keeps its caches.
const KEEP_CACHES_MINIMIZED: &str = "AZ_KEEP_CACHES_MINIMIZED";
/// `AZ_HALO_RELEASE`: `lists` keeps the halo pictures the display lists paint.
const HALO_RELEASE: &str = "AZ_HALO_RELEASE";
/// `AZ_A11Y_EAGER`: the macOS accessibility tree is built after every layout.
const A11Y_EAGER: &str = "AZ_A11Y_EAGER";
/// `AZ_CURSOR_SET_ALWAYS`: the macOS shell sets the cursor on every call.
const CURSOR_SET_ALWAYS: &str = "AZ_CURSOR_SET_ALWAYS";
/// `AZ_TELEMETRY_CHANNEL`: the release channel label of the telemetry meta.
const TELEMETRY_CHANNEL: &str = "AZ_TELEMETRY_CHANNEL";
/// `AZ_DUMP_SYSTEM_STYLE`: print what the desktop detection found.
const DUMP_SYSTEM_STYLE: &str = "AZ_DUMP_SYSTEM_STYLE";
/// `AZ_STARTUP`: record the startup timeline ([`crate::desktop::startup_timeline`]) and print it at
/// the first present.
const STARTUP: &str = "AZ_STARTUP";

/// `AZ_SOUNDS`: `off` records the system sounds the app asks for and plays none, `log` prints one
/// line per request ([`SoundsMode`]).
const SOUNDS: &str = "AZ_SOUNDS";

/// `AZ_MAX_CLIPBOARD_TEXT`: how much text one paste or one read of the system clipboard takes, in
/// bytes (a `k`, `m` or `g` after the number counts KiB, MiB and GiB; `0` takes it all); the default
/// is 16 MiB ([`clipboard_text_limit_from_value`]).
const MAX_CLIPBOARD_TEXT: &str = azul_layout::settings::window::MAX_CLIPBOARD_TEXT_VAR;

/// The channel the telemetry reports when the environment names none.
const DEFAULT_TELEMETRY_CHANNEL: &str = "default";

/// What the shell does with the system sounds the app asks for (`AZ_SOUNDS`).
#[derive(Debug, Copy, Clone, PartialEq, Eq, Default)]
pub enum SoundsMode {
    /// Play them (the default).
    #[default]
    On,
    /// Play them and print one line per request, played or not, with its route and the reason it
    /// did not play (`AZ_SOUNDS=log`).
    Log,
    /// Record them and play none, also in a window that could (screen recordings, a CI machine
    /// with a display: `AZ_SOUNDS=off`).
    Off,
}

/// Parses `AZ_SOUNDS` (`off`/`0`/`false`/`no`/`none` -> `Off`, `log` -> `Log`, otherwise `On`).
#[must_use]
pub fn sounds_from_value(value: Option<&str>) -> SoundsMode {
    match value.map(|v| v.trim().to_ascii_lowercase()).as_deref() {
        Some("off" | "0" | "false" | "no" | "none") => SoundsMode::Off,
        Some("log") => SoundsMode::Log,
        _ => SoundsMode::On,
    }
}

/// Parses `AZ_MAX_CLIPBOARD_TEXT`: bytes with an optional `k`, `m` or `g` (KiB, MiB, GiB), `0` or `unlimited`
/// takes all the text, the default is 16 MiB: the parser of every limit of text
/// ([`azul_layout::settings::window::text_limit_from_value`]).
#[must_use]
pub fn clipboard_text_limit_from_value(value: Option<&str>) -> usize {
    azul_layout::settings::window::text_limit_from_value(value)
}

/// Metadata for an environment knob whose implementing Cargo feature is disabled in this build.
struct GatedKnob {
    /// The variable.
    name: &'static str,
    /// Whether this build has the feature that implements it.
    compiled: bool,
    /// The feature.
    feature: &'static str,
    /// What to build to get it back.
    how: &'static str,
}

/// Whether a script or the debug server can drive this build: the libraries of developers and tests, not the one that ships. Such a
/// build can also write a picture of a window into a file that a variable names.
const SCRIPTING: bool = cfg!(any(feature = "debug-server", feature = "e2e-scripting"));

/// The picture file of a headless run (`AZ_HEADLESS_SNAPSHOT_PATH`), for a build that a script can drive (`scripting`) or not. The
/// library that ships takes none: a variable in a shell profile would write what the window shows, a mail for example, to that file.
fn headless_snapshot_path(scripting: bool, env: &dyn EnvSource) -> Option<String> {
    if !scripting {
        return None;
    }
    env.var(HEADLESS_SNAPSHOT_PATH)
}

/// Feature-gated knobs checked via `cfg!` (not `#[cfg]`) so every entry stays evaluated across builds.
fn gated_knobs() -> [GatedKnob; 7] {
    [
        GatedKnob {
            name: E2E,
            compiled: SCRIPTING,
            feature: "debug-server",
            how: "cargo build -p azul-dll --features build-dll,debug-server",
        },
        GatedKnob {
            name: "AZ_DEBUG",
            compiled: SCRIPTING,
            feature: "debug-server",
            how: "cargo build -p azul-dll --features build-dll,debug-server",
        },
        // The deterministic resize/tick scenario runner (common/e2e_test.rs). Without `e2e-test`
        // BOTH run.rs hooks are compiled out and the whole module does not exist: the app just
        // opens its normal window.
        GatedKnob {
            name: E2E_TEST,
            compiled: cfg!(feature = "e2e-test"),
            feature: "e2e-test",
            how: "cargo build -p azul-dll --features build-dll,e2e-test",
        },
        // First-frame PNG snapshot (headless/mod.rs). `debug-server` and `e2e-scripting` bring the
        // software renderer that paints it.
        GatedKnob {
            name: HEADLESS_SNAPSHOT_PATH,
            compiled: SCRIPTING,
            feature: "debug-server",
            how: "cargo build -p azul-dll --features build-dll,debug-server",
        },
        // Per-frame PNGs and display lists out of CpuBackend::render_frame
        // (`azul_layout::settings::render::CAN_DUMP`): the same two features.
        GatedKnob {
            name: "AZ_DUMP_FRAME_DIR",
            compiled: SCRIPTING,
            feature: "debug-server",
            how: "cargo build -p azul-dll --features build-dll,debug-server",
        },
        GatedKnob {
            name: "AZ_DUMP_DL_DIR",
            compiled: SCRIPTING,
            feature: "debug-server",
            how: "cargo build -p azul-dll --features build-dll,debug-server",
        },
        // Layout profiling (`azul-layout`'s `probe` feature, enabled by `_internal_deps`). Uses
        // `Probe::enabled()` because `azul-dll` has no `probe` feature of its own for `cfg!`.
        GatedKnob {
            name: "AZ_PROFILE",
            compiled: azul_layout::probe::Probe::enabled(),
            feature: "probe",
            how: "cargo build -p azul-dll --features build-dll,azul-layout/probe",
        },
    ]
}

/// A knob set in the environment that this build cannot honour.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InertKnob {
    /// The variable.
    pub name: &'static str,
    /// The cargo feature that implements it.
    pub feature: &'static str,
    /// What to build to get it back.
    pub how: &'static str,
}

/// Parses `AZ_VALIDATE`: `false` when unset, empty, or negative (`0`/`off`/`false`/`no`/`none`), else `true`.
#[must_use]
pub fn validation_from_value(value: Option<&str>) -> bool {
    match value {
        None => false,
        Some(v) => {
            let v = v.trim().to_ascii_lowercase();
            !matches!(v.as_str(), "" | "0" | "off" | "false" | "no" | "none")
        }
    }
}

/// Parses `AZ_STARTUP` with the same boolean rules as [`validation_from_value`].
#[must_use]
pub fn startup_from_value(value: Option<&str>) -> bool {
    validation_from_value(value)
}

/// The settings of the app start and of the platform shells.
// Each flag is its own switch of a debugging session: a set of enums would only rename them.
#[allow(clippy::struct_excessive_bools)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShellSettings {
    /// `AZ_BACKEND` value (`cpu`, `gpu`, `auto`, `headless`, `web://..`, or `x11`/`wayland`), or `None` if unset/non-UTF-8.
    pub backend: Option<String>,
    /// `AZ_WINDOW` as typed: the windowing system (`x11`, `wayland`, `auto`). `None` when it is
    /// unset or not UTF-8.
    pub window: Option<String>,
    /// `AZ_E2E`: the script (a file, or a directory of them) of an end-to-end run; `None` when it
    /// is unset, empty or not UTF-8.
    pub e2e_script: Option<String>,
    /// True when `AZ_E2E` is set; suppresses interactive dialogs such as the fatal-panic modal.
    pub e2e_run: bool,
    /// `CI` is set and neither empty, `0` nor `false`: the app runs on a build server.
    pub build_server: bool,
    /// `AZ_E2E_TEST`: the scenario file of a scripted resize / tick test run; `None` when it is
    /// unset, empty or not UTF-8.
    pub e2e_scenario: Option<String>,
    /// `AZ_E2E_RUNTIME`: JS runtime binary (`node`, `bun`, or `deno`) for embedded web E2E runs.
    pub e2e_runtime: Option<String>,
    /// `AZ_EXIT_SUCCESS_AFTER_FRAME_RENDER` is set (to a UTF-8 value): the shell exits with 0
    /// after the first rendered frame.
    pub exit_after_first_frame: bool,
    /// `AZ_HEADLESS_SNAPSHOT_PATH`: the PNG the first rendered frame of a headless run is written
    /// to; `None` when it is unset or not UTF-8, and in a build without [`SCRIPTING`].
    pub headless_snapshot_path: Option<String>,
    /// `NO_COLOR` is set: disable ANSI colors in the built-in stderr logger.
    pub no_color: bool,
    /// `RUST_LOG` when `AZ_LOG` is unset: which targets the built-in stderr logger prints, and from
    /// which level.
    pub rust_log: Option<azul_core::rust_log::RustLog>,
    /// `AZ_LOG_STDERR` is negative (`0`, `off`, `false`, `no`, `none`): suppress stderr logging even with the debug server active.
    pub log_stderr_off: bool,
    /// `AZ_LOG_FILE`: the file the log gate writes every record to; `None` when it is unset or
    /// not UTF-8.
    pub log_file: Option<String>,
    /// `AZ_HIT_DEBUG` is set (to a UTF-8 value): trace every hit test.
    pub hit_debug: bool,
    /// `AZ_FOCUS_TRACE` is set (to a UTF-8 value): one line per focus or popup decision.
    pub focus_trace: bool,
    /// `AZ_RECONCILE_DEBUG` is set (to anything): name the nodes a reconcile could not match.
    pub reconcile_debug: bool,
    /// `AZ_LAYOUT_TRACE` is set, not empty and not `0`: with the debug server, the layout pass
    /// collects a line per node.
    pub layout_trace: bool,
    /// `AZ_VALIDATE` turns the window-state validation gate on ([`validation_from_value`]); a
    /// debug build validates whatever it says ([`ShellSettings::validation_enabled`]).
    pub validate: bool,
    /// The CPU present goes through the native back buffer. On unless `AZ_NATIVE_BACKBUFFER=0`.
    pub native_backbuffer: bool,
    /// `AZ_DUMP_PRESENT` is set (to anything), or `AZ_PRESENT` (the Android property
    /// `debug.az.present`) is neither empty, `0` nor `false`: the Android shell reports whether a
    /// present is partial or full.
    pub dump_present: bool,
    /// `AZ_PACE_TRACE` is set (to anything): the macOS shell prints the timeline of its
    /// frame-pacing pipeline (display-link fire, dirty-marking, `drawRect:`, redraw requests).
    pub pace_trace: bool,
    /// `AZ_CPU_PRESENT` as typed (`bitmap,twice,layer`, parsed by the macOS shell): how the CPU
    /// view presents. `None` when it is unset or not UTF-8.
    pub cpu_present: Option<String>,
    /// `AZ_KEEP_CACHES_MINIMIZED` is set and not `0`: a window nobody sees (the Dock, Cmd-H,
    /// memory pressure) keeps its caches.
    pub keep_caches_minimized: bool,
    /// A window nobody sees gives back the text halo pictures its display lists paint too. On
    /// unless `AZ_HALO_RELEASE=lists`.
    pub halo_release_full: bool,
    /// `AZ_A11Y_EAGER` as typed: when it is set and not `0` the macOS accessibility tree is built
    /// after every layout. `None` when it is unset or not UTF-8.
    pub a11y_eager: Option<String>,
    /// `AZ_CURSOR_SET_ALWAYS` is set and not `0`: the macOS shell sends `-[NSCursor set]` on
    /// every call, as it did before audit A6-12.
    pub cursor_set_always: bool,
    /// `AZ_TELEMETRY_CHANNEL`: the release channel label of the telemetry meta; `default` when
    /// the variable is unset.
    pub telemetry_channel: String,
    /// `AZ_DUMP_SYSTEM_STYLE=1`: print what the desktop detection found.
    pub dump_system_style: bool,
    /// `AZ_STARTUP` is on ([`startup_from_value`]): the app records the startup timeline and prints
    /// it at the first present (on Android `adb shell setprop debug.az.startup 1`).
    pub startup_timeline: bool,
    /// `AZ_SOUNDS` ([`sounds_from_value`]): what the shell does with the system sounds the app
    /// asks for.
    pub sounds: SoundsMode,
    /// `AZ_MAX_CLIPBOARD_TEXT` ([`clipboard_text_limit_from_value`]): how many bytes of text one
    /// paste or one read of the system clipboard takes; `0` takes it all. The default is 16 MiB.
    pub max_clipboard_text: usize,
    /// The names of the knobs of [`gated_knobs`] that are set to something that is not empty.
    gated_knobs_set: Vec<&'static str>,
}

/// The environment with the second names of a variable resolved: where `AZ_BACKEND` is unset, a true
/// `AZUL_HEADLESS` (as [`validation_from_value`] reads it) answers `headless` for it. Every group of
/// [`AppSettings`](super::app_settings::AppSettings) reads through it.
pub struct WithAliases<'a>(pub &'a dyn EnvSource);

impl WithAliases<'_> {
    fn alias(&self, name: &str) -> Option<&'static str> {
        (name == BACKEND
            && !self.0.is_set(BACKEND)
            && validation_from_value(self.0.var(HEADLESS_ALIAS).as_deref()))
        .then_some("headless")
    }
}

impl EnvSource for WithAliases<'_> {
    fn var(&self, name: &str) -> Option<String> {
        self.alias(name).map(str::to_owned).or_else(|| self.0.var(name))
    }

    fn var_os(&self, name: &str) -> Option<std::ffi::OsString> {
        self.alias(name).map(std::ffi::OsString::from).or_else(|| self.0.var_os(name))
    }
}

impl ShellSettings {
    /// Builds [`ShellSettings`] from `env` (an empty source produces [`ShellSettings::default`]).
    #[must_use]
    pub fn from_lookup(env: &dyn EnvSource) -> Self {
        let env: &dyn EnvSource = &WithAliases(env);
        let not_empty = |name: &str| env.var(name).filter(|value| !value.is_empty());
        Self {
            backend: env.var(BACKEND),
            window: env.var(WINDOW),
            e2e_script: not_empty(E2E),
            e2e_run: env.is_set(E2E),
            build_server: not_empty(CI).is_some_and(|v| v != "0" && v != "false"),
            e2e_scenario: not_empty(E2E_TEST),
            e2e_runtime: not_empty(E2E_RUNTIME),
            exit_after_first_frame: env.var(EXIT_AFTER_FIRST_FRAME).is_some(),
            headless_snapshot_path: headless_snapshot_path(SCRIPTING, env),
            no_color: env.is_set(NO_COLOR),
            rust_log: azul_core::rust_log::RustLog::from_lookup(env),
            log_stderr_off: env.var(LOG_STDERR).is_some_and(|v| {
                matches!(
                    v.trim().to_ascii_lowercase().as_str(),
                    "0" | "off" | "false" | "no" | "none"
                )
            }),
            log_file: env.var(LOG_FILE),
            hit_debug: env.var(HIT_DEBUG).is_some(),
            focus_trace: env.var(FOCUS_TRACE).is_some(),
            reconcile_debug: env.is_set(RECONCILE_DEBUG),
            layout_trace: env
                .var_os(LAYOUT_TRACE)
                .is_some_and(|v| !v.is_empty() && v != "0"),
            validate: validation_from_value(env.var(VALIDATE).as_deref()),
            native_backbuffer: !env.var(NATIVE_BACKBUFFER).is_some_and(|v| v == "0"),
            dump_present: env.is_set(DUMP_PRESENT)
                || env
                    .var(PRESENT)
                    .is_some_and(|v| !v.is_empty() && v != "0" && v != "false"),
            pace_trace: env.is_set(PACE_TRACE),
            cpu_present: env.var(CPU_PRESENT),
            keep_caches_minimized: env.var_os(KEEP_CACHES_MINIMIZED).is_some_and(|v| v != "0"),
            halo_release_full: !env.var(HALO_RELEASE).is_some_and(|v| v == "lists"),
            a11y_eager: env.var(A11Y_EAGER),
            cursor_set_always: env.var_os(CURSOR_SET_ALWAYS).is_some_and(|v| v != "0"),
            telemetry_channel: env
                .var(TELEMETRY_CHANNEL)
                .unwrap_or_else(|| DEFAULT_TELEMETRY_CHANNEL.to_owned()),
            dump_system_style: env.var(DUMP_SYSTEM_STYLE).as_deref() == Some("1"),
            startup_timeline: startup_from_value(env.var(STARTUP).as_deref()),
            sounds: sounds_from_value(env.var(SOUNDS).as_deref()),
            max_clipboard_text: clipboard_text_limit_from_value(env.var(MAX_CLIPBOARD_TEXT).as_deref()),
            gated_knobs_set: gated_knobs()
                .iter()
                .filter(|knob| not_empty(knob.name).is_some())
                .map(|knob| knob.name)
                .collect(),
        }
    }

    /// Whether the window-state validation gate is on: always in a debug build, in a release
    /// build only when `AZ_VALIDATE` asked for it.
    #[must_use]
    pub const fn validation_enabled(&self) -> bool {
        cfg!(debug_assertions) || self.validate
    }

    /// True when nobody is there to close a dialog: a scripted run (`AZ_E2E`), a build server (`CI`), no window at all
    /// (`AZ_BACKEND=headless`) or an app that a browser shows (`AZ_BACKEND=web://..`). The message box of a panic or of a failed
    /// start would hold the job until its time is over.
    #[must_use]
    pub fn unattended(&self) -> bool {
        self.e2e_run
            || self.build_server
            || self
                .backend
                .as_deref()
                .is_some_and(|backend| backend.trim_start().starts_with("web://"))
            || crate::desktop::shell2::common::compositor::AzBackend::headless_selected_by(
                self.backend.as_deref(),
            )
    }

    /// Returns environment knobs set by the caller whose Cargo features are compiled out in this build.
    #[must_use]
    pub fn inert_knobs(&self) -> Vec<InertKnob> {
        gated_knobs()
            .into_iter()
            .filter(|knob| !knob.compiled && self.gated_knobs_set.contains(&knob.name))
            .map(|knob| InertKnob {
                name: knob.name,
                feature: knob.feature,
                how: knob.how,
            })
            .collect()
    }
}

impl Default for ShellSettings {
    /// The empty environment's.
    fn default() -> Self {
        Self::from_lookup(&azul_css::env::NoEnv)
    }
}

#[cfg(test)]
#[path = "shell_settings_test.rs"]
mod tests;
