//! Pure credential metadata, Windows Hello key naming/status mapping, and Linux gate-check logic (tested cross-platform without OS backends).

use azul_core::{
    biometric::BiometricResult,
    keyring::{KeyringProtection, KeyringResult},
};

/// Comment prefix for protected Windows credentials (`version` + [`KeyringProtection::code`]); credentials without it default to `DeviceUnlocked`.
pub(crate) const COMMENT_PREFIX: &str = "azul-keyring:v1;p=";

/// The comment of an item guarded as `protection`; `None` for the unprotected one, which has no
/// record (it is the plain credential every azul app wrote before the levels).
#[cfg_attr(not(any(target_os = "windows", test)), allow(dead_code))] // only keyring/windows.rs and the tests use it
pub(crate) fn comment_of(protection: KeyringProtection) -> Option<String> {
    protection
        .needs_user()
        .then(|| format!("{COMMENT_PREFIX}{}", protection.code()))
}

/// What every record of ours starts with, whatever its version: a comment that starts so is a
/// record of azul, one this version may not be able to read.
const COMMENT_FAMILY: &str = "azul-keyring:";

/// The comment of an unprotected item called `label`: the name, in the 255 characters a comment may have. `None`
/// without a name, and for one that would read as a record.
#[cfg_attr(not(any(target_os = "windows", test)), allow(dead_code))] // only keyring/windows.rs and the tests use it
pub(crate) fn comment_of_label(label: &str) -> Option<String> {
    let label = label.replace('\0', "");
    let label = label.trim();
    (!label.is_empty() && !label.starts_with(COMMENT_FAMILY)).then(|| label.chars().take(120).collect())
}

/// Parses [`KeyringProtection`] from a Windows credential comment; unknown Azul record formats default to `Biometric` so reads require user verification.
#[cfg_attr(not(any(target_os = "windows", test)), allow(dead_code))] // only keyring/windows.rs and the tests use it
pub(crate) fn protection_of_comment(comment: Option<&str>) -> KeyringProtection {
    let Some(text) = comment else {
        return KeyringProtection::DeviceUnlocked;
    };
    match text.strip_prefix(COMMENT_PREFIX) {
        // behind the number may stand where the rest of a long secret is (`parts.rs`)
        Some(said) => said
            .split(';')
            .next()
            .unwrap_or_default()
            .trim()
            .parse::<u8>()
            .ok()
            .and_then(KeyringProtection::from_code)
            .unwrap_or(KeyringProtection::Biometric),
        None if text.starts_with(COMMENT_FAMILY) => KeyringProtection::Biometric,
        None => KeyringProtection::DeviceUnlocked,
    }
}

/// Fixed challenge signed deterministically via RSA PKCS#1 v1.5 to derive the sealing key after a Windows Hello gesture.
#[cfg_attr(not(any(target_os = "windows", test)), allow(dead_code))] // only keyring/windows.rs and the tests use it
pub(crate) const HELLO_CHALLENGE: &[u8] = b"azul-keyring-hello-challenge-v1";

