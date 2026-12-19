//! Unified `Passkey` namespace (WebAuthn registration and PRF assertions). See [`crate::unified`].
//!
//! Native targets re-export `desktop::extra::passkey`; wasm and `az_engine_stubs` builds get
//! `#[repr(C)]` stubs of the same layout whose calls complete at once with `NotAvailable`.
//! The web implementation (WebAuthn) belongs in the lift-replacement DLL, not here and not in
//! `dll/src/web`: an app calls the same `Passkey` API on every target.

#[cfg(az_desktop)]
pub use crate::desktop::extra::passkey::*;

#[cfg(any(target_arch = "wasm32", az_engine_stubs))]
use azul_core::{refany::RefAny, task::RequestId};
#[cfg(any(target_arch = "wasm32", az_engine_stubs))]
use azul_css::{AzString, OptionU8Vec, U8Vec};
#[cfg(any(target_arch = "wasm32", az_engine_stubs))]
use azul_layout::callbacks::ResumeCallback;

/// wasm stub of the desktop `Passkey` namespace; `#[repr(C)]` layout MUST match.
#[cfg(any(target_arch = "wasm32", az_engine_stubs))]
#[repr(C)]
#[derive(Debug, Copy, Clone, PartialEq, Eq, Hash, Default)]
pub struct Passkey {
    pub _reserved: u8,
}

/// wasm stub of the desktop `PasskeyStatus`; variants and order MUST match.
#[cfg(any(target_arch = "wasm32", az_engine_stubs))]
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum PasskeyStatus {
    Ok,
    Cancelled,
    NoPrf,
    NoCredential,
    NotAvailable,
    Failed,
}

/// wasm stub of the desktop `PasskeyRegistration`; `#[repr(C)]` layout MUST match.
#[cfg(any(target_arch = "wasm32", az_engine_stubs))]
#[repr(C)]
#[derive(Debug, Clone)]
pub struct PasskeyRegistration {
    pub credential_id: U8Vec,
    pub public_key_spki: U8Vec,
    pub public_key_alg: i64,
    pub client_data_json: U8Vec,
    pub auth_data: U8Vec,
    pub prf_supported: bool,
    pub status: PasskeyStatus,
}

#[cfg(any(target_arch = "wasm32", az_engine_stubs))]
azul_css::impl_option!(
    PasskeyRegistration,
    OptionPasskeyRegistration,
    copy = false,
    [Debug, Clone]
);

#[cfg(any(target_arch = "wasm32", az_engine_stubs))]
impl PasskeyRegistration {
    #[must_use]
    pub const fn with_status(status: PasskeyStatus) -> Self {
        Self {
            credential_id: U8Vec::new(),
            public_key_spki: U8Vec::new(),
            public_key_alg: 0,
            client_data_json: U8Vec::new(),
            auth_data: U8Vec::new(),
            prf_supported: false,
            status,
        }
    }

    pub fn downcast(mut result: RefAny) -> OptionPasskeyRegistration {
        result.downcast_ref::<Self>().map(|r| r.clone()).into()
    }
}

/// wasm stub of the desktop `PasskeyPrf`; `#[repr(C)]` layout MUST match.
#[cfg(any(target_arch = "wasm32", az_engine_stubs))]
#[repr(C)]
#[derive(Debug, Clone)]
pub struct PasskeyPrf {
    pub credential_id: U8Vec,
    pub output: OptionU8Vec,
    pub client_data_json: U8Vec,
    pub auth_data: U8Vec,
    pub signature_der: U8Vec,
    pub status: PasskeyStatus,
}

#[cfg(any(target_arch = "wasm32", az_engine_stubs))]
azul_css::impl_option!(PasskeyPrf, OptionPasskeyPrf, copy = false, [Debug, Clone]);

#[cfg(any(target_arch = "wasm32", az_engine_stubs))]
impl PasskeyPrf {
    #[must_use]
    pub const fn with_status(status: PasskeyStatus) -> Self {
        Self {
            credential_id: U8Vec::new(),
            output: OptionU8Vec::None,
            client_data_json: U8Vec::new(),
            auth_data: U8Vec::new(),
            signature_der: U8Vec::new(),
            status,
        }
    }

    pub fn downcast(mut result: RefAny) -> OptionPasskeyPrf {
        result.downcast_ref::<Self>().map(|r| r.clone()).into()
    }
}

#[cfg(any(target_arch = "wasm32", az_engine_stubs))]
impl Passkey {
    #[must_use]
    pub const fn new() -> Self {
        Self { _reserved: 0 }
    }

    /// No passkeys here. A lifted web build gets its passkeys from the lift-replacement DLL,
    /// whose `Passkey` calls WebAuthn; this stub is not that implementation.
    #[must_use]
    pub fn is_available() -> bool {
        false
    }

    /// Completes at once with `NotAvailable`.
    #[allow(clippy::needless_pass_by_value)]
    pub fn register(
        _rp_id: AzString,
        _user_id: U8Vec,
        _user_name: AzString,
        _challenge: U8Vec,
        data: RefAny,
        on_result: ResumeCallback,
    ) -> RequestId {
        azul_layout::request::complete(
            data,
            on_result,
            PasskeyRegistration::with_status(PasskeyStatus::NotAvailable),
        )
    }

    /// Completes at once with `NotAvailable`.
    #[allow(clippy::needless_pass_by_value)]
    pub fn prf(
        _rp_id: AzString,
        _credential_ids: U8Vec,
        _challenge: U8Vec,
        _salt: U8Vec,
        data: RefAny,
        on_result: ResumeCallback,
    ) -> RequestId {
        azul_layout::request::complete(
            data,
            on_result,
            PasskeyPrf::with_status(PasskeyStatus::NotAvailable),
        )
    }
}
