//! What a platform's answer becomes, without the platform: the raw bytes a credential gives, read
//! into `PasskeyRegistration` / `PasskeyAssertion` (the public key out of the attestation object's
//! authenticator data), and the platform's errors as `PasskeyStatus`. Every platform file fills a
//! [`RawRegistration`] or a [`RawAssertion`]; the reading is here, tested on every host.

use azul_css::{AzString, OptionU8Vec, U8Vec};

use crate::unified::passkey::{
    PasskeyAssertion, PasskeyAttachment, PasskeyRegistration, PasskeyStatus, COSE_EDDSA, COSE_ES256,
};

/// A registration as the platform gave it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct RawRegistration {
    pub credential_id: Vec<u8>,
    pub client_data_json: Vec<u8>,
    pub attestation_object: Vec<u8>,
    pub attachment: PasskeyAttachment,
    pub prf_enabled: bool,
    pub prf_first: Option<Vec<u8>>,
    pub prf_second: Option<Vec<u8>>,
}

/// An assertion as the platform gave it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct RawAssertion {
    pub credential_id: Vec<u8>,
    pub user_handle: Vec<u8>,
    pub client_data_json: Vec<u8>,
    pub authenticator_data: Vec<u8>,
    pub signature: Vec<u8>,
    pub prf_first: Option<Vec<u8>>,
    pub prf_second: Option<Vec<u8>>,
}

fn bytes(v: Vec<u8>) -> U8Vec {
    U8Vec::from_vec(v)
}

fn optional(v: Option<Vec<u8>>) -> OptionU8Vec {
    v.map_or(OptionU8Vec::None, |b| OptionU8Vec::Some(U8Vec::from_vec(b)))
}

/// The registration `raw` gives: `Ok`, with the authenticator data and the public key read out of
/// the attestation object (empty when it cannot be read: the caller still has the object).
#[must_use]
pub(crate) fn registration(raw: RawRegistration) -> PasskeyRegistration {
    let auth_data = auth_data_of_attestation(&raw.attestation_object).map(<[u8]>::to_vec);
    let (spki, alg) = auth_data.as_deref().and_then(public_key_of_auth_data).unwrap_or_default();
    PasskeyRegistration {
        status: PasskeyStatus::Ok,
        credential_id: bytes(raw.credential_id),
        public_key_spki: bytes(spki),
        public_key_alg: alg,
        client_data_json: bytes(raw.client_data_json),
        attestation_object: bytes(raw.attestation_object),
        authenticator_data: bytes(auth_data.unwrap_or_default()),
        attachment: raw.attachment,
        prf_enabled: raw.prf_enabled,
        prf_first: optional(raw.prf_first),
        prf_second: optional(raw.prf_second),
        message: AzString::from_const_str(""),
    }
}

/// The assertion `raw` gives: `Ok` with its fields.
#[must_use]
pub(crate) fn assertion(raw: RawAssertion) -> PasskeyAssertion {
    PasskeyAssertion {
        status: PasskeyStatus::Ok,
        credential_id: bytes(raw.credential_id),
        user_handle: bytes(raw.user_handle),
        client_data_json: bytes(raw.client_data_json),
        authenticator_data: bytes(raw.authenticator_data),
        signature: bytes(raw.signature),
        prf_first: optional(raw.prf_first),
        prf_second: optional(raw.prf_second),
        message: AzString::from_const_str(""),
    }
}

/// `ASAuthorizationError` codes (AuthenticationServices).
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub(crate) mod apple_code {
    pub(crate) const UNKNOWN: isize = 1000;
    pub(crate) const CANCELED: isize = 1001;
    pub(crate) const INVALID_RESPONSE: isize = 1002;
    pub(crate) const NOT_HANDLED: isize = 1003;
    pub(crate) const FAILED: isize = 1004;
    pub(crate) const NOT_INTERACTIVE: isize = 1005;
    pub(crate) const MATCHED_EXCLUDED_CREDENTIAL: isize = 1006;
}

/// An `ASAuthorizationError` as a status. `Failed` is `Security` when the system says the app is
/// not associated with the relying party (no `webcredentials:` entry), else `Unknown`.
#[must_use]
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub(crate) fn apple_status(code: isize, description: &str) -> PasskeyStatus {
    match code {
        apple_code::CANCELED | apple_code::NOT_INTERACTIVE => PasskeyStatus::NotAllowed,
        apple_code::MATCHED_EXCLUDED_CREDENTIAL => PasskeyStatus::InvalidState,
        apple_code::NOT_HANDLED => PasskeyStatus::NotSupported,
        apple_code::FAILED if description.contains("not associated with domain") => PasskeyStatus::Security,
        _ => PasskeyStatus::Unknown,
    }
}

