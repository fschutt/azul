//! What a wipe reports: each buffer that held the seed, a share, a KEM secret or a member key, its
//! length, and whether every byte was zero after the wipe.
//!
//! The wipe is in place: the bytes of the buffer are overwritten with zeros (`zeroize` on the slice)
//! and then read back. The report is what the key agent shows an officer after a recovery. The
//! honest limit: this sees the buffers the agent owns. It cannot see copies the compiler made on the
//! stack or the allocator left behind. The real agent's answer to that is its VM.

use azul_crypto::kem::{kem_secret_len, KemSecret};
use zeroize::Zeroize;

use crate::custody::{SEED_BYTES, SHARE_BYTES};
use crate::key::MasterSeed;
use crate::shares::SeedShare;

/// One buffer that was wiped.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WipedBuffer {
    /// What the buffer held: `share`, `share-plain`, `seed`, `escrow-secret`, `session-secret` or
    /// `member-key`.
    pub what: &'static str,
    /// The length of the buffer in bytes.
    pub len: usize,
    /// Whether every byte was zero after the wipe.
    pub zeroed: bool,
}

/// What was wiped when a task ended, whether it worked or not.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WipeReport {
    buffers: Vec<WipedBuffer>,
}

impl WipeReport {
    /// An empty report.
    #[must_use]
    pub fn new() -> WipeReport {
        WipeReport::default()
    }

    /// Every buffer that was wiped.
    #[must_use]
    pub fn buffers(&self) -> &[WipedBuffer] {
        &self.buffers
    }

    /// Whether every buffer was zero afterwards. An empty report is `true`.
    #[must_use]
    pub fn all_zeroed(&self) -> bool {
        self.buffers.iter().all(|buffer| buffer.zeroed)
    }

    /// How many buffers of this kind were wiped.
    #[must_use]
    pub fn count(&self, what: &str) -> usize {
        self.buffers.iter().filter(|buffer| buffer.what == what).count()
    }

    /// Adds what another report holds.
    pub fn absorb(&mut self, other: WipeReport) {
        self.buffers.extend(other.buffers);
    }

    /// Zeroes `bytes` in place and notes the result.
    pub(crate) fn wipe_bytes(&mut self, what: &'static str, bytes: &mut [u8]) {
        let len = bytes.len();
        bytes.zeroize();
        self.buffers.push(WipedBuffer { what, len, zeroed: bytes.iter().all(|byte| *byte == 0) });
    }

    /// Wipes a KEM secret in place and notes the result.
    pub(crate) fn wipe_secret(&mut self, what: &'static str, secret: &mut KemSecret) {
        let len = kem_secret_len(secret.suite()).unwrap_or(0);
        let zeroed = secret.wipe();
        self.buffers.push(WipedBuffer { what, len, zeroed });
    }

    /// Wipes a share in place and notes the result.
    pub(crate) fn wipe_share(&mut self, share: &mut SeedShare) {
        let zeroed = share.wipe();
        self.buffers.push(WipedBuffer { what: "share", len: SHARE_BYTES, zeroed });
    }

    /// Wipes a seed in place and notes the result.
    pub(crate) fn wipe_seed(&mut self, what: &'static str, seed: &mut MasterSeed) {
        let zeroed = seed.wipe();
        self.buffers.push(WipedBuffer { what, len: SEED_BYTES, zeroed });
    }
}

#[cfg(test)]
#[path = "wipe_test.rs"]
mod wipe_test;
