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
    let keep1 = scratch("blobs-store");
    let store = BlobStore::open(keep1.join("b")).unwrap();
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

fn tree(name: &str) -> (crate::scratch::Scratch, Vec<String>) {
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
    let (manifest, paths) = build_manifest(Worker::locked(), &top, &names).unwrap();
    assert_eq!(Manifest::parse(&manifest.to_bytes()).unwrap(), manifest);
    assert_eq!(manifest.wants().len(), 2, "two files with the same bytes are one want (and the script is the other)");
    assert_eq!(paths.len(), 2);
    let keep2 = scratch("blobs-tree-store");
    let store = BlobStore::open(keep2.to_path_buf()).unwrap();
    for (id, path) in &paths {
        assert_eq!(&store.put(&fs::read(path).unwrap()).unwrap(), id);
    }
    let out = scratch("blobs-tree-out");
    materialize(Worker::locked(), &manifest, &store, &out).unwrap();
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
    let keep3 = scratch("blobs-link-store");
    let store = BlobStore::open(keep3.to_path_buf()).unwrap();
    let id = store.put(b"x").unwrap();
    let manifest = Manifest { entries: vec![Entry { path: "door/file".to_string(), id, size: 1, exec: false, link: None }] };
    let error = materialize(Worker::locked(), &manifest, &store, &out).unwrap_err();
    assert!(error.contains("a symbolic link or a file is where a folder belongs"), "{error}");
    assert!(!elsewhere.join("file").exists());
}

#[test]
fn two_names_of_a_list_that_are_one_on_this_disk_are_refused_with_both_names() {
    let (keep, out) = (scratch("blobs-names-store"), scratch("blobs-names"));
    let store = BlobStore::open(keep.to_path_buf()).unwrap();
    let entry = |path: &str, text: &str| Entry { path: path.to_string(), id: store.put(text.as_bytes()).unwrap(), size: text.len() as u64, exec: false, link: None };
    let manifest = Manifest { entries: vec![entry("a/Read.me", "first"), entry("a/read.me", "second")] };
    match materialize(Worker::locked(), &manifest, &store, &out) {
        Ok(()) => assert_eq!(fs::read_to_string(out.join("a/read.me")).unwrap(), "second"),
        Err(why) => assert!(why.contains("\"a/Read.me\" and \"a/read.me\""), "{why}"),
    }
    assert_eq!(fs::read_to_string(out.join("a/Read.me")).unwrap(), "first");
}

#[cfg(unix)]
#[test]
fn a_link_of_a_list_is_not_the_way_of_a_file_below_its_other_name() {
    let (keep, bed) = (scratch("blobs-other-name-store"), scratch("blobs-other-name"));
    let store = BlobStore::open(keep.to_path_buf()).unwrap();
    let out = bed.join("out");
    for folder in [&out, &bed.join("home")] {
        fs::create_dir(folder).unwrap();
    }
    fs::write(bed.join("home/key"), "of the person").unwrap();
    let id = store.put(b"of a stranger").unwrap();
    let link = Entry { path: "AB".to_string(), id: String::new(), size: 0, exec: false, link: Some("../home".to_string()) };
    let file = Entry { path: "Ab/key".to_string(), id, size: 13, exec: false, link: None };
    if let Err(why) = materialize(Worker::locked(), &Manifest { entries: vec![link, file] }, &store, &out) {
        assert!(why.contains("\"AB\" and \"Ab/key\""), "{why}");
    }
    assert_eq!(fs::read_to_string(bed.join("home/key")).unwrap(), "of the person");
}

#[cfg(unix)]
#[test]
fn a_file_behind_a_link_does_not_come_on_the_list() {
    let bed = scratch("blobs-behind");
    for folder in ["home", "top"] {
        fs::create_dir(bed.join(folder)).unwrap();
    }
    fs::write(bed.join("home/key"), "of the person").unwrap();
    std::os::unix::fs::symlink("../home", bed.join("top/keys")).unwrap();
    let why = build_manifest(Worker::locked(), &bed.join("top"), &["keys/key".to_string()]).unwrap_err();
    assert!(why.contains("is a link"), "{why}");
}

