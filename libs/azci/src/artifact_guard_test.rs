use super::*;
use crate::scratch::Scratch;

/// A folder of its own for one test.
fn folder(name: &str) -> Scratch {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target").join(format!("azci-guard-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&folder);
    fs::create_dir_all(folder.join("blobs")).unwrap();
    fs::create_dir_all(folder.join("cache")).unwrap();
    Scratch::new(folder)
}

/// A stored file `blobs/sha384-<hex>` with these bytes, named by the digest of the bytes as the store names it.
fn stored(folder: &Path, bytes: &[u8]) -> PathBuf {
    let digest = replicate::sha384(|out| out.write_all(bytes).map_err(|e| e.to_string())).unwrap();
    let file = folder.join("blobs").join(digest.replace(':', "-"));
    fs::write(&file, bytes).unwrap();
    file
}

fn make_writable(file: &Path) {
    let mut mode = fs::metadata(file).unwrap().permissions();
    #[allow(clippy::permissions_set_readonly_false)]
    mode.set_readonly(false);
    fs::set_permissions(file, mode).unwrap();
}

#[cfg(unix)]
#[test]
fn the_engine_gets_a_link_to_the_stored_file_and_the_stored_file_is_read_only() {
    let folder = folder("link");
    let file = stored(&folder, b"compiled by LLVM");
    let to = folder.join("cache/MODULE.bin");
    let kept = place_kept(&file, &to, "program").unwrap().expect("nothing was there");
    assert_eq!(fs::read(&to).unwrap(), b"compiled by LLVM");
    assert_eq!(fs::read(&file).unwrap(), b"compiled by LLVM");
    assert!(same_file(&file, &to));
    assert!(fs::metadata(&file).unwrap().permissions().readonly());
    assert!(kept.check().is_empty(), "{:?}", kept.check());
    // no temporary file is left in the folder of the engine
    assert_eq!(fs::read_dir(folder.join("cache")).unwrap().count(), 1);
}

#[test]
fn a_file_that_is_there_stays_and_nothing_is_kept_of_it() {
    let folder = folder("there");
    let file = stored(&folder, b"compiled by LLVM");
    let to = folder.join("cache/MODULE.bin");
    fs::write(&to, b"what the engine compiled itself").unwrap();
    assert!(place_kept(&file, &to, "program").unwrap().is_none());
    assert_eq!(fs::read(&to).unwrap(), b"what the engine compiled itself");
    assert!(!fs::metadata(&file).unwrap().permissions().readonly(), "the stored file is not touched either");
}

#[cfg(unix)]
#[test]
fn an_engine_that_replaces_its_file_leaves_the_stored_one_as_it_was_and_it_is_said() {
    let folder = folder("replace");
    let file = stored(&folder, b"compiled by LLVM");
    let to = folder.join("cache/MODULE.bin");
    let kept = place_kept(&file, &to, "program:atom").unwrap().unwrap();
    // what Wasmer does with a file it cannot load: a temporary file in the same folder, renamed over it
    let part = folder.join("cache/MODULE.bin.engine.part");
    fs::write(&part, b"compiled by Cranelift").unwrap();
    fs::rename(&part, &to).unwrap();
    assert_eq!(fs::read(&file).unwrap(), b"compiled by LLVM");
    let lines = kept.check();
    assert_eq!(lines.len(), 1, "{lines:?}");
    assert!(lines[0].starts_with("program:atom: the engine replaced the compiled module of the store with one of its own"), "{}", lines[0]);
    assert!(lines[0].contains("is as it was"), "{}", lines[0]);
}

#[test]
fn a_stored_file_that_was_changed_is_said_and_never_written_back() {
    let folder = folder("changed");
    let file = stored(&folder, b"compiled by LLVM");
    let kept = place_kept(&file, &folder.join("cache/MODULE.bin"), "program").unwrap().unwrap();
    make_writable(&file);
    fs::write(&file, b"somebody wrote here, and longer").unwrap();
    let lines = kept.check();
    assert!(lines.iter().any(|line| line.contains("the stored compiled module") && line.contains("was changed")), "{lines:?}");
    // the check changes nothing
    assert_eq!(fs::read(&file).unwrap(), b"somebody wrote here, and longer");
    fs::remove_file(&file).unwrap();
    let lines = kept.check();
    assert!(lines.iter().any(|line| line.contains("cannot be read any more")), "{lines:?}");
}

#[test]
fn a_file_that_is_not_named_by_a_sha384_is_refused() {
    let folder = folder("name");
    let file = folder.join("blobs/not-a-digest");
    fs::write(&file, b"x").unwrap();
    let why = place_kept(&file, &folder.join("cache/MODULE.bin"), "program").unwrap_err();
    assert!(why.contains("named by its sha384"), "{why}");
    assert!(!folder.join("cache/MODULE.bin").exists());
    assert_eq!(digest_of_name(Path::new("/s/blobs/sha384-ab")), None);
    assert_eq!(digest_of_name(Path::new(&format!("/s/blobs/sha384-{}", "ab".repeat(48)))), Some(format!("sha384:{}", "ab".repeat(48))));
}

#[test]
fn two_files_with_the_same_bytes_are_the_same_module_and_files_that_differ_are_two() {
    let dir = folder("same-bytes");
    let (one, two, other, longer) = (dir.join("one"), dir.join("two"), dir.join("other"), dir.join("longer"));
    fs::write(&one, b"compiled module").unwrap();
    fs::write(&two, b"compiled module").unwrap();
    fs::write(&other, b"compiled modulf").unwrap();
    fs::write(&longer, b"compiled module and more").unwrap();
    assert!(same_bytes(&one, &two));
    assert!(!same_bytes(&one, &other));
    assert!(!same_bytes(&one, &longer));
    assert!(!same_bytes(&one, &dir.join("missing")));
    assert!(!same_bytes(&dir.join("missing"), &one));
}
