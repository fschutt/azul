//! The randomness seam. Nothing in this crate reads a clock or a random source on its own: a
//! caller passes an [`Rng`]. [`OsRng`] is the operating system's source (feature `os-rng`);
//! [`testing::SeqRng`] replays a fixed byte stream, which is what the known-answer tests use.

use crate::error::RngError;

/// A source of random bytes. `fill` either fills the whole slice or fails.
pub trait Rng {
    /// Fills `out` with random bytes.
    ///
    /// # Errors
    ///
    /// [`RngError`] when the source fails. The caller produces nothing in that case.
    fn fill(&mut self, out: &mut [u8]) -> Result<(), RngError>;
}

/// The operating system's random source.
#[cfg(feature = "os-rng")]
#[derive(Debug, Default, Clone, Copy)]
pub struct OsRng;

#[cfg(feature = "os-rng")]
impl Rng for OsRng {
    fn fill(&mut self, out: &mut [u8]) -> Result<(), RngError> {
        getrandom::getrandom(out).map_err(|_| RngError)
    }
}

/// Helpers for tests and for known-answer vectors.
pub mod testing {
    use super::{Rng, RngError};

    /// Replays a fixed byte stream in the order it is asked for. Fails when the stream is used up.
    /// ONLY for tests and vectors: a real caller never fixes the bytes.
    #[derive(Debug, Clone)]
    pub struct SeqRng {
        bytes: Vec<u8>,
        used: usize,
    }

    impl SeqRng {
        /// A stream of exactly `bytes`.
        #[must_use]
        pub fn new(bytes: &[u8]) -> SeqRng {
            SeqRng { bytes: bytes.to_vec(), used: 0 }
        }

        /// A stream of `len` bytes made by counting: `seed`, `seed + 1`, ... (wrapping).
        #[must_use]
        pub fn counting(seed: u8, len: usize) -> SeqRng {
            let mut bytes = Vec::with_capacity(len);
            let mut value = seed;
            for _ in 0..len {
                bytes.push(value);
                value = value.wrapping_add(1);
            }
            SeqRng { bytes, used: 0 }
        }

        /// How many bytes were asked for so far.
        #[must_use]
        pub fn used(&self) -> usize {
            self.used
        }
    }

    impl Rng for SeqRng {
        fn fill(&mut self, out: &mut [u8]) -> Result<(), RngError> {
            let end = self.used.checked_add(out.len()).ok_or(RngError)?;
            let chunk = self.bytes.get(self.used..end).ok_or(RngError)?;
            out.copy_from_slice(chunk);
            self.used = end;
            Ok(())
        }
    }
}

#[cfg(test)]
#[path = "rng_test.rs"]
mod rng_test;
