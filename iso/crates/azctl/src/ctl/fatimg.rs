//! The config disk of a new server: a small FAT12 image labelled `AZLINESP` that holds
//! `azlin/node.toml`, which the server's init finds by its label and mounts as vfat (azinit's
//! `init/config.rs`). It is attached as a second virtual medium beside the ISO, or written to a
//! USB stick, so the operator needs no disk tool of their own.
//!
//! The image is built byte by byte: a boot sector with the label in its extended BPB (where
//! init reads it), two FATs, a root directory with the volume label and the `azlin` folder, and
//! the folder holding `node.toml` under its long name (a VFAT long-name entry beside the short
//! name `NODE~1.TOM`, since "toml" does not fit an 8.3 extension).

/// The volume label init looks for: the one `azlin_proto::node_toml::labels::ESP` names for init,
/// the rescue script and the image (REVIEW28 X-AR4-4).
pub const LABEL: &str = azlin_proto::node_toml::labels::ESP;

/// The file init reads, in the image's folder `azlin` (`azlin/node.toml`).
pub const FILE: &str = "node.toml";

/// The image's size: 4 MiB, small enough to attach anywhere, large enough for FAT12's minimum.
pub const SECTORS: u32 = 8192;
const SECTOR: usize = 512;
/// 4 KiB clusters: about 1000 of them, well under FAT12's limit of 4084.
const SECTORS_PER_CLUSTER: u32 = 8;
const RESERVED: u32 = 1;
const FATS: u32 = 2;
const ROOT_ENTRIES: u32 = 512;
const ROOT_SECTORS: u32 = ROOT_ENTRIES * 32 / SECTOR as u32;
const SECTORS_PER_FAT: u32 = 3;
/// The first sector of the data area (cluster 2).
const DATA_START: u32 = RESERVED + FATS * SECTORS_PER_FAT + ROOT_SECTORS;
/// The data clusters the image has.
pub const CLUSTERS: u32 = (SECTORS - DATA_START) / SECTORS_PER_CLUSTER;
const CLUSTER_BYTES: usize = SECTORS_PER_CLUSTER as usize * SECTOR;
/// The folder's cluster; the file starts in the one after it.
const FOLDER_CLUSTER: u32 = 2;
const FILE_CLUSTER: u32 = 3;
/// The short name the long name `node.toml` stands beside.
const SHORT_FILE: &[u8; 11] = b"NODE~1  TOM";
const SHORT_FOLDER: &[u8; 11] = b"AZLIN      ";

/// The largest node.toml the image holds.
pub const MAX_FILE: usize = (CLUSTERS as usize - 1) * CLUSTER_BYTES;

