use super::*;
use crate::scratch::Scratch;

/// Reads a zip back by its list at the end, as a program does.
fn read(bytes: &[u8]) -> Vec<(String, Vec<u8>, u32)> {
    let word = |at: usize| u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap()) as usize;
    let half = |at: usize| usize::from(u16::from_le_bytes(bytes[at..at + 2].try_into().unwrap()));
    let end = bytes.len() - 22;
    assert_eq!(word(end), 0x0605_4b50);
    let mut at = word(end + 16);
    (0..half(end + 10))
        .map(|_| {
            assert_eq!(word(at), 0x0201_4b50);
            let (crc, packed, size, length, mode, start) = (word(at + 16), word(at + 20), word(at + 24), half(at + 28), word(at + 38) >> 16, word(at + 42));
            let name = String::from_utf8(bytes[at + 46..at + 46 + length].to_vec()).unwrap();
            assert_eq!((word(start), word(start + 14), word(start + 18), word(start + 22)), (0x0403_4b50, crc, packed, size));
            let data = start + 30 + length;
            let mut out = Vec::new();
            flate2::read::DeflateDecoder::new(&bytes[data..data + packed]).read_to_end(&mut out).unwrap();
            let mut sum = Crc::new();
            sum.update(&out);
            assert_eq!((sum.sum() as usize, out.len()), (crc, size));
            at += 46 + length;
            (name, out, mode as u32)
        })
        .collect()
}

#[test]
fn a_folder_comes_back_out_of_its_zip() {
    let root = Scratch::new(Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../target/azci-zip-{}", std::process::id())));
    fs::create_dir_all(root.join("in/b/c")).unwrap();
    let long = b"0123456789".repeat(50_000);
    for (name, text) in [("a.txt", &b"hello"[..]), ("b/\u{e4}.bin", &long), ("b/c/empty", b"")] {
        fs::write(root.join("in").join(name), text).unwrap();
    }
    #[cfg(unix)]
    fs::set_permissions(root.join("in/a.txt"), std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    let mut file = File::options().read(true).write(true).create(true).truncate(true).open(root.join("out.zip")).unwrap();
    let length = folder(&root.join("in"), &mut file).unwrap();
    let bytes = fs::read(root.join("out.zip")).unwrap();
    assert_eq!(bytes.len() as u64, length);
    assert!(length < long.len() as u64 / 10, "it is not packed: {length} bytes");
    let found = read(&bytes);
    assert_eq!(found.iter().map(|(name, ..)| name.as_str()).collect::<Vec<_>>(), ["a.txt", "b/c/empty", "b/\u{e4}.bin"]);
    assert_eq!((&found[0].1[..], found[1].1.len(), &found[2].1), (&b"hello"[..], 0, &long));
    #[cfg(unix)]
    {
        assert_eq!((found[0].2 & 0o777, found[1].2 & 0o777), (0o755, 0o644));
        std::os::unix::fs::symlink("/etc/passwd", root.join("in/link")).unwrap();
        assert!(folder(&root.join("in"), &mut file).unwrap_err().contains("link is no file"));
    }
}
