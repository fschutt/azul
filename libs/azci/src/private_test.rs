//! Folders and files that only this user opens.
#![cfg(unix)]

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use super::*;
use crate::job::{Spec, Store};

fn folder(name: &str) -> PathBuf {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../target/azci-private-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&folder);
    folder
}

fn mode_of(path: &Path) -> u32 {
    fs::metadata(path).unwrap().permissions().mode() & 0o7777
}

fn set_mode(path: &Path, mode: u32) {
    fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
}

#[test]
fn a_new_store_folder_has_mode_0700_and_so_have_the_folders_made_above_it() {
    let root = folder("new").join("above/store");
    open_root(&root).unwrap();
    assert_eq!(mode_of(&root), 0o700);
    assert_eq!(mode_of(root.parent().unwrap()), 0o700);
}

#[test]
fn a_folder_that_others_can_read_is_closed_and_its_files_stay() {
    let root = folder("readable");
    fs::create_dir_all(&root).unwrap();
    fs::write(root.join("kept"), "text").unwrap();
    set_mode(&root, 0o755);
    open_root(&root).unwrap();
    assert_eq!(mode_of(&root), 0o700);
    assert_eq!(fs::read_to_string(root.join("kept")).unwrap(), "text");
}

#[test]
fn a_folder_that_others_can_write_in_is_refused_with_its_name_and_mode() {
    for mode in [0o777, 0o775, 0o757, 0o722] {
        let root = folder(&format!("writable{mode:o}"));
        fs::create_dir_all(&root).unwrap();
        set_mode(&root, mode);
        let why = open_root(&root).unwrap_err();
        assert!(why.starts_with(&format!("{}: the folder has mode {mode:04o}", root.display())), "{why}");
        assert!(why.ends_with(&format!("chmod 700 {}", root.display())), "{why}");
        assert_eq!(mode_of(&root), mode, "a refused folder is left as it is");
    }
}

#[test]
fn a_file_is_made_with_mode_0600_and_an_existing_file_keeps_its_mode() {
    let root = folder("files");
    fs::create_dir_all(&root).unwrap();
    write(&root.join("written"), "a").unwrap();
    create(&root.join("created")).unwrap();
    append(&root.join("appended")).unwrap();
    for name in ["written", "created", "appended"] {
        assert_eq!(mode_of(&root.join(name)), 0o600, "{name}");
    }
    fs::write(root.join("old"), "x").unwrap();
    set_mode(&root.join("old"), 0o640);
    write(&root.join("old"), "y").unwrap();
    assert_eq!(mode_of(&root.join("old")), 0o640);
    assert_eq!(fs::read_to_string(root.join("old")).unwrap(), "y");
}

#[test]
fn a_job_of_a_new_store_is_made_with_mode_0700_for_the_folders_and_0600_for_the_files() {
    let root = folder("job");
    let store = Store::open_at(root.clone()).unwrap();
    assert_eq!(mode_of(&root), 0o700);
    let job = store.create(&Spec::default()).unwrap();
    assert_eq!(mode_of(&root.join("jobs")), 0o700);
    for name in ["spec", "queued", "made", "log", "state"] {
        assert_eq!(mode_of(&job.dir.join(name)), 0o600, "{name}");
    }
    assert_eq!(mode_of(&job.log_path()), 0o600);
}

#[test]
fn a_store_with_mode_0777_gives_a_named_refusal() {
    let root = folder("refusal");
    fs::create_dir_all(&root).unwrap();
    set_mode(&root, 0o777);
    let why = Store::open_at(root.clone()).unwrap_err();
    assert!(why.contains(&root.display().to_string()) && why.contains("mode 0777"), "{why}");
}
