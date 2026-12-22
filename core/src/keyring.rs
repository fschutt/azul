//! POD request and result types for the OS system-keyring surface.
//!
//! Crosses FFI between `azul-core` and `azul_layout::managers::keyring::KeyringManager` for
//! macOS/iOS Keychain, Android `KeyStore`, Linux libsecret, and Windows Credential Manager /
//! Windows Hello. Interactive user checks only run for [`KeyringRequest::Unlock`] and protected
//! [`KeyringRequest::Store`]; non-interactive reads return [`KeyringResult::WouldPrompt`].

use alloc::string::ToString;

use azul_css::AzString;

/// Keyring namespace (service) isolating stored entries.
///
/// - An empty service defaults to `AppConfig::app_id` (or bundle/package ID) so apps do not
///   read each other's secrets; cooperating apps can share a common service string.
/// - Maps to Keychain service on macOS/iOS, libsecret schema on Linux, and credential target
///   prefix on Windows; ignored on Android where storage is already app-private.
/// - On Linux and Windows, any process running as the same user can still access entries.
#[repr(C)]
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct KeyringNamespace {
    /// The service name (reverse-DNS); empty: the app's own id.
    pub service: AzString,
}

impl KeyringNamespace {
    /// The service every azul app shared before namespaces existed. An entry
    /// still there moves into the namespace that first asks for its name.
    pub const LEGACY_SERVICE: &'static str = "com.azul.keyring";

    /// The namespace `service` (reverse-DNS, `com.example.shared`); an empty one
    /// is the app's own.
    ///
    /// # Arguments
    ///
    /// * `service` - Service string (for example `"Hello"`).
    ///
    /// # Returns
    ///
    /// A newly constructed `KeyringNamespace` instance ready for configuration or use.
    #[must_use]
    pub fn create(service: AzString) -> Self {
        let trimmed = service.as_str().trim();
        if trimmed.len() == service.as_str().len() {
            Self { service }
        } else {
            Self {
                service: AzString::from(trimmed.to_string()),
            }
        }
    }

    /// The app's own namespace: its id, which the platform layer fills in.
    ///
    /// # Returns
    ///
    /// A new `KeyringNamespace` instance initialized via `app` (for example `KeyringNamespace::app(...)`).
    #[must_use]
    pub const fn app() -> Self {
        Self {
            service: AzString::from_const_str(""),
        }
    }

    /// Whether this is the app's own namespace (no service named).
    ///
    /// # Returns
    ///
    /// `true` if the condition holds, or `false` otherwise.
    #[must_use]
    pub fn is_app(&self) -> bool {
        self.service.as_str().trim().is_empty()
    }
}

/// Guard level enforced when reading back a stored secret.
///
/// Chosen at store time and persisted with the item; `KeyringNeed` reports this level without
/// triggering a prompt.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub enum KeyringProtection {
    /// Readable while the user's session / the device is unlocked, and by the app that stored
    /// it. Never shows a sheet.
    #[default]
    DeviceUnlocked,
    /// The user must be present on every read: a biometric or the device passcode / PIN /
    /// password. Survives a change of the enrolled biometrics (the passcode still works).
    UserPresence,
    /// A biometric match is required on every read, with no passcode fallback. The item is
    /// invalidated (`KeyringResult::Invalidated`) when the enrolled set changes: a finger or a
    /// face is added or removed.
    Biometric,
}

impl KeyringProtection {
    /// `true` for the levels that need the user on every read.
    #[must_use]
    pub const fn needs_user(self) -> bool {
        !matches!(self, Self::DeviceUnlocked)
    }

    /// The level as the number the backends keep in an item's record (0, 1, 2).
    #[must_use]
    pub const fn code(self) -> u8 {
        match self {
            Self::DeviceUnlocked => 0,
            Self::UserPresence => 1,
            Self::Biometric => 2,
        }
    }

    /// The level of a record's number; `None` for a number no level has.
    #[must_use]
    pub const fn from_code(code: u8) -> Option<Self> {
        match code {
            0 => Some(Self::DeviceUnlocked),
            1 => Some(Self::UserPresence),
            2 => Some(Self::Biometric),
            _ => None,
        }
    }
}

