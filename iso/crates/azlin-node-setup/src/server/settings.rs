//! The one file on the boot partition that each server gets with another content: `node.json`.
//!
//! The image brings it full of spaces, and always in the same length. So its bytes are written over where they lie, and nothing else of the file system
//! changes. The file can lie in several pieces.

use azlin_orders::Zeroizing;
use azlin_proto::node_json::{NodeJson, FILE, MOST};

use super::{
    disks::Bytes,
    fat::{Fat, Piece},
    image::FIRST,
    table::Table,
};
use crate::SettingsNo;

/// The partition of the image that has the boot loader and the settings.
pub const PARTITION: &str = azlin_proto::node_toml::labels::ESP;

/// What will be written, and where: `(start, bytes)`. The bytes hold the join code.
pub struct Settings {
    pub writes: Vec<(u64, Zeroizing<Vec<u8>>)>,
}

/// The content of a file, cut as the file lies on the disk.
fn cut(pieces: &[Piece], bytes: &[u8]) -> Vec<(u64, Zeroizing<Vec<u8>>)> {
    let mut left = bytes;
    pieces
        .iter()
        .map(|(at, length)| {
            let (piece, rest) =
                left.split_at(usize::try_from(*length).unwrap_or(0).min(left.len()));
            left = rest;
            (*at, Zeroizing::new(piece.to_vec()))
        })
        .collect()
}

/// Where the file for the settings lies, on a disk or in an image. `None` when it is not there in its full length.
pub fn place(from: &dyn Bytes) -> Option<Vec<Piece>> {
    let first = from.bytes_at(0, FIRST as u64).ok()?;
    let (start, bytes) = Table::of(&first)?.partition(PARTITION)?;
    let fat = Fat::at(from, start, bytes).ok()?;
    let path: Vec<&str> = FILE.split('/').collect();
    fat.file(&path, MOST as u64).ok().map(|(pieces, _)| pieces)
}

impl Settings {
    /// Finds the file on the disk, and makes its new content. Nothing is written yet.
    ///
    /// # Errors
    ///
    /// [`SettingsNo`].
    pub fn find(disk: &dyn Bytes, node: &NodeJson) -> Result<Settings, SettingsNo> {
        let node = node.to_file().map_err(|_| SettingsNo::TooLong)?;
        disk.bytes_at(0, FIRST as u64)
            .map_err(|_| SettingsNo::NotRead)?;
        let place = place(disk).ok_or(SettingsNo::NoPlace)?;
        Ok(Settings {
            writes: cut(&place, &node),
        })
    }
}

#[cfg(test)]
#[path = "settings_test.rs"]
mod settings_test;
