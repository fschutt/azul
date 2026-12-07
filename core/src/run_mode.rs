//! Process-wide test hooks (`TestHooks`, `test_hooks()`, `install()`).
//!
//! Builds without the `test-hooks` cargo feature always observe `TestHooks::NONE` without
//! reading environment variables. When `test-hooks` is enabled, `dll` installs hooks once
//! at startup from `AZ_BACKEND=headless`, `AZ_E2E*`, `AZ_KEYRING*`, and
//! `AZ_AUTH_SESSION_REDIRECT` so consumers query `test_hooks()` instead of reading env vars.

use std::ffi::OsString;

use azul_css::env::EnvSource;

/// The variable that picks a test run's keyring: `system`, `file` or `memory`.
pub const KEYRING_CHOICE_VAR: &str = "AZ_KEYRING";

/// The variable naming the file that keeps a test stack's keyring instead of the system's.
pub const KEYRING_FILE_VAR: &str = "AZ_KEYRING_FILE";

/// The scenario file of a scripted test run (any value, an empty one too, makes the run a test
/// run for the stand-ins; the request mocks need a non-empty one).
pub const SCENARIO_VAR: &str = "AZ_E2E_TEST";

/// The script of an end-to-end run (the request mocks need a non-empty one).
pub const SCRIPT_VAR: &str = "AZ_E2E";

/// The URL a test run's sign-in comes back to, with `{redirect_uri}`, `{state}` and
/// `{code_challenge}` replaced by the request's; `cancel` or `timeout` for those answers.
pub const FAKE_REDIRECT_VAR: &str = "AZ_AUTH_SESSION_REDIRECT";

/// The windowing choice. `headless` is a stand-in switch here and nowhere else.
const BACKEND_VAR: &str = "AZ_BACKEND";

/// The file a test's battery reading is taken from (read at every query, so a test drains it).
const BATTERY_STATE_FILE_VAR: &str = "AZ_BATTERY_STATE_FILE";

/// The file a test's network reading is taken from (read at every query).
const NETWORK_STATE_FILE_VAR: &str = "AZ_NETWORK_STATE_FILE";

/// The file that says a test's desktop (the app in front, the pointer, the lock; read at every query).
const DESKTOP_STATE_FILE_VAR: &str = "AZ_DESKTOP_STATE_FILE";

/// The file a test's utterances are appended to.
const SPEECH_LOG_VAR: &str = "AZ_SPEECH_LOG";

/// What a headless run hears, as text.
const SPEECH_HEARD_VAR: &str = "AZ_SPEECH_HEARD";

/// The file that scripts what a headless run's recognizers hear and refuse, call after call (a
/// JSON script: see the speech module's `script`).
const SPEECH_SCRIPT_VAR: &str = "AZ_SPEECH_SCRIPT";

/// The stages of a phone's GPU bring-up that fail on purpose (`context`, `surface:1`, `renderer:2,lost:1`).
const GPU_FAIL_VAR: &str = "AZ_GPU_FAIL";

/// Whether this build can have hooks at all: the cargo feature `test-hooks`. A shipped build
/// (`dist`) is built without it.
pub const AVAILABLE: bool = cfg!(feature = "test-hooks");

