//! The config disk reads back the way the server's init reads it: the label where init looks for
//! it, a FAT12 volume whose `azlin` folder holds `node.toml` under its long name, the file's
//! bytes along its cluster chain.

use super::*;
use azlin_proto::units::UnixSecs;

/// The label as azinit's `fat_label` reads a boot sector: the extended boot signature before
/// it, at offset 43 on FAT12/16.
fn label_of(bs: &[u8]) -> Option<String> {
    if bs[510..512] != [0x55, 0xAA] || bs[38] != 0x29 {
        return None;
    }
    Some(String::from_utf8_lossy(&bs[43..54]).trim().to_string())
}

/// The 32-byte entries of a directory starting at `at`, up to the first free one.
fn entries(img: &[u8], at: usize, max: usize) -> Vec<[u8; 32]> {
    (0..max)
        .map(|i| {
            let mut e = [0u8; 32];
            e.copy_from_slice(&img[at + i * 32..at + i * 32 + 32]);
            e
        })
        .take_while(|e| e[0] != 0)
        .collect()
}

/// The long name an entry carries (one entry: up to 13 characters).
fn long_name(e: &[u8; 32]) -> String {
    let slots = (1..11)
        .step_by(2)
        .chain((14..26).step_by(2))
        .chain((28..32).step_by(2));
    let units: Vec<u16> = slots
        .map(|at| u16::from_le_bytes([e[at], e[at + 1]]))
        .take_while(|u| *u != 0 && *u != 0xFFFF)
        .collect();
    String::from_utf16_lossy(&units)
}

/// What a FAT driver reads as `azlin/node.toml`: the folder found in the root, the file by its
/// long name (its checksum matching its short entry), its bytes along the chain.
fn read_node_toml(img: &[u8]) -> Option<Vec<u8>> {
    let fat = &img[fat_offset()..];
    let root = entries(img, root_offset(), 512);
    let folder = root
        .iter()
        .find(|e| e[11] == 0x10 && &e[0..11] == b"AZLIN      ")?;
    let folder_cluster = u32::from(u16::from_le_bytes([folder[26], folder[27]]));
    let inside = entries(img, cluster_offset(folder_cluster), 128);
    let lfn = inside
        .iter()
        .position(|e| e[11] == 0x0F && long_name(e) == FILE)?;
    let short = inside.get(lfn + 1)?;
    let mut name = [0u8; 11];
    name.copy_from_slice(&short[0..11]);
    if inside[lfn][13] != checksum(&name) {
        return None;
    }
    let size = u32::from_le_bytes([short[28], short[29], short[30], short[31]]) as usize;
    let mut cluster = u32::from(u16::from_le_bytes([short[26], short[27]]));
    let mut out = Vec::new();
    while out.len() < size {
        let at = cluster_offset(cluster);
        let take = (size - out.len()).min(4096);
        out.extend_from_slice(&img[at..at + take]);
        let next = fat12_get(fat, cluster);
        if next >= 0xFF8 {
            break;
        }
        cluster = next;
    }
    (out.len() == size).then_some(out)
}

#[test]
fn the_config_disk_carries_the_label_init_looks_for() {
    let img = config_disk(b"[node]\nname = \"s2\"\n", UnixSecs::new(1_790_000_000)).unwrap();
    assert_eq!(img.len(), SECTORS as usize * 512);
    assert_eq!(label_of(&img[..512]).as_deref(), Some(LABEL));
    // FAT12 by its cluster count, as Linux tells the type
    const { assert!(CLUSTERS < 4085) };
    // the root directory's volume label says the same
    let root = entries(&img, root_offset(), 512);
    assert!(root
        .iter()
        .any(|e| e[11] == 0x08 && &e[0..8] == b"AZLINESP"));
}

#[cfg(target_os = "linux")]
#[test]
fn the_servers_own_reader_finds_the_label() {
    let img = config_disk(b"x", UnixSecs::new(0)).unwrap();
    assert_eq!(
        azinit::init::parse::fat_label(&img[..512]).as_deref(),
        Some(LABEL)
    );
}

#[test]
fn node_toml_reads_back_from_the_azlin_folder_under_its_long_name() {
    let text = b"[node]\nname = \"s2\"\n[map]\nkeys = [\"g1:abc\"]\n";
    let img = config_disk(text, UnixSecs::new(1_790_000_000)).unwrap();
    assert_eq!(read_node_toml(&img).as_deref(), Some(&text[..]));
}

#[test]
fn a_file_longer_than_one_cluster_follows_its_chain() {
    let text: Vec<u8> = (0..10_000u32).map(|i| b'a' + (i % 26) as u8).collect();
    let img = config_disk(&text, UnixSecs::new(0)).unwrap();
    assert_eq!(read_node_toml(&img), Some(text));
}

#[test]
fn the_same_file_makes_the_same_image_and_a_file_too_large_is_refused() {
    assert_eq!(
        config_disk(b"a", UnixSecs::new(5)).unwrap(),
        config_disk(b"a", UnixSecs::new(5)).unwrap()
    );
    assert!(config_disk(&vec![0u8; MAX_FILE + 1], UnixSecs::new(0)).is_err());
}

#[test]
fn fat12_entries_pack_two_in_three_bytes() {
    let mut fat = vec![0u8; 12];
    fat12_set(&mut fat, 2, 0xABC);
    fat12_set(&mut fat, 3, 0x123);
    assert_eq!(fat12_get(&fat, 2), 0xABC);
    assert_eq!(fat12_get(&fat, 3), 0x123);
    fat12_set(&mut fat, 2, 0xFFF);
    assert_eq!(fat12_get(&fat, 3), 0x123);
}
