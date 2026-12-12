//! `Hash32`: the 32-byte hash value of the engine's chains, heads, checkpoints and commitments,
//! `hash32`, the one way this crate hashes under a domain string, and `Digest`, the versioned digest
//! (planning/architecture.md section 5.9 "The team log and the space chains": every entry is
//! hash-chained through `prev`; section 2.5 "Signed structures, each with its own domain string";
//! build unit S17, lane W1-S17a; crypto audit 2026-12-09, CRYPTO-37).
//!
//! - `Hash32` is 32 opaque bytes: `Copy`, ordered and hashable as bytes (it can be a map key), with
//!   NO `Default` (an all-zero hash is [`Hash32::ZERO`], named: the `prev` of a genesis entry).
//! - Its text form is 64 lowercase hex digits and [`FromStr`] accepts nothing else (no uppercase,
//!   no whitespace, no `0x`, no other length), so a hash has exactly one spelling.
//! - `hash32(domain, parts)` is BLAKE3 in its `derive_key` mode with `domain` as the context, over
//!   the parts with a LENGTH FRAME in front of each (`len as u64, little-endian`, then the bytes), so
//!   `["ab", "c"]` and `["a", "bc"]` are two different inputs, and so are `[]` and `[""]`. Two
//!   domains give two unrelated functions. The byte layout is pinned by
//!   `hash32_is_domain_separated_and_displays_lowercase_hex`, which re-derives it with
//!   `blake3_derive_key`. The key derivation role of `azlin-crypto` makes the hash; this crate names
//!   no primitive crate.
//! - A digest that anyone can compute and that others compare or name (the state hash of a space,
//!   an id) has a VERSION. [`HashVersion`] fixes the hash and the length: version 1 is `hash32`
//!   (BLAKE3, 32 bytes), version 2 is SHA-384 (48 bytes) through the hash role `Id` of
//!   `azlin-crypto`. [`Digest`] holds the version and the bytes. A digest of version 1 is read as
//!   before and converts to a `Hash32`. New digests are of [`HashVersion::CURRENT`].
//!
//! The byte-exact canonical encoding of a team-log or space-chain entry and the preimage of its
//! signature are azlin-cbor's and azlin-contract's (a later glue unit, CHAIN-GLUE, makes the entry
//! hashes with them): `hash32` is the generic helper for the hashes this engine makes of its own
//! data (state hashes, commitments, capability hashes).

use core::fmt;
use core::str::FromStr;

use azlin_keys::IdError;
use azul_crypto::hash::{Blake3Hasher, HashRole, Hasher};
use azul_crypto::kdf::Blake3Derive;

/// A 32-byte hash value.
///
/// Implements planning/architecture.md section 5.9 (`prev` and the head hash of a chain, the
/// checkpoint's state hash).
///
/// Caller: azlin-chain (`ChainEntry::prev`/`hash`, `Head`), S17c (`TeamState::state_hash`), S16a
/// (`state_hash`, value hashes), S16b (`key_id`, capability hashes), S16d, S17d, S17f, S17g.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Hash32([u8; 32]);

impl Hash32 {
    /// The number of bytes of a hash.
    pub const LEN: usize = 32;

    /// The hash of 32 zero bytes: the `prev` of a genesis entry (it is a name for "no previous
    /// entry", not the output of any hashing).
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

/// 64 lowercase hex digits.
impl fmt::Display for Hash32 {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for byte in &self.0 {
            write!(f, "{byte:02x}")?;
        }
        Ok(())
    }
}

impl fmt::Debug for Hash32 {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Hash32({self})")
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

/// Strict: exactly 64 lowercase hex digits. The error is `IdError::Length` for any other length
/// (the empty text included) and `IdError::BadDigit` for a character that is not a lowercase hex
/// digit.
impl FromStr for Hash32 {
    type Err = IdError;