/// The HRESULTs webauthn.dll ends a call with (winerror.h).
#[allow(clippy::cast_possible_wrap)]
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub(crate) mod windows_code {
    pub(crate) const NTE_EXISTS: i32 = 0x8009_000F_u32 as i32;
    pub(crate) const NTE_NOT_FOUND: i32 = 0x8009_0011_u32 as i32;
    pub(crate) const NTE_INVALID_PARAMETER: i32 = 0x8009_0027_u32 as i32;
    pub(crate) const NTE_NOT_SUPPORTED: i32 = 0x8009_0029_u32 as i32;
    pub(crate) const NTE_DEVICE_NOT_FOUND: i32 = 0x8009_0035_u32 as i32;
    pub(crate) const NTE_USER_CANCELLED: i32 = 0x8009_0036_u32 as i32;
    pub(crate) const E_INVALIDARG: i32 = 0x8007_0057_u32 as i32;
    /// `HRESULT_FROM_WIN32(ERROR_CANCELLED)`.
    pub(crate) const CANCELLED: i32 = 0x8007_04C7_u32 as i32;
    /// `HRESULT_FROM_WIN32(ERROR_TIMEOUT)`.
    pub(crate) const TIMEOUT: i32 = 0x8007_05B4_u32 as i32;
}

/// A webauthn.dll error as a status: by the DOMException name `WebAuthNGetErrorName` gives for
/// it, else by the HRESULT. The name of a cancel, of a timeout and of a missing passkey is the same
/// one (`NotAllowedError`), so there the HRESULT says which of them it was.
#[must_use]
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub(crate) fn windows_status(name: &str, hresult: i32) -> PasskeyStatus {
    match name {
        "NotAllowedError" => return windows_not_allowed(hresult).unwrap_or(PasskeyStatus::NotAllowed),
        "InvalidStateError" => return PasskeyStatus::InvalidState,
        "NotSupportedError" => return PasskeyStatus::NotSupported,
        "ConstraintError" => return PasskeyStatus::Constraint,
        "SecurityError" => return PasskeyStatus::Security,
        "AbortError" => return PasskeyStatus::Abort,
        "TypeError" => return PasskeyStatus::Type,
        _ => {}
    }
    if let Some(status) = windows_not_allowed(hresult) {
        return status;
    }
    match hresult {
        windows_code::NTE_EXISTS => PasskeyStatus::InvalidState,
        windows_code::NTE_NOT_SUPPORTED => PasskeyStatus::NotSupported,
        windows_code::NTE_INVALID_PARAMETER | windows_code::E_INVALIDARG => PasskeyStatus::Type,
        _ => PasskeyStatus::Unknown,
    }
}

/// Which of the cases it was that webauthn.dll calls `NotAllowedError`; `None`: another error.
fn windows_not_allowed(hresult: i32) -> Option<PasskeyStatus> {
    match hresult {
        windows_code::NTE_USER_CANCELLED | windows_code::CANCELLED => Some(PasskeyStatus::NotAllowed),
        windows_code::TIMEOUT => Some(PasskeyStatus::TimedOut),
        windows_code::NTE_NOT_FOUND | windows_code::NTE_DEVICE_NOT_FOUND => Some(PasskeyStatus::NoPasskey),
        _ => None,
    }
}

/// The most nesting [`Cbor::skip`] follows.
const MAX_DEPTH: usize = 16;

/// A reader of the definite-length CBOR an authenticator writes (RFC 8949): enough to find the
/// authenticator data in an attestation object and the key in a COSE map.
struct Cbor<'a> {
    rest: &'a [u8],
}

impl<'a> Cbor<'a> {
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        if self.rest.len() < n {
            return None;
        }
        let (head, tail) = self.rest.split_at(n);
        self.rest = tail;
        Some(head)
    }

    /// The major type and the argument of the next item (indefinite lengths: `None`).
    fn head(&mut self) -> Option<(u8, u64)> {
        let first = *self.take(1)?.first()?;
        let (major, info) = (first >> 5, first & 0x1f);
        let arg = match info {
            0..=23 => u64::from(info),
            24 => u64::from(self.take(1)?[0]),
            25 => u64::from(u16::from_be_bytes(self.take(2)?.try_into().ok()?)),
            26 => u64::from(u32::from_be_bytes(self.take(4)?.try_into().ok()?)),
            27 => u64::from_be_bytes(self.take(8)?.try_into().ok()?),
            _ => return None,
        };
        Some((major, arg))
    }

    fn len(arg: u64) -> Option<usize> {
        usize::try_from(arg).ok()
    }

    /// The next item when it is a byte string (major 2).
    fn byte_string(&mut self) -> Option<&'a [u8]> {
        match self.head()? {
            (2, arg) => self.take(Self::len(arg)?),
            _ => None,
        }
    }

    /// The next item when it is an integer (major 0 or 1).
    fn int(&mut self) -> Option<i64> {
        match self.head()? {
            (0, arg) => i64::try_from(arg).ok(),
            (1, arg) => i64::try_from(arg).ok().map(|n| -1 - n),
            _ => None,
        }
    }

    /// Skips one whole item.
    fn skip(&mut self, depth: usize) -> Option<()> {
        if depth > MAX_DEPTH {
            return None;
        }
        let (major, arg) = self.head()?;
        match major {
            0 | 1 | 7 => {}
            2 | 3 => {
                self.take(Self::len(arg)?)?;
            }
            4 => {
                for _ in 0..arg {
                    self.skip(depth + 1)?;
                }
            }
            5 => {
                for _ in 0..arg {
                    self.skip(depth + 1)?;
                    self.skip(depth + 1)?;
                }
            }
            6 => self.skip(depth + 1)?,
            _ => return None,
        }
        Some(())
    }
}

