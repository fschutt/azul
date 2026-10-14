//! The shard volumes of one disk: append-only files of shard needles in `<disk>/shards/`.

use std::fs::File;
use std::io;
use std::path::{Path, PathBuf};

use azlin_proto::needle::ShardHeader;

/// The directory of a disk that holds its shard volumes.
pub const SHARD_DIR: &str = "shards";
/// Bytes after a volume's end that are cleared when the disk opens.
pub const TAIL_CLEAR: u64 = 16 * 1024 * 1024;

pub fn shard_dir(disk_dir: &Path) -> PathBuf {
    disk_dir.join(SHARD_DIR)
}

pub fn volume_path(dir: &Path, number: u32) -> PathBuf {
    dir.join(format!("v{number:08x}.dat"))
}

pub fn volume_numbers(_dir: &Path) -> io::Result<Vec<u32>> {
    Ok(Vec::new())
}

fn not_built() -> io::Error {
    io::Error::other("not built yet")
}

/// One volume, open for appending.
pub struct Volume {
    /// The volume's number.
    pub number: u32,
    /// The file.
    file: File,
    /// The most bytes the volume may hold.
    pub capacity: u64,
    /// The append position.
    pub end: u64,
}

impl Volume {
    pub fn create(
        _dir: &Path,
        _number: u32,
        _capacity: u64,
        _preallocate: bool,
    ) -> io::Result<Volume> {
        Err(not_built())
    }

    pub fn open(_dir: &Path, _number: u32, _end: u64, _capacity: u64) -> io::Result<Volume> {
        Err(not_built())
    }

    pub fn fits(&self, _len: u32) -> bool {
        let _ = &self.file;
        false
    }

    pub fn append(
        &mut self,
        _header: &ShardHeader,
        _table: &[u8],
        _payload: &[u8],
    ) -> io::Result<u64> {
        Err(not_built())
    }

    pub fn sync(&self) -> io::Result<()> {
        Ok(())
    }

    pub fn clear_tail(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// One needle as a scan finds it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
    /// Where the needle starts in its volume.
    pub offset: u64,
    /// Its header.
    pub header: ShardHeader,
    /// Its block table.
    pub table: Vec<u8>,
    /// The payload matched its hashes.
    pub intact: bool,
}

/// How a scan of a volume ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ScanEnd {
    /// Where the needles end.
    pub end: u64,
    /// Needles found.
    pub needles: u64,
    /// Needles whose payload did not match its hashes.
    pub broken: u64,
    /// An intact header lies past `end`.
    pub dirty: bool,
}

pub fn scan(
    _path: &Path,
    _from: u64,
    _verify_from: u64,
    _visit: impl FnMut(Found) -> io::Result<()>,
) -> io::Result<ScanEnd> {
    Err(not_built())
}

#[cfg(test)]
#[path = "volume_tests.rs"]
mod tests;
