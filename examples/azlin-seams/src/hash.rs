//! The two hash values of the engine, and the two ways this crate hashes under a domain string
//! (planning/architecture.md section 5.9 "The team log and the space chains": every entry is
//! hash-chained through `prev`; section 2.5 "Signed structures, each with its own domain string";
//! build unit S17, lane W1-S17a; the hash policy of the crypto audit, CRYPTO-37).
//!
//! - [`Hash48`] is a SHA-384 value, 48 opaque bytes. It is the value of every hash that anyone can
//!   compute and that names or authenticates something others check: an entry id, the `prev` and the
//!   head of a chain, a checkpoint, the digest of a state that replicas compare. SHA-384 gives 192
//!   bits of collision resistance, which a chain link needs. [`hash48`] makes it, through the `Id`
//!   role of azul-crypto.
//! - [`Hash32`] is a BLAKE3 value, 32 opaque bytes. It is for keyed and key-derivation uses only: the
//!   hash of a bearer secret, a fingerprint of the simulator. BLAKE3 has a 128-bit collision target,
//!   which is enough there. [`hash32`] makes it, through the `Blake3Derive` role of azul-crypto.
//! - Both are `Copy`, ordered and hashable as bytes (a map key), with NO `Default`: an all-zero value
//!   is `ZERO`, named: the `prev` of a genesis entry.
//! - Their text form is lowercase hex (64 digits for `Hash32`, 96 for `Hash48`) and [`FromStr`]
//!   accepts nothing else (no uppercase, no whitespace, no `0x`, no other length), so a hash has
//!   exactly one spelling.
//! - `hash32(domain, parts)` is BLAKE3 in its `derive_key` mode with `domain` as the context, over
//!   the parts with a LENGTH FRAME in front of each (`len as u64, little-endian`, then the bytes), so
//!   `["ab", "c"]` and `["a", "bc"]` are two different inputs, and so are `[]` and `[""]`. Two
//!   domains give two unrelated functions.
//! - `hash48(domain, parts)` is SHA-384, which has no context mode, so the domain is framed like a
//!   part: the length of the domain (`u64`, little-endian), the domain, then each part behind its
//!   length. The domain comes first, so no part can be taken for it.
//!
//! The byte-exact canonical encoding of a team-log or space-chain entry and the preimage of its
//! signature are azlin-cbor's and azlin-contract's (a later glue unit, CHAIN-GLUE, makes the entry
//! hashes with them): `hash48` is the generic helper for the hashes this engine makes of its own
//! public data (state hashes, entry hashes, commitments), and `hash32` the one for its secrets.

use core::fmt;
use core::str::FromStr;

use azlin_keys::IdError;
use azul_crypto::hash::{Blake3Hasher, HashRole, Hasher};
use azul_crypto::kdf::Blake3Derive;

// `Hash48` holds what the `Id` role of azul-crypto makes: a SHA-384 digest of 48 bytes. A role that
// changes its length does not compile here.
const _: () = assert!(HashRole::Id.alg().digest_len() == Hash48::LEN);

/// A 32-byte hash value: BLAKE3, for keyed and key-derivation uses only (the hash of a bearer
/// secret, a fingerprint of the simulator). A value that anyone can compute and that others check is
/// a [`Hash48`].
///
/// Implements planning/architecture.md section 5.9 (the digest of a secret that a log holds) and
/// the hash policy of the crypto audit (CRYPTO-37).
///
/// Caller: azlin-teamlog (`invite_hash`), azlin-sim (fingerprints), S16b (capability hashes) and
/// every lane that hashes a secret.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Hash32([u8; 32]);

impl Hash32 {
    /// The number of bytes of a hash.
    pub const LEN: usize = 32;

    /// The hash of 32 zero bytes: a name for "no value" (it is not the output of any hashing).
    pub const ZERO: Hash32 = Hash32([0u8; 32]);

    /// The hash with these bytes.
    pub const fn from_bytes(bytes: [u8; 32]) -> Hash32 {
        Hash32(bytes)
    }

    /// The bytes of the hash.
    pub const fn as_bytes(&self) -> &[u8; 32] {
        &self.0
    }

