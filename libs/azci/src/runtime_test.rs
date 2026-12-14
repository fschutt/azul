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
