//! What the tests of the hero pictures and of the screenshots share: a WebP file with a header, and a
//! site folder made of the files a test names.
use std::fs;

/// A lossy WebP of 16 x 8 pixels, made by cwebp (the header is all the reader looks at).
pub(super) const LOSSY_16X8: [u8; 78] = [
    0x52, 0x49, 0x46, 0x46, 0x46, 0x00, 0x00, 0x00, 0x57, 0x45, 0x42, 0x50, 0x56, 0x50, 0x38, 0x20, 0x3a, 0x00, 0x00, 0x00, 0xd0,
    0x01, 0x00, 0x9d, 0x01, 0x2a, 0x10, 0x00, 0x08, 0x00, 0x02, 0xc0, 0x4c, 0x25, 0xb0, 0x02, 0x74, 0x01, 0x0e, 0xbb, 0x05, 0x8e,
    0x00, 0x00, 0xfe, 0xf4, 0xa0, 0xde, 0xa6, 0xb3, 0x6d, 0x38, 0x2c, 0xe8, 0xa4, 0x36, 0x4f, 0x6e, 0xa1, 0x49, 0x12, 0x2b, 0xbb,
    0x77, 0x5a, 0x0a, 0xbf, 0xd8, 0x11, 0xcb, 0x4f, 0xf9, 0x5b, 0xf9, 0x79, 0xf0, 0x00, 0x00,
];

/// A file with the lossy header of a picture of `w` x `h` pixels and `len` bytes in all.
pub(super) fn lossy_file(w: u16, h: u16, len: usize) -> Vec<u8> {
    let mut b = LOSSY_16X8.to_vec();
    b[26..28].copy_from_slice(&w.to_le_bytes());
    b[28..30].copy_from_slice(&h.to_le_bytes());
    assert!(len >= b.len());
    b.resize(len, 0);
    b
}

/// A folder in a temp root with the files `files` (a path below the folder, and the text of the file).
pub(super) fn site_with(files: &[(&str, &str)]) -> tempfile::TempDir {
    let site = tempfile::tempdir().unwrap();
    for (path, text) in files {
        let full = site.path().join(path);
        fs::create_dir_all(full.parent().unwrap()).unwrap();
        fs::write(full, text).unwrap();
    }
    site
}

#[test]
fn a_lossy_file_has_the_size_in_its_header_and_the_length_asked_for() {
    let b = lossy_file(1200, 760, 1500);
    assert_eq!(b.len(), 1500);
    assert_eq!(&b[..4], b"RIFF");
    assert_eq!(u16::from_le_bytes([b[26], b[27]]), 1200);
    assert_eq!(u16::from_le_bytes([b[28], b[29]]), 760);
    assert_eq!(lossy_file(16, 8, LOSSY_16X8.len()), LOSSY_16X8.to_vec());
}

#[test]
fn a_site_folder_holds_the_files_named_below_folders_made_on_the_way() {
    let site = site_with(&[("a/b/c.html", "one"), ("d.txt", "two")]);
    assert_eq!(fs::read_to_string(site.path().join("a/b/c.html")).unwrap(), "one");
    assert_eq!(fs::read_to_string(site.path().join("d.txt")).unwrap(), "two");
}