/// Text displayed on the OS authentication prompt (iOS `localizedReason`/`localizedCancelTitle`,
/// Android `PromptInfo`, Windows Hello, or polkit).
///
/// Empty `reason` defaults to `"Unlock"` with the app name; empty `cancel_label` uses the
/// localized system cancel label. `item_label` names the item itself when it is stored.
#[repr(C)]
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct KeyringPrompt {
    /// Why the app wants the secret, as the sheet's main line ("Unlock your vault").
    pub reason: AzString,
    /// The sheet's cancel button ("Use password"); empty: the platform's own.
    pub cancel_label: AzString,
    /// The name of the item in plain words ("Notes: password of anna@example.org"), for a store.
    /// The system lists the item under it (macOS, Windows, Linux), and macOS and Linux show it
    /// when they ask about the item; empty: the service.
    pub item_label: AzString,
}

impl KeyringPrompt {
    /// A prompt that shows `reason` and the platform's own cancel button.
    ///
    /// # Arguments
    ///
    /// * `reason` - Reason string (for example `"Hello"`).
    ///
    /// # Returns
    ///
    /// A newly constructed `KeyringPrompt` instance ready for configuration or use.
    #[must_use]
    pub const fn create(reason: AzString) -> Self {
        Self {
            reason,
            cancel_label: AzString::from_const_str(""),
            item_label: AzString::from_const_str(""),
        }
    }

    /// The same prompt with `cancel_label` on the sheet's cancel button.
    ///
    /// # Arguments
    ///
    /// * `cancel_label` - Cancel label string (for example `"Save"`).
    ///
    /// # Returns
    ///
    /// Updated `KeyringPrompt` with `cancel label` configured, allowing chained builder calls.
    #[must_use]
    pub fn with_cancel_label(mut self, cancel_label: AzString) -> Self {
        self.cancel_label = cancel_label;
        self
    }

    /// The same prompt for an item called `item_label` in the system's keyring. macOS shows the
    /// name an item was first stored with, so give it from the first store on.
    ///
    /// # Arguments
    ///
    /// * `item_label` - Name of the item (for example `"Notes: password of anna@example.org"`).
    ///
    /// # Returns
    ///
    /// Updated `KeyringPrompt` with `item label` configured, allowing chained builder calls.
    #[must_use]
    pub fn with_item_label(mut self, item_label: AzString) -> Self {
        self.item_label = item_label;
        self
    }
}

/// A keyring operation queued by a callback and dispatched to the platform backend by the layout
/// pass.
///
/// The callbacks are `CallbackInfo::keyring_store`, `keyring_store_protected`, `keyring_get`,
/// `keyring_unlock` and `keyring_delete`. `secret` is an [`AzString`] (typically a password or
/// token; binary blobs should be base64-encoded by the caller), and `key` is scoped to a
/// [`KeyringNamespace`] (the app's own unless specified).
#[repr(C, u8)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KeyringRequest {
    /// Writes `secret` under `key`, overwriting any existing value while enforcing `protection`.
    ///
    /// Protection above `DeviceUnlocked` may display the authentication sheet (`prompt`) and
    /// returns `NotEnrolled` or `Unavailable` if the device cannot satisfy the requested level;
    /// items are never downgraded.
    Store {
        key: AzString,
        secret: AzString,
        protection: KeyringProtection,
        prompt: KeyringPrompt,
    },
    /// Read the secret stored under `key` without the user: an unprotected item answers
    /// `Retrieved`, a protected one `WouldPrompt` (no sheet), a protected one whose enrolled set
    /// changed `Invalidated`.
    Get { key: AzString },
    /// Read the secret stored under `key` behind the user check its protection asks (the only
    /// read that shows the sheet, with `prompt`). An unprotected item is read plainly.
    Unlock { key: AzString, prompt: KeyringPrompt },
    /// Remove the item stored under `key` and its record (no-op if absent); never a sheet.
    Delete { key: AzString },
}

impl KeyringRequest {
    /// The key the op names.
    #[must_use]
    pub const fn key(&self) -> &AzString {
        match self {
            Self::Store { key, .. }
            | Self::Get { key }
            | Self::Unlock { key, .. }
            | Self::Delete { key } => key,
        }
    }

    /// `true` for the ops that may show the user-check sheet: an `Unlock`, and a `Store` of a
    /// protected level.
    #[must_use]
    pub const fn may_show_sheet(&self) -> bool {
        match self {
            Self::Store { protection, .. } => protection.needs_user(),
            Self::Unlock { .. } => true,
            Self::Get { .. } | Self::Delete { .. } => false,
        }
    }
}

