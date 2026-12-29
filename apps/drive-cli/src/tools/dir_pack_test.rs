//! Which file a name leads to: the disk and the number of the file on it, together.

use std::{fs, path::Path};

use super::{check_opened, hash_file, same_file_state, unchanged};
use crate::{
    testdir::TestDir,
    tools::{
        dir_list::{Entry, Kind, Name},
        dir_scan::describe,
    },
};

/// What a scan writes down for the file at `path`.
fn scanned(path: &Path) -> Entry {
    let mut entry = Entry::new(Name::default(), Kind::File);
    describe(&mut entry, &fs::symlink_metadata(path).unwrap());
    entry
}

/// The entry of a file with the same number, size and times on another disk.
fn on_another_disk(entry: &Entry) -> Entry {
    let mut other = entry.clone();
    other.disk += 1;
    other
}

#[test]
fn a_file_with_the_same_number_on_another_disk_is_another_file() {
    let dir = TestDir::new("same-number");
    let path = dir.join("file");
    fs::write(&path, "content").unwrap();
    let mut entry = scanned(&path);
    assert!(entry.disk != 0 && entry.inode != 0);
    let other = on_another_disk(&entry);

    assert!(hash_file(&path, &entry).is_some());
    assert_eq!(hash_file(&path, &other), None, "it is not the file the scan saw");
    assert!(same_file_state(&entry, &entry.clone()) && !same_file_state(&entry, &other));
    entry.sha256 = "00".repeat(32);
    assert!(unchanged(&scanned(&path), &entry));
    entry.disk += 1;
    assert!(!unchanged(&scanned(&path), &entry), "the content is compared, as for every file with new times");
}

/// A folder of the backup became a link while the backup ran, and the file behind it is on another disk under the same number.
#[test]
fn a_folder_that_became_a_link_to_another_disk_is_seen() {
    let dir = TestDir::new("other-disk");
    // the folder for the temporary files can be a link itself
    let root = fs::canonicalize(dir.join(".")).unwrap();
    fs::create_dir(root.join("real")).unwrap();
    fs::write(root.join("real/file"), "content").unwrap();
    std::os::unix::fs::symlink(root.join("real"), root.join("link")).unwrap();
    let opened = fs::metadata(root.join("link/file")).unwrap();
    let same = scanned(&root.join("real/file"));
    let other = on_another_disk(&same);

    assert!(check_opened(&same, &root.join("link/file"), &opened).is_ok(), "the very file the scan saw");
    assert!(check_opened(&other, &root.join("link/file"), &opened).is_err(), "another file, by way of the link");
    assert!(check_opened(&other, &root.join("real/file"), &opened).is_ok(), "a new file in the same folder is read");
}
