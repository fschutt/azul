//! The record of an installed version.

use azul_storage::testing::TempDir;

use super::*;

fn entry(path: &str, bytes: &[u8], runs: bool) -> Entry {
    Entry {
        path: path.into(),
        sha384: sha384_of(bytes).unwrap().0,
        runs,
    }
}

#[test]
fn the_hash_is_sha_384() {
    let (hash, size) = sha384_of(&b"abc"[..]).unwrap();
    assert_eq!(size, 3);
    assert_eq!(
        text::hex(&hash),
        "cb00753f45a35e8bb5a03d699ac65007272c32ab0eded1631a8b605a43ff5bed8086072ba1e7cc2358baeca134c825a7",
        "the example of FIPS 180-4"
    );
}

#[test]
fn a_version_is_checked_against_its_record() {
    let dir = TempDir::new("record");
    let entries = vec![
        entry("share/a b.txt", b"text", false),
        entry("AzWriter", b"program", true),
    ];
    let written = record(&entries);
    assert!(
        written.contains(" x AzWriter\n") && written.contains(" - share/a b.txt\n"),
        "{written}"
    );
    let read = read_record(&written).unwrap();
    std::fs::create_dir_all(dir.path().join("share")).unwrap();
    std::fs::write(dir.path().join("share/a b.txt"), b"text").unwrap();
    std::fs::write(dir.path().join("AzWriter"), b"program").unwrap();
    check(dir.path(), &read).unwrap();
    std::fs::write(dir.path().join(".DS_Store"), b"x").unwrap();
    check(dir.path(), &read).expect("a file that was added");
    std::fs::write(dir.path().join("AzWriter"), b"progrem").unwrap();
    assert_eq!(check(dir.path(), &read).unwrap_err().why, Why::Changed);
    std::fs::remove_file(dir.path().join("AzWriter")).unwrap();
    assert_eq!(check(dir.path(), &read).unwrap_err().why, Why::Changed);
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(
            dir.path().join("share/a b.txt"),
            dir.path().join("AzWriter"),
        )
        .unwrap();
        let linked = vec![entry("AzWriter", b"text", true)];
        assert_eq!(
            check(dir.path(), &linked).unwrap_err().why,
            Why::Changed,
            "a link is not the file"
        );
    }
}

#[test]
fn a_record_that_names_nothing_or_leads_outside_is_none() {
    let good = record(&[entry("AzWriter", b"program", true)]);
    for wrong in [
        String::new(),
        "azlin-app-files 1\n".into(),
        good.replace(" x ", " y "),
        good.replace(" AzWriter", " ../AzWriter"),
        good.replace(" AzWriter", " /bin/sh"),
        good + "note\n",
    ] {
        assert_eq!(
            read_record(&wrong).unwrap_err().why,
            Why::Changed,
            "{wrong:?}"
        );
    }
}