/// The `authData` of an attestation object (a CBOR map of `fmt`, `attStmt`, `authData`).
#[must_use]
pub(crate) fn auth_data_of_attestation(object: &[u8]) -> Option<&[u8]> {
    let mut cbor = Cbor { rest: object };
    let (major, pairs) = cbor.head()?;
    if major != 5 {
        return None;
    }
    for _ in 0..pairs {
        let key = match cbor.head()? {
            (3, arg) => cbor.take(Cbor::len(arg)?)?,
            _ => return None,
        };
        if key == b"authData" {
            return cbor.byte_string();
        }
        cbor.skip(0)?;
    }
    None
}

/// Where the attested credential data starts: after the RP id hash (32), the flags (1) and the
/// counter (4).
const ATTESTED_AT: usize = 37;
/// The flag of attested credential data in the authenticator data.
const FLAG_AT: u8 = 0x40;
/// The DER of a P-256 `SubjectPublicKeyInfo` before the uncompressed point.
const P256_SPKI_PREFIX: [u8; 26] = [
    0x30, 0x59, 0x30, 0x13, 0x06, 0x07, 0x2a, 0x86, 0x48, 0xce, 0x3d, 0x02, 0x01, 0x06, 0x08, 0x2a, 0x86, 0x48,
    0xce, 0x3d, 0x03, 0x01, 0x07, 0x03, 0x42, 0x00,
];
/// The DER of an Ed25519 `SubjectPublicKeyInfo` before the key.
const ED25519_SPKI_PREFIX: [u8; 12] = [0x30, 0x2a, 0x30, 0x05, 0x06, 0x03, 0x2b, 0x65, 0x70, 0x03, 0x21, 0x00];

/// The credential's public key in authenticator data with attested credential data: its DER
/// `SubjectPublicKeyInfo` and its COSE algorithm. ES256 (P-256) and EdDSA (Ed25519) only.
#[must_use]
pub(crate) fn public_key_of_auth_data(auth_data: &[u8]) -> Option<(Vec<u8>, i64)> {
    if auth_data.get(32)? & FLAG_AT == 0 {
        return None;
    }
    let at = auth_data.get(ATTESTED_AT..)?;
    let id_len = usize::from(u16::from_be_bytes([*at.get(16)?, *at.get(17)?]));
    let cose = at.get(18 + id_len..)?;
    let mut cbor = Cbor { rest: cose };
    let (major, pairs) = cbor.head()?;
    if major != 5 {
        return None;
    }
    let (mut kty, mut alg, mut crv) = (None, None, None);
    let (mut x, mut y): (Option<&[u8]>, Option<&[u8]>) = (None, None);
    for _ in 0..pairs {
        match cbor.int()? {
            1 => kty = Some(cbor.int()?),
            3 => alg = Some(cbor.int()?),
            -1 => crv = Some(cbor.int()?),
            -2 => x = Some(cbor.byte_string()?),
            -3 => y = Some(cbor.byte_string()?),
            _ => cbor.skip(0)?,
        }
    }
    match (kty?, alg?, crv?) {
        (2, COSE_ES256, 1) => {
            let (x, y) = (x?, y?);
            if x.len() != 32 || y.len() != 32 {
                return None;
            }
            let mut spki = P256_SPKI_PREFIX.to_vec();
            spki.push(0x04);
            spki.extend_from_slice(x);
            spki.extend_from_slice(y);
            Some((spki, COSE_ES256))
        }
        (1, COSE_EDDSA, 6) => {
            let x = x?;
            if x.len() != 32 {
                return None;
            }
            let mut spki = ED25519_SPKI_PREFIX.to_vec();
            spki.extend_from_slice(x);
            Some((spki, COSE_EDDSA))
        }
        _ => None,
    }
}

#[cfg(test)]
#[path = "answer_test.rs"]
mod tests;
