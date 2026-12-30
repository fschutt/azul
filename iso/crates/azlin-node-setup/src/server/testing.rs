//! The disk of a server for tests, also for those of the node: it reads there what this program wrote.

pub mod esp;

use std::io;

use azlin_proto::node_json::NodeJson;

use self::esp::Esp;
use super::{
    disks::Bytes,
    fat::Fat,
    image::FIRST,
    settings::{Settings, PARTITION},
    table::Table,
};

pub const MIB: u64 = 1 << 20;

/// The boot partition of a server after `first-settings`.
pub struct BootPartition(Vec<u8>);

impl Bytes for BootPartition {
    fn bytes_at(&self, at: u64, length: u64) -> io::Result<Vec<u8>> {
        let part = usize::try_from(at)
            .ok()
            .zip(usize::try_from(at + length).ok())
            .and_then(|(at, end)| self.0.get(at..end));
        part.map(<[u8]>::to_vec)
            .ok_or_else(|| io::ErrorKind::UnexpectedEof.into())
    }
}

impl BootPartition {
    /// Writes the settings as the order does.
    ///
    /// # Panics
    ///
    /// The image has no place for them.
    #[must_use]
    pub fn with(node: &NodeJson) -> BootPartition {
        let mut disk = BootPartition(image());
        let settings = Settings::find(&disk, node).expect("the image has a place for the settings");
        for (at, bytes) in settings.writes {
            let at = usize::try_from(at).expect("the image is short");
            disk.0[at..at + bytes.len()].copy_from_slice(&bytes);
        }
        disk
    }

    /// What a system reads that mounts the partition. `None`: there is no such file of this length.
    #[must_use]
    pub fn file(&self, path: &str, bytes: u64) -> Option<Vec<u8>> {
        let first = self.bytes_at(0, FIRST as u64).ok()?;
        let (start, length) = Table::of(&first)?.partition(PARTITION)?;
        let path: Vec<&str> = path.split('/').collect();
        let fat = Fat::at(self, start, length).ok()?;
        fat.file(&path, bytes).ok().map(|(_, bytes)| bytes)
    }
}

/// An image of 5 MiB: a table with two partitions, the boot partition with its files, and something in each MiB.
pub fn image() -> Vec<u8> {
    let mut image: Vec<u8> = (0..5 * MIB)
        .map(|at| u8::try_from((at / 4096 + at) % 251).unwrap())
        .collect();
    image[..34 * 512].fill(0);
    image[446 + 4] = 0xee;
    image[510..512].copy_from_slice(&[0x55, 0xaa]);
    let mut entries = vec![0; 128 * 128];
    for (at, (start, end, name)) in [(2048_u64, 4095_u64, "BIOSBOOT"), (4096, 10_206, "AZLINESP")]
        .into_iter()
        .enumerate()
    {
        let entry = &mut entries[at * 128..(at + 1) * 128];
        entry[..32].fill(7);
        entry[32..40].copy_from_slice(&start.to_le_bytes());
        entry[40..48].copy_from_slice(&end.to_le_bytes());
        for (letter, unit) in name.encode_utf16().enumerate() {
            entry[56 + 2 * letter..58 + 2 * letter].copy_from_slice(&unit.to_le_bytes());
        }
    }
    let mut head = vec![0; 92];
    head[..8].copy_from_slice(b"EFI PART");
    head[8..16].copy_from_slice(&[0, 0, 1, 0, 92, 0, 0, 0]);
    let sectors = 5 * MIB / 512;
    for (at, value) in [
        (24, 1),
        (32, sectors - 1),
        (40, 34),
        (48, sectors - 34),
        (72, 2),
    ] {
        head[at..at + 8].copy_from_slice(&u64::to_le_bytes(value));
    }
    for (at, value) in [(80, 128), (84, 128), (88, crc32fast::hash(&entries))] {
        head[at..at + 4].copy_from_slice(&u32::to_le_bytes(value));
    }
    let sum = crc32fast::hash(&head);
    head[16..20].copy_from_slice(&sum.to_le_bytes());
    image[512..512 + 92].copy_from_slice(&head);
    image[1024..1024 + entries.len()].copy_from_slice(&entries);
    // the file system is short, and what lies behind its files stays as it was
    let esp = Esp::new().0;
    let used = Esp::at(64);
    image[2 << 20..][..used].copy_from_slice(&esp[..used]);
    image
}
