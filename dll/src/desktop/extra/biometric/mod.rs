//! Platform dispatcher for biometric authentication requests.
//!
//! Cross-platform state lives in `azul_layout::managers::biometric::BiometricManager`.
//! The layout pass drains queued prompts and calls [`request`], routing to `LAContext`
//! (iOS/macOS), `BiometricPrompt` JNI (Android), `UserConsentVerifier` (Windows), or
//! `fprintd` over D-Bus (Linux), and posting results asynchronously to the result queue.

use azul_core::biometric::{BiometricKind, BiometricPrompt, BiometricResult};
use azul_layout::managers::{shared_queue::SharedQueue, stand_in_user::StandInUser};

#[cfg(target_os = "android")]
pub mod android;
#[cfg(any(target_os = "ios", target_os = "macos"))]
pub mod apple;
#[cfg(target_os = "linux")]
pub mod linux;
#[cfg(target_os = "windows")]
pub mod windows;
#[cfg(target_os = "windows")]
mod windows_password;

/// Dispatches a biometric prompt to the native backend and parks the outcome in `results`.
///
/// iOS/macOS (`LAContext`), Android (`BiometricPrompt`), Windows (`UserConsentVerifier`), and
/// Linux (`fprintd`) deliver outcomes asynchronously; unsupported targets resolve immediately
/// to `Unavailable` for next-frame pickup via `CallbackInfo::get_biometric_result()`.
/// Test runs answer from the scripted `StandInUser` (`Unavailable` when unenrolled).
pub fn request(
    prompt: &BiometricPrompt,
    results: &SharedQueue<BiometricResult>,
    user: &StandInUser,
) {
    request_with(azul_core::run_mode::test_hooks(), prompt, results, user);
}

/// [`request`] under the hooks `hooks` of the run.
fn request_with(
    hooks: &azul_core::run_mode::TestHooks,
    prompt: &BiometricPrompt,
    results: &SharedQueue<BiometricResult>,
    user: &StandInUser,
) {
    // In test builds with `no_biometric`, answer via the scripted stand-in user instead of
    // raising a live OS auth sheet; production builds ignore environment overrides.
    if hooks.no_biometric {
        results.push(user.gate(prompt.allow_device_credential));
        return;
    }
    #[cfg(any(target_os = "ios", target_os = "macos"))]
    apple::request(prompt, results);
    #[cfg(target_os = "android")]
    android::request(prompt, results);
    #[cfg(target_os = "windows")]
    windows::request(prompt, results);
    #[cfg(target_os = "linux")]
    linux::request(prompt, results);
    #[cfg(not(any(
        target_os = "ios",
        target_os = "macos",
        target_os = "android",
        target_os = "windows",
        target_os = "linux"
    )))]
    {
        let _ = prompt;
        results.push(BiometricResult::Unavailable);
    }
}

/// Synchronously probes available biometric hardware for `BiometricManager::set_availability`.
///
/// Queries `LAContext` on iOS/macOS, `BiometricManager` on Android, and native backends on
/// Windows/Linux; unsupported targets return `NotAvailable`.
pub fn probe_availability() -> BiometricKind {
    #[cfg(any(target_os = "ios", target_os = "macos"))]
    {
        apple::probe_availability()
    }
    #[cfg(target_os = "android")]
    {
        android::probe_availability()
    }
    #[cfg(target_os = "windows")]
    {
        windows::probe_availability()
    }
    #[cfg(target_os = "linux")]
    {
        linux::probe_availability()
    }
    #[cfg(not(any(
        target_os = "ios",
        target_os = "macos",
        target_os = "android",
        target_os = "windows",
        target_os = "linux"
    )))]
    {
        BiometricKind::NotAvailable
    }
}

/// Returns cached device biometric capability, probing native APIs once per process to avoid
/// per-frame `LAContext`/JNI overhead.
pub fn availability_cached() -> BiometricKind {
    static CACHED: std::sync::OnceLock<BiometricKind> = std::sync::OnceLock::new();
    *CACHED.get_or_init(probe_availability)
}

/// Returns the device's cached biometric kind, or the scripted `StandInUser`'s enrolled sensor in test runs.
pub fn availability_for(user: &StandInUser) -> BiometricKind {
    availability_in(azul_core::run_mode::test_hooks(), user)
}

/// [`availability_for`] under the hooks `hooks` of the run.
fn availability_in(hooks: &azul_core::run_mode::TestHooks, user: &StandInUser) -> BiometricKind {
    if hooks.no_biometric {
        user.kind()
    } else {
        availability_cached()
    }
}

#[cfg(test)]
mod tests {
    use azul_core::{
        biometric::{BiometricKind, BiometricPrompt, BiometricResult},
        run_mode::TestHooks,
    };
    use azul_layout::managers::{
        shared_queue::SharedQueue,
        stand_in_user::{ScriptedOutcome, StandInUser},
    };

    /// Verifies that test builds resolve prompts to `Unavailable` without raising a native sheet.
    #[test]
    fn a_test_runs_prompt_resolves_unavailable_without_a_sheet() {
        let results = SharedQueue::new();
        super::request_with(
            &TestHooks::HEADLESS,
            &BiometricPrompt::default(),
            &results,
            &StandInUser::new(),
        );
        assert_eq!(results.drain(), vec![BiometricResult::Unavailable]);
    }

    /// With a biometric enrolled the stand-in user answers from its script, still with no
    /// sheet: a mismatch, a cancel, a lockout, then (the script used up) a match.
    #[test]
    fn a_test_runs_prompt_is_answered_by_the_scripted_user() {
        let user = StandInUser::new();
        user.enroll(true, true);
        user.script([
            ScriptedOutcome::Mismatch,
            ScriptedOutcome::Cancel,
            ScriptedOutcome::Lockout,
        ]);
        let results = SharedQueue::new();
        for _ in 0..4 {
            super::request_with(
                &TestHooks::HEADLESS,
                &BiometricPrompt::default(),
                &results,
                &user,
            );
        }
        assert_eq!(
            results.drain(),
            vec![
                BiometricResult::Failed,
                BiometricResult::Cancelled,
                BiometricResult::LockedOut,
                BiometricResult::Authenticated,
            ]
        );
    }

    /// A test run reports the sensor the scripted user has enrolled, not the machine's.
    #[test]
    fn a_test_run_sees_the_sensor_of_the_scripted_user() {
        let user = StandInUser::new();
        assert_eq!(
            super::availability_in(&TestHooks::HEADLESS, &user),
            BiometricKind::NotAvailable
        );
        user.enroll(true, false);
        assert_eq!(
            super::availability_in(&TestHooks::HEADLESS, &user),
            BiometricKind::Fingerprint
        );
    }
}
