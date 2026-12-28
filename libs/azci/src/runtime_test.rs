// That a Wasmer from the tool store runs a job, here and on a node, is checked by
// smoke.sh and node-smoke.sh.

use super::*;
use crate::scratch::Scratch;

#[test]
fn the_store_names_each_system_by_its_target() {
    assert_eq!(target("linux", "x86_64"), Some("x86_64-unknown-linux-gnu"));
    assert_eq!(target("linux", "aarch64"), Some("aarch64-unknown-linux-gnu"));
    assert_eq!(target("macos", "aarch64"), Some("aarch64-apple-darwin"));
    assert_eq!(target("windows", "x86_64"), None);
}

#[test]
fn a_system_without_an_engine_in_the_store_says_so_and_names_no_other_source() {
    let intel = no_engine_for("macos", "x86_64");
    assert!(intel.starts_with("the tool store has no Wasmer for this machine yet"), "{intel}");
    assert!(intel.contains("AZCI_WASMER"), "{intel}");
    let other = no_engine_for("freebsd", "x86_64");
    assert!(other.contains("no Wasmer for freebsd x86_64"), "{other}");
    let windows = no_engine_for("windows", "x86_64");
    assert!(windows.starts_with("not supported on Windows yet"), "{windows}");
    assert!(windows.contains("AZCI_WASMER"), "{windows}");
    for text in [&intel, &other, &windows] {
        assert!(!text.to_ascii_lowercase().contains("github"), "{text}");
    }
}

#[test]
fn a_wasmer_without_its_digest_is_not_kept() {
    let root = Scratch::new(PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../target")
        .join(format!("azci-runtime-{}", std::process::id())));
    let store = Store { root: root.to_path_buf() };
    let digest = format!("sha384:{}", "0".repeat(96));
    let why = take(&store, &digest, &[], &b"not Wasmer"[..]).unwrap_err();
    assert!(why.contains("does not have its digest"), "{why}");
    assert!(!has(&store));
    assert!(!binary(&store).exists());
}

