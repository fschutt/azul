//! Passkeys (WebAuthn L3): `Passkey::capabilities`, `Passkey::create`, `Passkey::get` and
//! `Passkey::cancel`, the same on every target.
//!
//! The shape is WebAuthn's, so each call maps 1:1 to `navigator.credentials.create` / `get`:
//! a lifted web build swaps in a DLL whose `Passkey` calls WebAuthn (that implementation lives in
//! the lift-replacement DLL, not here and not in `dll/src/web`). On a desktop the same calls reach
//! the platform (`desktop::extra::passkey`: AuthenticationServices on Apple platforms,
//! webauthn.dll on Windows, Credential Manager on Android; Linux has no platform authenticator).
//! Every other build answers `NotAvailable`.
//!
//! `create` and `get` are resumable like `FileDialog`: the call returns a `RequestId` and the
//! result reaches the app's `ResumeCallback` on a later pump, never inside the call.
//!
//! Byte lists (`allow_credentials`, `exclude_credentials`, `prf_by_credential`) are one `U8Vec`
//! each: entries of a 2-byte big-endian length followed by the bytes ([`byte_list`],
//! [`parse_byte_list`]). Attestation is always `none`; the algorithms offered are ES256 (`-7`),
//! then EdDSA (`-8`).

use azul_core::{refany::RefAny, task::RequestId};
use azul_css::{AzString, OptionU8Vec, U8Vec};
use azul_layout::callbacks::ResumeCallback;

/// The most bytes of one entry of a byte list (WebAuthn's limit of a credential id).
pub const MAX_LIST_ENTRY_LEN: usize = 1023;
/// The most entries of one byte list.
pub const MAX_LIST_ENTRIES: usize = 64;
/// The most bytes of a user handle (WebAuthn's limit).
pub const MAX_USER_ID_LEN: usize = 64;
/// The fewest bytes of a challenge (WebAuthn asks for at least 16 random bytes).
pub const MIN_CHALLENGE_LEN: usize = 16;
/// The most bytes of a challenge, a PRF input or a name.
pub const MAX_FIELD_LEN: usize = 4096;
/// COSE algorithm ES256 (ECDSA P-256 with SHA-256).
pub const COSE_ES256: i64 = -7;
/// COSE algorithm EdDSA (Ed25519).
pub const COSE_EDDSA: i64 = -8;

/// Static-method namespace of the passkey calls.
#[repr(C)]
#[derive(Debug, Copy, Clone, PartialEq, Eq, Hash, Default)]
pub struct Passkey {
    /// Placeholder byte reserved for C ABI struct compatibility (zero in normal use).
    pub _reserved: u8,
}

/// How a `create` or `get` ended. The names are the DOMException names a browser throws. `NoPasskey` and `TimedOut` are two
/// cases of `NotAllowedError` that Windows and Android tell apart and a browser does not.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum PasskeyStatus {
    /// The authenticator answered.
    Ok,
    /// `NotAllowedError`: the person cancelled. On Apple platforms and in a browser also: none of the passkeys that may answer is
    /// here.
    NotAllowed,
    /// `AbortError`: the app called `Passkey::cancel`.
    Abort,
    /// `InvalidStateError`: the authenticator already holds a passkey of `exclude_credentials`.
    InvalidState,
    /// `NotSupportedError`: no offered algorithm or option is supported.
    NotSupported,
    /// `SecurityError`: the relying party id does not belong to the app (a web origin, or an app
    /// not associated with the domain).
    Security,
    /// `ConstraintError`: a required option (user verification, a discoverable key) cannot be met.
    Constraint,
    /// `TypeError`: the options are malformed (checked before the platform is asked).
    Type,
    /// `UnknownError`: the platform failed in another way.
    Unknown,
    /// This build or platform offers no passkeys.
    NotAvailable,
    /// None of the passkeys that may answer is on this device, or for a `create`: no authenticator is there that can make one.
    NoPasskey,
    /// Nobody answered before the time was over.
    TimedOut,
}

/// WebAuthn `userVerification` (and `authenticatorSelection.userVerification`).
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub enum PasskeyUserVerification {
    /// `required`.
    Required,
    /// `preferred` (WebAuthn's default).
    #[default]
    Preferred,
    /// `discouraged`.
    Discouraged,
}