#[test]
fn a_part_that_goes_out_of_scope_before_its_release_is_taken_away() {
    let keep4 = scratch("blobs-part-guard");
    let store = BlobStore::open(keep4.to_path_buf()).unwrap();
    let start = store.usage();
    for _ in 0..20 {
        let part = Part::new(store.part_path("sha384:aa"));
        fs::write(part.path(), vec![7u8; 4096]).unwrap();
        assert_eq!(store.usage(), start + 4096, "the half file is in the store while the transfer runs");
        drop(part);
        assert_eq!(store.usage(), start, "a cut transfer leaves the store as it was");
    }
    let mut kept = Part::new(store.part_path("sha384:bb"));
    let at = kept.path().to_path_buf();
    fs::write(&at, b"whole").unwrap();
    kept.release();
    drop(kept);
    assert!(at.is_file(), "a released part is the file of its name");
}

#[test]
fn two_parts_of_one_id_have_names_of_their_own() {
    let keep5 = scratch("blobs-part-names");
    let store = BlobStore::open(keep5.to_path_buf()).unwrap();
    let first = store.part_path("sha384:aa");
    let second = store.part_path("sha384:aa");
    assert_ne!(first, second);
    assert!(first.to_string_lossy().ends_with(".part"));
    assert_eq!(first.parent(), Some(store.dir.as_path()));
}

fn stale_part(dir: &Path, name: &str, bytes: usize) -> PathBuf {
    let path = dir.join(name);
    fs::write(&path, vec![1u8; bytes]).unwrap();
    let old = SystemTime::now() - std::time::Duration::from_secs(PART_STALE_S + 60);
    fs::OpenOptions::new().write(true).open(&path).unwrap().set_modified(old).unwrap();
    path
}

#[test]
fn a_store_that_is_opened_takes_away_the_stale_parts_and_keeps_the_young_ones() {
    let dir = scratch("blobs-part-sweep");
    fs::create_dir_all(&dir).unwrap();
    let stale = stale_part(&dir, "sha384-aa.4242.1111.part", 100);
    let young = dir.join("sha384-bb.4243.2222.part");
    fs::write(&young, b"in flight").unwrap();
    let store = BlobStore::open(dir.clone()).unwrap();
    assert!(!stale.exists(), "a part that was left alone for ten minutes is what a crash left");
    assert!(young.exists(), "a part that is written to is a transfer in flight");
    assert_eq!(store.sweep_parts(SystemTime::now() + std::time::Duration::from_secs(PART_STALE_S + 1)), 1);
    assert!(!young.exists());
}

