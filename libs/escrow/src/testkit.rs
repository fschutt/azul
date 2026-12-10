//! Helpers for the tests: a deterministic random source and throw-away keys. Every key made here is
//! a test key. It is made from a fixed stream and is thrown away with the test.

use azul_crypto::kem::KemSecret;
use azul_crypto::{Rng, RngError};

use crate::key::{derive_escrow_key, EscrowKey, MasterSeed};

/// A deterministic source (SplitMix64). ONLY for tests: a real caller never fixes its bytes.
pub(crate) struct TestRng(u64);

impl TestRng {
    pub(crate) fn new(seed: u64) -> TestRng {
        TestRng(seed)
    }

    fn draw(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
}

impl Rng for TestRng {
    fn fill(&mut self, out: &mut [u8]) -> Result<(), RngError> {
        for chunk in out.chunks_mut(8) {
            let bytes = self.draw().to_le_bytes();
            chunk.copy_from_slice(&bytes[..chunk.len()]);
        }
        Ok(())
    }
}

/// A source that fails.
pub(crate) struct BrokenRng;

impl Rng for BrokenRng {
    fn fill(&mut self, _out: &mut [u8]) -> Result<(), RngError> {
        Err(RngError)
    }
}

/// A seed of 64 bytes that all have the value `byte`.
pub(crate) fn seed_of(byte: u8) -> MasterSeed {
    MasterSeed::from_bytes(&[byte; 64]).unwrap()
}

/// The escrow key pair of the seed `seed_of(byte)`.
pub(crate) fn escrow_of(byte: u8) -> (MasterSeed, EscrowKey, KemSecret) {
    let seed = seed_of(byte);
    let (escrow, secret) = derive_escrow_key(&seed).unwrap();
    (seed, escrow, secret)
}
