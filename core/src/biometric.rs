//! POD types for request-driven biometric authentication.
//!
//! Defines FFI-safe prompt and result types in `azul-core` without depending on `azul-layout`;
//! stateful availability and async results live in `azul_layout::managers::biometric::BiometricManager`.

use azul_css::AzString;

/// Biometric hardware currently available on the device for synchronous probing.
///
/// - Maps to `LAContext.biometryType` / `canEvaluatePolicy` on iOS and `BiometricManager.canAuthenticate` on Android (use `BiometricResult` for attempt outcomes).
/// - `NotAvailable` covers absent sensors, unenrolled biometrics, and policy restrictions alike.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub enum BiometricKind {
    /// No usable biometric sensor (absent, unenrolled, or disabled).
    #[default]
    NotAvailable,
    /// Fingerprint reader (Touch ID, Android fingerprint, Windows Hello
    /// fingerprint).
    Fingerprint,
    /// Face recognition (Face ID, Android face unlock, Windows Hello face).
    Face,
    /// Iris scanner (Samsung legacy, some Android OEMs).
    Iris,
}

impl BiometricKind {
    /// Returns `true` for any available biometric sensor (anything except `NotAvailable`).
    #[must_use]
    pub const fn is_available(&self) -> bool {
        !matches!(self, Self::NotAvailable)
    }
}

/// Outcome of a `request_biometric_auth` attempt delivered to the completion callback once the OS prompt resolves.
///
/// - Maps platform results across iOS (`LAError`), Android (`BiometricPrompt.AuthenticationCallback`), Windows (`UserConsentVerificationResult`), and Linux (polkit / PAM).
/// - Standalone library-enforced gate that yields no secret; use `CallbackInfo::keyring_store_protected` and `keyring_unlock` for OS/hardware-protected secrets.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum BiometricResult {
    /// The user matched their face / finger / iris. Unlock granted.
    Authenticated,
    /// The user presented a biometric but it did not match (wrong
    /// finger / face). Distinct from `Cancelled` - the prompt is still
    /// up or retries were exhausted without a deliberate cancel.
    Failed,
    /// The user dismissed the prompt (tapped Cancel / pressed back).
    Cancelled,
    /// Biometrics failed, and the user authenticated via OS passcode, PIN, or device credential (only delivered when `BiometricPrompt::allow_device_credential` is `true`).
    FellBackToPasscode,
    /// No usable biometric is available on this device (hardware absent or degraded Linux path), pairing with `BiometricKind::NotAvailable`.
    Unavailable,
    /// A platform error occurred (sensor busy, key invalidated, or an
    /// unmapped native error code).
    Error,
    /// Biometrics are locked out (temporarily or until passcode entry) due to too many failed attempts.
    LockedOut,
    /// Biometric sensor is present, but no biometric (or fallback passcode when allowed) is enrolled; `Unavailable` indicates no sensor or service.
    NotEnrolled,
}

impl BiometricResult {
    /// Returns `true` if authentication succeeded via biometrics (`Authenticated`) or OS passcode
    /// fallback (`FellBackToPasscode`).
    #[must_use]
    pub const fn is_success(&self) -> bool {
        matches!(self, Self::Authenticated | Self::FellBackToPasscode)
    }
}

// FFI Option wrapper for `CallbackInfo::get_biometric_result()` (`None` until completion).
impl_option!(
    BiometricResult,
    OptionBiometricResult,
    [Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash]
);

/// Configuration for a biometric authentication prompt passed to `App::request_biometric_auth`.
///
/// - Empty `AzString` fields fall back to platform default labels to keep the FFI struct flat without nested option wrappers.
#[repr(C)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BiometricPrompt {
    /// User-facing prompt reason (required on iOS `localizedReason` alongside `NSFaceIDUsageDescription`; shown as Android subtitle and Windows/Linux message).
    ///
    /// - Empty strings are accepted but discouraged.
    pub reason: AzString,
    /// Label for the cancel / negative button (Android requires one;
    /// iOS `localizedCancelTitle`). Empty -> platform default ("Cancel").
    pub cancel_label: AzString,
    /// Whether OS passcode, PIN, or device-credential fallback is allowed when biometrics fail or are not enrolled (`BiometricResult::FellBackToPasscode`).
    ///
    /// - `false` restricts to biometrics only (iOS `...WithBiometrics`, Android `BIOMETRIC_STRONG` without `DEVICE_CREDENTIAL`).
    pub allow_device_credential: bool,
}

impl Default for BiometricPrompt {
    fn default() -> Self {
        Self {
            reason: AzString::from_const_str(""),
            cancel_label: AzString::from_const_str(""),
            allow_device_credential: false,
        }
    }
}

impl BiometricPrompt {
    /// Convenience constructor: a biometric-only prompt showing `reason`,
    /// with the platform-default cancel label and no passcode fallback.
    #[must_use]
    pub fn new(reason: AzString) -> Self {
        Self {
            reason,
            ..Self::default()
        }
    }
}

#[cfg(test)]
#[path = "biometric_test.rs"]
mod biometric_test;
