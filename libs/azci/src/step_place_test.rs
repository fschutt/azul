//! The restore moves files through open folders: new folders, a replaced file, and a link on the way.

use super::*;
use crate::scratch::Scratch;
use std::fs;

fn folder(name: &str) -> Scratch {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../target/place-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&folder);
    fs::create_dir_all(&folder).unwrap();
    Scratch::new(folder.canonicalize().unwrap())
}

#[test]
fn a_file_goes_into_new_and_old_folders_and_replaces_the_file_that_was_there() {
    let base = folder("plain");
    let (root, from) = (base.join("root"), base.join("from"));
    fs::create_dir_all(root.join("gen")).unwrap();
    fs::write(&from, b"one").unwrap();
    place_below(&root, "gen/deep/out.txt", &from).unwrap();
    assert_eq!(fs::read(root.join("gen/deep/out.txt")).unwrap(), b"one");
    fs::write(&from, b"two").unwrap();
    place_below(&root, "gen/deep/out.txt", &from).unwrap();
    assert_eq!(fs::read(root.join("gen/deep/out.txt")).unwrap(), b"two");
    assert!(!from.exists());
}

#[test]
fn a_path_with_a_part_that_is_no_plain_name_or_too_many_parts_is_refused() {
    let base = folder("names");
    let from = base.join("from");
    fs::write(&from, b"x").unwrap();
    for bad in ["../out", "/out", "./out", ""] {
        assert!(place_below(&base, bad, &from).is_err(), "{bad}");
    }
    let long = vec!["d"; MOST_PARTS + 1].join("/");
    assert!(place_below(&base, &long, &from).unwrap_err().contains("more than"));
    assert!(from.exists());
}

#[cfg(unix)]
#[test]
fn a_link_in_the_way_is_refused_and_a_link_at_the_end_is_replaced_not_followed() {
    let base = folder("links");
    let (root, outside, from) = (base.join("root"), base.join("outside"), base.join("from"));
    fs::create_dir_all(root.join("gen")).unwrap();
    fs::create_dir_all(&outside).unwrap();
    fs::write(&from, b"data").unwrap();
    std::os::unix::fs::symlink(&outside, root.join("gen/sub")).unwrap();
    let why = place_below(&root, "gen/sub/out.txt", &from).unwrap_err();
    assert!(why.contains("symbolic link"), "{why}");
    assert!(fs::read_dir(&outside).unwrap().next().is_none(), "the file went below the link");
    assert!(from.exists());
    // a file where a folder belongs is refused too
    fs::write(root.join("gen/file"), b"f").unwrap();
    assert!(place_below(&root, "gen/file/out.txt", &from).is_err());
    // a link at the last part is replaced, and the folder it names stays as it was
    let target = outside.join("kept.txt");
    fs::write(&target, b"kept").unwrap();
    std::os::unix::fs::symlink(&target, root.join("gen/out.txt")).unwrap();
    place_below(&root, "gen/out.txt", &from).unwrap();
    assert_eq!(fs::read(&target).unwrap(), b"kept");
    assert_eq!(fs::read(root.join("gen/out.txt")).unwrap(), b"data");
    assert!(!fs::symlink_metadata(root.join("gen/out.txt")).unwrap().file_type().is_symlink());
}

#[cfg(unix)]
#[test]
fn a_copy_makes_folders_files_and_links_below_the_root_and_keeps_the_mode() {
    use std::os::unix::fs::PermissionsExt;
    let base = folder("copy");
    let (root, staging) = (base.join("root"), base.join("staging"));
    fs::create_dir_all(&root).unwrap();
    fs::create_dir_all(staging.join("gen/empty")).unwrap();
    fs::write(staging.join("gen/run.sh"), b"#!/bin/sh\n").unwrap();
    fs::set_permissions(staging.join("gen/run.sh"), fs::Permissions::from_mode(0o755)).unwrap();
    std::os::unix::fs::symlink("run.sh", staging.join("gen/alias")).unwrap();
    for rel in ["gen", "gen/empty", "gen/run.sh", "gen/alias"] {
        copy_below(&root, rel, &staging.join(rel)).unwrap();
    }
    assert!(root.join("gen/empty").is_dir());
    assert_eq!(fs::read(root.join("gen/run.sh")).unwrap(), b"#!/bin/sh\n");
    assert_eq!(fs::metadata(root.join("gen/run.sh")).unwrap().permissions().mode() & 0o777, 0o755);
    assert_eq!(fs::read_link(root.join("gen/alias")).unwrap(), Path::new("run.sh"));
    // a second copy replaces the file, and no temporary file stays
    fs::write(staging.join("gen/run.sh"), b"two").unwrap();
    copy_below(&root, "gen/run.sh", &staging.join("gen/run.sh")).unwrap();
    assert_eq!(fs::read(root.join("gen/run.sh")).unwrap(), b"two");
    let names: Vec<String> = fs::read_dir(root.join("gen")).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
    assert!(names.iter().all(|n| !n.starts_with(".azci-copy-")), "{names:?}");
    assert!(staging.join("gen/run.sh").exists());
}