/// Independent test-run stand-in switches enabled by the `test-hooks` feature.
// Each field is one independent switch of a test: a state machine or a set of enums would only
// rename them.
#[allow(clippy::struct_excessive_bools)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TestHooks {
    /// `AZ_KEYRING` backend override (`system`, `file`, or `memory`, case-insensitive); ignored otherwise.
    pub keyring_choice: Option<OsString>,
    /// `AZ_KEYRING_FILE` as typed: the file that keeps the stand-in keyring (a blank name is
    /// none).
    pub keyring_file: Option<OsString>,
    /// The run never reaches the system keyring (a test on a developer's Mac would raise the
    /// keychain's prompts).
    pub keyring_headless: bool,
    /// A sign-in opens no browser and is answered by [`FAKE_REDIRECT_VAR`] (`fake_redirect`).
    pub fake_sign_in: bool,
    /// `AZ_AUTH_SESSION_REDIRECT` as typed; read only in a run with `fake_sign_in`.
    pub fake_redirect: Option<String>,
    /// `AZ_BATTERY_STATE_FILE` as typed: the switch file of a test's battery reading, meaningful
    /// in a run with `no_sensors` (a blank name is none).
    pub battery_state_file: Option<OsString>,
    /// `AZ_NETWORK_STATE_FILE` as typed: the switch file of a test's network reading, meaningful
    /// in a run with `no_sensors` (a blank name is none).
    pub network_state_file: Option<OsString>,
    /// `AZ_DESKTOP_STATE_FILE` as typed: the script of a test's desktop (the app in front, the
    /// pointer, the lock), meaningful in a run with `no_sensors` (a blank name is none).
    pub desktop_state_file: Option<OsString>,
    /// `AZ_SPEECH_LOG` as typed: the file a run with `no_speech` appends its utterances to (a
    /// blank name is none).
    pub speech_log: Option<OsString>,
    /// `AZ_SPEECH_HEARD` as text (a value that is not UTF-8 is none): what a run with `no_speech`
    /// hears.
    pub speech_heard: Option<String>,
    /// `AZ_SPEECH_SCRIPT` path to the JSON script used by `no_speech` runs for simulated
    /// recognizer outputs and delays; overrides `speech_heard` when both are set.
    pub speech_script: Option<OsString>,
    /// `AZ_GPU_FAIL` plan simulating GPU initialization failures or context loss
    /// (`<stage>`, `<stage>:<n>`, `lost`, comma-separated); does not enable other stand-ins.
    pub gpu_fail: Option<String>,
    /// `Url::open` skips launching an external opener and reports success.
    pub open_nothing: bool,
    /// The biometric prompt answers "unavailable" and shows no sheet. `presence::decide` of
    /// `AzDrive` runs the action of an unavailable sensor only when this is on.
    pub no_biometric: bool,
    /// The device-state readings (battery, network, power) are fixed values or a test's switch
    /// file, never the machine's own.
    pub no_sensors: bool,
    /// Speech output/input uses test logs and canned text instead of system audio.
    pub no_speech: bool,
    /// The request mock store (file dialogs, color pickers, HTTP) is armed by the environment.
    pub mocks: bool,
    /// A script drives the run (`AZ_E2E` or `AZ_E2E_TEST`, non-empty), rather than a bare
    /// headless launch: unmocked HTTP requests are refused unless a pattern allows them.
    pub scripted: bool,
}

impl Default for TestHooks {
    /// No hook: the empty environment's, and what every shipped build has.
    fn default() -> Self {
        Self::NONE
    }
}

impl TestHooks {
    /// No hook: what every shipped build has.
    pub const NONE: Self = Self {
        keyring_choice: None,
        keyring_file: None,
        keyring_headless: false,
        fake_sign_in: false,
        fake_redirect: None,
        battery_state_file: None,
        network_state_file: None,
        desktop_state_file: None,
        speech_log: None,
        speech_heard: None,
        speech_script: None,
        gpu_fail: None,
        open_nothing: false,
        no_biometric: false,
        no_sensors: false,
        no_speech: false,
        mocks: false,
        scripted: false,
    };

    /// All headless stand-ins enabled with no specific keyring or script options set.
    pub const HEADLESS: Self = Self {
        keyring_choice: None,
        keyring_file: None,
        keyring_headless: true,
        fake_sign_in: true,
        fake_redirect: None,
        battery_state_file: None,
        network_state_file: None,
        desktop_state_file: None,
        speech_log: None,
        speech_heard: None,
        speech_script: None,
        gpu_fail: None,
        open_nothing: true,
        no_biometric: true,
        no_sensors: true,
        no_speech: true,
        mocks: true,
        scripted: false,
    };

    /// The hooks a run asks for whose environment is `env` ([`Self::from_env`] over an
    /// [`EnvSource`]). A path keeps its bytes.
    #[must_use]
    pub fn from_lookup(env: &dyn EnvSource) -> Self {
        Self::from_env(&|name| env.var_os(name))
    }