/// The config disk holding `node_toml` as `azlin/node.toml`, dated `now`. Its
/// volume serial is taken from the file's hash, so the same file makes the same image.
///
/// # Errors
/// A file larger than [`MAX_FILE`].
pub fn config_disk(
    node_toml: &[u8],
    now: azlin_proto::units::UnixSecs<azlin_proto::units::OperatorClock>,
) -> anyhow::Result<Vec<u8>> {
    let now = now.get();
    anyhow::ensure!(
        node_toml.len() <= MAX_FILE,
        "node.toml is {} bytes, the config disk holds at most {MAX_FILE}",
        node_toml.len()
    );
    let mut img = vec![0u8; SECTORS as usize * SECTOR];
    let serial = {
        let h = blake3::hash(node_toml);
        let b = h.as_bytes();
        u32::from_le_bytes([b[0], b[1], b[2], b[3]])
    };
    boot_sector(&mut img[..SECTOR], serial);
    let (date, time) = dos_stamp(now);

    // the clusters: the folder's one, then the file's chain (an empty file has none)
    let file_clusters = node_toml.len().div_ceil(CLUSTER_BYTES) as u32;
    let mut fat = vec![0u8; SECTORS_PER_FAT as usize * SECTOR];
    fat12_set(&mut fat, 0, 0xFF8);
    fat12_set(&mut fat, 1, 0xFFF);
    fat12_set(&mut fat, FOLDER_CLUSTER, 0xFFF);
    for i in 0..file_clusters {
        let c = FILE_CLUSTER + i;
        let next = if i + 1 == file_clusters { 0xFFF } else { c + 1 };
        fat12_set(&mut fat, c, next);
    }
    for n in 0..FATS {
        let at = (RESERVED + n * SECTORS_PER_FAT) as usize * SECTOR;
        img[at..at + fat.len()].copy_from_slice(&fat);
    }

    // the root directory: the volume label, then the folder
    let root = (RESERVED + FATS * SECTORS_PER_FAT) as usize * SECTOR;
    let mut label = [b' '; 11];
    label[..LABEL.len()].copy_from_slice(LABEL.as_bytes());
    img[root..root + 32].copy_from_slice(&entry(&label, 0x08, 0, 0, 0, date, time));
    // case byte 0x08: the short name shows in lower case ("azlin")
    img[root + 32..root + 64].copy_from_slice(&entry(
        SHORT_FOLDER,
        0x10,
        0x08,
        FOLDER_CLUSTER,
        0,
        date,
        time,
    ));

    // the folder: ".", "..", the long name of node.toml, its short entry
    let folder = cluster_offset(FOLDER_CLUSTER);
    let mut dot = [b' '; 11];
    dot[0] = b'.';
    let mut dotdot = [b' '; 11];
    dotdot[..2].copy_from_slice(b"..");
    img[folder..folder + 32].copy_from_slice(&entry(&dot, 0x10, 0, FOLDER_CLUSTER, 0, date, time));
    img[folder + 32..folder + 64].copy_from_slice(&entry(&dotdot, 0x10, 0, 0, 0, date, time));
    img[folder + 64..folder + 96].copy_from_slice(&long_name_entry(FILE, checksum(SHORT_FILE)));
    let first = if file_clusters == 0 { 0 } else { FILE_CLUSTER };
    img[folder + 96..folder + 128].copy_from_slice(&entry(
        SHORT_FILE,
        0x20,
        0,
        first,
        node_toml.len() as u32,
        date,
        time,
    ));

    let data = cluster_offset(FILE_CLUSTER);
    img[data..data + node_toml.len()].copy_from_slice(node_toml);
    Ok(img)
}

/// The boot sector: a FAT12 BIOS parameter block with the extended boot signature, the serial
/// and the label (offset 43, where init reads it), no boot code.
fn boot_sector(bs: &mut [u8], serial: u32) {
    bs[0..3].copy_from_slice(&[0xEB, 0x3C, 0x90]);
    bs[3..11].copy_from_slice(b"MSWIN4.1");
    bs[11..13].copy_from_slice(&(SECTOR as u16).to_le_bytes());
    bs[13] = SECTORS_PER_CLUSTER as u8;
    bs[14..16].copy_from_slice(&(RESERVED as u16).to_le_bytes());
    bs[16] = FATS as u8;
    bs[17..19].copy_from_slice(&(ROOT_ENTRIES as u16).to_le_bytes());
    bs[19..21].copy_from_slice(&(SECTORS as u16).to_le_bytes());
    // a fixed disk (a USB stick or a virtual removable disk reads it the same way)
    bs[21] = 0xF8;
    bs[22..24].copy_from_slice(&(SECTORS_PER_FAT as u16).to_le_bytes());
    bs[24..26].copy_from_slice(&32u16.to_le_bytes());
    bs[26..28].copy_from_slice(&64u16.to_le_bytes());
    // hidden sectors (0) and the 32-bit sector count (0: the 16-bit one holds it)
    bs[36] = 0x80;
    bs[38] = 0x29;
    bs[39..43].copy_from_slice(&serial.to_le_bytes());
    let mut label = [b' '; 11];
    label[..LABEL.len()].copy_from_slice(LABEL.as_bytes());
    bs[43..54].copy_from_slice(&label);
    bs[54..62].copy_from_slice(b"FAT12   ");
    bs[510] = 0x55;
    bs[511] = 0xAA;
}

