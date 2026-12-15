// That a Wasmer from the tool store runs a job, here and on a node, is checked by
// smoke.sh and node-smoke.sh.

use super::*;

#[test]
fn the_store_names_each_system_by_its_target() {
    assert_eq!(target("linux", "x86_64"), Some("x86_64-unknown-linux-gnu"));
    assert_eq!(target("linux", "aarch64"), Some("aarch64-unknown-linux-gnu"));
    assert_eq!(target("macos", "aarch64"), Some("aarch64-apple-darwin"));
    assert_eq!(target("windows", "x86_64"), None);
}

#[test]
fn the_release_has_a_file_for_each_system_it_ships_and_names_the_gap_of_an_intel_mac() {
    assert_eq!(release_for("macos", "aarch64").unwrap().0, "wasmer-darwin-arm64.tar.gz");
    assert_eq!(release_for("linux", "x86_64").unwrap().0, "wasmer-linux-amd64.tar.gz");
    assert_eq!(release_for("linux", "aarch64").unwrap().0, "wasmer-linux-aarch64.tar.gz");
    let intel = release_for("macos", "x86_64").unwrap_err();
    assert!(intel.contains("no release for an Intel Mac"), "{intel}");
    assert!(intel.contains("AZCI_WASMER"), "{intel}");
    assert!(intel.contains(WASMER_VERSION), "{intel}");
    let other = release_for("freebsd", "x86_64").unwrap_err();
    assert!(other.contains("no pinned Wasmer for freebsd x86_64"), "{other}");
}

#[test]
fn a_wasmer_without_its_digest_is_not_kept() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../target")
        .join(format!("azci-runtime-{}", std::process::id()));
    let store = Store { root };
    let digest = format!("sha384:{}", "0".repeat(96));
    let why = take(&store, &digest, &[], &b"not Wasmer"[..]).unwrap_err();
    assert!(why.contains("does not have its digest"), "{why}");
    assert!(!has(&store));
    assert!(!binary(&store).exists());
}

#[cfg(unix)]
#[test]
fn the_patch_set_of_a_wasmer_from_the_store_is_kept_apart_from_its_patch_lines_and_only_for_that_wasmer() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../target")
        .join(format!("azci-runtime-set-{}", std::process::id()));
    fs::create_dir_all(&root).unwrap();
    let store = Store { root: root.clone() };
    let script = b"#!/bin/sh\necho wasmer 7.6.0\n";
    let sample = root.join("sample");
    fs::write(&sample, script).unwrap();
    let digest = replicate::sha384_of(&sample).unwrap();
    let set = format!("sha384:{}", "ab".repeat(48));
    let lines = vec!["warning: wasmer 7.6.0 is patched (a.patch): why".to_string(), format!("{PATCH_SET_LINE}{set}")];
    take(&store, &digest, &lines, &script[..]).unwrap();
    // the patch lines stay what they were, the set is in a file of its own and is read only for the Wasmer of the store
    assert_eq!(fs::read_to_string(patches_file(&store)).unwrap(), "warning: wasmer 7.6.0 is patched (a.patch): why\n");
    assert_eq!(patch_set_of(&store, &binary(&store)).as_deref(), Some(set.as_str()));
    assert_eq!(patch_set_of(&store, Path::new("/somewhere/else/wasmer")), None);
    // a Wasmer that comes without a set takes the old set away
    take(&store, &digest, &[], &script[..]).unwrap();
    assert_eq!(patch_set_of(&store, &binary(&store)), None);
    assert!(!patch_set_file(&store).exists());
    // a file that is not a digest of 96 hex digits is no set
    fs::write(patch_set_file(&store), "sha384:abc\n").unwrap();
    assert_eq!(patch_set_of(&store, &binary(&store)), None);
}