    /// Derive [`TestHooks`] from an environment lookup function `var`.
    ///
    /// - `AZ_BACKEND=headless` or any `AZ_E2E_TEST` value enables all stand-ins and request mocks.
    /// - Non-empty `AZ_E2E` enables request mocks; non-empty `AZ_E2E` or `AZ_E2E_TEST` sets `scripted`.
    #[must_use]
    pub fn from_env(var: &dyn Fn(&str) -> Option<OsString>) -> Self {
        let non_empty = |name: &str| var(name).is_some_and(|value| !value.is_empty());
        let headless = var(BACKEND_VAR).is_some_and(|backend| backend == "headless");
        let stand_in = headless || var(SCENARIO_VAR).is_some();
        let scripted = non_empty(SCRIPT_VAR) || non_empty(SCENARIO_VAR);
        Self {
            keyring_choice: var(KEYRING_CHOICE_VAR),
            keyring_file: var(KEYRING_FILE_VAR),
            keyring_headless: stand_in,
            fake_sign_in: stand_in,
            fake_redirect: var(FAKE_REDIRECT_VAR).and_then(|value| value.into_string().ok()),
            battery_state_file: var(BATTERY_STATE_FILE_VAR),
            network_state_file: var(NETWORK_STATE_FILE_VAR),
            desktop_state_file: var(DESKTOP_STATE_FILE_VAR),
            speech_log: var(SPEECH_LOG_VAR),
            speech_heard: var(SPEECH_HEARD_VAR).and_then(|value| value.into_string().ok()),
            speech_script: var(SPEECH_SCRIPT_VAR),
            gpu_fail: var(GPU_FAIL_VAR).and_then(|value| value.into_string().ok()),
            open_nothing: stand_in,
            no_biometric: stand_in,
            no_sensors: stand_in,
            no_speech: stand_in,
            mocks: scripted || headless,
            scripted,
        }
    }
}

/// Binary marker embedded when `test-hooks` is compiled in via the `#[used]` static in [`test_hooks`].
///
/// Checked by `scripts/sign-release.sh` and `scripts/check_no_test_hooks.py` to reject accidental
/// release builds that pull in `test-hooks` via workspace feature unification.
pub const TEST_HOOKS_MARKER: &str =
    "AZLIN-BUILD-MARKER:test-hooks:libazul-reads-its-stand-ins-from-the-environment";

/// The marker in a test build's binary.
#[cfg(feature = "test-hooks")]
#[used]
static TEST_HOOKS_IN_THIS_BINARY: &str = TEST_HOOKS_MARKER;

/// The hooks of this process: what [`install`] put there in a build with the cargo feature
/// `test-hooks`, [`TestHooks::NONE`] before that.
#[cfg(feature = "test-hooks")]
#[must_use]
pub fn test_hooks() -> &'static TestHooks {
    // Keep the marker referenced so the linker preserves it whenever hooks are queried.
    std::hint::black_box(TEST_HOOKS_IN_THIS_BINARY);
    HOOKS.get().unwrap_or(&TestHooks::NONE)
}

/// The hooks of this process: none. This build has no cargo feature `test-hooks`, so no variable
/// is read and whatever the environment holds is not a test switch.
#[cfg(not(feature = "test-hooks"))]
#[must_use]
pub const fn test_hooks() -> &'static TestHooks {
    &TestHooks::NONE
}

// Process-wide test hooks installed once at startup via `install` for context-free consumers.
#[cfg(feature = "test-hooks")]
static HOOKS: std::sync::OnceLock<TestHooks> = std::sync::OnceLock::new();