/// Hashes `service` and `key` into a bounded-length Windows Hello key account name.
#[cfg_attr(not(any(target_os = "windows", test)), allow(dead_code))] // only keyring/windows.rs and the tests use it
pub(crate) fn hello_account(service: &str, key: &str) -> String {
    // 64-bit FNV-1a over `service NUL key`: a name, not a secret.
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in service.bytes().chain(core::iter::once(0)).chain(key.bytes()) {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("azul-keyring-{hash:016x}")
}

/// What a `KeyCredentialStatus` (the number Windows Hello answers a create, an open or a sign
/// with) means for the keyring.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(any(target_os = "windows", test)), allow(dead_code))] // only keyring/windows.rs and the tests use it
pub(crate) enum HelloStatus {
    /// `Success`: the key is there / the data is signed.
    Success,
    /// `UserCanceled` and `UserPrefersPassword`: the user dismissed the Hello sheet or chose to
    /// type a password instead.
    Cancelled,
    /// `SecurityDeviceLocked`: the TPM / security device is locked out (too many wrong PINs).
    LockedOut,
    /// `NotFound`: there is no key of that name (Hello was reset, or the item's key was removed).
    NotFound,
    /// `UnknownError`, `CredentialAlreadyExists` and anything Windows adds later.
    Other,
}

/// The meaning of a `KeyCredentialStatus` number: 0 `Success`, 1 `UnknownError`, 2 `NotFound`,
/// 3 `UserCanceled`, 4 `UserPrefersPassword`, 5 `CredentialAlreadyExists`, 6
/// `SecurityDeviceLocked`.
#[cfg_attr(not(any(target_os = "windows", test)), allow(dead_code))] // only keyring/windows.rs and the tests use it
pub(crate) const fn hello_status(code: i32) -> HelloStatus {
    match code {
        0 => HelloStatus::Success,
        2 => HelloStatus::NotFound,
        3 | 4 => HelloStatus::Cancelled,
        6 => HelloStatus::LockedOut,
        _ => HelloStatus::Other,
    }
}


// Library-gated user verification (Linux and non-binding macOS builds)

/// Key suffix for sibling metadata items storing protection levels where the platform store lacks inline metadata (uses ASCII unit separator).
#[cfg_attr(not(any(target_os = "linux", test)), allow(dead_code))] // only keyring/linux.rs and the tests use it
pub(crate) const META_SUFFIX: &str = "\u{1f}azul-meta";

/// The key of the record of the item `key`.
#[cfg_attr(not(any(target_os = "linux", test)), allow(dead_code))] // only keyring/linux.rs and the tests use it
pub(crate) fn meta_key(key: &str) -> String {
    format!("{key}{META_SUFFIX}")
}

/// What a library-gated item's record says: its level and, for `Biometric`, the digest of the
/// fingers that were enrolled when it was stored.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(any(target_os = "linux", test)), allow(dead_code))] // only keyring/linux.rs and the tests use it
pub(crate) struct GateRecord {
    pub protection: KeyringProtection,
    pub enrolled: Option<String>,
}

impl GateRecord {
    /// The record as the text that is stored: `v1;p=<level>` and, when there is one, `;f=<digest>`.
    #[cfg_attr(not(any(target_os = "linux", test)), allow(dead_code))] // only keyring/linux.rs and the tests use it
    pub(crate) fn text(&self) -> String {
        match &self.enrolled {
            Some(digest) => format!("v1;p={};f={digest}", self.protection.code()),
            None => format!("v1;p={}", self.protection.code()),
        }
    }

    /// The record a text holds; `None` for a text that is no record of ours (an item with no
    /// record is read as unprotected).
    #[cfg_attr(not(any(target_os = "linux", test)), allow(dead_code))] // only keyring/linux.rs and the tests use it
    pub(crate) fn parse(text: &str) -> Option<Self> {
        let mut parts = text.split(';');
        if parts.next()? != "v1" {
            return None;
        }
        let protection = parts
            .next()?
            .strip_prefix("p=")?
            .parse::<u8>()
            .ok()
            .and_then(KeyringProtection::from_code)?;
        let enrolled = parts
            .next()
            .and_then(|part| part.strip_prefix("f="))
            .map(str::to_string);
        Some(Self {
            protection,
            enrolled,
        })
    }
}

/// What the fingerprint service says about the enrolled fingers.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(any(target_os = "linux", test)), allow(dead_code))] // only keyring/linux.rs and the tests use it
pub(crate) enum Fingers {
    /// No fingerprint service or reader at all.
    Absent,
    /// A reader with no finger enrolled.
    None,
    /// The enrolled fingers, as a digest of their names (it changes when one is added or removed).
    Enrolled(String),
}

/// The digest of the enrolled fingers' names, whatever order the service lists them in.
#[cfg_attr(not(any(target_os = "linux", test)), allow(dead_code))] // only keyring/linux.rs and the tests use it
pub(crate) fn fingers_digest(names: &[String]) -> String {
    let mut sorted: Vec<&str> = names.iter().map(String::as_str).collect();
    sorted.sort_unstable();
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for name in sorted {
        for byte in name.bytes().chain(core::iter::once(0)) {
            hash ^= u64::from(byte);
            hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
        }
    }
    format!("{hash:016x}")
}

/// What the desktop's authorisation service answered.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(any(target_os = "linux", test)), allow(dead_code))] // only keyring/linux.rs and the tests use it
pub(crate) enum Authorization {
    /// The user proved who they are (password or fingerprint, as the system is set up).
    Granted,
    /// The user dismissed the dialog, or did not prove it.
    Cancelled,
    /// The service does not know the action: its policy file is not installed.
    Unregistered,
    /// No authorisation service or no agent to ask the user.
    Unavailable,
    /// Any other answer.
    Error,
}

/// The services the library gate asks the user through: a fingerprint reader and the desktop's
/// authorisation dialog. A trait so the decision below is tested without either.
#[cfg_attr(not(any(target_os = "linux", test)), allow(dead_code))] // only keyring/linux.rs and the tests use it
pub(crate) trait UserCheck {
    /// The enrolled fingers, asked quietly.
    fn fingers(&self) -> Fingers;
    /// One fingerprint verification (the reader waits for a finger).
    fn verify_finger(&self) -> BiometricResult;
    /// The desktop's authorisation dialog, with `reason` as its text.
    fn authorize(&self, reason: &str) -> Authorization;
}

/// Evaluates the user check required before reading a protected item (`UserPresence` via desktop authorization dialog; `Biometric` via fingerprint reader matching `record.enrolled`, returning `Invalidated` on mismatch).
#[cfg_attr(not(any(target_os = "linux", test)), allow(dead_code))] // only keyring/linux.rs and the tests use it
pub(crate) fn run_check(
    record: &GateRecord,
    check: &dyn UserCheck,
    reason: &str,
) -> Result<(), KeyringResult> {
    match record.protection {
        KeyringProtection::DeviceUnlocked => Ok(()),
        KeyringProtection::UserPresence => match check.authorize(reason) {
            Authorization::Granted => Ok(()),
            Authorization::Cancelled => Err(KeyringResult::Cancelled),
            Authorization::Unregistered => Err(KeyringResult::NotEnrolled),
            Authorization::Unavailable => Err(KeyringResult::Unavailable),
            Authorization::Error => Err(KeyringResult::Error),
        },
        KeyringProtection::Biometric => {
            match check.fingers() {
                Fingers::Absent => return Err(KeyringResult::Unavailable),
                Fingers::None => return Err(KeyringResult::NotEnrolled),
                Fingers::Enrolled(now) => {
                    if record.enrolled.as_deref().is_some_and(|then| then != now) {
                        return Err(KeyringResult::Invalidated);
                    }
                }
            }
            match check.verify_finger() {
                BiometricResult::Authenticated | BiometricResult::FellBackToPasscode => Ok(()),
                BiometricResult::Failed => Err(KeyringResult::Failed),
                BiometricResult::Cancelled => Err(KeyringResult::Cancelled),
                BiometricResult::LockedOut => Err(KeyringResult::LockedOut),
                BiometricResult::NotEnrolled => Err(KeyringResult::NotEnrolled),
                BiometricResult::Unavailable => Err(KeyringResult::Unavailable),
                BiometricResult::Error => Err(KeyringResult::Error),
            }
        }
    }
}

/// What a read of an item with `record` needs, from the record and the fingers alone.
#[cfg_attr(not(any(target_os = "linux", test)), allow(dead_code))] // only keyring/linux.rs and the tests use it
pub(crate) fn need_of_record(record: &GateRecord, fingers: &Fingers) -> azul_core::keyring::KeyringNeed {
    use azul_core::keyring::KeyringNeed;
    match record.protection {
        KeyringProtection::DeviceUnlocked => KeyringNeed::Nothing,
        KeyringProtection::UserPresence => KeyringNeed::UserPresence,
        KeyringProtection::Biometric => match (fingers, &record.enrolled) {
            (Fingers::Enrolled(now), Some(then)) if now != then => KeyringNeed::Invalidated,
            _ => KeyringNeed::Biometric,
        },
    }
}

#[cfg(test)]
#[path = "record_test.rs"]
mod record_test;
