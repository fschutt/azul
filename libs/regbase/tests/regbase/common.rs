//! Shared helpers of the tests: a seeded generator (xorshift64*, no dependency), two entropy
//! sources (a counting one and a failing one) and the keys the tests sign with.

use azlin_keys::{Entropy, EntropyError};
use azlin_regbase::{bundle_lens, new_key_suite, DocumentKey, SignerPublic};
use azul_crypto::sig::SigSet;
use azul_crypto::Policy;

/// A real signing key, the same one for the same `n`. Nobody else uses it.
pub fn signing_key(n: u8) -> DocumentKey {
    DocumentKey::generate(&mut Counting(n)).expect("the counting source never fails")
}

/// A public key of the right length that is no key: for tests that verify nothing.
pub fn filler_signer(n: u8) -> SignerPublic {
    let suite = new_key_suite();
    let (_, len) = bundle_lens(suite).expect("the suite of new keys has bundles");
    SignerPublic::new(suite, &vec![n; len]).expect("filler of the right length")
}

/// The records of a signature set, to take one out or to change one.
pub fn records(set: &[u8]) -> SigSet {
    SigSet::from_bytes(set, &Policy::strongest().limits).expect("a signature set")
}

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// A xorshift64* generator: the same seed gives the same sequence on every machine.
pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Rng {
        Rng(seed | 1)
    }

    pub fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.0 = x;
        x.wrapping_mul(0x2545_f491_4f6c_dd1d)
    }

    pub fn below(&mut self, bound: u64) -> u64 {
        self.next() % bound
    }
}

/// An entropy source that fills with 1, 2, 3, ... (wrapping): never zeroes.
pub struct Counting(pub u8);

impl Entropy for Counting {
    fn fill(&mut self, out: &mut [u8]) -> Result<(), EntropyError> {
        for byte in out.iter_mut() {
            self.0 = self.0.wrapping_add(1);
            *byte = self.0;
        }
        Ok(())
    }
}

/// An entropy source that always fails.
pub struct Failing;

impl Entropy for Failing {
    fn fill(&mut self, _out: &mut [u8]) -> Result<(), EntropyError> {
        Err(EntropyError::Exhausted)
    }
}