#[test]
fn trim_takes_the_stale_parts_first_and_a_full_store_takes_jobs_again() {
    let dir = scratch("blobs-part-trim");
    fs::create_dir_all(&dir).unwrap();
    let store = BlobStore { dir: dir.clone() };
    let id = store.put(&[5u8; 1000]).unwrap();
    let stale = stale_part(&dir, "sha384-cc.4242.3333.part", 5000);
    let young = dir.join("sha384-dd.4243.4444.part");
    fs::write(&young, vec![2u8; 300]).unwrap();
    assert_eq!(store.usage(), 6300);
    let keep: HashSet<String> = [id.clone()].into_iter().collect();
    assert_eq!(store.trim(u64::MAX, &keep), 5000, "the stale part goes even when the store is under its limit");
    assert!(!stale.exists() && young.exists() && store.has(&id));
    // the intake of jobs: a stale part of a crash counts against the disk maximum
    let stale = stale_part(&dir, "sha384-ee.4242.5555.part", 5000);
    make_room(&store, 100, 2000, &keep).unwrap();
    assert!(!stale.exists());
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

/// A program of a job goes on after its end, and puts a link to a key of the person in the place of an output that is on the list already.
#[cfg(unix)]
#[test]
fn a_file_that_a_job_exchanged_after_the_list_was_made_does_not_leave_the_machine() {
    let bed = scratch("blobs-exchanged");
    let store = BlobStore::open(bed.join("store")).unwrap();
    let giving = Giving::new("net", Id::parse(&"07".repeat(48)).unwrap(), &store);
    let large = vec![b'x'; usize::try_from(OWN_CARRIER_BYTES).unwrap() + 1];
    for (name, bytes) in [("small", b"made".as_slice()), ("large", large.as_slice())] {
        let (made, key) = (bed.join(name), bed.join(format!("key-{name}")));
        fs::write(&made, bytes).unwrap();
        let mut other = bytes.to_vec();
        other[0] = b'K';
        fs::write(&key, &other).unwrap();
        let id = id_of_bytes(bytes).unwrap();
        giving.allow_of_job(id.clone(), OfJob { work: bed.to_path_buf(), name: name.to_string(), bytes: bytes.len() as u64 });
        let loaded = giving.load(vec![id.clone()]).unwrap();
        assert_eq!(loaded.load.carriers.iter().map(|carrier| carrier.holds.len()).sum::<usize>(), 1, "{name}: the control");
        drop(loaded);

        fs::remove_file(&made).unwrap();
        std::os::unix::fs::symlink(&key, &made).unwrap();
        let of_the_person = |loaded: &Loaded| loaded.made.iter().any(|path| fs::read(path).unwrap().starts_with(b"K"));
        let loaded = giving.load(vec![id.clone()]).unwrap();
        assert!(loaded.load.missing == [id.clone()] && !of_the_person(&loaded), "{name}: a link");
        drop(loaded);
        // another file of the same length, with no link
        fs::remove_file(&made).unwrap();
        fs::copy(&key, &made).unwrap();
        let loaded = giving.load(vec![id.clone()]).unwrap();
        assert_eq!(loaded.load.missing, [id.clone()]);
        assert!(loaded.load.carriers.iter().all(|carrier| carrier.holds.is_empty()), "{name}: another file");
        drop(loaded);
        // one of 1 TB that takes no room on this disk, until somebody copies it
        fs::File::create(&made).unwrap().set_len(1 << 40).unwrap();
        let loaded = giving.load(vec![id.clone()]).unwrap();
        assert!(loaded.load.missing == [id.clone()] && loaded.made.iter().all(|path| fs::metadata(path).unwrap().len() == 0), "{name}: a huge file");
        assert_eq!(giving.sizes(vec![id.clone()]).0, [(id, bytes.len() as u64)], "{name}: the size of the list, and not of what stands there");
    }
}

/// The folder above an output is a link to the home of the person now. Its files stay there, and so does what they are.
#[cfg(unix)]
#[test]
fn a_folder_that_a_job_exchanged_gives_no_file_of_the_person() {
    let bed = scratch("blobs-folder");
    let (work, home) = (bed.join("work"), bed.join("home"));
    fs::create_dir_all(work.join("out")).unwrap();
    fs::create_dir_all(&home).unwrap();
    let giving = Giving::new("net", Id::parse(&"07".repeat(48)).unwrap(), &BlobStore::open(bed.join("store")).unwrap());
    let large = vec![b'x'; usize::try_from(OWN_CARRIER_BYTES).unwrap() + 1];
    for (name, bytes) in [("small", b"made".as_slice()), ("large", large.as_slice())] {
        // the same bytes, so that only the way to the file is wrong
        fs::write(work.join("out").join(name), bytes).unwrap();
        fs::write(home.join(name), bytes).unwrap();
        giving.allow_of_job(id_of_bytes(bytes).unwrap(), OfJob { work: work.clone(), name: format!("out/{name}"), bytes: bytes.len() as u64 });
    }
    let ids = vec![id_of_bytes(b"made").unwrap(), id_of_bytes(&large).unwrap()];
    assert!(giving.load(ids.clone()).unwrap().load.missing.is_empty(), "the control");
    fs::rename(work.join("out"), work.join("old")).unwrap();
    std::os::unix::fs::symlink(&home, work.join("out")).unwrap();
    let mut missing = giving.load(ids.clone()).unwrap().load.missing.clone();
    missing.sort_unstable();
    let mut all = ids;
    all.sort_unstable();
    assert_eq!(missing, all);
}
