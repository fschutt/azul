//! Unified `Keyring` namespace for blocking worker-thread credential calls (see [`crate::unified`]).
//!
//! Native targets re-export `desktop::extra::keyring::Keyring`; wasm provides a matching
//! `#[repr(C)]` stub returning `Unavailable`.

#[cfg(any(target_arch = "wasm32", az_engine_stubs))]
use azul_core::keyring::{
    KeyringNamespace, KeyringNeed, KeyringPrompt, KeyringProtection, KeyringResult, KeyringSupport,
};
#[cfg(any(target_arch = "wasm32", az_engine_stubs))]
use azul_css::AzString;

#[cfg(az_desktop)]
pub use crate::desktop::extra::keyring::Keyring;

/// wasm stub of the desktop `Keyring` namespace; `#[repr(C)]` layout MUST match.
#[cfg(any(target_arch = "wasm32", az_engine_stubs))]
#[repr(C)]
#[derive(Debug, Copy, Clone, PartialEq, Eq, Hash, Default)]
pub struct Keyring {
    pub _reserved: u8,
}

#[cfg(any(target_arch = "wasm32", az_engine_stubs))]
impl Keyring {
    pub const fn new() -> Self {
        Self { _reserved: 0 }
    }
    /// No keyring on wasm.
    pub fn get_blocking(_key: AzString) -> KeyringResult {
        KeyringResult::Unavailable
    }
    /// No keyring on wasm.
    pub fn store_blocking(_key: AzString, _secret: AzString) -> KeyringResult {
        KeyringResult::Unavailable
    }
    /// No keyring on wasm.
    pub fn delete_blocking(_key: AzString) -> KeyringResult {
        KeyringResult::Unavailable
    }
    /// No keyring on wasm.
    pub fn get_blocking_in(_namespace: KeyringNamespace, _key: AzString) -> KeyringResult {
        KeyringResult::Unavailable
    }
    /// No keyring on wasm.
    pub fn store_blocking_in(
        _namespace: KeyringNamespace,
        _key: AzString,
        _secret: AzString,
    ) -> KeyringResult {
        KeyringResult::Unavailable
    }
    /// No keyring on wasm.
    pub fn delete_blocking_in(_namespace: KeyringNamespace, _key: AzString) -> KeyringResult {
        KeyringResult::Unavailable
    }
    /// Reads a credential from `namespace` without triggering interactive OS unlock or biometric prompts (returns `Denied` if user interaction would be required).
    pub fn get_quietly_in(_namespace: KeyringNamespace, _key: AzString) -> KeyringResult {
        KeyringResult::Unavailable
    }
    /// `store_blocking_in` without ever showing a prompt (`Denied` where
    /// the system would have to ask).
    pub fn store_quietly_in(
        _namespace: KeyringNamespace,
        _key: AzString,
        _secret: AzString,
    ) -> KeyringResult {
        KeyringResult::Unavailable
    }
    /// `delete_blocking_in` without ever showing a prompt (`Denied`
    /// where the system would have to ask).
    pub fn delete_quietly_in(_namespace: KeyringNamespace, _key: AzString) -> KeyringResult {
        KeyringResult::Unavailable
    }
    /// No keyring on wasm.
    #[must_use]
    pub fn store_protected_blocking_in(
        _namespace: KeyringNamespace,
        _key: AzString,
        _secret: AzString,
        _protection: KeyringProtection,
        _prompt: KeyringPrompt,
    ) -> KeyringResult {
        KeyringResult::Unavailable
    }
    /// No keyring on wasm.
    #[must_use]
    pub fn unlock_blocking_in(_namespace: KeyringNamespace, _key: AzString, _prompt: KeyringPrompt) -> KeyringResult {
        KeyringResult::Unavailable
    }
    /// No keyring on wasm.
    #[must_use]
    pub fn store_named_quietly_in(
        _namespace: KeyringNamespace,
        _key: AzString,
        _secret: AzString,
        _prompt: KeyringPrompt,
    ) -> KeyringResult {
        KeyringResult::Unavailable
    }
    /// No keyring on wasm.
    pub fn needs_prompt(_key: AzString) -> KeyringNeed {
        KeyringNeed::Unavailable
    }
    /// No keyring on wasm.
    pub fn needs_prompt_in(_namespace: KeyringNamespace, _key: AzString) -> KeyringNeed {
        KeyringNeed::Unavailable
    }
    /// No keyring on wasm.
    pub fn support(_protection: KeyringProtection) -> KeyringSupport {
        KeyringSupport::Unavailable
    }
}
