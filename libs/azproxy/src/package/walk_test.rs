use std::fs;

use azul_storage::testing::TempDir;

use super::*;

/// Writes `files` (path, text) under a new folder.
pub(crate) fn fixture(what: &str, files: &[(&str, &str)]) -> TempDir {
    let dir = TempDir::new(what);
    for (path, text) in files {
        let at = dir.path().join(path);
        fs::create_dir_all(at.parent().unwrap()).unwrap();
        fs::write(at, text).unwrap();
    }
    dir
}

#[test]
fn the_walk_lists_files_sorted_and_leaves_out_git_and_its_own_folder() {
    let dir = fixture("pkg-walk", &[("index.php", "<?php echo 1;"), ("css/a.css", "a{}"), (".git/config", "[core]"), ("lib/.git/HEAD", "x"), (".azproxy/azproxy.json", "x"), ("sub/.azproxy/kept", "x")]);
    let tree = walk(dir.path(), WalkLimits::default()).unwrap();
    let paths: Vec<&str> = tree.files.iter().map(|file| file.path.as_str()).collect();
    assert_eq!(paths, ["css/a.css", "index.php", "sub/.azproxy/kept"]);
    assert!(tree.has("css/a.css") && !tree.has("css"));
    assert!(tree.has_dir("css") && !tree.has_dir("cs"));
    assert_eq!(tree.read("css/a.css").unwrap(), b"a{}");
    assert_eq!(tree.ending(".php", &[]).count(), 1);
    assert_eq!(tree.ending(".php", &["index"]).count(), 0);
}

#[cfg(unix)]
#[test]
fn a_link_is_listed_as_left_out_and_never_followed() {
    let dir = fixture("pkg-walk-link", &[("a.txt", "a")]);
    std::os::unix::fs::symlink("/etc", dir.path().join("etc")).unwrap();
    std::os::unix::fs::symlink(dir.path().join("a.txt"), dir.path().join("b.txt")).unwrap();
    let tree = walk(dir.path(), WalkLimits::default()).unwrap();
    assert_eq!(tree.files.len(), 1);
    assert_eq!(tree.skipped.len(), 2);
    assert!(tree.skipped.iter().all(|(_, why)| why.contains("link")));
}

#[test]
fn the_caps_stop_the_walk_and_a_large_file_is_not_read() {
    let dir = fixture("pkg-walk-cap", &[("a", "1"), ("b", "22"), ("c", "333"), ("d/e/f/g", "x")]);
    let tree = walk(dir.path(), WalkLimits { max_files: 2, max_file_bytes: 2, max_depth: 2, not_entered: &[] }).unwrap();
    assert!(tree.capped);
    assert_eq!(tree.files.len(), 2);
    assert_eq!(tree.read("b").unwrap(), b"22");
    let tree = walk(dir.path(), WalkLimits { max_files: 10, max_file_bytes: 2, max_depth: 2, not_entered: &[] }).unwrap();
    assert!(tree.read("c").is_none(), "3 bytes are over the cap of 2");
    assert!(tree.skipped.iter().any(|(path, _)| path == "d/e/f"));
    assert_eq!(WalkLimits { max_files: usize::MAX, max_file_bytes: 0, max_depth: 0, not_entered: &[] }.capped(), WalkLimits { max_files: HARD_WALK.max_files, max_file_bytes: 1, max_depth: 1, not_entered: &[] });
}

#[test]
fn paths_join_and_never_leave_the_root() {
    assert_eq!(parent("a/b/c.php"), "a/b");
    assert_eq!(parent("c.php"), "");
    assert_eq!(join("php/crm", "core/init.php").unwrap(), "php/crm/core/init.php");
    assert_eq!(join("php/crm", "../x.php").unwrap(), "php/x.php");
    assert_eq!(join("php", "./a/./b").unwrap(), "php/a/b");
    assert_eq!(join("php", "/abs.php").unwrap(), "abs.php");
    assert!(join("", "../etc/passwd").is_none());
}

#[test]
fn the_look_at_a_folder_leaves_the_packages_of_a_tool_out_at_any_depth() {
    let dir = fixture("pkg-walk-look", &[("package.json", "{}"), ("node_modules/astro/package.json", "{}"), ("web/node_modules/a/b.js", "x"), ("web/package.json", "{}"), ("vendor/a.php", "x")]);
    let tree = walk(dir.path(), LOOK_WALK).unwrap();
    let paths: Vec<&str> = tree.files.iter().map(|file| file.path.as_str()).collect();
    assert_eq!(paths, ["package.json", "web/package.json"]);
}