/// WebAuthn `authenticatorSelection.residentKey`: whether the passkey is discoverable.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub enum PasskeyResidentKey {
    /// `required`: a passkey proper.
    #[default]
    Required,
    /// `preferred`.
    Preferred,
    /// `discouraged`.
    Discouraged,
}

/// WebAuthn `authenticatorSelection.authenticatorAttachment` (and the attachment a result names).
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub enum PasskeyAttachment {
    /// No preference (a result: not known).
    #[default]
    Any,
    /// `platform`: this device's own authenticator.
    Platform,
    /// `cross-platform`: a security key or another device (hybrid).
    CrossPlatform,
}

/// What the platform offers. The web build reports `PublicKeyCredential.getClientCapabilities()`.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct PasskeyCapabilities {
    /// `passkeyPlatformAuthenticator`: this device can hold passkeys.
    pub platform_authenticator: bool,
    /// `userVerifyingPlatformAuthenticator`: and verify the person (biometrics or a PIN).
    pub user_verifying_platform_authenticator: bool,
    /// `extension:prf`: `prf_first` / `prf_second` give outputs.
    pub prf: bool,
    /// `conditionalGet`: a `get` can wait in the autofill of a text field.
    pub conditional_get: bool,
    /// `hybridTransport`: a phone nearby can answer (a QR code).
    pub hybrid_transport: bool,
}

impl PasskeyCapabilities {
    /// Nothing offered.
    #[must_use]
    pub const fn none() -> Self {
        Self {
            platform_authenticator: false,
            user_verifying_platform_authenticator: false,
            prf: false,
            conditional_get: false,
            hybrid_transport: false,
        }
    }

    /// Whether `create` and `get` can reach an authenticator at all.
    #[must_use]
    pub const fn any(&self) -> bool {
        self.platform_authenticator || self.hybrid_transport
    }
}

/// The options of `Passkey::create` (WebAuthn `PublicKeyCredentialCreationOptions`).
#[repr(C)]
#[derive(Debug, Clone)]
pub struct PasskeyCreateOptions {
    /// `rp.id`: the relying party, a domain (`"azlin.io"`).
    pub rp_id: AzString,
    /// `rp.name`: the relying party's name.
    pub rp_name: AzString,
    /// `user.id`: the user handle, 1 to 64 random bytes, never a name or an address.
    pub user_id: U8Vec,
    /// `user.name`: the name the system's sheet shows.
    pub user_name: AzString,
    /// `user.displayName`: empty means `user_name`.
    pub user_display_name: AzString,
    /// `challenge`: at least 16 random bytes.
    pub challenge: U8Vec,
    /// `excludeCredentials`: a byte list of credential ids the authenticator must not hold.
    pub exclude_credentials: U8Vec,
    /// `authenticatorSelection.authenticatorAttachment`.
    pub attachment: PasskeyAttachment,
    /// `authenticatorSelection.residentKey`.
    pub resident_key: PasskeyResidentKey,
    /// `authenticatorSelection.userVerification`.
    pub user_verification: PasskeyUserVerification,
    /// `timeout` in milliseconds; `0`: the platform's own.
    pub timeout_ms: u32,
    /// `extensions.prf.eval.first`: a PRF input to evaluate at once (where the authenticator can).
    pub prf_first: OptionU8Vec,
    /// `extensions.prf.eval.second`.
    pub prf_second: OptionU8Vec,
}

/// The options of `Passkey::get` (WebAuthn `PublicKeyCredentialRequestOptions`).
#[repr(C)]
#[derive(Debug, Clone)]
pub struct PasskeyGetOptions {
    /// `rpId`.
    pub rp_id: AzString,
    /// `challenge`: at least 16 random bytes.
    pub challenge: U8Vec,
    /// `allowCredentials`: a byte list of credential ids; empty: any discoverable passkey.
    pub allow_credentials: U8Vec,
    /// `userVerification`.
    pub user_verification: PasskeyUserVerification,
    /// `timeout` in milliseconds; `0`: the platform's own.
    pub timeout_ms: u32,
    /// `extensions.prf.eval.first`: the PRF input; the same passkey and input give the same output.
    pub prf_first: OptionU8Vec,
    /// `extensions.prf.eval.second`.
    pub prf_second: OptionU8Vec,
    /// `extensions.prf.evalByCredential`: a byte list of pairs, a credential id and then its
    /// first PRF input; a passkey named here uses its own input instead of `prf_first`.
    pub prf_by_credential: U8Vec,
}

