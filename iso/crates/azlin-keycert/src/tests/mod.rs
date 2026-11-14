//! The tests of azlin-keycert: checks K1 to K17 of the lane brief (`W1-S45a.md` section 6), each named with its
//! number. Every test enters through the public API (`Directory`, `Cert`, `Revocation`, `KeySigner`), never a
//! private helper: this module uses only what `lib.rs` exports.
//!
//! The doubles are here: [`MapDouble`] is a `MapKeys` that knows a few map keys (the real one is S42-INT's),
//! [`signer`] makes a key from one byte, [`Rng`] is the seeded generator of the property tests (no `rand`, no
//! `proptest` in wave 1). The golden vectors of `text_tests` and `signing_tests` were computed by an
//! independent Ed25519 (RFC 8032, pure Python, `scratch/W1-S45a/golden.py`), not copied from this crate's
//! output.

use azlin_proto::units::{AnyClock, UnixSecs};
use azlin_proto::Secret;
use ed25519_dalek::VerifyingKey;

use crate::{
    signing_input, Cert, KeyId, MapKeyId, MapKeyRefusal, MapKeys, MemorySigner, Name, Revocation,
    Role, Signature, Statement,
};

mod directory_tests;
mod property_tests;
mod signing_tests;
mod text_tests;

/// The verifier's time.
pub(super) fn at(secs: i64) -> UnixSecs<AnyClock> {
    UnixSecs::new(secs)
}

/// A seed of one repeated byte.
pub(super) fn seed(byte: u8) -> Secret<[u8; 32]> {
    Secret::new([byte; 32])
}

/// The in-memory signer of the key whose seed is `byte` repeated 32 times.
pub(super) fn signer(byte: u8) -> MemorySigner {
    MemorySigner::from_seed(seed(byte))
}

pub(super) fn map_id(text: &str) -> MapKeyId {
    MapKeyId::new(text).unwrap()
}

pub(super) fn name(text: &str) -> Name {
    Name::new(text).unwrap()
}

/// A statement for `key`: `not_before` and `not_after` in unix seconds.
pub(super) fn statement(
    role: Role,
    generation: u32,
    key: &MemorySigner,
    not_before: i64,
    not_after: Option<i64>,
    label: &str,
) -> Statement {
    Statement {
        role,
        generation,
        key: key.public_key(),
        not_before: at(not_before),
        not_after: not_after.map(at),
        name: name(label),
    }
}

/// The certificate of `statement`, vouched for by `map` as generation `voucher`.
pub(super) fn cert(statement: Statement, voucher: &str, map: &MemorySigner) -> Cert {
    Cert::issue(statement, map_id(voucher), map).unwrap()
}

/// The revocation of the `role` key `key` from `from`, signed by `map` as generation `voucher`.
pub(super) fn revocation(
    role: Role,
    key: &KeyId,
    from: i64,
    voucher: &str,
    map: &MemorySigner,
) -> Revocation {
    Revocation::issue(role, *key, at(from), map_id(voucher), map).unwrap()
}

struct Known {
    id: MapKeyId,
    key: VerifyingKey,
    from: UnixSecs<AnyClock>,
    until: Option<UnixSecs<AnyClock>>,
}

/// A `MapKeys` that knows a few map key generations: the double of S42-INT's chain. It frames the signed input
/// with the crate's `signing_input` (the production `MapKeys` does the same) and checks the Ed25519 signature
/// strictly; a key is valid in `[from, until)`.
pub(super) struct MapDouble {
    keys: Vec<Known>,
}

impl MapDouble {
    pub(super) fn new() -> MapDouble {
        MapDouble { keys: Vec::new() }
    }

    /// Knows `signer` as map key generation `id`, valid for ever.
    pub(super) fn with(self, id: &str, signer: &MemorySigner) -> MapDouble {
        self.with_window(id, signer, i64::MIN, None)
    }

    /// Knows `signer` as map key generation `id`, valid from `from` (inclusive) to `until` (exclusive).
    pub(super) fn with_window(
        mut self,
        id: &str,
        signer: &MemorySigner,
        from: i64,
        until: Option<i64>,
    ) -> MapDouble {
        self.keys.push(Known {
            id: map_id(id),
            key: VerifyingKey::from_bytes(signer.public_key().as_bytes()).unwrap(),
            from: at(from),
            until: until.map(at),
        });
        self
    }
}

impl MapKeys for MapDouble {
    fn verify(
        &self,
        voucher: &MapKeyId,
        domain: &str,
        message: &[u8],
        sig: &Signature,
        now: UnixSecs<AnyClock>,
    ) -> Result<(), MapKeyRefusal> {
        let known = self
            .keys
            .iter()
            .find(|k| k.id == *voucher)
            .ok_or(MapKeyRefusal::UnknownKey)?;
        if now < known.from || known.until.is_some_and(|end| now >= end) {
            return Err(MapKeyRefusal::NotValid);
        }
        let input = signing_input(domain, message).map_err(|_| MapKeyRefusal::BadSignature)?;
        let signature = ed25519_dalek::Signature::from_bytes(sig.as_bytes());
        known
            .key
            .verify_strict(&input, &signature)
            .map_err(|_| MapKeyRefusal::BadSignature)
    }
}

/// SplitMix64: a seeded generator, so every property test names its seed in its failure message.
pub(super) struct Rng(pub(super) u64);

impl Rng {
    pub(super) fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// A number in `0..n`.
    pub(super) fn below(&mut self, n: u64) -> u64 {
        self.next_u64() % n
    }

    /// A number in `lo..hi`.
    pub(super) fn range(&mut self, lo: i64, hi: i64) -> i64 {
        lo + i64::try_from(self.below(u64::try_from(hi - lo).unwrap())).unwrap()
    }

    pub(super) fn chance(&mut self, percent: u64) -> bool {
        self.below(100) < percent
    }

    pub(super) fn bytes32(&mut self) -> [u8; 32] {
        let mut out = [0u8; 32];
        for chunk in out.chunks_mut(8) {
            chunk.copy_from_slice(&self.next_u64().to_le_bytes()[..chunk.len()]);
        }
        out
    }

    /// A printable ASCII name of 1 to 64 characters, no space at either end.
    pub(super) fn name(&mut self) -> String {
        let len = 1 + self.below(64) as usize;
        (0..len)
            .map(|i| {
                let edge = i == 0 || i + 1 == len;
                let lo = if edge { 0x21 } else { 0x20 };
                char::from(u8::try_from(lo + self.below(0x7f - lo)).unwrap())
            })
            .collect()
    }

    /// A random permutation of `0..n` (Fisher-Yates).
    pub(super) fn shuffled(&mut self, n: usize) -> Vec<usize> {
        let mut order: Vec<usize> = (0..n).collect();
        for i in (1..n).rev() {
            let j = self.below(i as u64 + 1) as usize;
            order.swap(i, j);
        }
        order
    }
}
