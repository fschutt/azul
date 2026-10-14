//! The read side of one disk: a queue of shard reads, served by a few threads in disk order.

use std::io;
use std::path::PathBuf;
use std::sync::Arc;

use bytes::Bytes;

use crate::s3d::store::faults::Faults;

/// How a disk reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReadConfig {
    /// Reader threads.
    pub threads: usize,
    /// Reads that may wait.
    pub queue: usize,
    /// Read with `O_DIRECT`.
    pub direct: bool,
}

/// What a read checks before it hands its bytes over.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Check {
    Whole {
        chunk: [u8; 16],
        pos: u8,
        len: u32,
        blake3: [u8; 32],
    },
    Blocks {
        hashes: Vec<u8>,
        keep: (u64, u64),
    },
}

#[derive(Debug, thiserror::Error)]
pub enum ReadError {
    #[error("io: {0}")]
    Io(#[from] io::Error),
    #[error("corrupt: {0}")]
    Corrupt(&'static str),
    #[error("the disk's read queue is full")]
    Busy,
    #[error("the disk's reader stopped")]
    Stopped,
}

/// What a disk's reader did since it started.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize)]
pub struct ReadStats {
    pub reads: u64,
    pub preads: u64,
    pub bytes: u64,
    pub merged: u64,
    pub advised: u64,
    pub corrupt: u64,
    pub queued: u64,
}

pub struct Reader {
    _faults: Arc<Faults>,
}

impl Reader {
    pub fn spawn(
        _dir: PathBuf,
        _label: String,
        _cfg: ReadConfig,
        faults: Arc<Faults>,
    ) -> io::Result<Reader> {
        Ok(Reader { _faults: faults })
    }

    pub async fn read(
        &self,
        _volume: u32,
        _offset: u64,
        _len: u64,
        _check: Check,
    ) -> Result<Bytes, ReadError> {
        Err(ReadError::Stopped)
    }

    pub fn prefetch(&self, _volume: u32, _offset: u64, _len: u64) {}

    pub fn forget(&self, _volume: u32) {}

    pub fn queued(&self) -> usize {
        0
    }

    pub fn stats(&self) -> ReadStats {
        ReadStats::default()
    }

    #[cfg(test)]
    pub fn pause(&self, _on: bool) {}

    #[cfg(test)]
    pub fn served(&self) -> Vec<(u32, u64)> {
        Vec::new()
    }
}

pub fn range_plan(
    _needle: u64,
    _payload_len: u32,
    _table: &[u8],
    _offset: u32,
    _len: u32,
) -> Option<(u64, u64, Check)> {
    None
}

#[cfg(test)]
#[path = "reader_tests.rs"]
mod tests;