    fn from_str(text: &str) -> Result<Hash32, IdError> {
        let digits = text.as_bytes();
        if digits.len() != Hash32::LEN * 2 {
            return Err(IdError::Length);
        }
        let mut out = [0u8; 32];
        // The length is exactly 64, so the pairs cover every digit and nothing is left over.
        let (pairs, _) = digits.as_chunks::<2>();
        for (byte, [high, low]) in out.iter_mut().zip(pairs) {
            match (nibble(*high), nibble(*low)) {
                (Some(high), Some(low)) => *byte = (high << 4) | low,
                _ => return Err(IdError::BadDigit),
            }
        }
        Ok(Hash32(out))
    }
}

/// The hash of `parts` under `domain`: BLAKE3 `derive_key` with `domain` as the context string, then
/// each part preceded by its length (`u64`, little-endian). Deterministic; the same parts under
/// another domain, or the same bytes cut into other parts, give another hash. This is the digest of
/// [`HashVersion::V1`]; [`digest`] makes one of any version.
///
/// A domain is a `const` of the crate that owns the hash (lowercase ASCII such as
/// `azlin-state-v1`); this function does not validate it.
///
/// Implements planning/architecture.md section 5.9 (hash chains) and section 2.5 (a domain string
/// per structure).
///
/// Caller: azlin-chain's tests and checkpoints; S17c (`state_hash`, entry hashes through the glue),
/// S16a/S16b (state and key commitments), S9a (registry digest).
pub fn hash32(domain: &str, parts: &[&[u8]]) -> Hash32 {
    if mutant!("seams_hash32_ignores_domain") {
        let mut hasher = Blake3Hasher::new();
        feed_framed(parts, |bytes| hasher.update(bytes));
        return Hash32(hasher.snapshot());
    }
    let mut hasher = Blake3Derive::new(domain);
    feed_framed(parts, |bytes| hasher.update(bytes));
    Hash32(*hasher.finish())
}

/// Hands `parts` to `write`, each behind its length (`u64`, little-endian).
fn feed_framed(parts: &[&[u8]], mut write: impl FnMut(&[u8])) {
    for part in parts {
        if !mutant!("seams_hash32_no_length_frame") {
            // `usize` fits `u64` on every supported target (the assertion in lib.rs).
            write(&(part.len() as u64).to_le_bytes());
        }
        write(part);
    }
}

// ---- the versioned digest -----------------------------------------------------------------------

/// Which hash made a [`Digest`]. The version fixes the algorithm and the length, so a length is
/// never a number at a call site. An unknown version is an error, never a guess.
///
/// Implements planning/architecture.md section 5.9 (a hash of the state that replicas compare) and
/// section 2.5 (a domain string per structure); crypto audit 2026-12-09, CRYPTO-37.
///
/// Caller: `Digest`, `digest`, `DigestWriter`; azlin-spaces (`SpaceState::state_digest`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum HashVersion {
    /// BLAKE3 in `derive_key` mode, 32 bytes: [`hash32`]. Read as before. The digests that exist
    /// today have this version.
    V1,
    /// SHA-384, 48 bytes, through the hash role `Id` of `azlin-crypto`: 192 bits of collision
    /// resistance for a digest that anyone can compute and that others compare.
    V2,
}

impl HashVersion {
    /// The version a new digest is made with.
    pub const CURRENT: HashVersion = HashVersion::V2;

    /// The id of the version as a byte: the first byte of [`Digest::to_versioned_bytes`].
    pub const fn id(self) -> u8 {
        match self {
            HashVersion::V1 => 1,
            HashVersion::V2 => 2,
        }
    }

    /// The version with this id.
    ///
    /// # Errors
    ///
    /// [`DigestError::UnknownVersion`] for an id this build does not know.
    pub const fn from_id(id: u8) -> Result<HashVersion, DigestError> {
        match id {
            1 => Ok(HashVersion::V1),
            2 => Ok(HashVersion::V2),
            other => Err(DigestError::UnknownVersion(other)),
        }
    }

    /// The length of a digest of this version, in bytes.
    pub const fn digest_len(self) -> usize {
        match self {
            HashVersion::V1 => 32,
            HashVersion::V2 => 48,
        }
    }

    /// The name of the hash, for people and logs.
    pub const fn name(self) -> &'static str {
        match self {
            HashVersion::V1 => "BLAKE3-256 derive_key",
            HashVersion::V2 => "SHA-384",
        }
    }
}