/// The result of `Passkey::create` (a `PublicKeyCredential` with an attestation response).
#[repr(C)]
#[derive(Debug, Clone)]
pub struct PasskeyRegistration {
    /// How it ended; the other fields are empty unless `Ok`.
    pub status: PasskeyStatus,
    /// `rawId`.
    pub credential_id: U8Vec,
    /// `response.getPublicKey()`: DER `SubjectPublicKeyInfo`; empty when not known.
    pub public_key_spki: U8Vec,
    /// `response.getPublicKeyAlgorithm()`: a COSE algorithm; `0` when not known.
    pub public_key_alg: i64,
    /// `response.clientDataJSON`.
    pub client_data_json: U8Vec,
    /// `response.attestationObject` (format `none`).
    pub attestation_object: U8Vec,
    /// `response.getAuthenticatorData()`.
    pub authenticator_data: U8Vec,
    /// `authenticatorAttachment`.
    pub attachment: PasskeyAttachment,
    /// `getClientExtensionResults().prf.enabled`.
    pub prf_enabled: bool,
    /// `prf.results.first`, when `prf_first` was given and the authenticator evaluated it.
    pub prf_first: OptionU8Vec,
    /// `prf.results.second`.
    pub prf_second: OptionU8Vec,
    /// The platform's own words on a failure, for logs; empty on `Ok`.
    pub message: AzString,
}

/// The result of `Passkey::get` (a `PublicKeyCredential` with an assertion response).
#[repr(C)]
#[derive(Debug, Clone)]
pub struct PasskeyAssertion {
    /// How it ended; the other fields are empty unless `Ok`.
    pub status: PasskeyStatus,
    /// `rawId`: the passkey that answered.
    pub credential_id: U8Vec,
    /// `response.userHandle`: the `user_id` of its registration.
    pub user_handle: U8Vec,
    /// `response.clientDataJSON`.
    pub client_data_json: U8Vec,
    /// `response.authenticatorData`.
    pub authenticator_data: U8Vec,
    /// `response.signature`: over `authenticator_data` and the SHA-256 of `client_data_json`
    /// (DER for ES256).
    pub signature: U8Vec,
    /// `prf.results.first` (32 bytes).
    pub prf_first: OptionU8Vec,
    /// `prf.results.second` (32 bytes).
    pub prf_second: OptionU8Vec,
    /// The platform's own words on a failure, for logs; empty on `Ok`.
    pub message: AzString,
}

azul_css::impl_option!(
    PasskeyRegistration,
    OptionPasskeyRegistration,
    copy = false,
    [Debug, Clone]
);
azul_css::impl_option!(
    PasskeyAssertion,
    OptionPasskeyAssertion,
    copy = false,
    [Debug, Clone]
);

impl PasskeyCreateOptions {
    /// Options with WebAuthn's defaults: a discoverable passkey, user verification preferred, any
    /// attachment, no exclusions, the platform's timeout, no PRF input.
    ///
    /// # Arguments
    ///
    /// * `rp_id` - The relying party, a domain (for example `"azlin.io"`).
    /// * `user_id` - The user handle, 1 to 64 random bytes.
    /// * `user_name` - The name the system's sheet shows.
    /// * `challenge` - At least 16 random bytes.
    ///
    /// # Returns
    ///
    /// The options; set the other fields before `Passkey::create`.
    #[must_use]
    pub fn create(rp_id: AzString, user_id: U8Vec, user_name: AzString, challenge: U8Vec) -> Self {
        Self {
            rp_name: rp_id.clone(),
            rp_id,
            user_id,
            user_name,
            user_display_name: AzString::from_const_str(""),
            challenge,
            exclude_credentials: U8Vec::new(),
            attachment: PasskeyAttachment::Any,
            resident_key: PasskeyResidentKey::Required,
            user_verification: PasskeyUserVerification::Preferred,
            timeout_ms: 0,
            prf_first: OptionU8Vec::None,
            prf_second: OptionU8Vec::None,
        }
    }
}