/// Sets FAT12 entry `n` (12 bits, two entries in three bytes) to `value`.
fn fat12_set(fat: &mut [u8], n: u32, value: u32) {
    let at = (n as usize * 3) / 2;
    let v = (value & 0xFFF) as u16;
    if n.is_multiple_of(2) {
        fat[at] = (v & 0xFF) as u8;
        fat[at + 1] = (fat[at + 1] & 0xF0) | ((v >> 8) as u8 & 0x0F);
    } else {
        fat[at] = (fat[at] & 0x0F) | (((v & 0x0F) as u8) << 4);
        fat[at + 1] = (v >> 4) as u8;
    }
}

/// FAT12 entry `n`.
#[cfg(test)]
pub(crate) fn fat12_get(fat: &[u8], n: u32) -> u32 {
    let at = (n as usize * 3) / 2;
    let pair = u16::from_le_bytes([fat[at], fat[at + 1]]);
    u32::from(if n.is_multiple_of(2) {
        pair & 0x0FFF
    } else {
        pair >> 4
    })
}

/// Where cluster `c` starts in the image.
pub(crate) fn cluster_offset(c: u32) -> usize {
    (DATA_START + (c - 2) * SECTORS_PER_CLUSTER) as usize * SECTOR
}

/// The start of the first FAT and of the root directory (for the tests' reader).
#[cfg(test)]
pub(crate) fn fat_offset() -> usize {
    RESERVED as usize * SECTOR
}

#[cfg(test)]
pub(crate) fn root_offset() -> usize {
    (RESERVED + FATS * SECTORS_PER_FAT) as usize * SECTOR
}

/// A short directory entry.
fn entry(
    name: &[u8; 11],
    attr: u8,
    case: u8,
    cluster: u32,
    size: u32,
    date: u16,
    time: u16,
) -> [u8; 32] {
    let mut e = [0u8; 32];
    e[0..11].copy_from_slice(name);
    e[11] = attr;
    e[12] = case;
    e[14..16].copy_from_slice(&time.to_le_bytes());
    e[16..18].copy_from_slice(&date.to_le_bytes());
    e[18..20].copy_from_slice(&date.to_le_bytes());
    e[22..24].copy_from_slice(&time.to_le_bytes());
    e[24..26].copy_from_slice(&date.to_le_bytes());
    e[26..28].copy_from_slice(&(cluster as u16).to_le_bytes());
    e[28..32].copy_from_slice(&size.to_le_bytes());
    e
}

/// The one long-name entry of a name of at most 13 characters, for the short name whose
/// checksum is `sum`: the characters as UTF-16, a 0 after them, 0xFFFF to the end.
fn long_name_entry(name: &str, sum: u8) -> [u8; 32] {
    let mut chars: Vec<u16> = name.encode_utf16().collect();
    chars.push(0);
    chars.resize(13, 0xFFFF);
    let mut e = [0u8; 32];
    // the first and last (only) entry of its sequence
    e[0] = 0x41;
    e[11] = 0x0F;
    e[13] = sum;
    let slots = (1..11)
        .step_by(2)
        .chain((14..26).step_by(2))
        .chain((28..32).step_by(2));
    for (c, at) in chars.iter().zip(slots) {
        e[at..at + 2].copy_from_slice(&c.to_le_bytes());
    }
    e
}

/// The checksum of a short name that ties its long-name entries to it.
pub(crate) fn checksum(short: &[u8; 11]) -> u8 {
    short.iter().fold(0u8, |sum, b| {
        ((sum & 1) << 7).wrapping_add(sum >> 1).wrapping_add(*b)
    })
}

/// `now` as a FAT date and time (local time is what FAT means; UTC is what a server reads it as).
fn dos_stamp(now: i64) -> (u16, u16) {
    let days = now.div_euclid(86_400);
    let secs = now.rem_euclid(86_400);
    let (y, m, d) = azlin_proto::time::civil_from_days(days);
    // FAT dates start in 1980
    let year = (y - 1980).clamp(0, 127) as u16;
    let date = (year << 9) | ((m as u16) << 5) | d as u16;
    let time = (((secs / 3600) as u16) << 11)
        | ((((secs / 60) % 60) as u16) << 5)
        | (((secs % 60) / 2) as u16);
    (date, time)
}

#[cfg(test)]
#[path = "fatimg_tests.rs"]
mod tests;
