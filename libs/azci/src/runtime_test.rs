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
