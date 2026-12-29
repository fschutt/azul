//! The tests of azlin-keycert: checks K1 to K17 of the lane brief (`W1-S45a.md` section 6), each named with its
//! number. Every test enters through the public API (`Directory`, `Cert`, `SignerRevocation`, `KeySigner`), never a
//! private helper: this module uses only what `lib.rs` exports.
//!
//! The doubles are here: [`MapDouble`] is a `MapKeys` that knows a few map keys (the real one is S42-INT's),
//! [`signer`] makes a key from one byte, [`Rng`] is the seeded generator of the property tests (no `rand`, no
//! `proptest` in wave 1). The post-quantum signature takes random bytes, so no test pins a whole signature: the
//! classical half of a key and the framed bytes are pinned against an independent Ed25519 (RFC 8032, pure
//! Python, `scratch/W1-S45a/golden.py`).

use azlin_keys::{Entropy, EntropyError};
use azlin_proto::units::{AnyClock, UnixSecs};
use azlin_regbase::new_key_suite;

use crate::{
    document_verifier, signing_input, Cert, DocumentKey, Domain, MapKeyId, MapKeyRefusal, MapKeys,
    MemorySigner, Name, Role, SignatureSet, SignerId, SignerPublic, SignerRevocation, Statement,
};

mod directory_tests;
mod property_tests;
mod signing_tests;
mod text_tests;

/// The verifier's time.
pub(super) fn at(secs: i64) -> UnixSecs<AnyClock> {
    UnixSecs::new(secs)
}

/// The random source of a test: it always gives the same bytes in the same order.
struct Drawn(Rng);

impl Entropy for Drawn {
    fn fill(&mut self, out: &mut [u8]) -> Result<(), EntropyError> {
        for chunk in out.chunks_mut(8) {
            chunk.copy_from_slice(&self.0.next_u64().to_le_bytes()[..chunk.len()]);
        }
        Ok(())
    }
}

/// The key whose secret is the suite of new keys and `byte` 64 times: a seed of 32 bytes for each of the two
/// algorithms.
pub(super) fn document_key(byte: u8) -> DocumentKey {
    let secret = [new_key_suite().0.to_be_bytes().as_slice(), &[byte; 64]].concat();
    DocumentKey::from_secret(&secret).unwrap()
}

/// The in-memory signer of [`document_key`] `byte`.
pub(super) fn signer(byte: u8) -> MemorySigner {
    MemorySigner::new(
        document_key(byte),
        Box::new(Drawn(Rng(0x0E47 + u64::from(byte)))),
    )
}

/// The set with the lowest bit of byte `at` changed. In a set of the suite of new keys the bytes 50 to 113 are
/// the classical signature and the bytes from 138 on the post-quantum one; before and between them stand the
/// header and the heads of the two.
pub(super) fn with_flipped(sig: &SignatureSet, at: usize) -> SignatureSet {
    let mut bytes = sig.as_bytes().to_vec();
    bytes[at] ^= 0x01;
    SignatureSet::from_bytes(&bytes).unwrap()
}

/// The bytes of a set that holds only one of the two signatures: 0 is the classical one, 1 the post-quantum
/// one. Apart from the missing signature the set is well formed: its count says 1 and its header names the key
/// of the signature that is left.
pub(super) fn half_of(sig: &SignatureSet, left: usize) -> Vec<u8> {
    let bytes = sig.as_bytes();
    let record = if left == 0 {
        &bytes[26..114]
    } else {
        &bytes[114..]
    };
    let mut half = bytes[..24].to_vec();
    half[7..23].copy_from_slice(&record[4..20]);
    half.extend_from_slice(&1u16.to_be_bytes());
    half.extend_from_slice(record);
    half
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
        key: key.public_key().clone(),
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
    key: &SignerId,
    from: i64,
    voucher: &str,
    map: &MemorySigner,
) -> SignerRevocation {
    SignerRevocation::issue(role, *key, at(from), map_id(voucher), map).unwrap()
}

struct Known {
    id: MapKeyId,
    key: SignerPublic,
    from: UnixSecs<AnyClock>,
    until: Option<UnixSecs<AnyClock>>,
}

/// A `MapKeys` that knows a few map key generations: the double of S42-INT's chain. It frames the signed input
/// with `signing_input` (the production `MapKeys` does the same) and checks both signatures; a key is valid in
/// `[from, until)`.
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
            key: signer.public_key().clone(),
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
        domain: &Domain,
        message: &[u8],
        sig: &SignatureSet,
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
        known
            .key
            .check(&document_verifier(), &signing_input(domain, message), sig)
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