/// Why a digest could not be read.
///
/// Implements planning/architecture.md section 5.9 (a hash has exactly one spelling).
///
/// Caller: `Digest::from_bytes`, `Digest::from_versioned_bytes`, `Digest`'s `FromStr`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, thiserror::Error)]
pub enum DigestError {
    /// The length is not that of any version (as text: not 64 or 96 digits; as bytes: not the
    /// length the version says).
    #[error("the digest has the wrong length")]
    Length,
    /// A character of the text is not a lowercase hex digit.
    #[error("the digest has a character that is not a lowercase hex digit")]
    BadDigit,
    /// The version id names no hash of this build.
    #[error("the digest version {0} is unknown")]
    UnknownVersion(u8),
}

/// A digest and the version that made it: the size of the digest is a property of the version.
///
/// `Copy`, ordered and hashable as bytes. The text form is the hex digits of the digest alone, 64
/// for version 1 and 96 for version 2, so the length names the version and a digest has exactly
/// one spelling. The binary form [`Digest::to_versioned_bytes`] starts with the version id.
///
/// Implements planning/architecture.md section 5.9 (the checkpoint's state hash, "a hash of the
/// registry state it produced") and section 2.5.
///
/// Caller: azlin-spaces (`SpaceState::state_hash`), the tests.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Digest {
    version: HashVersion,
    /// The digest in the first `version.digest_len()` bytes; the rest is zero.
    bytes: [u8; MAX_DIGEST_LEN],
}

/// The longest digest of any version, in bytes (SHA-384).
const MAX_DIGEST_LEN: usize = 48;

impl Digest {
    /// The longest digest of any version.
    pub const MAX_LEN: usize = MAX_DIGEST_LEN;

    /// The digest of `version` made of the first bytes of `source` (a longer `source` is cut, a
    /// shorter one is padded with zero: only the callers of this crate pass what the version says).
    fn of(version: HashVersion, source: &[u8]) -> Digest {
        let mut bytes = [0u8; MAX_DIGEST_LEN];
        for (to, from) in bytes
            .iter_mut()
            .zip(source.iter().take(version.digest_len()))
        {
            *to = *from;
        }
        Digest { version, bytes }
    }

    /// The digest with these bytes under `version`.
    ///
    /// # Errors
    ///
    /// [`DigestError::Length`] when `bytes` is not exactly the length the version says.
    pub fn from_bytes(version: HashVersion, bytes: &[u8]) -> Result<Digest, DigestError> {
        if bytes.len() != version.digest_len() {
            return Err(DigestError::Length);
        }
        Ok(Digest::of(version, bytes))
    }

    /// The version that made the digest.
    pub const fn version(&self) -> HashVersion {
        self.version
    }

    /// The bytes of the digest: as many as the version says.
    pub fn as_bytes(&self) -> &[u8] {
        self.bytes.get(..self.version.digest_len()).unwrap_or(&[])
    }

    /// The version id, then the digest: a form that names its version.
    pub fn to_versioned_bytes(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(1 + self.version.digest_len());
        out.push(self.version.id());
        out.extend_from_slice(self.as_bytes());
        out
    }

    /// Reads the form of [`Digest::to_versioned_bytes`].
    ///
    /// # Errors
    ///
    /// [`DigestError::UnknownVersion`] for a version this build does not know, and
    /// [`DigestError::Length`] when the rest is not the length the version says (the empty input
    /// included).
    pub fn from_versioned_bytes(bytes: &[u8]) -> Result<Digest, DigestError> {
        let (id, rest) = bytes.split_first().ok_or(DigestError::Length)?;
        Digest::from_bytes(HashVersion::from_id(*id)?, rest)
    }

    /// The digest as a [`Hash32`], when it is of version 1; `None` for any other version.
    pub fn as_hash32(&self) -> Option<Hash32> {
        if self.version != HashVersion::V1 {
            return None;
        }
        let mut out = [0u8; 32];
        for (to, from) in out.iter_mut().zip(self.as_bytes()) {
            *to = *from;
        }
        Some(Hash32(out))
    }
}

/// A `Hash32` is the digest of version 1.
impl From<Hash32> for Digest {
    fn from(hash: Hash32) -> Digest {
        Digest::of(HashVersion::V1, &hash.0)
    }
}

/// The hex digits of the digest: 64 for version 1, 96 for version 2, lowercase.
impl fmt::Display for Digest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for byte in self.as_bytes() {
            write!(f, "{byte:02x}")?;
        }
        Ok(())
    }
}