    /// Whether this is [`Hash32::ZERO`].
    pub fn is_zero(&self) -> bool {
        self.0 == [0u8; 32]
    }
}

/// A 48-byte hash value: SHA-384, for every hash that anyone can compute and that names or
/// authenticates something others check.
///
/// Implements planning/architecture.md section 5.9 (`prev` and the head hash of a chain, the
/// checkpoint's state hash) and the hash policy of the crypto audit (CRYPTO-37) (192 bits of collision
/// resistance for a public id).
///
/// Caller: azlin-chain (`ChainEntry::prev`/`hash`, `Head`), S17c (`TeamState::state_hash`), S16a
/// (`state_hash`, value hashes), S16b (entry hashes), S16d, S17d, S17f, S17g.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Hash48([u8; 48]);

impl Hash48 {
    /// The number of bytes of a hash.
    pub const LEN: usize = 48;

    /// The hash of 48 zero bytes: the `prev` of a genesis entry (it is a name for "no previous
    /// entry", not the output of any hashing).
    pub const ZERO: Hash48 = Hash48([0u8; 48]);

    /// The hash with these bytes.
    pub const fn from_bytes(bytes: [u8; 48]) -> Hash48 {
        Hash48(bytes)
    }

    /// The bytes of the hash.
    pub const fn as_bytes(&self) -> &[u8; 48] {
        &self.0
    }

    /// Whether this is [`Hash48::ZERO`].
    pub fn is_zero(&self) -> bool {
        self.0 == [0u8; 48]
    }
}

/// The bytes as lowercase hex digits.
fn write_hex(bytes: &[u8], f: &mut fmt::Formatter<'_>) -> fmt::Result {
    for byte in bytes {
        write!(f, "{byte:02x}")?;
    }
    Ok(())
}

/// 64 lowercase hex digits.
impl fmt::Display for Hash32 {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write_hex(&self.0, f)
    }
}

impl fmt::Debug for Hash32 {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Hash32({self})")
    }
}

/// 96 lowercase hex digits.
impl fmt::Display for Hash48 {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write_hex(&self.0, f)
    }
}

impl fmt::Debug for Hash48 {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Hash48({self})")
    }
}

/// The value of a lowercase hex digit; `None` for anything else (uppercase included).
fn nibble(digit: u8) -> Option<u8> {
    match digit {
        b'0'..=b'9' => Some(digit - b'0'),
        b'a'..=b'f' => Some(digit - b'a' + 10),
        _ => None,
    }
}

/// Strict: exactly `2 * N` lowercase hex digits. The error is `IdError::Length` for any other
/// length (the empty text included) and `IdError::BadDigit` for a character that is not a
/// lowercase hex digit.
fn parse_hex<const N: usize>(text: &str) -> Result<[u8; N], IdError> {
    let digits = text.as_bytes();
    if digits.len() != N * 2 {
        return Err(IdError::Length);
    }
    let mut out = [0u8; N];
    // The length is exactly `2 * N`, so the pairs cover every digit and nothing is left over.
    let (pairs, _) = digits.as_chunks::<2>();
    for (byte, [high, low]) in out.iter_mut().zip(pairs) {
        match (nibble(*high), nibble(*low)) {
            (Some(high), Some(low)) => *byte = (high << 4) | low,
            _ => return Err(IdError::BadDigit),
        }
    }
    Ok(out)
}

/// Strict: exactly 64 lowercase hex digits.
impl FromStr for Hash32 {
    type Err = IdError;

    fn from_str(text: &str) -> Result<Hash32, IdError> {
        parse_hex::<32>(text).map(Hash32)
    }
}

/// Strict: exactly 96 lowercase hex digits.
impl FromStr for Hash48 {
    type Err = IdError;

    fn from_str(text: &str) -> Result<Hash48, IdError> {
        parse_hex::<48>(text).map(Hash48)
    }
}

