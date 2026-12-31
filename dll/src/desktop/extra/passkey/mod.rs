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
//! - Android 14+: the system's Credential Manager, which hands the request to the person's password
//!   manager (`android.rs`); the relying party's Digital Asset Links file names the app.
//! - Linux: no platform authenticator (a FIDO2 USB path through libfido2 comes later).
//!
//! macOS (`apple.rs`), Windows (`windows.rs`) and Android are wired; elsewhere a call outside an
//! armed scenario ends `NotAvailable`. All own a running request inside its poll (`pending.rs`).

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
#[cfg_attr(not(any(target_os = "macos", target_os = "windows", target_os = "android")), allow(dead_code))]
mod answer;
#[cfg(all(target_os = "android", feature = "jni"))]
mod android;
#[cfg(target_os = "macos")]
mod apple;
/// What a running platform request hands its poll (tested on every host).
#[cfg_attr(not(any(target_os = "macos", target_os = "windows", target_os = "android")), allow(dead_code))]
mod pending;
#[cfg(target_os = "windows")]
mod windows;
/// WebAuthn's JSON, which Android's password managers read and write (tested on every host).
#[cfg_attr(not(target_os = "android"), allow(dead_code))]
mod web_json;
/// The Windows path's client data, PRF salts and versions (tested on every host).
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
mod windows_logic;

#[cfg(all(target_os = "android", feature = "jni"))]
use self::android as platform;
#[cfg(target_os = "macos")]
use self::apple as platform;
#[cfg(target_os = "windows")]
use self::windows as platform;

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

/// `Passkey::cancel`: a platform request still running leaves the request queue and resumes with
/// `Abort` (its poll is dropped, which closes the sheet); a mocked one has ended already.
#[must_use]
pub fn cancel(request: RequestId) -> bool {
    request::cancel(request)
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

#[cfg(any(target_os = "macos", target_os = "windows", all(target_os = "android", feature = "jni")))]
fn platform_capabilities() -> PasskeyCapabilities {
    platform::capabilities()
}

#[cfg(any(target_os = "macos", target_os = "windows", all(target_os = "android", feature = "jni")))]
fn platform_create(options: &PasskeyCreateOptions, data: RefAny, on_result: ResumeCallback) -> RequestId {
    match platform::create(options) {
        Ok(started) => request::defer_cancellable(data, on_result, started.poll, started.on_cancel),
        Err((status, why)) => request::complete(data, on_result, PasskeyRegistration::ended(status, &why)),
    }
}

#[cfg(any(target_os = "macos", target_os = "windows", all(target_os = "android", feature = "jni")))]
fn platform_get(options: &PasskeyGetOptions, data: RefAny, on_result: ResumeCallback) -> RequestId {
    match platform::get(options) {
        Ok(started) => request::defer_cancellable(data, on_result, started.poll, started.on_cancel),
        Err((status, why)) => request::complete(data, on_result, PasskeyAssertion::ended(status, &why)),
    }
}

#[cfg(not(any(target_os = "macos", target_os = "windows", all(target_os = "android", feature = "jni"))))]
fn platform_capabilities() -> PasskeyCapabilities {
    PasskeyCapabilities::none()
}

#[cfg(not(any(target_os = "macos", target_os = "windows", all(target_os = "android", feature = "jni"))))]
fn platform_create(_options: &PasskeyCreateOptions, data: RefAny, on_result: ResumeCallback) -> RequestId {
    request::complete(
        data,
        on_result,
        PasskeyRegistration::ended(PasskeyStatus::NotAvailable, "no passkey platform is wired on this system yet"),
    )
}

#[cfg(not(any(target_os = "macos", target_os = "windows", all(target_os = "android", feature = "jni"))))]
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
/// `prf_first`; a passkey `allow_credentials` does not name: `NoPasskey`; `null` or nothing queued:
/// `NotAllowed`. The mock signs nothing: an app does not verify its own assertion.
#[must_use]
pub fn assertion_from(answer: Answer<Option<MockPasskey>>, options: &PasskeyGetOptions) -> PasskeyAssertion {
    match answer {
        Answer::Mocked(Some(passkey)) => {
            let id = passkey.credential_id.as_slice();
            let allowed = parse_byte_list(options.allow_credentials.as_slice()).unwrap_or_default();
            if !allowed.is_empty() && !allowed.contains(&id) {
                return PasskeyAssertion::ended(PasskeyStatus::NoPasskey, "no passkey of allow_credentials answered");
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
