//! The parts of the Windows passkey path that need no Windows, tested on every host: the client
//! data webauthn.dll is handed (it takes the JSON a browser writes, not the challenge), the PRF
//! salts, which struct versions an API version reads and writes, and what it offers.
//!
//! The versions follow the history in webauthn.h: API 1 reads make-credential options 3 and
//! get-assertion options 4; API 3 reads 4 and 5; API 4 reads 5 and 6 (the PRF salts) and writes
//! assertions 3 (their outputs); API 6 reads make-credential options 6 (`bEnablePrf`) and writes
//! credential attestations 5 (`bPrfEnabled`). Checked against webauthn.h of
//! github.com/microsoft/webauthn at 0ef86c2fe31e5b0608cc4fce4820935bd644cabb: the struct versions
//! per API version, the PRF fields' versions and the field order up to those versions match the
//! `windows` crate; PRF salts go in hashed with `WEBAUTHN_AUTHENTICATOR_HMAC_SECRET_VALUES_FLAG`.

use azul_layout::auth_session::{base64url, sha256};

use super::pending::Kind;
use crate::unified::passkey::{PasskeyAttachment, PasskeyCapabilities};

/// The first API version that evaluates PRF salts on `get` and writes their outputs.
pub(crate) const API_PRF: u32 = 4;
/// The first API version whose `create` enables PRF by a flag; from [`API_PRF`] to it the
/// `hmac-secret` extension asks for it.
pub(crate) const API_ENABLE_PRF: u32 = 6;

/// `WEBAUTHN_CTAP_TRANSPORT_INTERNAL`: this device's own authenticator.
const TRANSPORT_INTERNAL: u32 = 0x10;

/// The client data JSON of a `create` or `get` for `rp_id`, as a browser writes it for the page
/// `https://<rp_id>`: what the authenticator signs over, and what the server reads back.
#[must_use]
pub(crate) fn client_data_json(kind: Kind, challenge: &[u8], rp_id: &str) -> Vec<u8> {
    let kind = match kind {
        Kind::Create => "webauthn.create",
        Kind::Get => "webauthn.get",
    };
    let mut json = String::with_capacity(96 + challenge.len() * 4 / 3 + rp_id.len());
    json.push_str("{\"type\":\"");
    json.push_str(kind);
    json.push_str("\",\"challenge\":\"");
    json.push_str(&base64url(challenge));
    json.push_str("\",\"origin\":");
    json_string(&mut json, &format!("https://{rp_id}"));
    json.push_str(",\"crossOrigin\":false}");
    json.into_bytes()
}

/// `s` as a JSON string, quotes included.
fn json_string(out: &mut String, s: &str) {
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            c if u32::from(c) < 0x20 => out.push_str(&format!("\\u{:04x}", u32::from(c))),
            c => out.push(c),
        }
    }
    out.push('"');
}

/// The hmac-secret salt of a PRF input: `SHA-256("WebAuthn PRF" || 0x00 || input)` (WebAuthn
/// level 3, the `prf` extension). webauthn.dll is handed the salts with
/// `WEBAUTHN_AUTHENTICATOR_HMAC_SECRET_VALUES_FLAG`, so it takes them as they are.
#[must_use]
pub(crate) fn prf_salt(input: &[u8]) -> [u8; 32] {
    let mut message = Vec::with_capacity(13 + input.len());
    message.extend_from_slice(b"WebAuthn PRF\0");
    message.extend_from_slice(input);
    sha256(&message)
}

/// The `WEBAUTHN_AUTHENTICATOR_MAKE_CREDENTIAL_OPTIONS` version an API version reads.
#[must_use]
pub(crate) const fn make_credential_options_version(api: u32) -> u32 {
    match api {
        0..=2 => 3,
        3 => 4,
        4 | 5 => 5,
        _ => 6,
    }
}

/// The `WEBAUTHN_AUTHENTICATOR_GET_ASSERTION_OPTIONS` version an API version reads.
#[must_use]
pub(crate) const fn get_assertion_options_version(api: u32) -> u32 {
    match api {
        0..=2 => 4,
        3 => 5,
        _ => 6,
    }
}

/// How a `create` asks for PRF.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CreatePrf {
    /// Not at all: this API cannot evaluate PRF later either.
    No,
    /// The `hmac-secret` extension; its output says whether the passkey has it.
    HmacSecretExtension,
    /// `bEnablePrf`; `bPrfEnabled` says whether the passkey has it.
    EnablePrf,
}

/// How a `create` on `api` asks for PRF (always where it can, as `checkForSupport` on Apple).
#[must_use]
pub(crate) const fn create_prf(api: u32) -> CreatePrf {
    if api >= API_ENABLE_PRF {
        CreatePrf::EnablePrf
    } else if api >= API_PRF {
        CreatePrf::HmacSecretExtension
    } else {
        CreatePrf::No
    }
}

/// Whether a `WEBAUTHN_CREDENTIAL_ATTESTATION` of `version` carries `Extensions` (2).
#[must_use]
pub(crate) const fn attestation_has_extensions(version: u32) -> bool {
    version >= 2
}

/// Whether a `WEBAUTHN_CREDENTIAL_ATTESTATION` of `version` carries `dwUsedTransport` (3).
#[must_use]
pub(crate) const fn attestation_has_transport(version: u32) -> bool {
    version >= 3
}

/// Whether a `WEBAUTHN_CREDENTIAL_ATTESTATION` of `version` carries `bPrfEnabled` (5).
#[must_use]
pub(crate) const fn attestation_has_prf_enabled(version: u32) -> bool {
    version >= 5
}

/// Whether a `WEBAUTHN_ASSERTION` of `version` carries `pHmacSecret` (3).
#[must_use]
pub(crate) const fn assertion_has_hmac_secret(version: u32) -> bool {
    version >= 3
}

/// The attachment of the transport a credential was made over: the internal one is this device's
/// own authenticator; USB, NFC, Bluetooth or a phone are another; none named: not known.
#[must_use]
pub(crate) const fn attachment_of_transport(transport: u32) -> PasskeyAttachment {
    if transport == 0 {
        PasskeyAttachment::Any
    } else if transport & TRANSPORT_INTERNAL != 0 {
        PasskeyAttachment::Platform
    } else {
        PasskeyAttachment::CrossPlatform
    }
}

/// What webauthn.dll of `api` offers when Windows Hello is (or is not) set up. A phone (hybrid)
/// is offered by the system's own dialog where Windows has it; webauthn.dll does not say.
#[must_use]
pub(crate) const fn capabilities_of(api: u32, user_verifying: bool) -> PasskeyCapabilities {
    if api == 0 {
        return PasskeyCapabilities::none();
    }
    PasskeyCapabilities {
        platform_authenticator: user_verifying,
        user_verifying_platform_authenticator: user_verifying,
        prf: api >= API_PRF,
        conditional_get: false,
        hybrid_transport: false,
    }
}

#[cfg(test)]
#[path = "windows_logic_test.rs"]
mod tests;
