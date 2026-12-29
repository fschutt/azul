//! The two hash values of the engine and the one way each of them is made under a domain string
//! (planning/architecture.md section 5.9 "The team log and the space chains": every entry is
//! hash-chained through `prev`; section 2.5 "Signed structures, each with its own domain string";
//! build unit S17, lane W1-S17a; crypto audit 2026-12-09, CRYPTO-37).
//!
//! - [`Hash48`] is SHA-384, 48 bytes: every hash that anybody can compute and that names or proves
//!   something. Examples: the hash of an entry, the `prev` of the entry after it, the head of a chain,
//!   the state hash of a checkpoint. Whoever finds two inputs with one hash could put another entry in
//!   the place of a signed one. Against that this hash has 192 bits. [`hash48`] makes it, through the
//!   role `Id` of `azlin-crypto`.
//! - [`Hash32`] is BLAKE3, 32 bytes: only the hash of a secret, or one made with a key. Examples: the
//!   hash of an invite secret, the hash of the bearer secret of a capability. The one other use are the
//!   sums with which a simulation compares two of its own runs. [`hash32`] makes it. The gate
//!   `short_hash_gate` of azlin-srcgate lists every file that may use it, each with the reason.
//!
//! The two are different types, so the short one never stands where an id is asked for:
//!
//! ```compile_fail,E0308
//! // a short hash is no id: the `prev` of an entry is a `Hash48`.
//! fn takes_an_id(_: azlin_seams::Hash48) {}
//! takes_an_id(azlin_seams::hash32("azlin-example-v1", &[b"entry"]));
//! ```
//!
//! Both are opaque bytes: `Copy`, ordered and hashable as bytes (a key of a map), with NO `Default`
//! (a hash of zeros is `ZERO`, named: the `prev` of a genesis entry). Their text is lowercase hex, 96
//! digits for `Hash48` and 64 for `Hash32`, and [`FromStr`] accepts nothing else (no uppercase, no
//! whitespace, no `0x`, no other length), so a hash has exactly one spelling.
//!
//! What is hashed: each part behind its LENGTH FRAME (`len as u64, little-endian`, then the bytes), so
//! `["ab", "c"]` and `["a", "bc"]` are two different inputs, and so are `[]` and `[""]`. The domain:
//!
//! - `hash48`: SHA-384 has no place for a domain, so it is a part of the input: the text
//!   `azlin-hash48-v1` and a zero byte, the domain in its length frame, then the parts in theirs.
//! - `hash32`: the domain is the context of BLAKE3's `derive_key` mode, the input is the parts.
//!
//! The byte-exact canonical encoding of a team-log or space-chain entry and the preimage of its
//! signature are azlin-cbor's and azlin-contract's (a later glue unit, CHAIN-GLUE, makes the entry
//! hashes with them): `hash48` is the generic helper for the hashes this engine makes of its own
//! data (entry hashes, state hashes, the hash of a value).

use core::fmt;
use core::str::FromStr;

use azlin_keys::IdError;
use azul_crypto::hash::{Blake3Hasher, HashRole, Hasher};
use azul_crypto::kdf::Blake3Derive;

/// The hash of something public: SHA-384, 48 bytes. It names what it is the hash of, or proves that
/// nothing in it was changed.
///
/// Implements planning/architecture.md section 5.9 (`prev` and the head hash of a chain, the
/// checkpoint's state hash).
///
/// Caller: azlin-chain (`ChainEntry::prev`/`hash`, `Head`, `Checkpoint`), azlin-teamlog and
/// azlin-spaces (entry and state hashes), azlin-sync (heads, logs), azlin-links (`ObjectRef`),
/// azlin-enroll (`RequestId`), azlin-space-kit.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Hash48([u8; 48]);

/// The hash of a secret, or one that was made with a key: BLAKE3, 32 bytes. It is no id: what
/// anybody can compute is a [`Hash48`].
///
/// Implements planning/architecture.md section 5.9 (the log holds the hash of an invite secret, never
/// the secret) and section 5.15 (a capability grant holds the hash of its secret).
///
/// Caller: azlin-teamlog (`invite_hash`), azlin-spaces (`capability_hash`), azlin-enroll (the phrase),
/// azlin-links (`seen_by`), azlin-space-kit (the number of a document key), the sums of azlin-sim.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Hash32([u8; 32]);

/// What both hashes have: their bytes, `ZERO`, the strict hex text, `Debug` with the name of the type.
macro_rules! hash_value {
    ($name:ident, $len:literal, $digits:literal) => {
        impl $name {
            /// The number of bytes of a hash.
            pub const LEN: usize = $len;

            /// The hash whose bytes are all zero: the name for "there is none", for example the `prev`
            /// of a genesis entry. It is not the output of any hashing.
            pub const ZERO: $name = $name([0u8; $len]);

            /// The hash with these bytes.
            pub const fn from_bytes(bytes: [u8; $len]) -> $name {
                $name(bytes)
            }

            /// The bytes of the hash.
            pub const fn as_bytes(&self) -> &[u8; $len] {
                &self.0
            }

            /// Whether this is `ZERO`.
            pub fn is_zero(&self) -> bool {
                self.0 == [0u8; $len]
            }
        }

        #[doc = concat!($digits, " lowercase hex digits.")]
        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                for byte in &self.0 {
                    write!(f, "{byte:02x}")?;
                }
                Ok(())
            }
        }

        impl fmt::Debug for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                write!(f, concat!(stringify!($name), "({})"), self)
            }
        }

        #[doc = concat!("Strict: exactly ", $digits, " lowercase hex digits. The error is")]
        /// `IdError::Length` for any other length (the empty text included) and `IdError::BadDigit`
        /// for a character that is not a lowercase hex digit.
        impl FromStr for $name {
            type Err = IdError;

            fn from_str(text: &str) -> Result<$name, IdError> {
                parse_hex(text).map($name)
            }
        }
    };
}

