//! Unified `AuthSession` namespace for native OAuth 2.0 sign-in flows.
//!
//! Re-exports `desktop::extra::auth_session` on desktop/mobile; on wasm, provides layout-compatible
//! `#[repr(C)]` stubs that return `AuthSessionStatus::Unsupported` and empty PKCE values.

#[cfg(az_desktop)]
pub use crate::desktop::extra::auth_session::{create_pkce, AuthSession};

#[cfg(any(target_arch = "wasm32", az_engine_stubs))]
use azul_core::{refany::RefAny, task::RequestId};
#[cfg(any(target_arch = "wasm32", az_engine_stubs))]
use azul_css::AzString;
#[cfg(any(target_arch = "wasm32", az_engine_stubs))]
use azul_layout::{
    auth_session::{AuthPkce, AuthRequest, AuthSessionResult, AuthSessionStatus},
    callbacks::{CallbackInfo, ResumeCallback},
};

/// wasm stub of the desktop `AuthSession` namespace; `#[repr(C)]` layout MUST match.
#[cfg(any(target_arch = "wasm32", az_engine_stubs))]
#[repr(C)]
#[derive(Debug, Copy, Clone, PartialEq, Eq, Hash, Default)]
pub struct AuthSession {
    pub _reserved: u8,
}

#[cfg(any(target_arch = "wasm32", az_engine_stubs))]
impl AuthSession {
    pub const fn new() -> Self {
        Self { _reserved: 0 }
    }

    /// Starts an OAuth sign-in flow for `request` and invokes `on_result` with an `AuthSessionResult` when completed.
    pub fn start(
        _info: &mut CallbackInfo,
        request: AuthRequest,
        data: RefAny,
        on_result: ResumeCallback,
    ) -> RequestId {
        azul_layout::request::complete(
            data,
            on_result,
            AuthSessionResult::ended(
                AuthSessionStatus::Unsupported,
                request.redirect_uri.as_str(),
                "a sign-in session needs a desktop or a phone; the web build has none yet",
            ),
        )
    }
}

/// Generates a fresh PKCE verifier/challenge pair and state parameter from OS randomness.
#[cfg(any(target_arch = "wasm32", az_engine_stubs))]
#[must_use]
pub fn create_pkce() -> AuthPkce {
    AuthPkce {
        code_verifier: AzString::default(),
        code_challenge: AzString::default(),
        state: AzString::default(),
    }
}
