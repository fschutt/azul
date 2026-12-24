//! Windows Hello biometric backend via WinRT `UserConsentVerifier`.
//!
//! Classic desktop apps (Win32 `HWND`, no `CoreWindow`) must invoke
//! `IUserConsentVerifierInterop::RequestVerificationForWindowAsync` using the foreground window.
//! Verification runs on a spawned thread and posts results to the shared queue; because Windows
//! availability does not report modality, `Available` maps to `BiometricKind::Fingerprint`.
//!
//! A prompt that allows the device credential asks for the password of the user where Windows Hello is not set up
//! (`windows_password.rs`).
//!
//! `UserConsentVerifier` is only a boolean consent gate (Windows Hello accepts a PIN as well as
//! biometrics and returns no key material); secret storage must use a protected keyring item.

// `windows` 0.62's blocking `Async` trait is private, so wait on `IntoFuture` via `pollster`
// (the WinRT completion handler drives the waker without a reactor).
use std::future::IntoFuture;

use azul_core::biometric::{BiometricKind, BiometricPrompt, BiometricResult};
use azul_layout::managers::shared_queue::SharedQueue;
use windows::{
    core::{factory, HSTRING},
    Security::Credentials::UI::{
        UserConsentVerificationResult, UserConsentVerifier, UserConsentVerifierAvailability,
    },
    Win32::{
        Foundation::HWND,
        System::{
            Com::{CoInitializeEx, COINIT_MULTITHREADED},
            WinRT::IUserConsentVerifierInterop,
        },
    },
};
use windows_future::IAsyncOperation;

/// Synchronous availability probe; no HWND required.
pub fn probe_availability() -> BiometricKind {
    let avail = (|| -> windows::core::Result<UserConsentVerifierAvailability> {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        }
        pollster::block_on(UserConsentVerifier::CheckAvailabilityAsync()?.into_future())
    })();
    match avail {
        Ok(UserConsentVerifierAvailability::Available) => BiometricKind::Fingerprint,
        _ => BiometricKind::NotAvailable,
    }
}

/// Show the Hello prompt; deliver the outcome async via the result channel.
pub fn request(prompt: &BiometricPrompt, results: &SharedQueue<BiometricResult>) {
    let message = HSTRING::from(prompt.reason.as_str());
    let has_password = prompt.allow_device_credential;
    let results = results.clone();
    std::thread::spawn(move || {
        let parent = foreground();
        let result = match run(parent, &message) {
            // Windows Hello asked, and this is its answer
            Ok(result @ (BiometricResult::Authenticated | BiometricResult::Cancelled | BiometricResult::Failed | BiometricResult::LockedOut | BiometricResult::Error | BiometricResult::FellBackToPasscode)) => result,
            Ok(BiometricResult::Unavailable | BiometricResult::NotEnrolled) | Err(_) if has_password => super::windows_password::ask(parent, &message),
            Ok(result @ (BiometricResult::Unavailable | BiometricResult::NotEnrolled)) => result,
            Err(_) => BiometricResult::Error,
        };
        results.push(result);
    });
}

/// The foreground window: the app's, when the user triggered the prompt.
fn foreground() -> HWND {
    let raw = crate::desktop::shell2::windows::dlopen::Win32Libraries::shared()
        .map_or(core::ptr::null_mut(), |win32| unsafe { (win32.user32.GetForegroundWindow)() });
    HWND(raw as *mut core::ffi::c_void)
}

fn run(hwnd: HWND, message: &HSTRING) -> windows::core::Result<BiometricResult> {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
    }
    // Desktop path: activation factory -> interop -> RequestVerificationForWindowAsync.
    let interop: IUserConsentVerifierInterop =
        factory::<UserConsentVerifier, IUserConsentVerifierInterop>()?;
    // The interop method is generic over the return interface, so name the type.
    let op: IAsyncOperation<UserConsentVerificationResult> =
        unsafe { interop.RequestVerificationForWindowAsync(hwnd, message)? };
    Ok(match pollster::block_on(op.into_future())? {
        UserConsentVerificationResult::Verified => BiometricResult::Authenticated,
        UserConsentVerificationResult::Canceled => BiometricResult::Cancelled,
        UserConsentVerificationResult::RetriesExhausted => BiometricResult::Failed,
        UserConsentVerificationResult::DeviceBusy => BiometricResult::Error,
        // Windows Hello is there but the user has not set it up (no PIN, no face / finger).
        UserConsentVerificationResult::NotConfiguredForUser => BiometricResult::NotEnrolled,
        UserConsentVerificationResult::DeviceNotPresent
        | UserConsentVerificationResult::DisabledByPolicy => BiometricResult::Unavailable,
        // an answer that this version does not know: an app may take "Unavailable" as "nobody can be asked here"
        _ => BiometricResult::Error,
    })
}