#[allow(variant_size_differences)]
// repr(C,u8) FFI enum: boxing the large variant would change the C ABI (api.json bindings); size
// disparity accepted
/// Outcome of a `KeyringRequest`, delivered to callbacks via `CallbackInfo::get_keyring_result()`.
/// Variants after `Error` indicate specific failure reasons.
#[repr(C, u8)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KeyringResult {
    /// A `Store` succeeded.
    Stored,
    /// A `Get` / `Unlock` returned the secret.
    Retrieved(AzString),
    /// A `Delete` succeeded (the key is now absent).
    Deleted,
    /// The requested key was not present in the keyring.
    NotFound,
    /// System policy, ACL, or ownership refused access (distinct from user cancellation
    /// `Cancelled` and prompt-required `WouldPrompt`).
    Denied,
    /// No keyring backend is available on this platform / it isn't
    /// configured (e.g. Linux without a running secret service).
    Unavailable,
    /// A platform error occurred (locked keychain, I/O, unmapped code); the backend logs the
    /// OS code.
    Error,
    /// The user dismissed the sheet (cancel, back, the negative button, the system cancelled it).
    Cancelled,
    /// The biometric did not match and the tries are used up; no lockout yet.
    Failed,
    /// Too many failures: biometrics are locked until the passcode is entered.
    LockedOut,
    /// The protection cannot be met or bound: no biometric enrolled, no passcode / PIN set, no
    /// Windows Hello key. The item was not stored weaker.
    NotEnrolled,
    /// The enrolled biometric set changed (or the key was permanently invalidated): the secret
    /// is gone, store it again.
    Invalidated,
    /// A user check (or, for a quiet op, the system keychain's own dialog) would be needed;
    /// none was shown. Wait for the user's own action, then `Unlock`.
    WouldPrompt,
}

impl KeyringResult {
    /// The retrieved secret, if this is a successful `Get`.
    #[must_use]
    pub const fn secret(&self) -> Option<&AzString> {
        match self {
            Self::Retrieved(s) => Some(s),
            _ => None,
        }
    }

    /// `true` for the success outcomes (`Stored` / `Retrieved` / `Deleted`).
    #[must_use]
    pub const fn is_ok(&self) -> bool {
        matches!(self, Self::Stored | Self::Retrieved(_) | Self::Deleted)
    }

    /// `true` when the user's check did not pass: they canceled, the biometric did not match,
    /// or biometrics are locked out. The app offers its own fallback (the password).
    #[must_use]
    pub const fn is_user_refusal(&self) -> bool {
        matches!(self, Self::Cancelled | Self::Failed | Self::LockedOut)
    }

    /// `true` when the op needs the user and was not allowed to ask: the app calls `Unlock`
    /// from the user's next action.
    #[must_use]
    pub const fn needs_user(&self) -> bool {
        matches!(self, Self::WouldPrompt)
    }
}

/// Quiet pre-check indicating what reading a key requires (inspected from item metadata
/// without showing a system prompt).
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub enum KeyringNeed {
    /// No entry is stored under this key (reads return `NotFound`).
    #[default]
    NotFound,
    /// A read answers at once, no sheet (`DeviceUnlocked`).
    Nothing,
    /// System keyring collection or keychain is locked; non-quiet reads trigger the OS unlock
    /// dialog.
    Unlock,
    /// `Unlock` shows a sheet that takes a biometric or the device passcode.
    UserPresence,
    /// `Unlock` shows a sheet that takes a biometric only.
    Biometric,
    /// The item can no longer be opened (the enrolled set changed): store it again.
    Invalidated,
    /// No keyring backend here.
    Unavailable,
    /// The probe itself failed (the backend logs why).
    Error,
}

/// What this device does for a `KeyringProtection` level, asked quietly. The honest answer to
/// "is my secret held by hardware?": the guide has the per-platform table.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub enum KeyringSupport {
    /// OS or secure hardware (Secure Enclave, Android Keystore TEE/`StrongBox`, or TPM) gates
    /// secret release behind user verification.
    Hardware,
    /// azul runs the user check and then reads an item that is not itself bound to it: a
    /// boolean gate. Another process of the same user can read the item without the check.
    Library,
    /// Device supports user verification, but no biometric, passcode, PIN, or Windows Hello
    /// credential is enrolled.
    NotEnrolled,
    /// This device cannot do it: no sensor, no backend, or the platform has no such level (Windows
    /// Hello cannot require a biometric over the PIN).
    #[default]
    Unavailable,
}

// FFI Option wrapper for `CallbackInfo::get_keyring_result() -> Option<KeyringResult>` (`copy = false`
// because `Retrieved` carries an `AzString`).
impl_option!(
    KeyringResult,
    OptionKeyringResult,
    copy = false,
    [Debug, Clone, PartialEq, Eq]
);

#[cfg(test)]
#[path = "keyring_test.rs"]
mod keyring_test;
