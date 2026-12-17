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
fn a_folder_that_others_can_read_keeps_its_mode_and_its_files() {
    let root = folder("readable");
    fs::create_dir_all(&root).unwrap();
    fs::write(root.join("kept"), "text").unwrap();
    set_mode(&root, 0o755);
    open_root(&root).unwrap();
    assert_eq!(mode_of(&root), 0o755, "the mode of a folder that is checked stays as it is");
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

#[test]
fn every_refusal_is_one_line_with_its_own_chmod_command() {
    let (first, second, fine) = (folder("lines-a"), folder("lines-b"), folder("lines-c"));
    for (path, mode) in [(&first, 0o775), (&second, 0o777), (&fine, 0o700)] {
        fs::create_dir_all(path).unwrap();
        set_mode(path, mode);
    }
    for told in [open_all(&[&first, &fine, &second]).unwrap_err(), check_all(&[&first, &fine, &second]).unwrap_err()] {
        println!("{told}");
        let lines: Vec<&str> = told.lines().collect();
        assert_eq!(lines.len(), 2, "{told}");
        assert!(lines[0].starts_with(&first.display().to_string()) && lines[0].ends_with(&format!("chmod 700 {}", first.display())), "{told}");
        assert!(lines[1].starts_with(&second.display().to_string()) && lines[1].ends_with(&format!("chmod 700 {}", second.display())), "{told}");
    }
    assert!(open_all(&[&fine]).is_ok());
}

#[test]
fn a_check_leaves_every_folder_as_it_is_and_a_missing_folder_passes_it() {
    let missing = folder("missing");
    check_root(&missing).unwrap();
    check_all(&[&missing]).unwrap();
    assert!(!missing.exists(), "a check leaves a missing folder missing");
    let readable = folder("check-readable");
    fs::create_dir_all(&readable).unwrap();
    set_mode(&readable, 0o755);
    check_root(&readable).unwrap();
    assert_eq!(mode_of(&readable), 0o755);
}

#[test]
fn a_link_where_the_folder_belongs_is_refused_by_its_name() {
    let real = folder("link-real");
    fs::create_dir_all(&real).unwrap();
    set_mode(&real, 0o700);
    let link = folder("link-name");
    std::os::unix::fs::symlink(&real, &link).unwrap();
    for why in [check_root(&link).unwrap_err(), open_root(&link).unwrap_err()] {
        assert!(why.starts_with(&format!("{}: a link stands where the folder belongs", link.display())), "{why}");
    }
    assert!(check_root(&real).is_ok());
    let file = folder("link-file");
    fs::write(&file, "a file").unwrap();
    assert!(check_root(&file).unwrap_err().starts_with(&file.display().to_string()));
}

#[test]
fn the_mode_that_is_read_is_the_mode_of_the_open_folder() {
    // a folder that is opened is the one that is judged, so a later change of the name leaves what was read as it was
    let root = folder("handle");
    fs::create_dir_all(&root).unwrap();
    set_mode(&root, 0o770);
    let why = check_root(&root).unwrap_err();
    assert!(why.contains("mode 0770"), "{why}");
    set_mode(&root, 0o700);
    assert!(check_root(&root).is_ok());
}

#[test]
fn files_and_folders_are_made_with_0600_and_0700_whatever_the_umask_of_the_user_was() {
    let root = folder("umask");
    fs::create_dir_all(&root).unwrap();
    for original in [0o000, 0o077, 0o022, 0o002] {
        // SAFETY: umask sets the mask of this process; the old mask is put back below.
        let saved = unsafe { libc::umask(original) };
        let was = close_umask();
        assert_eq!(was, u32::from(original), "close_umask answers the mask the user had");
        let (file, dir, mine) = (root.join(format!("file{original:o}")), root.join(format!("dir{original:o}")), root.join(format!("mine{original:o}")));
        fs::write(&file, "plain std").unwrap();
        fs::create_dir(&dir).unwrap();
        write(&mine, "private").unwrap();
        // SAFETY: as above.
        unsafe { libc::umask(saved) };
        assert_eq!(mode_of(&file), 0o600, "umask {original:03o}: a file of std");
        assert_eq!(mode_of(&dir), 0o700, "umask {original:03o}: a folder of std");
        assert_eq!(mode_of(&mine), 0o600, "umask {original:03o}: a file of private");
    }
}

#[test]
fn the_umask_of_the_user_is_the_variable_of_an_azci_that_started_this_one_else_the_umask_the_process_had() {
    assert_eq!(user_umask(Some("027"), 0o077), 0o027);
    assert_eq!(user_umask(Some(" 022\n"), 0o077), 0o022);
    assert_eq!(user_umask(Some("1777"), 0o002), 0o002);
    assert_eq!(user_umask(Some("words"), 0o002), 0o002);
    assert_eq!(user_umask(None, 0o022), 0o022);
}

#[test]
fn a_program_that_does_the_work_of_the_user_gets_the_umask_of_the_user_back() {
    for (text, shows) in [("027", "0027"), ("000", "0000"), ("077", "0077")] {
        let mut command = std::process::Command::new("sh");
        command.arg("-c").arg("umask");
        like_the_user_from(&mut command, Some(text));
        let out = command.output().unwrap();
        assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), shows, "the umask in the program for {text}");
    }
}
