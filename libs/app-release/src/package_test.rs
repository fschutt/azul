//! What comes out of a package, and what does not.

use azul_storage::testing::TempDir;
use tar::EntryType;

use super::*;
use crate::testkit::{file, package, package_of, texts};

fn refused(bytes: &[u8], program: &str) -> (Why, bool) {
    let dir = TempDir::new("package-bad");
    let into = dir.path().join("next");
    let why = unpack(bytes, &into, program)
        .expect_err("it was unpacked")
        .why;
    let outside = texts(dir.path())
        .into_keys()
        .any(|name| !name.starts_with("next/"));
    (why, outside)
}

#[test]
fn a_package_is_unpacked_with_its_names_and_two_kinds_of_bits() {
    let dir = TempDir::new("package");
    let into = dir.path().join("next");
    let bytes = package(&[
        ("Azlin Docs.app/Contents/MacOS/AzWriter", 0o4777, b"program"),
        (
            "Azlin Docs.app/Contents/Resources/de.lproj/InfoPlist.strings",
            0o600,
            b"names",
        ),
        ("README-macOS.txt", 0o644, b"read"),
    ]);
    let entries = unpack(&bytes[..], &into, "Azlin Docs.app/Contents/MacOS/AzWriter").unwrap();
    assert_eq!(entries.len(), 3);
    crate::files::check(&into, &entries).unwrap();
    assert_eq!(texts(&into)["README-macOS.txt"], "read");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let bits = |path: &str| {
            std::fs::metadata(into.join(path))
                .unwrap()
                .permissions()
                .mode()
                & 0o7777
        };
        assert_eq!(
            bits("Azlin Docs.app/Contents/MacOS/AzWriter"),
            0o755,
            "no set-uid bit, nothing writable for others"
        );
        assert_eq!(
            bits("Azlin Docs.app/Contents/Resources/de.lproj/InfoPlist.strings"),
            0o644
        );
    }
}

/// Ubuntu gives everybody the umask 002: a folder made without a thought could be written to by the group, and the program in it exchanged.
#[cfg(unix)]
#[test]
fn the_folders_of_a_version_belong_to_one_person() {
    azul_storage::testing::under_umask_002(
        module_path!(),
        "the_folders_of_a_version_belong_to_one_person",
        |base| {
            let bits = azul_storage::testing::mode_bits;
            let bytes = package(&[
                ("AzWriter", 0o775, b"program"),
                ("share/lang/de.txt", 0o664, b"words"),
            ]);
            let into = base.join("package");
            unpack(&bytes[..], &into, "AzWriter").unwrap();
            for folder in ["", "share", "share/lang"] {
                assert_eq!(bits(&into.join(folder)), 0o700, "{folder:?}");
            }
            assert_eq!(bits(&into.join("AzWriter")), 0o755);
            assert_eq!(bits(&into.join("share/lang/de.txt")), 0o644);
            let bare = base.join("bare");
            put_program(&mut &b"program"[..], &bare, "AzWriter").unwrap();
            assert_eq!(bits(&bare), 0o700);
        },
    );
}

#[test]
fn nothing_leaves_the_folder_and_nothing_but_files_comes_out() {
    let program: (&str, u32, &[u8]) = ("AzWriter", 0o755, b"program");
    for name in [
        "../AzWriter.txt",
        "share/../../x",
        "/etc/x",
        "//x",
        "./x",
        "share//x",
        "C:x",
        "share\\..\\..\\x",
        "nul",
        "share/COM1.txt",
        "lpt9",
        "aux.png",
        "x.",
        "x ",
        " x",
        "a\nb",
        "a\u{7f}b",
        "a?b",
        "release.json",
        "Files.SHA384",
        "version.id",
    ] {
        let bytes = package(&[program, (name, 0o644, b"text")]);
        assert_eq!(
            refused(&bytes, "AzWriter"),
            (Why::BadPackage, false),
            "{name:?}"
        );
    }
    for kind in [
        EntryType::Symlink,
        EntryType::Link,
        EntryType::Char,
        EntryType::Block,
        EntryType::Fifo,
    ] {
        let bytes = package_of(
            [
                (EntryType::Regular, "AzWriter", 0o755, &b"program"[..]),
                (kind, "link", 0o777, &b""[..]),
            ]
            .into_iter(),
        );
        assert_eq!(
            refused(&bytes, "AzWriter"),
            (Why::BadPackage, false),
            "{kind:?}"
        );
    }
}

