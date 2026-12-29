use std::fs;

use super::*;
use crate::hostile::{write, Bed};

#[test]
fn a_name_is_one_step_and_no_way() {
    let bed = Bed::new();
    write(&bed.path(), "in/a", "text");
    write(&bed.path(), "secret", "text");
    let folder = Folder::open(&bed.path().join("in")).unwrap();
    assert_eq!(folder.text("a", 10), Ok(Some("text".to_string())));
    assert_eq!(folder.text("b", 10), Ok(None));
    for name in ["..", ".", "", "../secret", "/etc/hosts", "a/b"] {
        assert!(folder.file(name).is_err() && folder.folder(name).is_err() && folder.is(name).is_err(), "{name:?}");
    }
}

#[test]
fn a_file_is_read_up_to_its_limit() {
    let bed = Bed::new();
    write(&bed.path(), "a", "12345");
    let folder = Folder::open(&bed.path()).unwrap();
    assert_eq!(folder.bytes("a", 5).unwrap(), b"12345");
    assert_eq!(folder.bytes("a", 4), Err(Fault::TooLarge { at: bed.path().join("a"), most: 4 }));
    for name in ["b", "c"] {
        write(&bed.path(), name, "");
    }
    // with `home`
    assert_eq!(folder.names(4).unwrap().len(), 4);
    assert_eq!(folder.names(3), Err(Fault::TooMany { at: bed.path(), most: 3 }));
}

#[test]
fn a_folder_is_no_file_and_a_file_no_folder() {
    let bed = Bed::new();
    write(&bed.path(), "a", "");
    let folder = Folder::open(&bed.path()).unwrap();
    assert!(matches!(folder.folder("a"), Err(Fault::OtherKind { wanted: "folder", .. })));
    assert!(matches!(folder.file("home"), Err(Fault::OtherKind { wanted: "file", .. })));
    assert!(matches!(folder.folder("none"), Err(Fault::Missing(_))));
    assert!(matches!(Folder::open(&bed.path().join("none")), Err(Fault::Missing(_))));
}

#[cfg(unix)]
#[test]
fn a_link_is_not_followed_and_a_pipe_keeps_nobody_waiting() {
    let bed = Bed::new();
    write(&bed.path(), "secret/key", "text");
    let folder = Folder::open(&bed.folder("in")).unwrap();
    std::os::unix::fs::symlink("../secret", bed.path().join("in/folder")).unwrap();
    std::os::unix::fs::symlink("../secret/key", bed.path().join("in/file")).unwrap();
    assert_eq!(folder.is("folder"), Ok(Some(Is::Link)));
    assert_eq!(folder.folder("folder").map(|_| ()), Err(Fault::Link(bed.path().join("in/folder"))));
    assert_eq!(folder.text("file", 10), Err(Fault::Link(bed.path().join("in/file"))));
    let pipe = bed.path().join("in/pipe");
    assert!(std::process::Command::new("mkfifo").arg(&pipe).status().unwrap().success());
    assert_eq!(folder.is("pipe"), Ok(Some(Is::Other)));
    assert!(matches!(folder.text("pipe", 10), Err(Fault::OtherKind { .. })));
}

#[cfg(unix)]
#[test]
fn a_folder_that_was_moved_away_stays_the_open_one() {
    let bed = Bed::new();
    write(&bed.path(), "a/b/file", "ours");
    write(&bed.path(), "other/b/file", "theirs");
    let folder = Folder::open(&bed.path().join("a")).unwrap();
    fs::rename(bed.path().join("a"), bed.path().join("old")).unwrap();
    std::os::unix::fs::symlink("other", bed.path().join("a")).unwrap();
    assert_eq!(folder.folder("b").unwrap().text("file", 10), Ok(Some("ours".to_string())));
}
