//! The random source as a seam. The program passes [`OsEntropy`] (feature `os-rng`); a test passes
//! [`Seeded`], which gives the same bytes for the same seed, so a sealed file can be compared byte
//! for byte.

#[cfg(feature = "os-rng")]
use azul_crypto::rng::{OsRng, Rng};

use crate::suite::sha256;

/// The random source failed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EntropyError;

/// Fills a buffer with random bytes.
pub trait Entropy {
    /// # Errors
    ///
    /// The source did not give the bytes. Nothing may go on with zeroes.
    fn fill(&mut self, out: &mut [u8]) -> Result<(), EntropyError>;
}

/// The operating system's random source.
#[cfg(feature = "os-rng")]
#[derive(Clone, Copy, Debug, Default)]
pub struct OsEntropy;

#[cfg(feature = "os-rng")]
impl Entropy for OsEntropy {
    fn fill(&mut self, out: &mut [u8]) -> Result<(), EntropyError> {
        OsRng.fill(out).map_err(|_| EntropyError)
    }
}

/// A stand-in for tests: SHA-256 of the seed and a counter, block after block. NOT random.
#[derive(Clone, Debug)]
pub struct Seeded {
    seed: Vec<u8>,
    counter: u64,
    block: [u8; 32],
    used: usize,
    /// How many bytes may still be drawn; `None` for no limit. Past it `fill` fails.
    budget: Option<usize>,
}

impl Seeded {
    /// A source for this seed.
    #[must_use]
    pub fn new(seed: &[u8]) -> Seeded {
        Seeded {
            seed: seed.to_vec(),
            counter: 0,
            block: [0; 32],
            used: 32,
            budget: None,
        }
    }

    /// A source that fails after `bytes` bytes (a test of a failing random source).
    #[must_use]
    pub fn failing_after(seed: &[u8], bytes: usize) -> Seeded {
        Seeded {
            budget: Some(bytes),
            ..Seeded::new(seed)
        }
    }
}

impl Entropy for Seeded {
    fn fill(&mut self, out: &mut [u8]) -> Result<(), EntropyError> {
        if let Some(left) = self.budget {
            if out.len() > left {
                return Err(EntropyError);
            }
            self.budget = Some(left - out.len());
        }
        for byte in out.iter_mut() {
            if self.used == 32 {
                let mut input = self.seed.clone();
                input.extend_from_slice(&self.counter.to_be_bytes());
                self.block = sha256(&input);
                self.counter += 1;
                self.used = 0;
            }
            *byte = self.block[self.used];
            self.used += 1;
        }
        Ok(())
    }
}
