//! Passkeys (WebAuthn): register one, and ask it for its PRF output (`Passkey::register`,
//! `Passkey::prf`), resumable like `FileDialog`: the call returns a `RequestId`, and the
//! result (`PasskeyRegistration`, `PasskeyPrf`) reaches the app's `ResumeCallback` on the next
//! pump, never inside the call (`azul_layout::request::complete`).
//!
//! Every platform answers `NotAvailable` for now; under an armed E2E mock store the answer is
//! the scenario's (the `mock` op's `passkey` key), so scripts register and assert without a
//! system sheet. The platform calls to add, one file per platform beside this one (the design
//! is `libs/storage/src/crypto/passkey.rs`):
//!
//! - macOS 15, iOS 18: `ASAuthorizationPlatformPublicKeyCredentialProvider` with
//!   `.prf = .checkForSupport` (registration) and `.prf = .inputValues(..)` (assertion); the app
//!   needs the relying party's `webcredentials:` associated domain.
//! - Windows 10 / 11: webauthn.dll `WebAuthNAuthenticatorMakeCredential` /
//!   `WebAuthNAuthenticatorGetAssertion` with the `hmac-secret` extension (PRF where the API
//!   version offers it).
//! - Android 9+: Credential Manager `CreatePublicKeyCredentialRequest` /
//!   `GetPublicKeyCredentialOption` with the `prf` extension; the relying party's Digital Asset
//!   Links file names the app.
//! - Linux: libfido2 with `hmac-secret` for security keys.

use azul_core::{refany::RefAny, task::RequestId};
use azul_css::{AzString, OptionU8Vec, U8Vec};
use azul_layout::{
    callbacks::ResumeCallback,
    request::{
        self,
        mock::{Answer, MockPasskey},
    },
};

/// The most bytes of one credential id (WebAuthn's limit).
pub const MAX_CREDENTIAL_ID_LEN: usize = 1023;
/// The most credential ids one `credential_ids` list of `Passkey::prf` holds.
pub const MAX_CREDENTIAL_IDS: usize = 64;

/// Static-method namespace of the passkey calls (`Passkey::register`, `Passkey::prf`).
#[repr(C)]
#[derive(Debug, Copy, Clone, PartialEq, Eq, Hash, Default)]
pub struct Passkey {
    /// Placeholder byte reserved for C ABI struct compatibility (zero in normal use).
    pub _reserved: u8,
}

/// How a `Passkey::register` or `Passkey::prf` ended.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum PasskeyStatus {
    /// The passkey answered.
    Ok,
    /// The person closed the system's sheet.
    Cancelled,
    /// The authenticator has no PRF extension: it signs, but gives no output.
    NoPrf,
    /// No passkey of the relying party (of the ones `credential_ids` names) is on this device.
    NoCredential,
    /// This platform offers no passkeys to the app.
    NotAvailable,
    /// The platform refused the request (a malformed argument, an app not associated with the
    /// relying party, an authenticator error).
    Failed,
}

/// Result of `Passkey::register`: the new credential's id and public key, the signed
/// registration data, and whether the authenticator has PRF.
#[repr(C)]
#[derive(Debug, Clone)]
pub struct PasskeyRegistration {
    /// The new credential's id (empty unless `status` is `Ok`).
    pub credential_id: U8Vec,
    /// The credential's public key, DER `SubjectPublicKeyInfo` (empty when the platform gives
    /// none).
    pub public_key_spki: U8Vec,
    /// The COSE algorithm of the public key (`-7` for ES256, `-8` for EdDSA; `0` when none).
    pub public_key_alg: i64,
    /// The client data JSON the authenticator signed over.
    pub client_data_json: U8Vec,
    /// The authenticator data of the registration.
    pub auth_data: U8Vec,
    /// Whether the authenticator has the PRF extension (`Passkey::prf` can then give an output).
    pub prf_supported: bool,
    /// How the registration ended.
    pub status: PasskeyStatus,
}

azul_css::impl_option!(
    PasskeyRegistration,
    OptionPasskeyRegistration,
    copy = false,
    [Debug, Clone]
);

impl PasskeyRegistration {
    /// A registration that ended with `status` and carries nothing else.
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

    /// Downcast the `result` `RefAny` delivered to a `ResumeCallback`.
    ///
    /// # Arguments
    ///
    /// * `result` - Result parameter (`RefAny`, for example `RefAny::new(MyState::default())`).
    ///
    /// # Returns
    ///
    /// `OptionPasskeyRegistration::Some(PasskeyRegistration)` when available, or `OptionPasskeyRegistration::None` if absent.
    pub fn downcast(mut result: RefAny) -> OptionPasskeyRegistration {
        result.downcast_ref::<Self>().map(|r| r.clone()).into()
    }
}

/// Result of `Passkey::prf`: the PRF output and the assertion it came with.
#[repr(C)]
#[derive(Debug, Clone)]
pub struct PasskeyPrf {
    /// The credential that answered.
    pub credential_id: U8Vec,
    /// The PRF output: 32 bytes when `status` is `Ok`, else `None`.
    pub output: OptionU8Vec,
    /// The client data JSON the authenticator signed over.
    pub client_data_json: U8Vec,
    /// The authenticator data of the assertion.
    pub auth_data: U8Vec,
    /// The assertion's signature over `auth_data` and the hash of `client_data_json`, DER.
    pub signature_der: U8Vec,
    /// How the assertion ended.
    pub status: PasskeyStatus,
}

