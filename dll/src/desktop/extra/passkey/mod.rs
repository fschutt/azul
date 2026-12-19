//! The desktop side of `Passkey` (`unified::passkey` has the types and the checks): the E2E
//! mock store when a scenario armed it, else the platform.
//!
//! The platform calls, one file per platform beside this one (the mapping table is in the
//! passkey design, `PLAN.md` of the bridge):
//!
//! - macOS 12+ / iOS 15+: `ASAuthorizationPlatformPublicKeyCredentialProvider` and
//!   `ASAuthorizationController`; PRF from macOS 15 / iOS 18. The app needs the relying party's
//!   `webcredentials:` associated domain.
//! - Windows 10 / 11: webauthn.dll `WebAuthNAuthenticatorMakeCredential` /
//!   `WebAuthNAuthenticatorGetAssertion`, PRF through hmac-secret where the API version has it.
//! - Android 9+: Credential Manager `CreatePublicKeyCredentialRequest` /
//!   `GetPublicKeyCredentialOption`; the relying party's Digital Asset Links file names the app.
//! - Linux: no platform authenticator (a FIDO2 USB path through libfido2 comes later).
//!
//! macOS is wired (`apple.rs`); elsewhere a call outside an armed scenario ends `NotAvailable`.

use azul_core::{refany::RefAny, task::RequestId};
use azul_css::{OptionU8Vec, U8Vec};
use azul_layout::{
    callbacks::ResumeCallback,
    request::{
        self,
        mock::{self, Answer, MockPasskey},
    },
};

/// The raw answers of a platform read into results (every desktop; tested on every host).
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
mod answer;
#[cfg(target_os = "macos")]
mod apple;

use crate::unified::passkey::{
    parse_byte_list, parse_prf_by_credential, PasskeyAssertion, PasskeyAttachment, PasskeyCapabilities,
    PasskeyCreateOptions, PasskeyGetOptions, PasskeyRegistration, PasskeyStatus,
};

/// What the platform offers; under an armed scenario, what the mock offers (a platform
/// authenticator with PRF).
#[must_use]
pub fn capabilities() -> PasskeyCapabilities {
    if mock::is_armed() {
        return mocked_capabilities();
    }
    platform_capabilities()
}

/// `Passkey::create` once the options passed the checks.
pub fn create(options: PasskeyCreateOptions, data: RefAny, on_result: ResumeCallback) -> RequestId {
    match mock::take_passkey("Passkey::create") {
        Answer::NotArmed => platform_create(&options, data, on_result),
        answer => request::complete(data, on_result, registration_from(answer, &options)),
    }
}

/// `Passkey::get` once the options passed the checks.
pub fn get(options: PasskeyGetOptions, data: RefAny, on_result: ResumeCallback) -> RequestId {
    match mock::take_passkey("Passkey::get") {
        Answer::NotArmed => platform_get(&options, data, on_result),
        answer => request::complete(data, on_result, assertion_from(answer, &options)),
    }
}

/// `Passkey::cancel`: a platform request still running resumes with `Abort`; a mocked one has
/// ended already.
#[must_use]
pub fn cancel(request: RequestId) -> bool {
    #[cfg(target_os = "macos")]
    {
        apple::cancel(request)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = request;
        false
    }
}

/// The capabilities a scenario's mock answers with.
#[must_use]
pub const fn mocked_capabilities() -> PasskeyCapabilities {
    PasskeyCapabilities {
        platform_authenticator: true,
        user_verifying_platform_authenticator: true,
        prf: true,
        conditional_get: false,
        hybrid_transport: false,
    }
}

#[cfg(target_os = "macos")]
fn platform_capabilities() -> PasskeyCapabilities {
    apple::capabilities()
}

#[cfg(target_os = "macos")]
fn platform_create(options: &PasskeyCreateOptions, data: RefAny, on_result: ResumeCallback) -> RequestId {
    match apple::create(options) {
        Ok(started) => {
            let id = request::defer(data, on_result, started.poll);
            apple::bind(started.key, id);
            id
        }
        Err((status, why)) => request::complete(data, on_result, PasskeyRegistration::ended(status, &why)),
    }
}

#[cfg(target_os = "macos")]
fn platform_get(options: &PasskeyGetOptions, data: RefAny, on_result: ResumeCallback) -> RequestId {
    match apple::get(options) {
        Ok(started) => {
            let id = request::defer(data, on_result, started.poll);
            apple::bind(started.key, id);
            id
        }
        Err((status, why)) => request::complete(data, on_result, PasskeyAssertion::ended(status, &why)),
    }
}