#[test]
fn two_names_that_are_one_on_some_disks_are_refused() {
    let bytes = package(&[
        ("AzWriter", 0o755, b"program"),
        ("azwriter", 0o644, b"text"),
    ]);
    assert_eq!(refused(&bytes, "AzWriter").0, Why::BadPackage);
    let bytes = package(&[
        ("share/a", 0o644, b"1"),
        ("AzWriter", 0o755, b"program"),
        ("share/a", 0o644, b"2"),
    ]);
    assert_eq!(refused(&bytes, "AzWriter").0, Why::BadPackage);
}

#[test]
fn a_package_without_its_program_or_that_ends_early_is_refused() {
    let good = package(&[
        ("AzWriter", 0o755, b"program"),
        ("share/a", 0o644, &[7u8; 5000]),
    ]);
    assert_eq!(refused(&good, "AzSheets").0, Why::BadPackage);
    #[cfg(unix)]
    assert_eq!(
        refused(&good, "share/a").0,
        Why::BadPackage,
        "a file that is no program"
    );
    assert_eq!(
        refused(&good[..good.len() / 2], "AzWriter").0,
        Why::BadPackage
    );
    assert_eq!(refused(&package(&[]), "AzWriter").0, Why::BadPackage);
    assert_eq!(
        refused(b"\x7fELF, no archive", "AzWriter").0,
        Why::BadPackage
    );
}

#[test]
fn more_bytes_than_any_of_ours_end_the_reading() {
    let mut capped = Capped {
        inner: std::io::repeat(0),
        left: 1000,
    };
    let mut block = [0u8; 300];
    assert!((0..3).all(|_| capped.read(&mut block).is_ok()));
    assert!(capped.read(&mut block).is_err());
}

#[test]
fn a_file_that_was_swapped_after_the_check_is_not_laid_out() {
    let dir = TempDir::new("package-swapped");
    let download = dir.path().join("download");
    let bytes = package(&[("AzWriter", 0o755, b"program")]);
    let mut named = file("linux-x86_64", Form::Package, &bytes, "AzWriter");
    std::fs::write(&download, &bytes).unwrap();
    lay_out(&download, &named, &dir.path().join("a")).unwrap();
    std::fs::write(&download, package(&[("AzWriter", 0o755, b"other")])).unwrap();
    assert_eq!(
        lay_out(&download, &named, &dir.path().join("b"))
            .unwrap_err()
            .why,
        Why::Damaged
    );
    // bytes behind the end of the archive belong to the file
    let mut longer = bytes.clone();
    longer.extend_from_slice(b"more");
    std::fs::write(&download, &longer).unwrap();
    assert_eq!(
        lay_out(&download, &named, &dir.path().join("c"))
            .unwrap_err()
            .why,
        Why::Damaged
    );
    // a bare program
    named = file("linux-x86_64", Form::Program, b"bare", "AzWriter");
    std::fs::write(&download, b"bare").unwrap();
    let entries = lay_out(&download, &named, &dir.path().join("d")).unwrap();
    assert_eq!((entries.len(), entries[0].runs), (1, true));
    std::fs::write(&download, b"bore").unwrap();
    assert_eq!(
        lay_out(&download, &named, &dir.path().join("e"))
            .unwrap_err()
            .why,
        Why::Damaged
    );
}

#[test]
fn the_signer_sees_the_same_files() {
    let dir = TempDir::new("package-look");
    let path = dir.path().join("p.tar.gz");
    std::fs::write(
        &path,
        package(&[
            ("AzWriter-linux", 0o755, b"program"),
            ("share/x", 0o644, b"x"),
        ]),
    )
    .unwrap();
    assert_eq!(
        look(&path).unwrap(),
        [
            ("AzWriter-linux".to_string(), true),
            ("share/x".to_string(), false)
        ]
    );
    std::fs::write(&path, package(&[("../x", 0o755, b"program")])).unwrap();
    assert_eq!(look(&path).unwrap_err().why, Why::BadPackage);
}
