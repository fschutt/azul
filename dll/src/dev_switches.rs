//! Which variables of ours a library that ships listens to, and `AZ_DEV`: one variable for all switches of the engine's developers.
//!
//! The engine has about a hundred switches that help to find a fault: a trace, a cache that stays off, a picture of every frame in
//! a folder. A person who uses an app has no window that shows them, so a line in a shell profile could change an app without a word
//! about it. A library that ships therefore listens to the names in [`OPEN`] only. Everything else that begins with `AZ_` is a switch
//! for developers, and [`ProcessEnv`](crate::env::ProcessEnv) answers for it from `AZ_DEV`, in a build that a script can drive
//! ([`Build::Scripted`]).
//!
//! ```text
//! AZ_DEV="scroll-debug cpu-threads=1 overlay=hit-test,overdraw"
//! ```
//!
//! The words are separated by blanks. A word is the name the settings ask for, in small letters and without `AZ_`: `scroll-debug`
//! answers for `AZ_SCROLL_DEBUG`. A word without a value means `1`.
//!
//! A new variable starts closed. It becomes a switch with a row in [`SWITCHES`], or a variable for everybody with a row in [`OPEN`]
//! that says why. `libs/srcgate/tests/dev_switches_gate.rs` reports a name that has no row.

use std::collections::BTreeMap;

/// The variable with the switches.
pub const DEV: &str = "AZ_DEV";

/// The two kinds of build.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Build {
    /// A script or the debug server can drive it: the libraries of developers and tests. `AZ_DEV` counts.
    Scripted,
    /// The library that ships.
    Shipped,
}

impl Build {
    /// This build.
    pub const THIS: Self = if cfg!(any(feature = "debug-server", feature = "e2e-scripting")) { Self::Scripted } else { Self::Shipped };
}

/// Why a library that ships listens to a variable.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Why {
    /// A person or an administrator chooses it for all programs: the look, the backend, a limit.
    Choice,
    /// It reports what the library does: a log, the time a part takes, the memory. The checks on a phone read these reports from the app
    /// that ships.
    Report,
    /// Another part of ours hands it over: the Java shell of Android, the packer.
    HandedOver,
    /// The code that reads it comes with this cargo feature, and no library that ships has the feature. Example: `AZ_KEYRING` needs
    /// `test-hooks`. `dll/tests/run_mode_gate.rs` compares these features with the features of `dist`.
    Feature(&'static str),
}

/// A variable that is asked in every build.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Open {
    /// Its name.
    pub name: &'static str,
    /// Why it is open.
    pub why: Why,
}

const fn open(name: &'static str, why: Why) -> Open {
    Open { name, why }
}

