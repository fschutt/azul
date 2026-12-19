//! The numbers: suite ids, algorithm ids, key ids.
//!
//! ONE NUMBER SPACE for the whole code base (the crypto audit of 2026-12-09, section 0.3). Ids are
//! numbers on the wire and are never reused. Names are for people.
//!
//! Signatures 1 to 4, KEMs 16 to 22, hashes 32 to 36, AEADs 48 and 49, the password hash 64.

use core::fmt;

use crate::hash::sha384;

/// A suite id: a numbered bundle of algorithms (see [`crate::registry`]). Big endian on the wire.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(transparent))]
pub struct SuiteId(pub u16);

impl fmt::Display for SuiteId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

/// An algorithm's id on the wire. A number, so a name can change and an id cannot.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(transparent))]
pub struct AlgId(pub u16);

impl fmt::Display for AlgId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

/// One `(algorithm, version)` component of a suite. `ver` is the version of the algorithm's
/// encoding or parameters (1 today).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Component {
    pub alg: AlgId,
    pub ver: u16,
}

impl Component {
    #[must_use]
    pub const fn new(alg: AlgId, ver: u16) -> Self {
        Component { alg, ver }
    }
}

// Signatures.
/// Ed25519 (classical only; one parameter set).
pub const ED25519: AlgId = AlgId(1);
/// ML-DSA-65 (FIPS 204). A weaker set: for a peer that offers nothing larger.
pub const ML_DSA_65: AlgId = AlgId(2);
/// ML-DSA-87 (FIPS 204, the strongest set).
pub const ML_DSA_87: AlgId = AlgId(3);
/// SLH-DSA-SHAKE-256s (FIPS 205; for root keys).
pub const SLH_DSA_SHAKE_256S: AlgId = AlgId(4);
/// ML-DSA-44 (FIPS 204, the smallest set). Only inside the SSH hybrid `ssh-mldsa44-ed25519`, the
/// strongest user and host key a released OpenSSH takes (10.6); never in a suite of our own.
pub const ML_DSA_44: AlgId = AlgId(5);

// Key encapsulation (and Diffie-Hellman, as the classical half of a hybrid).
/// X25519.
pub const X25519: AlgId = AlgId(16);
/// P-384 ECDH.
pub const P384_ECDH: AlgId = AlgId(17);
/// ML-KEM-768 (FIPS 203). A weaker set: for a peer that offers nothing larger.
pub const ML_KEM_768: AlgId = AlgId(18);
/// ML-KEM-1024 (FIPS 203, the strongest set).
pub const ML_KEM_1024: AlgId = AlgId(19);
/// FrodoKEM-1344-SHAKE: the third KEM of the root suite (a different family, plain LWE).
pub const FRODO_KEM_1344_SHAKE: AlgId = AlgId(20);
/// Classic McEliece 8192128. RESERVED: not produced (the BSI advice of 2026-10 is against new deployments).
pub const CLASSIC_MCELIECE_8192128: AlgId = AlgId(21);
/// HQC-256. RESERVED: no vetted crate yet.
pub const HQC_256: AlgId = AlgId(22);

// Hashes.
/// SHA-256.
pub const SHA256: AlgId = AlgId(32);
/// SHA-384: the default hash of public ids.
pub const SHA384: AlgId = AlgId(33);
/// SHA-512.
pub const SHA512: AlgId = AlgId(34);
/// SHA3-512.
pub const SHA3_512: AlgId = AlgId(35);
/// BLAKE3-256: keyed and KDF uses only, never a public id.
pub const BLAKE3_256: AlgId = AlgId(36);

// AEADs.
/// XChaCha20-Poly1305 (256-bit key, 24-byte nonce): the default.
pub const XCHACHA20_POLY1305: AlgId = AlgId(48);
/// AES-256-GCM (12-byte nonce): only where WebCrypto must read it.
pub const AES_256_GCM: AlgId = AlgId(49);

// Password hash.
/// Argon2id version 1.3.
pub const ARGON2ID: AlgId = AlgId(64);

/// The length of a key id in bytes.
pub const KEY_ID_BYTES: usize = 16;

/// A key id: the first 16 bytes of SHA-384 over what names the key. For a KEM or a signer bundle:
/// the suite id (u16 big endian) and the bundle. For one component of a signature set:
/// [`component_key_id`]. 16 bytes are plenty for naming (never for authentication).
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct KeyId(pub [u8; KEY_ID_BYTES]);

impl KeyId {
    /// The id of no key: sixteen zero bytes.
    pub const NONE: KeyId = KeyId([0; KEY_ID_BYTES]);

    /// The id of a public bundle under a suite: `SHA-384(suite u16 BE || bundle)[..16]`.
    #[must_use]
    pub fn of_bundle(suite: SuiteId, bundle: &[u8]) -> KeyId {
        let mut input = Vec::with_capacity(2 + bundle.len());
        input.extend_from_slice(&suite.0.to_be_bytes());
        input.extend_from_slice(bundle);
        KeyId::from_digest(&sha384(&input))
    }

    pub(crate) fn from_digest(digest: &[u8]) -> KeyId {
        let mut out = [0u8; KEY_ID_BYTES];
        out.copy_from_slice(&digest[..KEY_ID_BYTES]);
        KeyId(out)
    }

    /// Thirty-two lowercase hexadecimal digits.
    #[must_use]
    pub fn to_hex(&self) -> String {
        let mut out = String::with_capacity(KEY_ID_BYTES * 2);
        for byte in self.0 {
            out.push(char::from(HEX[usize::from(byte >> 4)]));
            out.push(char::from(HEX[usize::from(byte & 15)]));
        }
        out
    }

    /// Reads thirty-two hexadecimal digits (either case). `None` for anything else.
    #[must_use]
    pub fn from_hex(text: &str) -> Option<KeyId> {
        let bytes = text.as_bytes();
        if bytes.len() != KEY_ID_BYTES * 2 {
            return None;
        }
        let mut out = [0u8; KEY_ID_BYTES];
        for (index, pair) in bytes.chunks(2).enumerate() {
            let high = hex_value(pair[0])?;
            let low = hex_value(pair[1])?;
            out[index] = (high << 4) | low;
        }
        Some(KeyId(out))
    }
}

const HEX: &[u8; 16] = b"0123456789abcdef";

fn hex_value(digit: u8) -> Option<u8> {
    match digit {
        b'0'..=b'9' => Some(digit - b'0'),
        b'a'..=b'f' => Some(digit - b'a' + 10),
        b'A'..=b'F' => Some(digit - b'A' + 10),
        _ => None,
    }
}

impl fmt::Debug for KeyId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "KeyId({})", self.to_hex())
    }
}

impl fmt::Display for KeyId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.to_hex())
    }
}

/// The key id of one component key of a signature set: `SHA-384(alg u16 BE || ver u16 BE ||
/// public)[..16]`.
#[must_use]
pub fn component_key_id(component: Component, public: &[u8]) -> KeyId {
    let mut input = Vec::with_capacity(4 + public.len());
    input.extend_from_slice(&component.alg.0.to_be_bytes());
    input.extend_from_slice(&component.ver.to_be_bytes());
    input.extend_from_slice(public);
    KeyId::from_digest(&sha384(&input))
}

#[cfg(test)]
#[path = "ids_test.rs"]
mod ids_test;