hash_value!(Hash48, 48, "96");
hash_value!(Hash32, 32, "64");

/// The value of a lowercase hex digit; `None` for anything else (uppercase included).
fn nibble(digit: u8) -> Option<u8> {
    match digit {
        b'0'..=b'9' => Some(digit - b'0'),
        b'a'..=b'f' => Some(digit - b'a' + 10),
        _ => None,
    }
}

/// `N` bytes from exactly `2 * N` lowercase hex digits.
fn parse_hex<const N: usize>(text: &str) -> Result<[u8; N], IdError> {
    let digits = text.as_bytes();
    if digits.len() != N.saturating_mul(2) {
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

/// The length of `part` as both hashes frame it: `u64`, little-endian.
fn length_frame(part: &[u8]) -> [u8; 8] {
    // `usize` fits `u64` on every supported target (the assertion in lib.rs).
    (part.len() as u64).to_le_bytes()
}

// ---- the hash of something public ---------------------------------------------------------------

/// The text that starts every input of [`hash48`]. It keeps this hash apart from the other SHA-384
/// hashes of the engine, for example the name of a stored pack, which is the hash of its bytes alone.
const HASH48_PREFIX: &[u8] = b"azlin-hash48-v1\0";

// The role `Id` of azlin-crypto gives as many bytes as a `Hash48` has. A role that moves to a hash of
// another length does not compile here.
const _: () = assert!(HashRole::Id.alg().digest_len() == Hash48::LEN);

/// Makes a [`Hash48`] part by part, for an input that is never held as a whole, such as a state with
/// many rows. The hash is the one of [`hash48`] over the same parts.
///
/// Implements planning/architecture.md section 5.9 (a state hash covers every field) and section 2.5
/// (a domain string per structure).
///
/// Caller: `hash48`; azlin-spaces (`SpaceState::state_hash`).
pub struct Hash48Writer {
    hasher: Hasher,
}

impl Hash48Writer {
    /// A writer under `domain`, a `const` of the crate that owns the hash (see [`hash48`]).
    pub fn new(domain: &str) -> Hash48Writer {
        let mut hasher = Hasher::for_role(HashRole::Id);
        hasher.update(HASH48_PREFIX);
        let mut writer = Hash48Writer { hasher };
        if !mutant!("seams_hash48_ignores_domain") {
            writer.part(domain.as_bytes());
        }
        writer
    }

    /// Adds one part behind its length, so `part(b"ab")` and `part(b"c")` give another hash than
    /// `part(b"abc")`.
    pub fn part(&mut self, part: &[u8]) {
        if !mutant!("seams_hash48_no_length_frame") {
            self.hasher.update(&length_frame(part));
        }
        self.hasher.update(part);
    }

    /// The hash of the parts.
    pub fn finish(self) -> Hash48 {
        let digest = self.hasher.finalize();
        // The digest has exactly 48 bytes (the assertion above), so no byte of `out` stays zero.
        let mut out = [0u8; 48];
        for (to, from) in out.iter_mut().zip(&digest.bytes) {
            *to = *from;
        }
        Hash48(out)
    }
}

/// The hash of the public `parts` under `domain`: SHA-384 of the layout in the text of this module.
/// The same parts under another domain, or the same bytes cut into other parts, give another hash.
///
/// A domain is a `const` of the crate that owns the hash (lowercase ASCII such as
/// `azlin-state-v1`); this function does not validate it.
///
/// Implements planning/architecture.md section 5.9 (hash chains) and section 2.5 (a domain string
/// per structure).
///
/// Caller: azlin-teamlog, azlin-spaces, azlin-sync, azlin-links, azlin-enroll and azlin-space-kit
/// (entry hashes, state hashes, ids).
pub fn hash48(domain: &str, parts: &[&[u8]]) -> Hash48 {
    let mut writer = Hash48Writer::new(domain);
    for part in parts {
        writer.part(part);
    }
    writer.finish()
}

// ---- the hash of a secret -----------------------------------------------------------------------

/// The hash of `parts` under `domain`, where a part is a secret: BLAKE3 `derive_key` with `domain`
/// as the context string, over each part behind its length. The same parts under another domain, or
/// the same bytes cut into other parts, give another hash.
///
/// What anybody can compute goes through [`hash48`]. A new caller stands in the list of the gate
/// `short_hash_gate` (azlin-srcgate) with its reason, or that test is red.
///
/// Implements planning/architecture.md section 5.9 (the log holds the hash of an invite secret) and
/// section 2.5 (a domain string per structure).
///
/// Caller: azlin-teamlog (`invite_hash`), azlin-enroll (the phrase), azlin-links (`seen_by`),
/// azlin-space-kit (the number of a document key), azlin-sim (its draws and the sums that compare two
/// runs).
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

/// Hands `parts` to `write`, each behind its length.
fn feed_framed(parts: &[&[u8]], mut write: impl FnMut(&[u8])) {
    for part in parts {
        if !mutant!("seams_hash32_no_length_frame") {
            write(&length_frame(part));
        }
        write(part);
    }
}