/// The variables that a library that ships listens to. The pins of the accessibility options (`AZ_A11Y_BOLD_TEXT`) are open too, see
/// [`door`].
pub static OPEN: &[Open] = &[
    open("AZ_AUTH_SESSION_REDIRECT", Why::Feature("test-hooks")),
    open("AZ_BACKEND", Why::Choice),
    open("AZ_BATTERY_STATE_FILE", Why::Feature("test-hooks")),
    open("AZ_CRASH_DUMP", Why::HandedOver),
    open("AZ_DEBUG", Why::Feature("debug-server")),
    open("AZ_DEBUG_KEY", Why::Feature("debug-server")),
    open("AZ_DESKTOP_STATE_FILE", Why::Feature("test-hooks")),
    open(DEV, Why::Feature("e2e-scripting")),
    open("AZ_DUMP_PRESENT", Why::Report),
    open("AZ_E2E", Why::Feature("e2e-scripting")),
    open("AZ_E2E_ALLOW_HTTP", Why::Feature("e2e-scripting")),
    open("AZ_E2E_DATA_DIR", Why::Feature("e2e-scripting")),
    open("AZ_E2E_DUMP", Why::Feature("e2e-scripting")),
    open("AZ_E2E_FILE_READ_CAP", Why::Feature("e2e-scripting")),
    open("AZ_E2E_INTERFACE", Why::Feature("e2e-scripting")),
    open("AZ_E2E_RECORD", Why::Feature("e2e-scripting")),
    open("AZ_E2E_RUNTIME", Why::Feature("web-e2e-runner")),
    open("AZ_E2E_SHOT_DIR", Why::Feature("e2e-scripting")),
    open("AZ_E2E_TEST", Why::Feature("e2e-test")),
    open("AZ_EXIT_SUCCESS_AFTER_FRAME_RENDER", Why::Report),
    open("AZ_GPU_FAIL", Why::Feature("test-hooks")),
    open("AZ_KEYRING", Why::Feature("test-hooks")),
    open("AZ_KEYRING_FILE", Why::Feature("test-hooks")),
    open("AZ_LIFTER", Why::HandedOver),
    open("AZ_LIFTER_STARTED", Why::HandedOver),
    open("AZ_LOG", Why::Report),
    open("AZ_LOG_FILE", Why::Report),
    open("AZ_LOG_STDERR", Why::Report),
    open("AZ_MAX_CLIPBOARD_TEXT", Why::Choice),
    open("AZ_MAX_TEXT_INPUT", Why::Choice),
    open("AZ_MAX_VIRTUAL_VIEW_EXTENT", Why::Choice),
    open("AZ_MODE", Why::Choice),
    open("AZ_NATURAL_SCROLL", Why::Choice),
    open("AZ_NETWORK_STATE_FILE", Why::Feature("test-hooks")),
    open("AZ_OBSERVE", Why::Choice),
    open("AZ_PROFILE", Why::Report),
    open("AZ_PROFILE_OUT", Why::Report),
    open("AZ_RECORD", Why::Feature("debug-server")),
    open("AZ_RICING", Why::Choice),
    open("AZ_SCREENSHOT_SHADOW", Why::Choice),
    open("AZ_SOUNDS", Why::Choice),
    open("AZ_SPEECH_HEARD", Why::Feature("test-hooks")),
    open("AZ_SPEECH_LOG", Why::Feature("test-hooks")),
    open("AZ_SPEECH_MODEL_DOWNLOAD", Why::Choice),
    open("AZ_SPEECH_OFFLINE", Why::Choice),
    open("AZ_SPEECH_SCRIPT", Why::Feature("test-hooks")),
    open("AZ_STARTUP", Why::Report),
    open("AZ_SUPPRESS", Why::Report),
    open("AZ_SYNTHETIC_DEVICES", Why::Feature("e2e-scripting")),
    open("AZ_SYSTEM_LANGUAGE", Why::HandedOver),
    open("AZ_TELEMETRY", Why::Choice),
    open("AZ_TELEMETRY_CHANNEL", Why::Choice),
    open("AZ_TELEMETRY_CLIENT_ID", Why::Choice),
    open("AZ_TELEMETRY_ENDPOINT", Why::Choice),
    open("AZ_TELEMETRY_FLUSH_SECS", Why::Choice),
    open("AZ_TELEMETRY_TOKEN", Why::Choice),
    open("AZ_TEXT_AA", Why::Choice),
    open("AZ_THEME", Why::Choice),
    open("AZ_UPDATE_BUCKET", Why::Choice),
    open("AZ_WINDOW", Why::Choice),
];