impl fmt::Debug for Digest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Digest(v{}:{self})", self.version.id())
    }
}

/// Strict, like [`Hash32`]: lowercase hex digits and nothing else. Exactly 64 digits are a digest
/// of version 1 and exactly 96 are one of version 2; any other length is
/// [`DigestError::Length`].
impl FromStr for Digest {
    type Err = DigestError;

    fn from_str(text: &str) -> Result<Digest, DigestError> {
        let digits = text.as_bytes();
        let version = if digits.len() == HashVersion::V1.digest_len() * 2 {
            HashVersion::V1
        } else if digits.len() == HashVersion::V2.digest_len() * 2 {
            HashVersion::V2
        } else {
            return Err(DigestError::Length);
        };
        let mut out = [0u8; MAX_DIGEST_LEN];
        let (pairs, _) = digits.as_chunks::<2>();
        for (byte, [high, low]) in out.iter_mut().zip(pairs) {
            match (nibble(*high), nibble(*low)) {
                (Some(high), Some(low)) => *byte = (high << 4) | low,
                _ => return Err(DigestError::BadDigit),
            }
        }
        Ok(Digest::of(version, &out))
    }
}

/// The text that starts a digest of version 2 and separates it from every other SHA-384 of the
/// engine.
const V2_PREFIX: &[u8] = b"azlin-digest-v2\0";

/// A digest built field by field. The caller frames its fields (a count or a length before each,
/// as the format it writes says); the writer puts nothing between them.
///
/// Version 1 feeds BLAKE3 in `derive_key` mode with the domain as the context. Version 2 feeds
/// SHA-384 (the role `Id`) the prefix `azlin-digest-v2`, a zero byte, the length of the domain
/// (`u64`, little-endian), the domain, and then the fields.
///
/// Implements planning/architecture.md section 5.9 (a state hash is a canonical encoding of every
/// field) and section 2.5 (a domain string per structure).
///
/// Caller: azlin-spaces (`SpaceState::state_digest`), `digest`.
pub struct DigestWriter {
    sink: Sink,
}

/// Both states sit in a box, so that a writer is small and its two variants are the same size.
enum Sink {
    V1(Box<Blake3Derive>),
    V2(Box<Hasher>),
}

impl DigestWriter {
    /// A writer of `version` under `domain`.
    pub fn new(version: HashVersion, domain: &str) -> DigestWriter {
        let sink = match version {
            HashVersion::V1 => Sink::V1(Box::new(Blake3Derive::new(domain))),
            HashVersion::V2 => {
                let mut hasher = Hasher::for_role(HashRole::Id);
                hasher.update(V2_PREFIX);
                hasher.update(&(domain.len() as u64).to_le_bytes());
                hasher.update(domain.as_bytes());
                Sink::V2(Box::new(hasher))
            }
        };
        DigestWriter { sink }
    }

    /// Feeds `bytes`.
    pub fn update(&mut self, bytes: &[u8]) {
        match &mut self.sink {
            Sink::V1(hasher) => hasher.update(bytes),
            Sink::V2(hasher) => hasher.update(bytes),
        }
    }

    /// The digest of everything fed.
    pub fn finish(self) -> Digest {
        match self.sink {
            Sink::V1(hasher) => Digest::of(HashVersion::V1, hasher.finish().as_slice()),
            Sink::V2(hasher) => Digest::of(HashVersion::V2, &hasher.finalize().bytes),
        }
    }
}

/// The digest of `parts` under `domain` with the hash of `version`, each part behind its length
/// like [`hash32`] does it. Version 1 is `hash32` itself. A digest of another domain, or of the
/// same bytes cut into other parts, is another digest.
///
/// Implements planning/architecture.md section 5.9 (hash chains and state hashes) and section 2.5
/// (a domain string per structure).
///
/// Caller: the tests; a crate that makes a digest of fixed parts rather than field by field.
pub fn digest(version: HashVersion, domain: &str, parts: &[&[u8]]) -> Digest {
    let mut writer = DigestWriter::new(version, domain);
    feed_framed(parts, |bytes| writer.update(bytes));
    writer.finish()
}
