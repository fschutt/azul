//! What the first and the last MiB of a disk or a partition look like.
//!
//! Only fixed places are read, and nothing in a label or an id steers the program: they are shown to the person, and compared with what an order names.

use crate::{Content, Kind, Shown};

/// How much is read at each end. The node calls a disk blank by the same number of bytes.
pub const END: u64 = azlin_proto::node_toml::labels::BLANK_HEAD.get();

/// The two ends of a disk or a partition. One that is shorter than [`END`] is read whole, twice.
pub struct Ends {
    pub first: Vec<u8>,
    pub last: Vec<u8>,
    pub bytes: u64,
}

fn part(from: &[u8], at: usize, length: usize) -> &[u8] {
    from.get(at..at.saturating_add(length)).unwrap_or(&[])
}

fn is(from: &[u8], at: usize, magic: &[u8]) -> bool {
    part(from, at, magic.len()) == magic
}

/// A label has a fixed length and ends with zeros or spaces.
fn label(from: &[u8], at: usize, length: usize) -> Shown {
    let text = part(from, at, length)
        .split(|byte| *byte == 0)
        .next()
        .unwrap_or(&[]);
    Shown::from(String::from_utf8_lossy(text).trim())
}

/// 16 bytes as people write them: `8f3c1a2e-....`.
fn uuid(from: &[u8], at: usize) -> Shown {
    let hex = azlin_proto::hex(part(from, at, 16));
    let text = match (
        hex.get(..8),
        hex.get(8..12),
        hex.get(12..16),
        hex.get(16..20),
        hex.get(20..32),
    ) {
        (Some(a), Some(b), Some(c), Some(d), Some(e)) => format!("{a}-{b}-{c}-{d}-{e}"),
        _ => hex,
    };
    Shown::from(text)
}

fn system(kind: Kind, label: Shown, id: Shown) -> Content {
    Content::FileSystem { kind, label, id }
}

/// The parts of a RAID say so in a block of 4 KiB. Where it lies depends on the version: at the start, 4 KiB behind it, or close to the end.
fn raid(ends: &Ends) -> Option<Content> {
    const MAGIC: [u8; 4] = 0xa92b_4efc_u32.to_le_bytes();
    let first = &ends.first;
    let close_to_the_end = (ends.bytes / 512)
        .checked_sub(16)
        .map(|sector| (sector & !7) * 512);
    let last = close_to_the_end
        .and_then(|at| at.checked_sub(ends.bytes - ends.last.len() as u64))
        .and_then(|at| usize::try_from(at).ok());
    let block = [
        Some((first, 4096)),
        Some((first, 0)),
        last.map(|at| (&ends.last, at)),
    ]
    .into_iter()
    .flatten()
    .find(|(end, at)| is(end, *at, &MAGIC));
    if let Some((end, at)) = block {
        return Some(system(
            Kind::Raid,
            label(end, at + 32, 32),
            uuid(end, at + 16),
        ));
    }
    // the oldest version: at the last full 64 KiB before the last 64 KiB, and its id is in four pieces
    let old = (ends.bytes & !0xffff)
        .checked_sub(0x1_0000)
        .and_then(|at| at.checked_sub(ends.bytes - ends.last.len() as u64))
        .and_then(|at| usize::try_from(at).ok())?;
    is(&ends.last, old, &MAGIC).then(|| {
        let id = [
            part(&ends.last, old + 20, 4),
            part(&ends.last, old + 52, 12),
        ]
        .concat();
        system(Kind::Raid, Shown::from(""), uuid(&id, 0))
    })
}

fn luks(first: &[u8]) -> Option<Content> {
    is(first, 0, b"LUKS\xba\xbe").then(|| {
        // version 1 has the name of a cipher where version 2 has its label
        let label = if is(first, 6, &[0, 2]) {
            label(first, 24, 48)
        } else {
            Shown::from("")
        };
        system(Kind::Luks, label, self::label(first, 168, 40))
    })
}

fn lvm(first: &[u8]) -> Option<Content> {
    (0..4)
        .map(|sector| sector * 512)
        .find(|at| is(first, *at, b"LABELONE") && is(first, at + 24, b"LVM2 001"))
        .map(|at| system(Kind::Lvm, Shown::from(""), label(first, at + 32, 32)))
}

fn fat(first: &[u8]) -> Option<Content> {
    let at = if is(first, 82, b"FAT32") {
        71
    } else if is(first, 54, b"FAT") {
        43
    } else {
        return None;
    };
    is(first, 510, &[0x55, 0xaa]).then(|| {
        system(
            Kind::Fat,
            label(first, at, 11),
            Shown::from(azlin_proto::hex(part(first, at - 4, 4))),
        )
    })
}

fn file_system(first: &[u8]) -> Option<Content> {
    if is(first, 0, b"XFSB") {
        Some(system(Kind::Xfs, label(first, 108, 12), uuid(first, 32)))
    } else if is(first, 1080, &[0x53, 0xef]) {
        Some(system(Kind::Ext, label(first, 1144, 16), uuid(first, 1128)))
    } else if is(first, 0x1_0040, b"_BHRfS_M") {
        Some(system(
            Kind::Btrfs,
            label(first, 0x1_012b, 256),
            uuid(first, 0x1_0020),
        ))
    } else if is(first, 4086, b"SWAPSPACE2") {
        Some(system(
            Kind::Swap,
            label(first, 1052, 16),
            uuid(first, 1036),
        ))
    } else {
        fat(first)
    }
}

/// What the two ends say. What encloses others comes first: a part of a RAID can also look like the file system that is on the RAID.
pub fn content(ends: &Ends) -> Content {
    let whole = usize::try_from(ends.bytes.min(END)).unwrap_or(usize::MAX);
    if ends.first.len() != whole || ends.last.len() != whole {
        return Content::NotRead;
    }
    if ends.first.iter().chain(&ends.last).all(|byte| *byte == 0) {
        return Content::Blank;
    }
    raid(ends)
        .or_else(|| luks(&ends.first))
        .or_else(|| lvm(&ends.first))
        .or_else(|| file_system(&ends.first))
        .unwrap_or(Content::Other)
}

#[cfg(test)]
#[path = "content_test.rs"]
mod content_test;