/// Installs the process-wide [`TestHooks`] once at startup; subsequent calls have no effect,
/// and builds without `test-hooks` ignore the value.
pub fn install(hooks: TestHooks) {
    #[cfg(feature = "test-hooks")]
    {
        drop(HOOKS.set(hooks));
    }
    #[cfg(not(feature = "test-hooks"))]
    {
        drop(hooks);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The environment `pairs` describe.
    fn env(pairs: &'static [(&'static str, &'static str)]) -> impl Fn(&str) -> Option<OsString> {
        move |name| {
            pairs
                .iter()
                .find(|(key, _)| *key == name)
                .map(|(_, value)| OsString::from(*value))
        }
    }

    fn hooks(pairs: &'static [(&'static str, &'static str)]) -> TestHooks {
        TestHooks::from_env(&env(pairs))
    }

    /// Verifies `TEST_HOOKS_MARKER` carries the expected `AZLIN-BUILD-MARKER:test-hooks:` prefix.
    #[test]
    fn x_delta_azdrive_keys_37_libazuls_test_hooks_carry_the_marker_the_release_script_refuses() {
        assert!(TEST_HOOKS_MARKER.starts_with("AZLIN-BUILD-MARKER:test-hooks:"));
        #[cfg(feature = "test-hooks")]
        {
            assert_eq!(TEST_HOOKS_IN_THIS_BINARY, TEST_HOOKS_MARKER);
            // `test_hooks()` keeps it in every binary that asks for a hook.
            let _ = test_hooks();
        }
    }

    /// An environment without a test switch asks for no hook at all.
    #[test]
    fn a_plain_environment_asks_for_no_hook() {
        assert_eq!(hooks(&[]), TestHooks::NONE);
        // The windowing choices that are not the headless stand-in, and variables of other
        // programs.
        assert_eq!(hooks(&[("AZ_BACKEND", "metal")]), TestHooks::NONE);
        assert_eq!(hooks(&[("AZ_BACKEND", "cpu")]), TestHooks::NONE);
        assert_eq!(
            hooks(&[("AZ_BACKEND", "web://0.0.0.0:8080")]),
            TestHooks::NONE
        );
        assert_eq!(hooks(&[("AZ_BACKEND", "")]), TestHooks::NONE);
        assert_eq!(hooks(&[("AZ_BACKEND", "Headless")]), TestHooks::NONE);
        assert_eq!(
            hooks(&[("AZ_DEBUG", "8765"), ("HOME", "/home/ada")]),
            TestHooks::NONE
        );
    }

    /// `AZ_BACKEND=headless` turns every stand-in on and arms the mocks, but no script drives it.
    #[test]
    fn a_headless_launch_turns_every_stand_in_on_and_arms_the_mocks_without_a_script() {
        assert_eq!(hooks(&[("AZ_BACKEND", "headless")]), TestHooks::HEADLESS);
        let headless = TestHooks::HEADLESS;
        assert!(headless.keyring_headless && headless.fake_sign_in && headless.open_nothing);
        assert!(headless.no_biometric && headless.no_sensors && headless.no_speech);
        assert!(headless.mocks && !headless.scripted);
    }

    /// Any value of `AZ_E2E_TEST` is a stand-in run, as every consumer read it before - the empty
    /// one too; the request mocks asked for a non-empty one.
    #[test]
    fn any_value_of_the_scenario_variable_is_a_stand_in_run_but_only_a_non_empty_one_scripts() {
        let full = hooks(&[("AZ_E2E_TEST", "/tmp/scenario.json")]);
        assert!(full.keyring_headless && full.fake_sign_in && full.open_nothing);
        assert!(full.no_biometric && full.no_sensors && full.no_speech);
        assert!(full.mocks && full.scripted);

        let empty = hooks(&[("AZ_E2E_TEST", "")]);
        assert!(empty.keyring_headless && empty.fake_sign_in && empty.open_nothing);
        assert!(empty.no_biometric && empty.no_sensors && empty.no_speech);
        assert!(!empty.mocks, "the mocks asked for a non-empty AZ_E2E_TEST");
        assert!(!empty.scripted);
    }

    /// Verifies `AZ_E2E` arms request mocks without enabling headless stand-ins.
    #[test]
    fn a_script_arms_the_mocks_and_no_stand_in() {
        let script = hooks(&[("AZ_E2E", "/tmp/script.json")]);
        assert!(script.mocks && script.scripted);
        assert!(!script.keyring_headless && !script.fake_sign_in && !script.open_nothing);
        assert!(!script.no_biometric && !script.no_sensors && !script.no_speech);
        assert_eq!(
            hooks(&[("AZ_E2E", "")]),
            TestHooks::NONE,
            "an empty AZ_E2E is none"
        );
    }

    /// A script on a headless launch: the stand-ins and the mocks, and the script drives it.
    #[test]
    fn a_script_on_a_headless_launch_is_a_scripted_stand_in_run() {
        let both = hooks(&[("AZ_BACKEND", "headless"), ("AZ_E2E", "/tmp/s.json")]);
        assert!(both.fake_sign_in && both.mocks && both.scripted);
    }

    /// The keyring's choice and file and the sign-in's answer are carried as they were typed.
    #[test]
    fn the_keyring_switches_and_the_fake_redirect_are_carried_as_typed() {
        let h = hooks(&[
            ("AZ_KEYRING", " File "),
            ("AZ_KEYRING_FILE", "/tmp/a-stack/keyring.json"),
            (
                "AZ_AUTH_SESSION_REDIRECT",
                "{redirect_uri}?code=x&state={state}",
            ),
        ]);
        assert_eq!(h.keyring_choice, Some(OsString::from(" File ")));
        assert_eq!(
            h.keyring_file,
            Some(OsString::from("/tmp/a-stack/keyring.json"))
        );
        assert_eq!(
            h.fake_redirect.as_deref(),
            Some("{redirect_uri}?code=x&state={state}")
        );
        // Naming a keyring file is not a headless run: a windowed run keeps its keyring there.
        assert!(!h.keyring_headless && !h.fake_sign_in);
    }

    /// A switch is looked at by its exact name.
    #[test]
    fn only_the_exact_names_are_switches() {
        for name in [
            "az_backend",
            "AZ_BACKEND_",
            "AZ_E2E_TESTS",
            "AZ_KEYRING_FILES",
            "AZ_AUTH_SESSION_REDIRECTS",
            "AZ_GPU_FAILS",
        ] {
            let var = move |asked: &str| (asked == name).then(|| OsString::from("headless"));
            assert_eq!(TestHooks::from_env(&var), TestHooks::NONE, "{name}");
        }
    }

    /// Verifies that builds without `test-hooks` always return `TestHooks::NONE` regardless of environment.
    #[cfg(not(feature = "test-hooks"))]
    #[test]
    fn a_build_without_the_feature_has_no_hook() {
        const { assert!(!AVAILABLE) };
        assert_eq!(test_hooks(), &TestHooks::NONE);
    }

    /// A build with the cargo feature hands out the same hooks every time (none until the dll
    /// installs them; `tests/run_mode_hooks.rs` installs some, in a process of its own).
    #[cfg(feature = "test-hooks")]
    #[test]
    fn a_build_with_the_feature_hands_out_the_same_hooks() {
        assert!(AVAILABLE);
        assert!(std::ptr::eq(test_hooks(), test_hooks()));
    }

    /// The switch files and the heard text of the sensors and the speech stand-ins are read as
    /// typed, whatever else is set; the heard text is text, a path is not.
    #[test]
    fn the_files_and_the_text_of_the_sensor_and_speech_stand_ins_are_read_as_typed() {
        let none = hooks(&[]);
        assert!(none.battery_state_file.is_none() && none.network_state_file.is_none() && none.desktop_state_file.is_none());
        assert!(none.speech_log.is_none() && none.speech_heard.is_none() && none.speech_script.is_none());
        let asked = hooks(&[
            ("AZ_BATTERY_STATE_FILE", "/tmp/battery"),
            ("AZ_NETWORK_STATE_FILE", "/tmp/network"),
            ("AZ_DESKTOP_STATE_FILE", "/tmp/desktop"),
            ("AZ_SPEECH_LOG", "/tmp/speech.log"),
            ("AZ_SPEECH_HEARD", "hello there"),
            ("AZ_SPEECH_SCRIPT", "/tmp/speech-script.json"),
        ]);
        assert_eq!(asked.battery_state_file, Some(OsString::from("/tmp/battery")));
        assert_eq!(asked.network_state_file, Some(OsString::from("/tmp/network")));
        assert_eq!(asked.desktop_state_file, Some(OsString::from("/tmp/desktop")));
        assert_eq!(asked.speech_log, Some(OsString::from("/tmp/speech.log")));
        assert_eq!(asked.speech_heard.as_deref(), Some("hello there"));
        assert_eq!(asked.speech_script, Some(OsString::from("/tmp/speech-script.json")));
        // they are values, not switches: no stand-in is turned on by them
        assert!(!asked.no_sensors && !asked.no_speech && !asked.mocks);
        // an empty value is passed on as typed (the consumer treats a blank name as none)
        let blank = hooks(&[("AZ_SPEECH_LOG", ""), ("AZ_SPEECH_HEARD", ""), ("AZ_SPEECH_SCRIPT", "")]);
        assert_eq!(blank.speech_log, Some(OsString::new()));
        assert_eq!(blank.speech_heard.as_deref(), Some(""));
        assert_eq!(blank.speech_script, Some(OsString::new()));
        // text that is not UTF-8 is no text
        #[cfg(unix)]
        {
            use std::os::unix::ffi::OsStringExt;
            let raw = |name: &str| (name == "AZ_SPEECH_HEARD").then(|| OsString::from_vec(vec![0xff, b'x']));
            assert_eq!(TestHooks::from_env(&raw).speech_heard, None);
        }
    }

    /// The failure plan of a phone's GPU bring-up is carried as typed text and turns no stand-in on;
    /// a plain environment has none and a value that is not text is none.
    #[test]
    fn the_gpu_failure_plan_is_carried_as_typed_and_turns_nothing_on() {
        assert_eq!(hooks(&[]).gpu_fail, None);
        let asked = hooks(&[("AZ_GPU_FAIL", "renderer:2,lost:1")]);
        assert_eq!(asked.gpu_fail.as_deref(), Some("renderer:2,lost:1"));
        assert!(!asked.no_sensors && !asked.no_speech && !asked.mocks && !asked.scripted);
        assert!(!asked.keyring_headless && !asked.fake_sign_in && !asked.open_nothing);
        assert_eq!(hooks(&[("AZ_GPU_FAIL", "")]).gpu_fail.as_deref(), Some(""));
        // the headless stand-ins and the plan are independent switches
        let both = hooks(&[("AZ_BACKEND", "headless"), ("AZ_GPU_FAIL", "context")]);
        assert!(both.fake_sign_in);
        assert_eq!(both.gpu_fail.as_deref(), Some("context"));
        #[cfg(unix)]
        {
            use std::os::unix::ffi::OsStringExt;
            let raw = |name: &str| (name == "AZ_GPU_FAIL").then(|| OsString::from_vec(vec![0xff, b'x']));
            assert_eq!(TestHooks::from_env(&raw).gpu_fail, None);
        }
    }

    /// Verifies `TestHooks::from_source` across map, empty, and non-UTF-8 `EnvSource` inputs.
    #[test]
    fn the_hooks_of_an_env_source_are_those_of_its_variables() {
        use azul_css::env::{MapEnv, NoEnv};
        assert_eq!(TestHooks::from_lookup(&NoEnv), TestHooks::NONE);
        assert_eq!(TestHooks::default(), TestHooks::NONE);
        let env = MapEnv::new()
            .with("AZ_BACKEND", "headless")
            .with("AZ_KEYRING", "memory")
            .with_os("AZ_KEYRING_FILE", "/tmp/a-stack/keyring.json");
        let hooks = TestHooks::from_lookup(&env);
        assert!(hooks.fake_sign_in && hooks.mocks && !hooks.scripted);
        assert_eq!(hooks.keyring_choice, Some(OsString::from("memory")));
        assert_eq!(
            hooks.keyring_file,
            Some(OsString::from("/tmp/a-stack/keyring.json"))
        );
        let env = MapEnv::new().with("AZ_E2E", "/tmp/script.json");
        let hooks = TestHooks::from_lookup(&env);
        assert!(hooks.mocks && hooks.scripted && !hooks.fake_sign_in);
    }
}
