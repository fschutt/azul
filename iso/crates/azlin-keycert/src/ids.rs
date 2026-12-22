//! The four small value types of the crate: [`KeyId`], [`MapKeyId`], [`PublicKey`] and [`Signature`]
//! (planning/architecture.md 1.2 rule 7, 2.19; build unit S45, lane W1-S45a).
//!
//! Each is a plain value with a strict text form (base64 with padding, lower-case hex): a text is
//! accepted only when writing the value back gives the same text, so two texts never name one value
//! and a signed text cannot be re-spelled (architecture 1.4 rule 4: decode strictly).
//!
//! These types are iso-local: this crate's 8-byte [`KeyId`] is not `azlin_keys::KeyId` and is always
//! imported by its qualified path next to the keys' types (COMMON-W1R R3 g).

use azlin_proto::{b64, b64_decode, hex, hex_decode, sha256};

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
    /// Canonical base64, but of another number of bytes than the value has.
    #[error("{got} bytes where the value has a fixed length")]
    Length {
        /// How many bytes the text decoded to.
        got: usize,
    },
    /// A key id is exactly 16 lower-case hex digits.
    #[error("a key id is 16 lower-case hex digits")]
    KeyIdHex,
    /// A map key id is 1 to [`MAX_MAP_KEY_ID`] visible ASCII characters (no space, no control character).
    #[error("a map key id is 1 to 64 visible ASCII characters")]
    MapKeyId,
}

/// Canonical standard base64 (padded) of exactly `N` bytes.
fn decode_fixed<const N: usize>(text: &str) -> Result<[u8; N], IdError> {
    let bytes = b64_decode(text).ok_or(IdError::Base64)?;
    // the one spelling of these bytes: `b64_decode` also takes missing padding and unused bits
    if b64(&bytes) != text {
        return Err(IdError::Base64);
    }
    <[u8; N]>::try_from(bytes.as_slice()).map_err(|_| IdError::Length { got: bytes.len() })
}

/// The Ed25519 public half of a key a map key vouches for: 32 bytes.
///
/// Seam: first caller is S13a (azlin-entitle), S13c (azlin-payadmin) and S45d (azlin-oprows) through
/// [`Directory`](crate::Directory), and AzCtl's `keys rotate payments|operator` (S45-INT), which writes
/// the public half into a [`Statement`](crate::Statement).
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct PublicKey([u8; 32]);

/// Seam: first caller of these functions is AzCtl's `keys rotate` (S45-INT: it writes the key into a
/// [`Statement`](crate::Statement)), the `ctl.key_certs` loaders (S45-INT) and S13a, S13c and S45d (key ids).
impl PublicKey {
    /// The key with these 32 bytes. Whether they are a point of the curve is checked where a key enters a
    /// [`Directory`](crate::Directory), not here.
    #[must_use]
    pub const fn from_bytes(bytes: [u8; 32]) -> PublicKey {
        PublicKey(bytes)
    }

    /// The 32 bytes.
    #[must_use]
    pub const fn as_bytes(&self) -> &[u8; 32] {
        &self.0
    }

    /// The id of this key: [`KeyId::of`].
    #[must_use]
    pub fn id(&self) -> KeyId {
        KeyId::of(self)
    }

    /// The canonical text: standard base64 with padding (44 characters).
    #[must_use]
    pub fn to_b64(&self) -> String {
        b64(&self.0)
    }

    /// The key of a canonical base64 text.
    ///
    /// # Errors
    ///
    /// [`IdError::Base64`] for any other spelling, [`IdError::Length`] for another number of bytes.
    pub fn from_b64(text: &str) -> Result<PublicKey, IdError> {
        decode_fixed::<32>(text).map(PublicKey)
    }
}

impl std::fmt::Debug for PublicKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("PublicKey").field(&self.to_b64()).finish()
    }
}

/// An Ed25519 signature: 64 bytes. Whose it is, and over what, is decided by the one who checks it.
///
/// Seam: first caller is S13a (the signature of an entitlement), S13c (an admin request's) and S45d (an
/// operator row's), which carry it next to a [`KeyId`].
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Signature([u8; 64]);