/// The hash of `parts` under `domain`: BLAKE3 `derive_key` with `domain` as the context string, then
/// each part preceded by its length (`u64`, little-endian). Deterministic; the same parts under
/// another domain, or the same bytes cut into other parts, give another hash.
///
/// For keyed and key-derivation uses only (see [`Hash32`]). A hash that anyone can compute and
/// that others check is [`hash48`].
///
/// A domain is a `const` of the crate that owns the hash (lowercase ASCII such as
/// `azlin-state-v1`); this function does not validate it.
///
/// Implements planning/architecture.md section 5.9 (hash chains) and section 2.5 (a domain string
/// per structure).
///
/// Caller: azlin-teamlog (`invite_hash`), azlin-sim fingerprints, S16b capability hashes.
pub fn hash32(domain: &str, parts: &[&[u8]]) -> Hash32 {
    if mutant!("seams_hash32_ignores_domain") {
        let mut hasher = Blake3Hasher::new();
        for part in parts {
            if !mutant!("seams_hash32_no_length_frame") {
                // `usize` fits `u64` on every supported target (the assertion in lib.rs).
                hasher.update(&(part.len() as u64).to_le_bytes());
            }
            hasher.update(part);
        }
        return Hash32(hasher.snapshot());
    }
    let mut hasher = Blake3Derive::new(domain);
    for part in parts {
        if !mutant!("seams_hash32_no_length_frame") {
            // `usize` fits `u64` on every supported target (the assertion in lib.rs).
            hasher.update(&(part.len() as u64).to_le_bytes());
        }
        hasher.update(part);
    }
    Hash32(*hasher.finish())
}

/// The hash of `parts` under `domain`: SHA-384 of the length of the domain (`u64`, little-endian),
/// the domain, and each part behind its length. Deterministic; the same parts under another
/// domain, or the same bytes cut into other parts, give another hash.
///
/// For every hash that anyone can compute and that names or authenticates something others check
/// (see [`Hash48`]). A hash of a secret is [`hash32`]. A caller that feeds its parts one at a time
/// uses [`Hash48Builder`], which gives the same value.
///
/// A domain is a `const` of the crate that owns the hash (lowercase ASCII such as
/// `azlin-state-v1`); this function does not validate it.
///
/// Implements planning/architecture.md section 5.9 (hash chains), section 2.5 (a domain string per
/// structure) and the hash policy of the crypto audit (CRYPTO-37).
///
/// Caller: azlin-teamlog (`entry_hash`, `state_hash`), azlin-spaces (`entry_hash`), azlin-sync
/// (heads and states), azlin-links (state), azlin-enroll (request ids), azlin-chain's tests and
/// checkpoints.
pub fn hash48(domain: &str, parts: &[&[u8]]) -> Hash48 {
    let mut builder = Hash48Builder::new(domain);
    for part in parts {
        builder.part(part);
    }
    builder.finish()
}

/// The writer of a [`Hash48`] that takes its parts one at a time: `Hash48Builder::new(d)`, then
/// `part(a)`, `part(b)`, then `finish()` is exactly `hash48(d, &[a, b])`, without the copy of the
/// parts into one buffer. A state hash that walks a large state feeds it this way.
///
/// Implements planning/architecture.md section 5.9 (a canonical hash of a whole state) and the
/// hash policy of the crypto audit (CRYPTO-37).
///
/// Caller: azlin-spaces (`state_hash`); every hash of a state that is too large to hold twice.
pub struct Hash48Builder {
    hasher: Hasher,
}

impl Hash48Builder {
    /// A writer for `domain`: the length of the domain and the domain are the first input.
    pub fn new(domain: &str) -> Hash48Builder {
        let mut hasher = Hasher::for_role(HashRole::Id);
        // `usize` fits `u64` on every supported target (the assertion in lib.rs).
        hasher.update(&(domain.len() as u64).to_le_bytes());
        hasher.update(domain.as_bytes());
        Hash48Builder { hasher }
    }

    /// Adds one part, behind its length (`u64`, little-endian).
    pub fn part(&mut self, bytes: &[u8]) {
        self.hasher.update(&(bytes.len() as u64).to_le_bytes());
        self.hasher.update(bytes);
    }

    /// The hash of everything added.
    pub fn finish(self) -> Hash48 {
        let digest = self.hasher.finalize();
        // The assertion at the top of this file pins the length: the zip never stops early.
        let mut out = [0u8; 48];
        for (slot, byte) in out.iter_mut().zip(&digest.bytes) {
            *slot = *byte;
        }
        Hash48(out)
    }
}