impl PasskeyGetOptions {
    /// Options with WebAuthn's defaults: any discoverable passkey, user verification preferred,
    /// the platform's timeout, no PRF input.
    ///
    /// # Arguments
    ///
    /// * `rp_id` - The relying party, a domain (for example `"azlin.io"`).
    /// * `challenge` - At least 16 random bytes.
    ///
    /// # Returns
    ///
    /// The options; set the other fields before `Passkey::get`.
    #[must_use]
    pub fn create(rp_id: AzString, challenge: U8Vec) -> Self {
        Self {
            rp_id,
            challenge,
            allow_credentials: U8Vec::new(),
            user_verification: PasskeyUserVerification::Preferred,
            timeout_ms: 0,
            prf_first: OptionU8Vec::None,
            prf_second: OptionU8Vec::None,
            prf_by_credential: U8Vec::new(),
        }
    }
}

impl PasskeyRegistration {
    /// A registration that ended with `status`, saying `message`, and carries nothing else.
    #[must_use]
    pub fn ended(status: PasskeyStatus, message: &str) -> Self {
        Self {
            status,
            credential_id: U8Vec::new(),
            public_key_spki: U8Vec::new(),
            public_key_alg: 0,
            client_data_json: U8Vec::new(),
            attestation_object: U8Vec::new(),
            authenticator_data: U8Vec::new(),
            attachment: PasskeyAttachment::Any,
            prf_enabled: false,
            prf_first: OptionU8Vec::None,
            prf_second: OptionU8Vec::None,
            message: AzString::from(message.to_string()),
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

impl PasskeyAssertion {
    /// An assertion that ended with `status`, saying `message`, and carries nothing else.
    #[must_use]
    pub fn ended(status: PasskeyStatus, message: &str) -> Self {
        Self {
            status,
            credential_id: U8Vec::new(),
            user_handle: U8Vec::new(),
            client_data_json: U8Vec::new(),
            authenticator_data: U8Vec::new(),
            signature: U8Vec::new(),
            prf_first: OptionU8Vec::None,
            prf_second: OptionU8Vec::None,
            message: AzString::from(message.to_string()),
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
    /// `OptionPasskeyAssertion::Some(PasskeyAssertion)` when available, or `OptionPasskeyAssertion::None` if absent.
    pub fn downcast(mut result: RefAny) -> OptionPasskeyAssertion {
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

    /// What this platform offers (WebAuthn `getClientCapabilities`). Ask before offering a
    /// passkey: without `platform_authenticator` or `hybrid_transport` nothing can answer, and
    /// without `prf` no key can be sealed to a passkey.
    ///
    /// # Returns
    ///
    /// The capabilities; all `false` where there are no passkeys.
    #[must_use]
    pub fn capabilities() -> PasskeyCapabilities {
        #[cfg(az_desktop)]
        {
            crate::desktop::extra::passkey::capabilities()
        }
        #[cfg(not(az_desktop))]
        {
            PasskeyCapabilities::none()
        }
    }

    /// Creates a passkey (WebAuthn `navigator.credentials.create`) and invokes `on_result` with a `PasskeyRegistration`.
    ///
    /// # Arguments
    ///
    /// * `options` - The relying party, the user, the challenge and the choices (`PasskeyCreateOptions::create` gives the defaults).
    /// * `data` - Caller-owned user state passed through to the callback via `RefAny` (for example `RefAny::new(MyState::default())`).
    /// * `on_result` - Callback of type `ResumeCallback` invoked by `Passkey::create` (`ResumeCallback` callback wrapper).
    ///
    /// # Returns
    ///
    /// The request's id, for `Passkey::cancel`.
    // owned C-ABI types passed by value per the azul FFI / api.json convention.
    #[allow(clippy::needless_pass_by_value)]
    pub fn create(options: PasskeyCreateOptions, data: RefAny, on_result: ResumeCallback) -> RequestId {
        if let Some(refused) = refuse_create(&options) {
            return azul_layout::request::complete(data, on_result, refused);
        }
        #[cfg(az_desktop)]
        {
            crate::desktop::extra::passkey::create(options, data, on_result)
        }
        #[cfg(not(az_desktop))]
        {
            azul_layout::request::complete(
                data,
                on_result,
                PasskeyRegistration::ended(PasskeyStatus::NotAvailable, "this build has no passkeys"),
            )
        }
    }

    /// Asks a passkey for an assertion (WebAuthn `navigator.credentials.get`), with the PRF outputs when asked, and invokes `on_result` with a `PasskeyAssertion`.
    ///
    /// # Arguments
    ///
    /// * `options` - The relying party, the challenge, the passkeys that may answer and the PRF inputs (`PasskeyGetOptions::create` gives the defaults).
    /// * `data` - Caller-owned user state passed through to the callback via `RefAny` (for example `RefAny::new(MyState::default())`).
    /// * `on_result` - Callback of type `ResumeCallback` invoked by `Passkey::get` (`ResumeCallback` callback wrapper).
    ///
    /// # Returns
    ///
    /// The request's id, for `Passkey::cancel`.
    // owned C-ABI types passed by value per the azul FFI / api.json convention.
    #[allow(clippy::needless_pass_by_value)]
    pub fn get(options: PasskeyGetOptions, data: RefAny, on_result: ResumeCallback) -> RequestId {
        if let Some(refused) = refuse_get(&options) {
            return azul_layout::request::complete(data, on_result, refused);
        }
        #[cfg(az_desktop)]
        {
            crate::desktop::extra::passkey::get(options, data, on_result)
        }
        #[cfg(not(az_desktop))]
        {
            azul_layout::request::complete(
                data,
                on_result,
                PasskeyAssertion::ended(PasskeyStatus::NotAvailable, "this build has no passkeys"),
            )
        }
    }

    /// Cancels a running `create` or `get` (WebAuthn's `AbortSignal`): it resumes with `Abort`.
    ///
    /// # Arguments
    ///
    /// * `request` - The id `Passkey::create` or `Passkey::get` returned.
    ///
    /// # Returns
    ///
    /// `true` when the request was still running; `false` when it had ended or is unknown.
    #[must_use]
    pub fn cancel(request: RequestId) -> bool {
        #[cfg(az_desktop)]
        {
            crate::desktop::extra::passkey::cancel(request)
        }
        #[cfg(not(az_desktop))]
        {
            let _ = request;
            false
        }
    }
}

/// A byte list for `allow_credentials`, `exclude_credentials` or `prf_by_credential`: each entry
/// as a 2-byte big-endian length followed by its bytes. `None` when an entry is empty or longer
/// than [`MAX_LIST_ENTRY_LEN`], or there are more than [`MAX_LIST_ENTRIES`].
#[must_use]
pub fn byte_list(entries: &[&[u8]]) -> Option<U8Vec> {
    if entries.len() > MAX_LIST_ENTRIES {
        return None;
    }
    let mut list = Vec::with_capacity(entries.iter().map(|e| e.len() + 2).sum());
    for entry in entries {
        if entry.is_empty() || entry.len() > MAX_LIST_ENTRY_LEN {
            return None;
        }
        let len = u16::try_from(entry.len()).ok()?;
        list.extend_from_slice(&len.to_be_bytes());
        list.extend_from_slice(entry);
    }
    Some(U8Vec::from_vec(list))
}

/// The entries of a byte list ([`byte_list`]'s format); `None` when it is malformed: a length past
/// the end, an empty or too long entry, too many entries.
#[must_use]
pub fn parse_byte_list(list: &[u8]) -> Option<Vec<&[u8]>> {
    let mut entries = Vec::new();
    let mut rest = list;
    while !rest.is_empty() {
        if entries.len() == MAX_LIST_ENTRIES {
            return None;
        }
        let [hi, lo, tail @ ..] = rest else {
            return None;
        };
        let len = usize::from(u16::from_be_bytes([*hi, *lo]));
        if len == 0 || len > MAX_LIST_ENTRY_LEN || tail.len() < len {
            return None;
        }
        let (entry, after) = tail.split_at(len);
        entries.push(entry);
        rest = after;
    }
    Some(entries)
}

/// The pairs of `prf_by_credential`: a credential id and its first PRF input. `None` when the
/// list is malformed or has an odd number of entries.
#[must_use]
pub fn parse_prf_by_credential(list: &[u8]) -> Option<Vec<(&[u8], &[u8])>> {
    let entries = parse_byte_list(list)?;
    if entries.len() % 2 != 0 {
        return None;
    }
    Some(entries.chunks_exact(2).map(|pair| (pair[0], pair[1])).collect())
}

fn check_rp_and_challenge(rp_id: &str, challenge: &[u8]) -> Result<(), &'static str> {
    if rp_id.is_empty() || rp_id.len() > 253 || rp_id.contains(['/', ':', ' ']) {
        return Err("rp_id must be a domain");
    }
    if challenge.len() < MIN_CHALLENGE_LEN || challenge.len() > MAX_FIELD_LEN {
        return Err("challenge must be 16 to 4096 bytes");
    }
    Ok(())
}

fn check_prf(first: &OptionU8Vec, second: &OptionU8Vec) -> Result<(), &'static str> {
    let first = first.as_ref().map(U8Vec::as_slice);
    let second = second.as_ref().map(U8Vec::as_slice);
    if second.is_some() && first.is_none() {
        return Err("prf_second needs prf_first");
    }
    if [first, second].into_iter().flatten().any(|input| input.is_empty() || input.len() > MAX_FIELD_LEN) {
        return Err("a PRF input must be 1 to 4096 bytes");
    }
    Ok(())
}

/// The checks a browser makes before it asks the authenticator (a `TypeError` there).
///
/// # Errors
///
/// Why the options are malformed.
pub fn check_create(options: &PasskeyCreateOptions) -> Result<(), &'static str> {
    check_rp_and_challenge(options.rp_id.as_str(), options.challenge.as_slice())?;
    let user_id = options.user_id.as_slice();
    if user_id.is_empty() || user_id.len() > MAX_USER_ID_LEN {
        return Err("user_id must be 1 to 64 bytes");
    }
    if options.user_name.as_str().is_empty() || options.user_name.as_str().len() > MAX_FIELD_LEN {
        return Err("user_name must be 1 to 4096 bytes");
    }
    if parse_byte_list(options.exclude_credentials.as_slice()).is_none() {
        return Err("exclude_credentials is not a byte list");
    }
    check_prf(&options.prf_first, &options.prf_second)
}

/// The checks a browser makes before it asks the authenticator (a `TypeError` there).
///
/// # Errors
///
/// Why the options are malformed.
pub fn check_get(options: &PasskeyGetOptions) -> Result<(), &'static str> {
    check_rp_and_challenge(options.rp_id.as_str(), options.challenge.as_slice())?;
    if parse_byte_list(options.allow_credentials.as_slice()).is_none() {
        return Err("allow_credentials is not a byte list");
    }
    match parse_prf_by_credential(options.prf_by_credential.as_slice()) {
        None => return Err("prf_by_credential is not a byte list of pairs"),
        Some(pairs) if pairs.iter().any(|(_, input)| input.len() > MAX_FIELD_LEN) => {
            return Err("a PRF input must be 1 to 4096 bytes");
        }
        Some(_) => {}
    }
    check_prf(&options.prf_first, &options.prf_second)
}

/// What `Passkey::create` resumes with at once when [`check_create`] refuses the options.
#[must_use]
pub fn refuse_create(options: &PasskeyCreateOptions) -> Option<PasskeyRegistration> {
    check_create(options).err().map(|why| PasskeyRegistration::ended(PasskeyStatus::Type, why))
}

/// What `Passkey::get` resumes with at once when [`check_get`] refuses the options.
#[must_use]
pub fn refuse_get(options: &PasskeyGetOptions) -> Option<PasskeyAssertion> {
    check_get(options).err().map(|why| PasskeyAssertion::ended(PasskeyStatus::Type, why))
}

#[cfg(test)]
#[path = "passkey_test.rs"]
mod tests;