/// The switches of `AZ_DEV`, each with what it does.
pub static SWITCHES: &[(&str, &str)] = &[
    ("a11y-eager", "macOS: build the accessibility tree after every layout"),
    ("act-debug", "say which default action a key starts"),
    ("anim-debug", "say what an animation patches"),
    ("bb-debug", "Wayland: say how a buffer is presented"),
    ("bb-probe", "Wayland: say the color of one pixel of each buffer; =X,Y"),
    ("blit-debug", "say what is copied from the last frame"),
    ("cascade-trace", "say what the passes of the cascade do"),
    ("check-abs-interior-reuse", "lay a reused positioned box out again and compare"),
    ("clip-debug", "say when a clip ends that never began"),
    ("cpu-full", "=layers: a full frame goes over the layers"),
    ("cpu-grid", "=0: no grid that finds the items of a band"),
    ("cpu-present", "macOS: how the CPU view presents; =bitmap,twice,layer"),
    ("cpu-retained-mb", "how much memory the kept pictures of groups take; =MB"),
    ("cpu-threads", "how many threads paint a frame; =N"),
    ("cpu-turned-text", "=group: turned text goes over a picture of its own"),
    ("cursor-set-always", "macOS: set the cursor on every call"),
    ("debug-damage", "say what each frame paints anew"),
    ("debug-fill", "fill what a frame paints anew with a color; =RRGGBBAA"),
    ("dense-text", "=0 or =verify: the dense form of laid out text off, or compared"),
    ("diff-first", "which fast ways a change may take; =NAME,NAME"),
    ("dl-diff-refine", "=0: damage in whole items"),
    ("dl-translate-moved-runs", "=0 or =verify: moved text is painted anew, or compared"),
    ("dump-dl-dir", "write the first display lists as JSON; =FOLDER"),
    ("dump-frame-dir", "write every frame as a picture; =FOLDER"),
    ("dump-scrollbar-os", "say what the system answers about scroll bars"),
    ("dump-system-style", "say what the detection of the desktop found"),
    ("eager-state-colors", "=0: colors of hover and focus are not computed ahead"),
    ("flat-widgets", "build the widgets with the flat builder"),
    ("focus-debug", "say what the focus manager does"),
    ("focus-trace", "say each decision about focus and popups"),
    ("font-fallback-debug", "say which font a character falls back to"),
    ("font-gc-trace", "say which fonts are let go"),
    ("halo-release", "=lists: keep the pictures of halos that display lists paint"),
    ("halo-slots", "=0: the picture of a halo takes a place of its own"),
    ("halo-stats", "say how many halos each scan drew and let go"),
    ("headless-snapshot-path", "write the first frame of a headless run as a picture; =FILE"),
    ("hint-light", "=0: letters go on whole pixels in both directions, as on Windows"),
    ("hit-debug", "say what each hit test finds"),
    ("keep-caches-minimized", "a window that nobody sees keeps its caches"),
    ("layout-trace", "one line for each node of a layout pass, in the debug server"),
    ("lcd-chroma-limit", "how much color a text edge may have; =0..255"),
    ("lcd-contrast", "the contrast of LCD text; =0..255"),
    ("lcd-coverage-gamma", "the gamma of LCD text; =0..255"),
    ("lcd-pretile", "=0: no tiles that are blended ahead"),
    ("malloc-trim", "Linux: give memory back to the system after a frame"),
    ("map-debug", "say what the map fetches"),
    ("map-stats", "count what the map renders and fetches"),
    ("move-in-place", "=0: a moved node is laid out again"),
    ("native-backbuffer", "=0: the old way to present, over a second copy"),
    ("no-abs-interior-reuse", "lay every positioned box out again"),
    ("no-dl-patch", "build every display list anew"),
    ("no-pace", "X11: draw as often as asked"),
    ("no-taffy-measure-journal", "measure again in every pass"),
    ("optical-size-steps", "=0: every optical size of a variable font is exact"),
    ("overlay", "draw over the window: hit-test, overdraw, tiles; =NAME,NAME"),
    ("pace-trace", "macOS: say when each frame was asked for and drawn"),
    ("paginate-trace", "say how pages break"),
    ("pagination-engine", "=tokens: the other engine for pages of a PDF"),
    ("patch-debug", "say what a patch of a display list does"),
    ("patch-verify", "build each patched display list anew too and compare"),
    ("patch-verify-dump", "write the two display lists that differ; =FOLDER"),
    ("present-verify", "Linux: compare what is on the screen with the frame"),
    ("probe-addr2line", "=0: the profiler names no function by its address"),
    ("recon-debug", "say which nodes a layout pass finds again"),
    ("reconcile-debug", "say how many nodes a new tree compares"),
    ("screencap-debug", "Linux: say each step of a screen capture"),
    ("screencap-start-timeout-secs", "Linux: how long the dialog for a screen capture may stay open; =N"),
    ("scroll-contract-trace", "say what a scroll asks and gets"),
    ("scroll-debug", "say what a scroll does"),
    ("t2-skip-restamp", "leave the numbers of shaped text as they are"),
    ("taffy-debug", "say what the flex and grid solver measures"),
    ("text-debug", "say which fonts a text comes to and how it flows"),
    ("text-hinting", "=0: no hinting"),
    ("text-subpixel", "=0: letters start on whole pixels"),
    ("trace-hit", "say each step of a hit test"),
    ("validate", "check the state of a window after each event"),
    ("video-framelog", "say when each frame of a video is shown"),
    ("vv-bar-trace", "say what the scroll bars of a virtual view do"),
    ("vv-reconcile-trace", "say which parts of a virtual view stay"),
    ("vv-trace", "one line each time a virtual view renders"),
    ("walk-gpu-values", "compare the values on the GPU in every frame"),
    ("walk-scroll-boxes", "look for the box that scrolls in every node"),
    ("wl-trace", "Wayland: say each event"),
    ("wr-atlas-size", "the size of the large textures; =512..4096"),
    ("wr-glyph-budget-mb", "how many letters the GPU keeps; =MB"),
    ("wr-hit-test", "hand the areas of hit tests to WebRender"),
    ("wr-hit-tester", "macOS: make WebRender's hit tester with the window"),
    ("wr-image-budget-mb", "how many pictures the GPU keeps; =MB"),
    ("wr-sync-scene", "wait for the scene in every frame"),
    ("wr-view-slice", "=0: a view has no layer of its own"),
    ("wr-zoom-tiles", "=0: a view is painted anew in every step of a zoom"),
    ("x11-shm", "=0: X11 without shared memory"),
];

