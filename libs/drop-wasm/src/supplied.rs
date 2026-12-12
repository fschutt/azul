//! The random bytes a caller hands to the module, as the random source of `azlin-drop`.

use azlin_drop::{Entropy, EntropyError};

/// Bytes the caller drew, given out in order. When they run out the next draw fails: the module
/// never goes on with zeroes.
#[derive(Debug)]
pub struct Supplied<'a> {
    bytes: &'a [u8],
}

impl<'a> Supplied<'a> {
    /// A source that gives out `bytes`.
    #[must_use]
    pub fn new(bytes: &'a [u8]) -> Supplied<'a> {
        Supplied { bytes }
    }
}

impl Entropy for Supplied<'_> {
    fn fill(&mut self, out: &mut [u8]) -> Result<(), EntropyError> {
        if out.len() > self.bytes.len() {
            return Err(EntropyError);
        }
        let (now, rest) = self.bytes.split_at(out.len());
        out.copy_from_slice(now);
        self.bytes = rest;
        Ok(())
    }
}