#[test]
fn the_manifest_pins_the_engine_of_each_linux_target_by_a_whole_digest() {
    for target in ["x86_64-unknown-linux-gnu", "aarch64-unknown-linux-gnu"] {
        let pin = pinned_in(MANIFEST, target).unwrap_or_else(|| panic!("no pin for {target}"));
        let hex = pin.strip_prefix("sha384:").unwrap();
        assert_eq!(hex.len(), 96, "{pin}");
        assert!(hex.chars().all(|c| c.is_ascii_hexdigit()), "{pin}");
    }
    assert_eq!(pinned_in(MANIFEST, "riscv64-unknown-linux-gnu"), None);
}

#[test]
fn a_pin_is_read_only_for_the_wasmer_of_this_version_and_only_when_it_is_a_whole_digest() {
    let hex = "ab".repeat(48);
    let manifest = |name: &str, version: &str, sha: &str| {
        format!(
            r#"{{"tools": [{{"name": "{name}", "version": "{version}", "engines": {{"t-1": {{"sha384": "{sha}"}}}}}}]}}"#
        )
    };
    assert_eq!(pinned_in(&manifest("wasmer", WASMER_VERSION, &hex), "t-1"), Some(format!("sha384:{hex}")));
    assert_eq!(pinned_in(&manifest("wasmer", WASMER_VERSION, &hex), "t-2"), None);
    assert_eq!(pinned_in(&manifest("wasmer", "0.0.1", &hex), "t-1"), None);
    assert_eq!(pinned_in(&manifest("other", WASMER_VERSION, &hex), "t-1"), None);
    assert_eq!(pinned_in(&manifest("wasmer", WASMER_VERSION, "abc"), "t-1"), None);
    assert_eq!(pinned_in("not json", "t-1"), None);
}

#[test]
fn an_engine_that_is_not_the_pinned_one_is_refused_with_both_digests() {
    let pin = format!("sha384:{}", "ab".repeat(48));
    let other = format!("sha384:{}", "cd".repeat(48));
    assert!(is_the_pin(&pin, &pin, "t-1").is_ok());
    let why = is_the_pin(&pin, &other, "t-1").unwrap_err();
    assert!(why.contains("for t-1 (sha384:cdcdcdcdcdcd)"), "{why}");
    assert!(why.contains("not the pinned engine (sha384:abababababab)"), "{why}");
    assert!(why.contains("AZCI_WASMER"), "{why}");
}

#[test]
fn a_store_row_for_a_target_without_a_pin_is_refused_before_anything_is_fetched() {
    use crate::location::{Folder, Location};
    let base = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../target")
        .join(format!("azci-runtime-pin-{}", std::process::id()));
    let shelf = base.join("shelf");
    fs::create_dir_all(&shelf).unwrap();
    // the index of a store with a Wasmer for Apple silicon that the manifest does not pin
    let row = serde_json::json!({
        "name": "wasmer", "version": WASMER_VERSION, "target": "aarch64-apple-darwin",
        "digest": format!("sha384:{}", "ab".repeat(48)), "size": 116_517_600u64, "chunks": 223,
        "file": "wasmer-7.6.0-aarch64-apple-darwin", "source": "", "smoke": ""
    });
    let index = serde_json::json!({"format": 1, "tools": [row], "tables": {}});
    fs::write(shelf.join("index.json"), index.to_string()).unwrap();
    let setup = Setup {
        own: Some(Location::Folder(Folder::Disk(shelf.clone()))),
        cache: base.join("cache/tools.db"),
        master: None,
        scratch: base.join("scratch"),
    };
    let store = Store { root: base.join("data") };
    let manifest = r#"{"tools": [{"name": "wasmer", "version": "7.6.0", "engines": {}}]}"#;
    let why = of_pinned(&store, &setup, "aarch64-apple-darwin", manifest).err().unwrap();
    assert_eq!(why, "no pinned engine for aarch64-apple-darwin: build one with azci (macOS build + upload)");
    // nothing was laid out for it
    assert!(!store.root.join("tools").exists());
    assert!(!base.join("cache").exists());
    // the same refusal is what the machine itself would get from the manifest of this build, until the target is pinned
    let linux = of_pinned(&store, &setup, "riscv64-unknown-linux-gnu", manifest).err().unwrap();
    assert_eq!(linux, "no pinned engine for riscv64-unknown-linux-gnu: build one with azci (build + upload)");
}
