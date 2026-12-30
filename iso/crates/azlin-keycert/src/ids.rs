//! The text forms of a public key, a signature and a key id, and the name of a map key ([`MapKeyId`])
//! (planning/architecture.md 1.2 rule 7, 2.19; build unit S45, lane W1-S45a).
//!
//! The keys, the signatures and the ids are the ones of azlin-regbase, which every signed document of the
//! registry uses: a [`SignerPublic`] is one public key of EACH algorithm of its suite (a classical and a
//! post-quantum one), a [`SignatureSet`] holds one signature of each, a [`SignerId`] is the SHA-384 of the
//! public key. This module only writes them as text for the lines of a certificate.
//!
//! Each text is strict (base64 with padding, lower-case hex): it is accepted only when writing the value back
//! gives the same text, so two texts never name one value and a signed text cannot be re-spelled
//! (architecture 1.4 rule 4: decode strictly).

use azlin_proto::{b64, b64_decode, hex, hex_decode};
use azlin_regbase::{BoundError, SetError, SignatureSet, SignerId, SignerPublic};

/// The most characters of a [`MapKeyId`]: `g12` is the usual shape, 64 is far more than any chain needs.
///
/// Caller: [`MapKeyId::new`] in this crate.
pub const MAX_MAP_KEY_ID: usize = 64;

/// Why a text is not one of the values of this module.
///
/// Seam: first caller is S45-INT's `ctl.key_certs` loaders (they parse stored texts) and S13a, S13c and S45d
/// (they read key ids and signatures off the wire).
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum IdError {
    /// Not standard base64 in its one canonical spelling: padded, no white space, no unused bits.
    #[error("not canonical standard base64 (padded, no white space, no unused bits)")]
    Base64,
    /// Canonical base64, but its bytes are no public key: a suite no document may be signed under, or
    /// another length than the suite says.
    #[error("no public key: {0}")]
    Key(BoundError),
    /// Canonical base64, but its bytes are no signature set, or one of the two signatures is missing.
    #[error("no signature set: {0}")]
    Signature(SetError),
    /// A key id is exactly 96 lower-case hex digits.
    #[error("a key id is 96 lower-case hex digits")]
    KeyIdHex,
    /// A map key id is 1 to [`MAX_MAP_KEY_ID`] visible ASCII characters (no space, no control character).
    #[error("a map key id is 1 to 64 visible ASCII characters")]
    MapKeyId,
}

/// The bytes of a canonical standard base64 text (padded).
fn decode_canonical(text: &str) -> Result<Vec<u8>, IdError> {
    let bytes = b64_decode(text).ok_or(IdError::Base64)?;
    // the one spelling of these bytes: `b64_decode` also takes missing padding and unused bits
    if b64(&bytes) != text {
        return Err(IdError::Base64);
    }
    Ok(bytes)
}

/// The text of a public key: its suite and its keys ([`SignerPublic::to_bytes`]) in standard base64 with
/// padding, 3,504 characters for the suite of new keys.
///
/// Caller: the `key=` line of a [`Cert`](crate::Cert); AzCtl's `keys` pages (S45-INT).
#[must_use]
pub fn key_text(key: &SignerPublic) -> String {
    b64(&key.to_bytes())
}

/// The public key of a text of [`key_text`].
///
/// # Errors
///
/// [`IdError::Base64`] for any other spelling, [`IdError::Key`] for bytes that are no public key.
///
/// Caller: [`Cert::parse`](crate::Cert::parse) in this crate.
pub fn key_from_text(text: &str) -> Result<SignerPublic, IdError> {
    SignerPublic::from_bytes(&decode_canonical(text)?).map_err(IdError::Key)
}

/// The text of a signature set: its bytes in standard base64 with padding, 6,356 characters for the suite of
/// new keys.
///
/// Caller: the `sig=` line of a [`Cert`](crate::Cert) and a [`SignerRevocation`](crate::SignerRevocation).
#[must_use]
pub fn signature_text(sig: &SignatureSet) -> String {
    b64(sig.as_bytes())
}

/// The signature set of a text of [`signature_text`].
///
/// # Errors
///
/// [`IdError::Base64`] for any other spelling, [`IdError::Signature`] for bytes that are no complete set.
///
/// Caller: [`Cert::parse`](crate::Cert::parse) and [`SignerRevocation::parse`](crate::SignerRevocation::parse) in this
/// crate.
pub fn signature_from_text(text: &str) -> Result<SignatureSet, IdError> {
    SignatureSet::from_bytes(&decode_canonical(text)?).map_err(IdError::Signature)
}

/// The text of a key id: 96 lower-case hex digits.
///
/// An id is a CLAIM that comes with a signature (an entitlement names the key that signed it): the
/// [`Directory`](crate::Directory) looks the claim up and checks the signature with the key it holds, never
/// with anything the signer supplies.
///
/// Caller: the `key=` line of a [`SignerRevocation`](crate::SignerRevocation); AzCtl's `keys` pages (S45-INT).
#[must_use]
pub fn key_id_text(id: &SignerId) -> String {
    hex(id.as_bytes())
}

/// The key id of a text of [`key_id_text`].
///
/// # Errors
///
/// [`IdError::KeyIdHex`] for anything but 96 lower-case hex digits.
///
/// Caller: [`SignerRevocation::parse`](crate::SignerRevocation::parse) in this crate; AzCtl's `keys revoke` (S45-INT: it
/// names the revoked key by id).
pub fn key_id_from_text(text: &str) -> Result<SignerId, IdError> {
    let bytes = hex_decode(text).ok_or(IdError::KeyIdHex)?;
    let id = <[u8; SignerId::LEN]>::try_from(bytes.as_slice()).map_err(|_| IdError::KeyIdHex)?;
    // `hex_decode` takes either case: the canonical text is lower case
    if hex(&id) != text {
        return Err(IdError::KeyIdHex);
    }
    Ok(SignerId::from_bytes(id))
}

/// The name of a map key generation that vouches for a statement: `g<N>` for the keys of
/// `azlin_proto::placement::sign`'s chain, or whatever that chain calls a generation. Opaque here: the
/// [`MapKeys`](crate::MapKeys) seam resolves it, and the type keeps a role key's [`SignerId`] from standing
/// in for it (a role key can never vouch for itself: `Cert.voucher = key_id` is a type error).
///
/// 1 to [`MAX_MAP_KEY_ID`] visible ASCII characters, so it is one token of the text form.
///
/// Seam: first caller is S42-INT (the `MapKeys` implementation over `placement::sign`) and AzCtl's
/// `keys rotate` (S45-INT), which names the generation it signs with.
#[derive(Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct MapKeyId(String);

/// Seam: first caller of these functions is S42-INT (the `MapKeys` implementation names generations) and AzCtl's
/// `keys rotate` (S45-INT: it names the generation it signs with).
impl MapKeyId {
    /// The id of a map key generation.
    ///
    /// # Errors
    ///
    /// [`IdError::MapKeyId`] for an empty text, one longer than [`MAX_MAP_KEY_ID`], or one with a
    /// character that is not visible ASCII.
    pub fn new(text: &str) -> Result<MapKeyId, IdError> {
        let visible = text.bytes().all(|b| (0x21..=0x7e).contains(&b));
        if text.is_empty() || text.len() > MAX_MAP_KEY_ID || !visible {
            return Err(IdError::MapKeyId);
        }
        Ok(MapKeyId(text.to_owned()))
    }

    /// The text.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Display for MapKeyId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::fmt::Debug for MapKeyId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("MapKeyId").field(&self.0).finish()
    }
}
