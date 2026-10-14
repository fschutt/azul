//! The index of one disk's shards (SQLite), a cache of the needle headers.

use std::io;
use std::path::Path;

use azlin_proto::shard::{PgDigest, ShardKey};

use super::volume::Found;

/// How a disk's index is kept.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct IndexConfig {
    /// SQLite's page cache for the index, in KiB.
    pub cache_kib: u32,
    /// The index lives on an HDD: keep it in RAM through the page cache.
    pub ram_cached: bool,
}

/// One shard as the index knows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub key: ShardKey,
    pub bucket: u64,
    pub volume: u32,
    pub offset: u64,
    pub len: u32,
    pub blake3: [u8; 32],
    pub blocks: Vec<u8>,
    pub epoch: u64,
    pub written_at: i64,
    pub dead: bool,
}

/// One volume as the index knows it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VolumeRow {
    pub id: u32,
    pub bytes: u64,
    pub live: u64,
    pub dead: u64,
    pub sealed: bool,
}

/// One change to the index.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Change {
    Volume(u32),
    Needle { volume: u32, found: Found },
    Seal(u32),
}

/// What a needle did to the index.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Applied {
    Stored,
    Duplicate,
    Conflict,
    Killed,
    Nothing,
    Broken,
    Other,
}

pub struct Index {
    _p: (),
}

fn not_built() -> io::Error {
    io::Error::other("not built yet")
}

impl Index {
    pub fn open(_path: &Path, _cfg: IndexConfig) -> io::Result<(Index, bool)> {
        Err(not_built())
    }
    pub fn apply(&mut self, _changes: &[Change]) -> io::Result<Vec<Applied>> {
        Err(not_built())
    }
    pub fn get(&self, _key: &ShardKey) -> io::Result<Option<Entry>> {
        Err(not_built())
    }
    pub fn live(&self, _key: &ShardKey) -> io::Result<Option<Entry>> {
        Err(not_built())
    }
    pub fn list_pg(
        &self,
        _pg: u32,
        _after: Option<([u8; 16], u8)>,
        _limit: u32,
    ) -> io::Result<(Vec<Entry>, bool)> {
        Err(not_built())
    }
    pub fn digest(&self, _pg: u32) -> io::Result<PgDigest> {
        Err(not_built())
    }
    pub fn volumes(&self) -> io::Result<Vec<VolumeRow>> {
        Err(not_built())
    }
    pub fn clear(&mut self) -> io::Result<()> {
        Err(not_built())
    }
    pub fn dump(&self) -> io::Result<Vec<u8>> {
        Err(not_built())
    }
    pub fn cache_kib(&self) -> io::Result<i64> {
        Err(not_built())
    }
}

#[cfg(test)]
#[path = "index_tests.rs"]
mod tests;
