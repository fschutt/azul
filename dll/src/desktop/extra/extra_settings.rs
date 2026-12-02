//! Typed environment configuration for `desktop::extra` platform services.
//!
//! Entry points called without an `App` (such as `Pdf::from_dom` or capture) read
//! [`ExtraSettings::of_process`] once at entry and pass fields down. Headless test
//! switch paths are populated from `azul_core::run_mode::TestHooks`, with env var
//! names centralized here. `Default` yields an empty environment (`NoEnv`).

use azul_css::env::{EnvSource, NoEnv};

/// The variable naming the file a headless run switches its battery with
/// (`BatteryState::from_words`); the installed `TestHooks` hold its value.
pub const BATTERY_STATE_FILE_VAR: &str = "AZ_BATTERY_STATE_FILE";

/// The variable naming the file a headless run switches its network with
/// (`NetworkState::from_words`); the installed `TestHooks` hold its value.
pub const NETWORK_STATE_FILE_VAR: &str = "AZ_NETWORK_STATE_FILE";

/// The variable naming the file a headless run appends its utterances to.
pub const SPEECH_LOG_VAR: &str = "AZ_SPEECH_LOG";

/// The variable holding what a headless run hears.
pub const SPEECH_HEARD_VAR: &str = "AZ_SPEECH_HEARD";

/// The variable naming the file that scripts what a headless run's recognizers hear and refuse.
pub const SPEECH_SCRIPT_VAR: &str = "AZ_SPEECH_SCRIPT";

/// The variable that says whether the built-in recognizer's model is fetched when it is missing:
/// `never`, `ask` (the default) or `automatic`. The app's own choice (`set_model_download`) wins
/// over it.
pub const SPEECH_MODEL_DOWNLOAD_VAR: &str = "AZ_SPEECH_MODEL_DOWNLOAD";

/// Disables network downloads for the speech model when set to anything other than empty, `0`, or `false`.
pub const SPEECH_OFFLINE_VAR: &str = "AZ_SPEECH_OFFLINE";

/// How long the portal's share dialog may stay open before a screen capture gives up: five
/// minutes.
pub const SCREENCAP_START_TIMEOUT_SECS: u64 = 300;

/// What [`SPEECH_MODEL_DOWNLOAD_VAR`] says.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModelDownloadSetting {
    /// `never`: the model is never fetched.
    Never,
    /// `ask`: not until the app allows it.
    Ask,
    /// `automatic`: at the first need.
    Automatic,
}

/// What the platform services read from the environment.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ExtraSettings {
    /// `AZ_PAGINATION_ENGINE=tokens`: the PDF export paginates with the token engine instead of
    /// the slicer (every other value, and unset, is the slicer).
    pub pagination_tokens: bool,
    /// `AZ_SCREENCAP_DEBUG` is set: trace the portal and PipeWire handshake of a screen capture
    /// to stderr, independent of the `logging` feature.
    pub screencap_debug: bool,
    /// `AZ_SCREENCAP_START_TIMEOUT_SECS`: how long the portal's share dialog may stay open
    /// ([`SCREENCAP_START_TIMEOUT_SECS`] when unset or not a number).
    pub screencap_start_timeout_secs: u64,
    /// `AZ_SPEECH_MODEL_DOWNLOAD`: whether the built-in recognizer's model is fetched when it is
    /// missing (`None`: the variable is unset or says none of the three words: the session's default,
    /// which asks).
    pub speech_model_download: Option<ModelDownloadSetting>,
    /// `AZ_SPEECH_OFFLINE`: disables network downloads when truthy.
    pub speech_offline: bool,
}

impl ExtraSettings {
    /// Reads the switches from `env`: the process at the entry of a service, a `MapEnv` in a
    /// test.
    #[must_use]
    pub fn from_lookup(env: &dyn EnvSource) -> Self {
        Self {
            pagination_tokens: env.var("AZ_PAGINATION_ENGINE").as_deref() == Some("tokens"),
            screencap_debug: env.is_set("AZ_SCREENCAP_DEBUG"),
            screencap_start_timeout_secs: env
                .var("AZ_SCREENCAP_START_TIMEOUT_SECS")
                .and_then(|v| v.parse::<u64>().ok())
                .unwrap_or(SCREENCAP_START_TIMEOUT_SECS),
            speech_model_download: env.var(SPEECH_MODEL_DOWNLOAD_VAR).and_then(|word| {
                match word.trim().to_ascii_lowercase().as_str() {
                    "never" => Some(ModelDownloadSetting::Never),
                    "ask" => Some(ModelDownloadSetting::Ask),
                    "automatic" => Some(ModelDownloadSetting::Automatic),
                    _ => None,
                }
            }),
            speech_offline: env
                .var(SPEECH_OFFLINE_VAR)
                .is_some_and(|word| !matches!(word.trim().to_ascii_lowercase().as_str(), "" | "0" | "false")),
        }
    }

    /// Reads settings from the current process environment for standalone service entry points.
    #[must_use]
    pub fn of_process() -> Self {
        Self::from_lookup(&crate::env::ProcessEnv::new())
    }
}

/// The empty environment: the slicer, no trace, the portal waits five minutes.
impl Default for ExtraSettings {
    fn default() -> Self {
        Self::from_lookup(&NoEnv)
    }
}

#[cfg(test)]
#[path = "extra_settings_test.rs"]
mod tests;