#[cfg(unix)]
#[test]
fn a_copy_through_a_link_in_the_way_is_refused_and_a_link_at_the_end_is_replaced() {
    let base = folder("copy-links");
    let (root, outside, staging) = (base.join("root"), base.join("outside"), base.join("staging"));
    fs::create_dir_all(root.join("gen")).unwrap();
    fs::create_dir_all(&outside).unwrap();
    fs::create_dir_all(staging.join("sub")).unwrap();
    fs::write(staging.join("sub/out.txt"), b"data").unwrap();
    std::os::unix::fs::symlink(&outside, root.join("sub")).unwrap();
    let why = copy_below(&root, "sub/out.txt", &staging.join("sub/out.txt")).unwrap_err();
    assert!(why.contains("symbolic link"), "{why}");
    let why = copy_below(&root, "sub", &staging.join("sub")).unwrap_err();
    assert!(why.contains("symbolic link"), "{why}");
    assert!(fs::read_dir(&outside).unwrap().next().is_none(), "the copy went below the link");
    // a link at the last part of a file is replaced by the file
    let target = outside.join("kept.txt");
    fs::write(&target, b"kept").unwrap();
    std::os::unix::fs::symlink(&target, root.join("gen/out.txt")).unwrap();
    fs::write(staging.join("out.txt"), b"data").unwrap();
    copy_below(&root, "gen/out.txt", &staging.join("out.txt")).unwrap();
    assert_eq!(fs::read(&target).unwrap(), b"kept");
    assert_eq!(fs::read(root.join("gen/out.txt")).unwrap(), b"data");
}

#[cfg(unix)]
#[test]
fn a_stream_is_written_below_the_folder_and_never_through_a_link() {
    let base = folder("stream");
    let (root, outside) = (base.join("root"), base.join("outside"));
    fs::create_dir_all(&root).unwrap();
    fs::create_dir_all(&outside).unwrap();
    fs::write(outside.join("s.sh"), "theirs").unwrap();
    stream_below(&root, ".job/s.sh", &mut "one".as_bytes(), 0o644).unwrap();
    assert_eq!(fs::read(root.join(".job/s.sh")).unwrap(), b"one");
    // a link in the place of the file is replaced, a link in the place of a folder is refused
    fs::remove_file(root.join(".job/s.sh")).unwrap();
    std::os::unix::fs::symlink(outside.join("s.sh"), root.join(".job/s.sh")).unwrap();
    stream_below(&root, ".job/s.sh", &mut "two".as_bytes(), 0o644).unwrap();
    assert_eq!(fs::read(root.join(".job/s.sh")).unwrap(), b"two");
    fs::remove_dir_all(root.join(".job")).unwrap();
    std::os::unix::fs::symlink(&outside, root.join(".job")).unwrap();
    assert!(stream_below(&root, ".job/s.sh", &mut "three".as_bytes(), 0o644).is_err());
    assert_eq!(fs::read(outside.join("s.sh")).unwrap(), b"theirs");
    assert_eq!(link_on_the_way(&root, "./.job/s.sh"), Some(root.join(".job")));
    assert_eq!(link_on_the_way(&root, "none/s.sh"), None);
}

#[test]
fn two_paths_are_joined_to_a_plain_one() {
    assert_eq!(joined(".", "a/b"), "a/b");
    assert_eq!(joined("./got/", "app"), "got/app");
    assert_eq!(joined("", "."), "");
}
