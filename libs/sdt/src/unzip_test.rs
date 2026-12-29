use std::io::Write;

use flate2::{write::DeflateEncoder, Compression, Crc};

use super::*;

/// A zip file as other programs write it: (name, content, deflated, the upper half of the attributes).
pub(crate) fn zip(files: &[(&str, &[u8], bool, u32)]) -> Vec<u8> {
    let (mut out, mut list) = (Vec::new(), Vec::new());
    for (name, body, deflated, mode) in files {
        let mut crc = Crc::new();
        crc.update(body);
        let data = if *deflated {
            let mut encoder = DeflateEncoder::new(Vec::new(), Compression::default());
            encoder.write_all(body).unwrap();
            encoder.finish().unwrap()
        } else {
            body.to_vec()
        };
        let at = out.len() as u32;
        let mut head = Vec::new();
        head.extend(20u16.to_le_bytes());
        head.extend(2u16.to_le_bytes());
        head.extend(if *deflated { 8u16 } else { 0 }.to_le_bytes());
        head.extend([0u8; 4]);
        head.extend(crc.sum().to_le_bytes());
        head.extend((data.len() as u32).to_le_bytes());
        head.extend((body.len() as u32).to_le_bytes());
        head.extend((name.len() as u16).to_le_bytes());
        head.extend(0u16.to_le_bytes());
        out.extend(LOCAL.to_le_bytes());
        out.extend(&head);
        out.extend(name.as_bytes());
        out.extend(&data);
        list.extend(CENTRAL.to_le_bytes());
        list.extend((3u16 << 8 | 20).to_le_bytes());
        list.extend(&head);
        list.extend([0u8; 6]);
        list.extend((mode << 16).to_le_bytes());
        list.extend(at.to_le_bytes());
        list.extend(name.as_bytes());
    }
    let at = out.len() as u32;
    let len = list.len() as u32;
    out.extend(list);
    out.extend(END.to_le_bytes());
    out.extend([0u8; 4]);
    out.extend((files.len() as u16).to_le_bytes());
    out.extend((files.len() as u16).to_le_bytes());
    out.extend(len.to_le_bytes());
    out.extend(at.to_le_bytes());
    out.extend(0u16.to_le_bytes());
    out
}

fn read(bytes: &[u8], caps: Caps) -> Result<Vec<(String, Vec<u8>)>> {
    let mut found = Vec::new();
    each(bytes, caps, &mut |name, body| {
        found.push((name.to_string(), body));
        Ok(())
    })?;
    Ok(found)
}

const FILE: u32 = 0o100_644;

#[test]
fn stored_and_deflated_files_come_out_and_folders_do_not() {
    let long = vec![b'a'; 100_000];
    let bytes = zip(&[("wordpress/", b"", false, 0o40_755), ("wordpress/index.php", b"<?php", false, FILE), ("wordpress/a.txt", &long, true, FILE)]);
    assert_eq!(read(&bytes, CAPS).unwrap(), [("wordpress/index.php".to_string(), b"<?php".to_vec()), ("wordpress/a.txt".to_string(), long)]);
}

#[test]
fn a_name_that_leaves_the_folder_and_a_link_are_refused() {
    for name in ["../evil.php", "/etc/passwd", "a/../../b", "a\\b", "a//b"] {
        assert!(read(&zip(&[(name, b"x", false, FILE)]), CAPS).is_err(), "{name}");
    }
    assert!(read(&zip(&[("link", b"/etc/passwd", false, 0o120_777)]), CAPS).unwrap_err().detail.contains("link"));
}

#[test]
fn the_caps_hold_and_a_size_that_lies_is_found() {
    let long = vec![0u8; 50_000];
    let bytes = zip(&[("a", &long, true, FILE), ("b", &long, true, FILE)]);
    assert!(read(&bytes, Caps { files: 1, ..CAPS }).is_err());
    assert!(read(&bytes, Caps { file_bytes: 40_000, ..CAPS }).is_err());
    assert!(read(&bytes, Caps { bytes: 60_000, ..CAPS }).is_err());
    // The list says 10 bytes, the data are 50,000.
    let mut lies = zip(&[("a", &long, true, FILE)]);
    let at = lies.windows(4).position(|four| four == CENTRAL.to_le_bytes()).unwrap();
    lies[at + 24..at + 28].copy_from_slice(&10u32.to_le_bytes());
    assert!(read(&lies, CAPS).unwrap_err().detail.contains("damaged"));
}

#[test]
fn a_damaged_file_never_crashes() {
    let good = zip(&[("a/b.txt", b"some text that is long enough to be packed, some text", true, FILE)]);
    assert!(read(b"", CAPS).is_err() && read(b"no zip at all, but longer than its end record", CAPS).is_err());
    for at in 0..good.len() {
        let _ = read(&good[..at], CAPS);
        for with in [0u8, 0xFF, good[at] ^ 1] {
            let mut one = good.clone();
            one[at] = with;
            let _ = read(&one, CAPS);
        }
    }
}