/// Seam: first caller of these functions is S13a, S13c and S45d (a signature off the wire and back) and the
/// `ctl.key_certs` loaders (S45-INT: the voucher's signature of a stored text).
impl Signature {
    /// The signature with these 64 bytes.
    #[must_use]
    pub const fn from_bytes(bytes: [u8; 64]) -> Signature {
        Signature(bytes)
    }

    /// The 64 bytes.
    #[must_use]
    pub const fn as_bytes(&self) -> &[u8; 64] {
        &self.0
    }

    /// The canonical text: standard base64 with padding (88 characters).
    #[must_use]
    pub fn to_b64(&self) -> String {
        b64(&self.0)
    }

    /// The signature of a canonical base64 text.
    ///
    /// # Errors
    ///
    /// [`IdError::Base64`] for any other spelling, [`IdError::Length`] for another number of bytes.
    pub fn from_b64(text: &str) -> Result<Signature, IdError> {
        decode_fixed::<64>(text).map(Signature)
    }
}

impl std::fmt::Debug for Signature {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("Signature").field(&self.to_b64()).finish()
    }
}

/// The name of a key: the first 8 bytes of SHA-256 of its 32-byte [`PublicKey`] (the audit key's id in
/// `operator_keys` hashes the base64 text of the key instead: drift row X-DELTA-W1S45A-9). Its text form is
/// `azlin_proto::hex`: 16 lower-case digits.
///
/// An id is a CLAIM that comes with a signature (an envelope names the key that signed it): the
/// [`Directory`](crate::Directory) looks the claim up and checks the signature with the key it holds, never
/// with anything the signer supplies.
///
/// Seam: first caller is S13c (`Envelope.key`), S13a (`SignedEntitlement.key`) and S45d (`SignedRow.key`).
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct KeyId([u8; 8]);

/// Seam: first caller of these functions is S13a, S13c and S45d (the key id of an entitlement, an envelope, a
/// row) and AzCtl's `keys revoke` (S45-INT: it names the revoked key by id).
impl KeyId {
    /// The id of `key`: the first 8 bytes of the SHA-256 of its 32 bytes.
    #[must_use]
    pub fn of(key: &PublicKey) -> KeyId {
        let [a, b, c, d, e, f, g, h, ..] = sha256(key.as_bytes());
        KeyId([a, b, c, d, e, f, g, h])
    }

    /// The id with these 8 bytes (an id read off the wire: a claim, not a proof).
    #[must_use]
    pub const fn from_bytes(bytes: [u8; 8]) -> KeyId {
        KeyId(bytes)
    }

    /// The 8 bytes.
    #[must_use]
    pub const fn as_bytes(&self) -> &[u8; 8] {
        &self.0
    }

    /// The canonical text: 16 lower-case hex digits.
    #[must_use]
    pub fn to_hex(&self) -> String {
        hex(&self.0)
    }

    /// The id of a canonical hex text.
    ///
    /// # Errors
    ///
    /// [`IdError::KeyIdHex`] for anything but 16 lower-case hex digits.
    pub fn from_hex(text: &str) -> Result<KeyId, IdError> {
        let bytes = hex_decode(text).ok_or(IdError::KeyIdHex)?;
        let id = <[u8; 8]>::try_from(bytes.as_slice()).map_err(|_| IdError::KeyIdHex)?;
        // `hex_decode` takes either case: the canonical text is lower case
        if hex(&id) != text {
            return Err(IdError::KeyIdHex);
        }
        Ok(KeyId(id))
    }
}

impl std::fmt::Display for KeyId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.to_hex())
    }
}

impl std::fmt::Debug for KeyId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("KeyId").field(&self.to_hex()).finish()
    }
}

/// The name of a map key generation that vouches for a statement: `g<N>` for the keys of
/// `azlin_proto::placement::sign`'s chain, or whatever that chain calls a generation. Opaque here: the
/// [`MapKeys`](crate::MapKeys) seam resolves it, and the type keeps a role key's [`KeyId`] from standing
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