#[cfg(unix)]
#[test]
fn the_patch_set_of_a_wasmer_from_the_store_is_kept_apart_from_its_patch_lines_and_only_for_that_wasmer() {
    let root = Scratch::new(PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../target")
        .join(format!("azci-runtime-set-{}", std::process::id())));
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
fn the_manifest_pins_the_engine_of_each_target_by_a_whole_digest() {
    for target in ["x86_64-unknown-linux-gnu", "aarch64-unknown-linux-gnu", "aarch64-apple-darwin"] {
        let pin = pinned_in(MANIFEST, target).unwrap_or_else(|| panic!("no pin for {target}"));
        let hex = pin.strip_prefix("sha384:").unwrap();
        assert_eq!(hex.len(), 96, "{pin}");
        assert!(hex.chars().all(|c| c.is_ascii_hexdigit()), "{pin}");
    }
    assert_eq!(pinned_in(MANIFEST, "riscv64-unknown-linux-gnu"), None);
    // every system that has a target has a pin: a machine never needs another source
    for (os, cpu) in [("linux", "x86_64"), ("linux", "aarch64"), ("macos", "aarch64")] {
        assert!(pinned_in(MANIFEST, target(os, cpu).unwrap()).is_some(), "{os} {cpu}");
    }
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
    let base = Scratch::new(PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../target")
        .join(format!("azci-runtime-pin-{}", std::process::id())));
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
    // an engine with a store version is asked for by it, and one without by the version of Wasmer
    let versioned = |more: &str| format!(r#"{{"tools": [{{"name": "wasmer", "version": "7.6.0", "engines": {{"aarch64-apple-darwin": {{"sha384": "{}"{more}}}}}}}]}}"#, "cd".repeat(48));
    let new = versioned(r#", "store_version": "7.6.0-p99""#);
    assert_eq!(store_version_in(&new, "aarch64-apple-darwin"), "7.6.0-p99");
    assert_eq!(of_pinned(&store, &setup, "aarch64-apple-darwin", &new).err().unwrap(), "the tool store has no Wasmer 7.6.0-p99 for aarch64-apple-darwin");
    assert_eq!(store_version_in(&versioned(""), "aarch64-apple-darwin"), WASMER_VERSION);
    assert_eq!((patches_in(&new, "aarch64-apple-darwin"), patches_in(&versioned(""), "aarch64-apple-darwin")), (99, 0));
    // an engine from before is said at every job
    let line = old_engine_line(&versioned(r#", "stale": true"#), "aarch64-apple-darwin").unwrap();
    assert!(line.contains("python3 - <<X") && line.contains("aarch64-apple-darwin"), "{line}");
    assert_eq!(old_engine_line(&new, "aarch64-apple-darwin"), None);
    assert_eq!(old_engine_line(MANIFEST, "x86_64-unknown-linux-gnu"), None);
    let _ = fs::remove_dir_all(store.root.join("tools"));
    let _ = fs::remove_dir_all(base.join("cache"));
    // nothing was laid out for it
    assert!(!store.root.join("tools").exists());
    assert!(!base.join("cache").exists());
    // the same refusal is what the machine itself would get from the manifest of this build, until the target is pinned
    let linux = of_pinned(&store, &setup, "riscv64-unknown-linux-gnu", &new).err().unwrap();
    assert_eq!(linux, "no pinned engine for riscv64-unknown-linux-gnu: build one with azci (build + upload)");
}

#[test]
fn a_wasmer_that_is_not_the_pinned_build_of_the_store_is_not_used() {
    let Some(pin) = pin_for_here() else { return };
    let root = Scratch::new(PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../target")
        .join(format!("azci-runtime-stale-{}", std::process::id())));
    let store = Store { root: root.to_path_buf() };
    fs::create_dir_all(folder(&store).join("bin")).unwrap();
    // a Wasmer that something else put there: no digest of the store beside it
    fs::write(binary(&store), b"#!/bin/sh\necho wasmer 7.6.0\n").unwrap();
    assert!(!is_pinned_build(&store));
    assert!(!has(&store));
    // the digest of another build
    fs::write(digest_file(&store), format!("sha384:{}\n", "00".repeat(48))).unwrap();
    assert!(!is_pinned_build(&store));
    // the digest the manifest pins, kept beside a file that is another one: the bytes differ from the pinned build
    fs::write(digest_file(&store), format!("{pin}\n")).unwrap();
    assert!(!is_pinned_build(&store));
    // the digest of the pinned build without the file is no build
    fs::remove_file(binary(&store)).unwrap();
    assert!(!is_pinned_build(&store));
}

#[test]
fn a_wasmer_is_the_pinned_build_when_its_bytes_have_the_pinned_digest() {
    let root = Scratch::new(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target").join(format!("azci-runtime-bytes-{}", std::process::id())));
    let _ = fs::remove_dir_all(&root);
    let store = Store { root: root.to_path_buf() };
    fs::create_dir_all(folder(&store).join("bin")).unwrap();
    let genuine = b"#!/bin/sh\necho wasmer 7.6.0 genuine\n";
    fs::write(binary(&store), genuine).unwrap();
    let pin = replicate::sha384_of(&binary(&store)).unwrap();
    // the file of the pinned bytes with its digest beside it
    assert!(!is_pinned_build_as(&store, &pin), "the digest file is missing");
    fs::write(digest_file(&store), format!("{pin}\n")).unwrap();
    // a file that changed a second ago is hashed at every start, and its stamp is left out
    let a_second_after_the_change = |store: &Store| is_pinned_build_at(store, &pin, stamp_of(&binary(store)).unwrap().changed_s + 1);
    assert!(a_second_after_the_change(&store));
    assert!(!seen_file(&store).exists(), "the file is too young for a kept stamp");
    // the file replaced inside the grace window by one of the same length, the old time put back: the bytes are hashed again
    let before = fs::metadata(binary(&store)).unwrap().modified().unwrap();
    let forged = b"#!/bin/sh\necho wasmer 7.6.0 forged!\n";
    assert_eq!(forged.len(), genuine.len());
    fs::remove_file(binary(&store)).unwrap();
    fs::write(binary(&store), forged).unwrap();
    fs::File::options().write(true).open(binary(&store)).unwrap().set_modified(before).unwrap();
    assert!(!a_second_after_the_change(&store), "the replacement inside the grace window shows in the hash");
    assert!(!seen_file(&store).exists());
    // the pinned bytes put back are the pinned build again
    fs::write(binary(&store), genuine).unwrap();
    assert!(a_second_after_the_change(&store));
    // the stamp is kept at a moment more than the grace behind the last change, and a moment at the grace itself is too young
    let changed = stamp_of(&binary(&store)).unwrap().changed_s;
    assert!(is_pinned_build_at(&store, &pin, changed + STAMP_GRACE_S));
    assert!(!seen_file(&store).exists(), "a moment at the grace itself is too young");
    assert!(is_pinned_build_at(&store, &pin, changed + STAMP_GRACE_S + 1));
    assert!(fs::read_to_string(seen_file(&store)).unwrap().starts_with(&format!("{STAMP_MARK} {pin} ")), "the stamp of the settled file is kept");
    // a file with an unchanged stamp is accepted on the kept stamp
    assert!(is_pinned_build_at(&store, &pin, changed + STAMP_GRACE_S + 1));
    // a change after the moment is too young
    assert!(!stamp_of(&binary(&store)).unwrap().is_settled_at(changed - 5));
    // another file with the stamp of an earlier AzCI (the pin and the stamp, the mark left out) is hashed
    fs::remove_file(binary(&store)).unwrap();
    fs::write(binary(&store), forged).unwrap();
    let old_line = format!("{pin} {}\n", stamp_of(&binary(&store)).unwrap().text);
    fs::write(seen_file(&store), old_line).unwrap();
    assert!(!is_pinned_build_at(&store, &pin, changed + 100), "a stamp of the earlier form is hashed again");
    // with the kept stamp removed the bytes are hashed
    let _ = fs::remove_file(seen_file(&store));
    assert!(!is_pinned_build_at(&store, &pin, changed + 100));
    // the pinned bytes put back are the pinned build again
    fs::write(binary(&store), genuine).unwrap();
    assert!(is_pinned_build_as(&store, &pin));
    // another pin than the digest file names
    assert!(!is_pinned_build_as(&store, &format!("sha384:{}", "00".repeat(48))));
}

#[test]
fn the_sha256_of_a_file_is_made_without_a_program() {
    let file = Scratch::new(PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../target")
        .join(format!("azci-sha256-{}", std::process::id())));
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::write(&file, b"abc").unwrap();
    assert_eq!(sha256(&file).unwrap(), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
    fs::write(&file, b"").unwrap();
    assert_eq!(sha256(&file).unwrap(), "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855");
    assert!(sha256(&file.with_extension("missing")).is_err());
}

/// The first jobs of a new machine start together: one fetches the Wasmer, the others wait and find it.
#[test]
fn two_first_jobs_fetch_the_wasmer_once() {
    let root = Scratch::new(std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(format!("../../target/azci-fetch-once-{}", std::process::id())));
    let store = Store { root: root.to_path_buf() };
    let there = store.root.join("there");
    let fetched = std::sync::atomic::AtomicUsize::new(0);
    std::thread::scope(|scope| {
        for _ in 0..4 {
            scope.spawn(|| {
                once(&store, Duration::from_secs(20), &|| there.is_file(), &|| {
                    fetched.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                    std::thread::sleep(Duration::from_millis(100));
                    std::fs::write(&there, "x").map_err(|e| e.to_string())
                })
                .unwrap();
            });
        }
    });
    assert_eq!(fetched.load(std::sync::atomic::Ordering::SeqCst), 1);
    // a fetch that failed leaves the turn to the next one
    std::fs::remove_file(&there).unwrap();
    assert_eq!(once(&store, Duration::from_secs(1), &|| there.is_file(), &|| Err("no network".to_string())), Err("no network".to_string()));
    assert_eq!(once(&store, Duration::from_secs(1), &|| there.is_file(), &|| Ok(())), Ok(()));
}

#[test]
fn a_patch_counts_only_when_the_pinned_engine_was_built_with_it() {
    let manifest = |built: &str| {
        let engine = format!(r#"{{"sha384": "{}", "store_version": "7.6.0-p{built}"}}"#, "a".repeat(96));
        format!(r#"{{"tools": [{{"name": "wasmer", "version": "{WASMER_VERSION}", "patches": [{{"file": "x/one.patch"}}, {{"file": "x/two.patch"}}], "engines": {{"x86_64-unknown-linux-gnu": {engine}}}}}]}}"#)
    };
    let has = |built: &str, target: &str, file: &str| has_patch(&manifest(built), target, file);
    let linux = "x86_64-unknown-linux-gnu";
    assert!(has("2", linux, "two.patch") && has("1", linux, "one.patch"));
    assert!(!has("1", linux, "two.patch"), "the patch came after the build");
    assert!(!has("2", linux, "three.patch") && !has("2", "aarch64-apple-darwin", "one.patch"));
}