azul_css::impl_option!(PasskeyPrf, OptionPasskeyPrf, copy = false, [Debug, Clone]);

impl PasskeyPrf {
    /// An assertion that ended with `status` and carries nothing else.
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

    /// Downcast the `result` `RefAny` delivered to a `ResumeCallback`.
    ///
    /// # Arguments
    ///
    /// * `result` - Result parameter (`RefAny`, for example `RefAny::new(MyState::default())`).
    ///
    /// # Returns
    ///
    /// `OptionPasskeyPrf::Some(PasskeyPrf)` when available, or `OptionPasskeyPrf::None` if absent.
    pub fn downcast(mut result: RefAny) -> OptionPasskeyPrf {
        result.downcast_ref::<Self>().map(|r| r.clone()).into()
    }
}

impl Passkey {
    /// A zero-initialized handle; the struct only exists so the FFI layer can hang static
    /// methods off it.
    #[must_use]
    pub const fn new() -> Self {
        Self { _reserved: 0 }
    }

    /// Whether the platform offers passkeys with the PRF extension.
    ///
    /// # Returns
    ///
    /// `true` when `Passkey::register` and `Passkey::prf` can reach an authenticator.
    #[must_use]
    pub fn is_available() -> bool {
        request::mock::is_armed()
    }

    /// Registers a new passkey for the relying party `rp_id` and invokes `on_result` with a `PasskeyRegistration` (its `status` says how it ended, `prf_supported` whether the authenticator has PRF).
    ///
    /// # Arguments
    ///
    /// * `rp_id` - The relying party id, a domain (for example `"azlin.io"`).
    /// * `user_id` - The user handle stored with the passkey: random bytes, at most 64.
    /// * `user_name` - The name the system's sheet shows for the passkey.
    /// * `challenge` - The server's random challenge, signed into the registration.
    /// * `data` - Caller-owned user state passed through to the callback via `RefAny` (for example `RefAny::new(MyState::default())`).
    /// * `on_result` - Callback of type `ResumeCallback` invoked by `Passkey::register` (`ResumeCallback` callback wrapper).
    ///
    /// # Returns
    ///
    /// Resulting `RequestId` value from `Passkey::register`.
    // owned C-ABI types passed by value per the azul FFI / api.json convention.
    #[allow(clippy::needless_pass_by_value)]
    pub fn register(
        rp_id: AzString,
        user_id: U8Vec,
        user_name: AzString,
        challenge: U8Vec,
        data: RefAny,
        on_result: ResumeCallback,
    ) -> RequestId {
        // No platform call is wired yet (see the module doc): these reach it once one is.
        let _ = (user_id.as_slice(), user_name.as_str(), challenge.as_slice());
        register_with(
            || request::mock::take_passkey("Passkey::register"),
            rp_id.as_str(),
            data,
            on_result,
        )
    }

    /// Asks a passkey of the relying party `rp_id` for its PRF output over `salt` and invokes `on_result` with a `PasskeyPrf` (`output` holds the 32 bytes when `status` is `Ok`).
    ///
    /// # Arguments
    ///
    /// * `rp_id` - The relying party id, a domain (for example `"azlin.io"`).
    /// * `credential_ids` - The passkeys that may answer, each id as a 2-byte big-endian length followed by its bytes ([`credential_list`]); empty: any discoverable passkey of the relying party.
    /// * `challenge` - The server's random challenge, signed into the assertion.
    /// * `salt` - The PRF input; the same salt gives the same output.
    /// * `data` - Caller-owned user state passed through to the callback via `RefAny` (for example `RefAny::new(MyState::default())`).
    /// * `on_result` - Callback of type `ResumeCallback` invoked by `Passkey::prf` (`ResumeCallback` callback wrapper).
    ///
    /// # Returns
    ///
    /// Resulting `RequestId` value from `Passkey::prf`.
    // owned C-ABI types passed by value per the azul FFI / api.json convention.
    #[allow(clippy::needless_pass_by_value)]
    pub fn prf(
        rp_id: AzString,
        credential_ids: U8Vec,
        challenge: U8Vec,
        salt: U8Vec,
        data: RefAny,
        on_result: ResumeCallback,
    ) -> RequestId {
        // No platform call is wired yet (see the module doc): these reach it once one is.
        let _ = (challenge.as_slice(), salt.as_slice());
        prf_with(
            || request::mock::take_passkey("Passkey::prf"),
            rp_id.as_str(),
            credential_ids.as_slice(),
            data,
            on_result,
        )
    }
}

/// `Passkey::register` once its arguments are read: a malformed request fails at once, else
/// `answer` (the mock store's verdict) decides.
fn register_with(
    answer: impl FnOnce() -> Answer<Option<MockPasskey>>,
    rp_id: &str,
    data: RefAny,
    on_result: ResumeCallback,
) -> RequestId {
    let result = if rp_id.is_empty() {
        PasskeyRegistration::with_status(PasskeyStatus::Failed)
    } else {
        registration_from(answer())
    };
    request::complete(data, on_result, result)
}

