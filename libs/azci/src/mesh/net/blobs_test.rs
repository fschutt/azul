use super::*;
use crate::mesh::net::scratch;

#[test]
fn an_id_is_the_sha384_of_the_bytes() {
    let id = id_of_bytes(b"abc").unwrap();
    assert_eq!(id, "sha384:cb00753f45a35e8bb5a03d699ac65007272c32ab0eded1631a8b605a43ff5bed8086072ba1e7cc2358baeca134c825a7");
    assert!(valid_id(&id));
    assert_ne!(id, id_of_bytes(b"abd").unwrap());
    let not_hex = format!("sha384:{}", "g".repeat(96));
    let short = format!("sha384:{}", "0".repeat(95));
    for bad in ["", "sha384:", "sha384:ABCD", "sha256:00", not_hex.as_str(), short.as_str()] {
        assert!(!valid_id(bad), "{bad:?}");
    }
}

#[test]
fn the_store_keeps_by_hash_and_cuts_back_the_oldest_first() {
    let store = BlobStore::open(scratch("blobs-store").join("b")).unwrap();
    let first = store.put(&[1u8; 1000]).unwrap();
    let second = store.put(&[2u8; 1000]).unwrap();
    assert_eq!(store.put(&[1u8; 1000]).unwrap(), first, "the same bytes are one file");
    assert!(store.has(&first) && store.has(&second));
    assert_eq!(store.usage(), 2000);
    assert_eq!(store.read(&first, 2000).unwrap(), vec![1u8; 1000]);
    let keep: HashSet<String> = [second.clone()].into_iter().collect();
    assert_eq!(store.trim(1000, &keep), 1000);
    assert!(!store.has(&first) && store.has(&second), "what is kept stays");
    // no room: the store holds only what is kept and the limit is under it
    let error = make_room(&store, 10, 500, &keep).unwrap_err();
    assert!(error.contains("disk maximum"), "{error}");
    make_room(&store, 10, 1 << 30, &keep).unwrap();
}

fn tree(name: &str) -> (std::path::PathBuf, Vec<String>) {
    let top = scratch(name);
    fs::create_dir_all(top.join("sub")).unwrap();
    fs::write(top.join("a.txt"), b"same").unwrap();
    fs::write(top.join("copy.txt"), b"same").unwrap();
    fs::write(top.join("sub/run.sh"), b"#!/bin/sh\necho hi\n").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(top.join("sub/run.sh"), fs::Permissions::from_mode(0o755)).unwrap();
        std::os::unix::fs::symlink("a.txt", top.join("ln")).unwrap();
    }
    let mut names: Vec<String> = ["a.txt", "copy.txt", "sub/run.sh"].iter().map(|n| n.to_string()).collect();
    #[cfg(unix)]
    names.push("ln".to_string());
    (top, names)
}

#[test]
fn a_tree_becomes_a_manifest_and_comes_out_the_same() {
    let (top, names) = tree("blobs-tree");
    let (manifest, paths) = build_manifest(&top, &names).unwrap();
    assert_eq!(Manifest::parse(&manifest.to_bytes()).unwrap(), manifest);
    assert_eq!(manifest.wants().len(), 2, "two files with the same bytes are one want (and the script is the other)");
    assert_eq!(paths.len(), 2);
    let store = BlobStore::open(scratch("blobs-tree-store")).unwrap();
    for (id, path) in &paths {
        assert_eq!(&store.put(&fs::read(path).unwrap()).unwrap(), id);
    }
    let out = scratch("blobs-tree-out");
    materialize(&manifest, &store, &out).unwrap();
    assert_eq!(fs::read(out.join("copy.txt")).unwrap(), b"same");
    assert_eq!(fs::read_to_string(out.join("sub/run.sh")).unwrap(), "#!/bin/sh\necho hi\n");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(fs::metadata(out.join("sub/run.sh")).unwrap().permissions().mode() & 0o111, 0o111, "the script stays executable");
        assert_eq!(fs::read_link(out.join("ln")).unwrap(), std::path::PathBuf::from("a.txt"));
    }
}

#[test]
fn a_manifest_from_a_peer_is_read_with_suspicion() {
    let id = format!("sha384:{}", "0".repeat(96));
    let one = |path: &str, hash: &str| serde_json::to_vec(&json!({"v": 1, "files": [{"p": path, "h": hash, "s": 1, "x": false}]})).unwrap();
    assert!(Manifest::parse(&one("ok/file", &id)).is_ok());
    for bad in ["../escape", "/abs", "a//b", "a/../b", ""] {
        assert!(Manifest::parse(&one(bad, &id)).is_err(), "{bad:?}");
    }
    assert!(Manifest::parse(&one("f", "sha384:12")).is_err());
    assert!(Manifest::parse(b"not json").is_err());
    assert!(Manifest::parse(br#"{"v":2,"files":[]}"#).is_err());
    let link = serde_json::to_vec(&json!({"v": 1, "files": [{"p": "l", "l": "/etc/passwd"}]})).unwrap();
    assert!(Manifest::parse(&link).is_err(), "a link to an absolute path is refused");
}

#[cfg(unix)]
#[test]
fn nothing_is_written_through_a_link() {
    let out = scratch("blobs-link");
    let elsewhere = scratch("blobs-link-elsewhere");
    std::os::unix::fs::symlink(&elsewhere, out.join("door")).unwrap();
    let store = BlobStore::open(scratch("blobs-link-store")).unwrap();
    let id = store.put(b"x").unwrap();
    let manifest = Manifest { entries: vec![Entry { path: "door/file".to_string(), id, size: 1, exec: false, link: None }] };
    let error = materialize(&manifest, &store, &out).unwrap_err();
    assert!(error.contains("goes through a link"), "{error}");
    assert!(!elsewhere.join("file").exists());
}

#[test]
fn a_link_that_points_out_of_the_tree_is_refused_and_a_link_inside_is_kept() {
    let link = |path: &str, target: &str| serde_json::to_vec(&json!({"v": 1, "files": [{"p": path, "l": target}]})).unwrap();
    for (path, target) in [("l", ".."), ("l", "../x"), ("a/l", "../../x"), ("a/b/l", "../../../x"), ("l", "a/../.."), ("l", "a/.."), ("a/l", "b/../../.."), ("l", "./../x")] {
        let error = Manifest::parse(&link(path, target)).unwrap_err();
        assert!(error.contains("points somewhere that a job's folder does not allow"), "{path} -> {target}: {error}");
    }
    for (path, target) in [("l", "a.txt"), ("l", "./a.txt"), ("a/l", "../a.txt"), ("a/b/l", "../../x/y"), ("a/b/l", "../.."), ("l", "a/b/c")] {
        let manifest = Manifest::parse(&link(path, target)).unwrap_or_else(|e| panic!("{path} -> {target}: {e}"));
        assert_eq!(manifest.entries[0].link.as_deref(), Some(target));
    }
}
