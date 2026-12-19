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