/// Who answers for a variable.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Door {
    /// The environment, in every build.
    Open,
    /// `AZ_DEV`, in a build that a script can drive.
    Developers,
}

/// Who answers for the variable `name`. Names of others (`HOME`, `WAYLAND_DISPLAY`) are open, and so is the pin of each accessibility
/// option: a person who needs large text gets it everywhere.
#[must_use]
pub fn door(name: &str) -> Door {
    let pin = |option: &str| azul_css::accessibility::PREFERENCE_FIELDS.iter().any(|field| field.eq_ignore_ascii_case(option));
    if !name.starts_with("AZ_") || name.strip_prefix("AZ_A11Y_").is_some_and(pin) || OPEN.iter().any(|open| open.name == name) {
        Door::Open
    } else {
        Door::Developers
    }
}

/// `scroll-debug` as the variable that the settings ask for: `AZ_SCROLL_DEBUG`.
#[must_use]
pub fn variable(word: &str) -> String {
    format!("AZ_{}", word.replace('-', "_").to_ascii_uppercase())
}

/// The switches that `AZ_DEV` turns on, by the variable each one answers for.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DevSwitches {
    on: BTreeMap<String, String>,
}

impl DevSwitches {
    /// The switches in the text of `AZ_DEV`. The library that ships takes none.
    #[must_use]
    pub fn parse(text: &str, build: Build) -> Self {
        match build {
            Build::Shipped => Self::default(),
            Build::Scripted => Self {
                on: words(text).map(|(word, value)| (variable(word), value.to_owned())).collect(),
            },
        }
    }

    /// What `AZ_DEV` says for the variable `name`: `cpu-threads=1` answers `1` for `AZ_CPU_THREADS`.
    #[must_use]
    pub fn value(&self, name: &str) -> Option<&str> {
        self.on.get(name).map(String::as_str)
    }
}

/// The words of `AZ_DEV`, each with its value.
fn words(text: &str) -> impl Iterator<Item = (&str, &str)> {
    text.split_whitespace().map(|word| word.split_once('=').unwrap_or((word, "1")))
}

/// What a person has to hear about the switches in the environment: a word of `AZ_DEV` (`text`) that is no switch, and a switch that
/// stands there as a variable of its own (`is_set`). Both have no effect, and a wrong measurement would be the way to find out.
#[must_use]
pub fn without_effect(text: &str, is_set: impl Fn(&str) -> bool, build: Build) -> Vec<String> {
    let mut told: Vec<String> = SWITCHES
        .iter()
        .map(|(word, _)| (*word, variable(word)))
        .filter(|(_, name)| is_set(name))
        .map(|(word, name)| format!("{name} has no effect. It is a switch for developers: {DEV}={word}, in a build with the cargo feature debug-server."))
        .collect();
    let unknown: Vec<&str> = match build {
        // `shell_settings::gated_knobs` says that the whole variable has no effect here.
        Build::Shipped => Vec::new(),
        Build::Scripted => words(text).map(|(word, _)| word).filter(|word| !SWITCHES.iter().any(|(known, _)| known == word)).collect(),
    };
    if !unknown.is_empty() {
        let known: Vec<String> = SWITCHES.iter().map(|(word, what)| format!("  {word}: {what}")).collect();
        told.push(format!("{DEV} has no switch {unknown:?}. The switches, separated by blanks:\n{}", known.join("\n")));
    }
    told
}

#[cfg(test)]
#[path = "dev_switches_test.rs"]
mod tests;