#[cfg(not(target_os = "macos"))]
fn platform_capabilities() -> PasskeyCapabilities {
    PasskeyCapabilities::none()
}

#[cfg(not(target_os = "macos"))]
fn platform_create(_options: &PasskeyCreateOptions, data: RefAny, on_result: ResumeCallback) -> RequestId {
    request::complete(
        data,
        on_result,
        PasskeyRegistration::ended(PasskeyStatus::NotAvailable, "no passkey platform is wired on this system yet"),
    )
}

#[cfg(not(target_os = "macos"))]
fn platform_get(_options: &PasskeyGetOptions, data: RefAny, on_result: ResumeCallback) -> RequestId {
    request::complete(
        data,
        on_result,
        PasskeyAssertion::ended(PasskeyStatus::NotAvailable, "no passkey platform is wired on this system yet"),
    )
}

fn output(prf: Option<[u8; 32]>, asked: bool) -> OptionU8Vec {
    match prf {
        Some(bytes) if asked => OptionU8Vec::Some(U8Vec::from_vec(bytes.to_vec())),
        _ => OptionU8Vec::None,
    }
}

/// The registration a mocked answer gives: `Ok` with the credential id, `prf_enabled` when the
/// mock has a PRF output, and that output as `prf_first` when `prf_first` was asked; `null` (the
/// person cancels) or nothing queued: `NotAllowed`.
#[must_use]
pub fn registration_from(answer: Answer<Option<MockPasskey>>, options: &PasskeyCreateOptions) -> PasskeyRegistration {
    match answer {
        Answer::Mocked(Some(passkey)) => {
            if parse_byte_list(options.exclude_credentials.as_slice())
                .is_some_and(|excluded| excluded.contains(&passkey.credential_id.as_slice()))
            {
                return PasskeyRegistration::ended(PasskeyStatus::InvalidState, "the authenticator holds an excluded passkey");
            }
            PasskeyRegistration {
                credential_id: U8Vec::from_vec(passkey.credential_id),
                attachment: PasskeyAttachment::Platform,
                prf_enabled: passkey.prf.is_some(),
                prf_first: output(passkey.prf, options.prf_first.is_some()),
                ..PasskeyRegistration::ended(PasskeyStatus::Ok, "")
            }
        }
        Answer::Mocked(None) | Answer::Unmocked => PasskeyRegistration::ended(PasskeyStatus::NotAllowed, "cancelled"),
        Answer::NotArmed => PasskeyRegistration::ended(PasskeyStatus::NotAvailable, "not an armed scenario"),
    }
}

/// The assertion a mocked answer gives: `Ok` with the credential id and, when a PRF input was
/// asked (`prf_first`, or `prf_by_credential` naming the passkey), the mock's output as
/// `prf_first`; a passkey `allow_credentials` does not name, `null` or nothing queued:
/// `NotAllowed`. The mock signs nothing: an app does not verify its own assertion.
#[must_use]
pub fn assertion_from(answer: Answer<Option<MockPasskey>>, options: &PasskeyGetOptions) -> PasskeyAssertion {
    match answer {
        Answer::Mocked(Some(passkey)) => {
            let id = passkey.credential_id.as_slice();
            let allowed = parse_byte_list(options.allow_credentials.as_slice()).unwrap_or_default();
            if !allowed.is_empty() && !allowed.contains(&id) {
                return PasskeyAssertion::ended(PasskeyStatus::NotAllowed, "no passkey of allow_credentials answered");
            }
            let by_credential = parse_prf_by_credential(options.prf_by_credential.as_slice())
                .unwrap_or_default()
                .iter()
                .any(|(credential, _)| *credential == id);
            let asked = options.prf_first.is_some() || by_credential;
            PasskeyAssertion {
                credential_id: U8Vec::from_vec(passkey.credential_id.clone()),
                prf_first: output(passkey.prf, asked),
                ..PasskeyAssertion::ended(PasskeyStatus::Ok, "")
            }
        }
        Answer::Mocked(None) | Answer::Unmocked => PasskeyAssertion::ended(PasskeyStatus::NotAllowed, "cancelled"),
        Answer::NotArmed => PasskeyAssertion::ended(PasskeyStatus::NotAvailable, "not an armed scenario"),
    }
}

#[cfg(test)]
#[path = "mod_test.rs"]
mod tests;
