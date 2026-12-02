//! Verifies Android cdylib targets are linked for 16 KB ELF page alignment (`-Wl,-z,max-page-size=16384`
//! and `-Wl,-z,common-page-size=16384`), required by Android 15 / API 35+ when building with NDK r27
//! (whose default is 4 KB alignment). Checks `dll/build.rs` and `.cargo/config.toml`.
//!
//! Standalone run: `CARGO_MANIFEST_DIR=$PWD/dll rustc --edition 2021 --test dll/tests/android_libraries_are_linked_for_16_kb_pages.rs -o /tmp/t && /tmp/t`

use std::{fs, path::Path};

fn read(rel: &str) -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join(rel);
    fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

#[test]
fn the_dll_build_script_links_libazul_for_16_kb_pages() {
    let build = read("dll/build.rs");
    let android = build
        .split("fn configure_android()")
        .nth(1)
        .expect("dll/build.rs has configure_android");
    assert!(
        android.contains("rustc-cdylib-link-arg=-Wl,-z,max-page-size=16384"),
        "libazul.so must be linked with -z max-page-size=16384 (NDK r27 defaults to 4 KB)"
    );
    assert!(android.contains("rustc-cdylib-link-arg=-Wl,-z,common-page-size=16384"));
}

#[test]
fn every_android_target_links_the_apps_cdylib_for_16_kb_pages() {
    let config = read(".cargo/config.toml");
    for triple in ["aarch64-linux-android", "x86_64-linux-android"] {
        let section = config
            .split(&format!("[target.{triple}]"))
            .nth(1)
            .unwrap_or_else(|| panic!(".cargo/config.toml has no [target.{triple}]"))
            .split("\n[")
            .next()
            .unwrap();
        assert!(
            section.contains("rustflags")
                && section.contains("max-page-size=16384")
                && section.contains("common-page-size=16384"),
            "[target.{triple}] must carry the 16 KB link flags in its rustflags"
        );
    }
}