/// `Passkey::prf` once its arguments are read: a malformed request fails at once, else
/// `answer` (the mock store's verdict) decides.
fn prf_with(
    answer: impl FnOnce() -> Answer<Option<MockPasskey>>,
    rp_id: &str,
    credential_ids: &[u8],
    data: RefAny,
    on_result: ResumeCallback,
) -> RequestId {
    let result = match parse_credential_list(credential_ids) {
        Some(allowed) if !rp_id.is_empty() => prf_from(answer(), &allowed),
        _ => PasskeyPrf::with_status(PasskeyStatus::Failed),
    };
    request::complete(data, on_result, result)
}

/// The registration `answer` gives. A mocked one answers `Ok` with the credential id and no
/// key or client data; a mocked cancel (or an armed store with nothing queued) `Cancelled`;
/// the platform (not wired yet) `NotAvailable`.
fn registration_from(answer: Answer<Option<MockPasskey>>) -> PasskeyRegistration {
    match answer {
        Answer::Mocked(Some(passkey)) => PasskeyRegistration {
            credential_id: U8Vec::from_vec(passkey.credential_id),
            prf_supported: passkey.prf.is_some(),
            ..PasskeyRegistration::with_status(PasskeyStatus::Ok)
        },
        Answer::Mocked(None) | Answer::Unmocked => {
            PasskeyRegistration::with_status(PasskeyStatus::Cancelled)
        }
        Answer::NotArmed => PasskeyRegistration::with_status(PasskeyStatus::NotAvailable),
    }
}

/// The assertion `answer` gives, for the passkeys `allowed` names (empty: any). A mocked one
/// answers `Ok` with the output and the credential id (no assertion fields: an app that runs
/// locally does not verify its own assertion), `NoPrf` without an output, `NoCredential` when
/// `allowed` does not name its credential; a mocked cancel (or an armed store with nothing
/// queued) `Cancelled`; the platform (not wired yet) `NotAvailable`.
fn prf_from(answer: Answer<Option<MockPasskey>>, allowed: &[&[u8]]) -> PasskeyPrf {
    match answer {
        Answer::Mocked(Some(passkey)) => {
            if !allowed.is_empty() && !allowed.contains(&passkey.credential_id.as_slice()) {
                return PasskeyPrf::with_status(PasskeyStatus::NoCredential);
            }
            let (output, status) = match passkey.prf {
                Some(prf) => (
                    OptionU8Vec::Some(U8Vec::from_vec(prf.to_vec())),
                    PasskeyStatus::Ok,
                ),
                None => (OptionU8Vec::None, PasskeyStatus::NoPrf),
            };
            PasskeyPrf {
                credential_id: U8Vec::from_vec(passkey.credential_id),
                output,
                ..PasskeyPrf::with_status(status)
            }
        }
        Answer::Mocked(None) | Answer::Unmocked => PasskeyPrf::with_status(PasskeyStatus::Cancelled),
        Answer::NotArmed => PasskeyPrf::with_status(PasskeyStatus::NotAvailable),
    }
}

/// The `credential_ids` list of `Passkey::prf` for `ids`: each id as a 2-byte big-endian length
/// followed by its bytes. `None` when an id is empty or longer than [`MAX_CREDENTIAL_ID_LEN`],
/// or there are more than [`MAX_CREDENTIAL_IDS`].
#[must_use]
pub fn credential_list(ids: &[&[u8]]) -> Option<U8Vec> {
    if ids.len() > MAX_CREDENTIAL_IDS {
        return None;
    }
    let mut list = Vec::with_capacity(ids.iter().map(|id| id.len() + 2).sum());
    for id in ids {
        if id.is_empty() || id.len() > MAX_CREDENTIAL_ID_LEN {
            return None;
        }
        let len = u16::try_from(id.len()).ok()?;
        list.extend_from_slice(&len.to_be_bytes());
        list.extend_from_slice(id);
    }
    Some(U8Vec::from_vec(list))
}

/// The credential ids of a `credential_ids` list ([`credential_list`]'s format); `None` when it
/// is malformed: a length past the end, an empty or too long id, too many ids.
#[must_use]
pub fn parse_credential_list(list: &[u8]) -> Option<Vec<&[u8]>> {
    let mut ids = Vec::new();
    let mut rest = list;
    while !rest.is_empty() {
        if ids.len() == MAX_CREDENTIAL_IDS {
            return None;
        }
        let [hi, lo, tail @ ..] = rest else {
            return None;
        };
        let len = usize::from(u16::from_be_bytes([*hi, *lo]));
        if len == 0 || len > MAX_CREDENTIAL_ID_LEN || tail.len() < len {
            return None;
        }
        let (id, after) = tail.split_at(len);
        ids.push(id);
        rest = after;
    }
    Some(ids)
}

#[cfg(test)]
#[path = "mod_test.rs"]
mod tests;
