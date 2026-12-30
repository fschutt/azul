//! What tells one disk of the server from every other one.
//!
//! The cluster map lists a data disk by its tag, and the pieces of the shards lie where the map says. So the tag has to name the same disk after every start.
//! The kernel's name of a disk (`sdc`) does not: it goes by the order in which the disks answered, so two disks can change names at a start. A serial number
//! does. A disk that reports none, for example the one of a rented virtual machine, is told by the file system on it.

use std::path::Path;

use azlin_proto::inventory::disk_tag;
use azlin_proto::keys::HasStoreKeys;
use serde::{Deserialize, Serialize};

use crate::s3d::health::{LabelState, LabelsAnswer};

/// The number that `mkfs.xfs` gives to every file system it makes. As text it is 32 hexadecimal digits.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct FsId([u8; 16]);

impl FsId {
    pub const fn new(bytes: [u8; 16]) -> FsId {
        FsId(bytes)
    }
}

impl std::fmt::Display for FsId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&azlin_proto::hex(&self.0))
    }
}

impl From<FsId> for String {
    fn from(id: FsId) -> String {
        id.to_string()
    }
}

impl TryFrom<String> for FsId {
    type Error = String;

    fn try_from(text: String) -> Result<FsId, String> {
        azlin_proto::hex_decode(&text)
            .and_then(|bytes| bytes.try_into().ok())
            .map(FsId)
            .ok_or_else(|| format!("{text:?} is no number of a file system"))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ToldBy {
    /// The serial number that the maker gave it.
    Serial(String),
    /// It reports none: the file system with its data.
    FileSystem(FsId),
    /// It reports none and holds no data of the cluster: a blank disk, or the one that the server starts from. This is the kernel's name, which holds until
    /// the next start. No map lists such a disk.
    Name(String),
}

impl ToldBy {
    /// For the disk `dev` that holds no data of the cluster.
    pub(crate) fn of_empty(serial: Option<String>, dev: &str) -> ToldBy {
        serial.map_or_else(|| ToldBy::Name(dev.to_string()), ToldBy::Serial)
    }

    /// For the data disk `dev` that is mounted at `dir`. `labels` is what init found on the disks: this process may not read a disk itself.
    ///
    /// None: the disk reports no serial number, and init did not say yet which file system it holds. It cannot be named then. With the kernel's name in its
    /// place it could be taken for another disk of the map.
    pub(crate) fn of_data(
        serial: Option<String>,
        dev: &str,
        dir: &Path,
        labels: impl FnOnce() -> Option<LabelsAnswer>,
    ) -> Option<ToldBy> {
        if let Some(serial) = serial {
            return Some(ToldBy::Serial(serial));
        }
        let label = dir.file_name()?.to_str()?;
        let answer = labels()?;
        let found: Vec<_> = answer
            .disks
            .iter()
            .filter(|disk| disk.label == label && whole_disk(&disk.dev) == dev)
            .collect();
        let disk = match found.as_slice() {
            [only] => only,
            // two partitions of one disk with the same label
            several => several
                .iter()
                .find(|disk| disk.state == LabelState::Mounted)?,
        };
        Some(ToldBy::FileSystem(disk.id))
    }

    /// The name of the disk in the map and in the reports.
    pub(crate) fn tag(&self, keys: &impl HasStoreKeys) -> String {
        match self {
            ToldBy::Serial(serial) => disk_tag(keys, serial),
            ToldBy::FileSystem(id) => disk_tag(keys, &format!("file system {id}")),
            ToldBy::Name(dev) => disk_tag(keys, &format!("name {dev}")),
        }
    }

    /// The serial number that is printed on the disk, when it reports one.
    pub(crate) fn serial(&self) -> Option<&str> {
        match self {
            ToldBy::Serial(serial) => Some(serial),
            ToldBy::FileSystem(_) | ToldBy::Name(_) => None,
        }
    }

    /// The serial number, or what stands in its place in a signed record, for example `xfs-0011…ff`.
    pub(crate) fn number(&self) -> String {
        match self {
            ToldBy::Serial(serial) => serial.clone(),
            ToldBy::FileSystem(id) => format!("xfs-{id}"),
            ToldBy::Name(dev) => dev.clone(),
        }
    }
}

/// The disk that a device is on: `sda` for `sda3`, `nvme0n1` for `nvme0n1p3`, and a whole disk for itself.
pub(crate) fn whole_disk(name: &str) -> &str {
    if name.starts_with("nvme") {
        name.split('p').next().unwrap_or(name)
    } else {
        name.trim_end_matches(|c: char| c.is_ascii_digit())
    }
}

#[cfg(test)]
#[path = "told_by_test.rs"]
mod told_by_test;
