//! A VM's blank data disk unpacks in-process (the zstd library, no `zstd` program), sparse: its
//! gigabytes of zeros become holes, as `zstd -d --sparse` wrote them.

use super::*;

#[test]
fn a_blank_disk_unpacks_in_process_with_its_zeros_as_holes() {
    let dir = tempfile::tempdir().unwrap();
    // APFS keeps a file below about 16 MiB whole however it was written: 32 MiB, so the zeros
    // can be holes on macOS too (ext4 makes holes at any size)
    let mut data = vec![0u8; 32 * 1024 * 1024 + 100];
    data[70_000..70_010].copy_from_slice(b"azlin-disk");
    let packed = zstd::encode_all(&data[..], 3).unwrap();
    let src = dir.path().join("data-blank.img.zst");
    let dest = dir.path().join("disk0.img");
    std::fs::write(&src, packed).unwrap();
    let n = unpack_zst(&src, &dest).unwrap();
    assert_eq!(n, data.len() as u64);
    assert_eq!(std::fs::read(&dest).unwrap(), data, "byte for byte");
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let used = std::fs::metadata(&dest).unwrap().blocks() * 512;
        assert!(
            used < data.len() as u64,
            "{used} bytes on disk: the zeros are holes"
        );
    }
    assert!(
        !dest.with_extension("part").exists(),
        "no half-written disk is left"
    );
}

#[test]
fn a_file_that_is_no_zstd_is_refused_and_leaves_no_disk() {
    let dir = tempfile::tempdir().unwrap();
    let src = dir.path().join("broken.img.zst");
    let dest = dir.path().join("disk0.img");
    std::fs::write(&src, b"not zstd at all").unwrap();
    assert!(unpack_zst(&src, &dest).is_err());
    assert!(
        !dest.exists(),
        "a broken image leaves no disk a VM would boot with"
    );
}
