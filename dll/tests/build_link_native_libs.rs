//! Unit tests of `dll/build_link.rs`: the list of `rustc --print native-static-libs`, and what the build says when a step fails.
//!
//! `cargo test -p azul-dll --test build_link_native_libs`

#![allow(dead_code)]

use std::{
    env, fs,
    path::{Path, PathBuf},
    process::Command,
};

include!("../build_link.rs");

#[test]
fn an_ios_archive_names_its_frameworks_and_libraries_in_order() {
    let (libs, ignored) =
        parse_native_static_libs("-framework Foundation -framework UIKit -lSystem -lc++ -liconv\n");
    assert_eq!(
        libs,
        vec![
            NativeLib::Framework("Foundation".into()),
            NativeLib::Framework("UIKit".into()),
            NativeLib::Library("System".into()),
            NativeLib::Library("c++".into()),
            NativeLib::Library("iconv".into()),
        ]
    );
    assert!(ignored.is_empty(), "{ignored:?}");
}

#[test]
fn an_msvc_archive_names_import_libraries_by_their_file() {
    let (libs, ignored) = parse_native_static_libs("kernel32.lib advapi32.lib ntdll.lib");
    assert_eq!(
        libs,
        vec![
            NativeLib::Library("kernel32".into()),
            NativeLib::Library("advapi32".into()),
            NativeLib::Library("ntdll".into()),
        ]
    );
    assert!(ignored.is_empty());
}

#[test]
fn a_search_path_is_kept_and_a_linker_argument_is_reported_not_dropped() {
    let (libs, ignored) = parse_native_static_libs("-L/opt/sdk/usr/lib -lm -Wl,--as-needed");
    assert_eq!(
        libs,
        vec![
            NativeLib::SearchPath("/opt/sdk/usr/lib".into()),
            NativeLib::Library("m".into()),
        ]
    );
    assert_eq!(ignored, vec!["-Wl,--as-needed".to_string()]);
}

#[test]
fn a_framework_flag_without_a_name_is_reported() {
    let (libs, ignored) = parse_native_static_libs("-lc -framework");
    assert_eq!(libs, vec![NativeLib::Library("c".into())]);
    assert_eq!(ignored, vec!["-framework".to_string()]);
}

#[test]
fn an_empty_list_is_an_empty_answer() {
    let (libs, ignored) = parse_native_static_libs("  \n");
    assert!(libs.is_empty() && ignored.is_empty());
}

#[test]
fn the_list_sits_next_to_the_archive_under_the_archives_own_name() {
    assert_eq!(
        native_libs_file(Path::new("/lib/ios/libazul.a")),
        PathBuf::from("/lib/ios/libazul.a.native-libs")
    );
    // a platform-suffixed release name keeps its suffix, so two archives in one folder do not share a list
    assert_eq!(
        native_libs_file(Path::new("libazul.macos-x86_64.a")),
        PathBuf::from("libazul.macos-x86_64.a.native-libs")
    );
}

#[test]
fn a_windows_consumer_of_the_prebuilt_lib_links_crypt32_for_the_certificate_verifier() {
    // `rustls-platform-verifier` (used by `reqwest` on Windows) requires `crypt32.dll` symbols (`CertOpenStore`, etc.).
    assert!(WINDOWS_SYSTEM_LIBS.contains(&"crypt32"), "{WINDOWS_SYSTEM_LIBS:?}");
    // what was there before is still there, once each
    for lib in ["user32", "gdi32", "advapi32", "shcore", "bcrypt", "ws2_32", "userenv", "ntdll"] {
        assert_eq!(WINDOWS_SYSTEM_LIBS.iter().filter(|l| **l == lib).count(), 1, "{lib}");
    }
    let mut sorted = WINDOWS_SYSTEM_LIBS.to_vec();
    sorted.sort_unstable();
    sorted.dedup();
    assert_eq!(sorted.len(), WINDOWS_SYSTEM_LIBS.len(), "a library is named twice");
}

#[test]
fn a_copy_that_fails_names_both_files_and_what_the_system_said() {
    let room = azul_testroom::Room::new("copy-library");
    let (from, to) = (room.join("libazul.so"), room.join("out.so"));
    let said = copy_library(&from, &to).unwrap_err();
    for part in [from.display().to_string(), to.display().to_string(), fs::read(&from).unwrap_err().to_string()] {
        assert!(said.contains(&part), "{part} is not in: {said}");
    }
    fs::write(&from, "library").unwrap();
    assert_eq!(copy_library(&from, &to), Ok(()));
    assert_eq!(fs::read(&to).unwrap(), b"library");
}

#[test]
fn a_library_that_is_copied_onto_itself_keeps_its_bytes() {
    let room = azul_testroom::Room::new("copy-onto-itself");
    let library = room.join("libazul.so");
    fs::write(&library, "library").unwrap();
    assert_eq!(copy_library(&library, &library), Ok(()));
    assert_eq!(fs::read(&library).unwrap(), b"library");
    // the same file by another way
    fs::create_dir(room.join("deps")).unwrap();
    assert_eq!(copy_library(&library, &room.join("deps/../libazul.so")), Ok(()));
    assert_eq!(fs::read(&library).unwrap(), b"library");
    #[cfg(unix)]
    {
        let link = room.join("link.so");
        std::os::unix::fs::symlink(&library, &link).unwrap();
        assert_eq!(copy_library(&library, &link), Ok(()));
        assert_eq!(copy_library(&link, &library), Ok(()));
        assert_eq!(fs::read(&library).unwrap(), b"library");
    }
}

#[test]
fn a_library_that_is_copied_onto_its_other_name_keeps_its_bytes() {
    let room = azul_testroom::Room::new("copy-onto-hard-link");
    let (library, other) = (room.join("libazul.so"), room.join("deps.so"));
    fs::write(&library, "library").unwrap();
    fs::hard_link(&library, &other).unwrap();
    assert_eq!(copy_library(&library, &other), Ok(()));
    assert_eq!(fs::read(&library).unwrap(), b"library");
    assert_eq!(fs::read(&other).unwrap(), b"library");
}

#[test]
fn an_older_library_is_replaced_and_what_cannot_be_removed_is_said() {
    let room = azul_testroom::Room::new("copy-over-older");
    let (library, older) = (room.join("libazul.so"), room.join("older.so"));
    fs::write(&library, "library").unwrap();
    fs::write(&older, "an older library").unwrap();
    assert_eq!(copy_library(&library, &older), Ok(()));
    assert_eq!(fs::read(&older).unwrap(), b"library");
    let folder = room.join("folder.so");
    fs::create_dir(&folder).unwrap();
    let said = copy_library(&library, &folder).unwrap_err();
    assert!(said.contains(&folder.display().to_string()), "{said}");
    assert!(folder.is_dir());
}

#[test]
fn an_install_name_that_was_not_set_is_said() {
    let room = azul_testroom::Room::new("install-name");
    let library = room.join("libazul.dylib");
    let tool = |name: &str, words: &[&str]| azul_testroom::stand_in(&room, name, words);
    assert_eq!(set_install_name(&tool("works", &[]), &library), Ok(()));
    let ended = set_install_name(&tool("fails", &["err", "no room for the name", "code", "3"]), &library).unwrap_err();
    assert!(ended.contains("no room for the name") && ended.contains(": 3:") && ended.contains("libazul.dylib"), "{ended}");
    let missing = set_install_name(&room.join("not-there"), &library).unwrap_err();
    assert!(missing.contains("could not be started") && missing.contains("not-there"), "{missing}");
}
