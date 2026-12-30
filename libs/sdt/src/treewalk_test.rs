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
    let tree = walk(dir.path(), WalkLimits { max_files: 2, max_folders: 10, max_file_bytes: 2, max_depth: 2, not_entered: &[] }).unwrap();
    assert!(tree.capped);
    assert_eq!(tree.files.len(), 2);
    assert_eq!(tree.read("b").unwrap(), b"22");
    let tree = walk(dir.path(), WalkLimits { max_files: 10, max_folders: 10, max_file_bytes: 2, max_depth: 2, not_entered: &[] }).unwrap();
    assert!(tree.read("c").is_none(), "3 bytes are over the cap of 2");
    assert!(tree.skipped.iter().any(|(path, _)| path == "d/e/f"));
    assert_eq!(WalkLimits { max_files: usize::MAX, max_folders: 0, max_file_bytes: 0, max_depth: 0, not_entered: &[] }.capped(), WalkLimits { max_files: HARD_WALK.max_files, max_folders: 1, max_file_bytes: 1, max_depth: 1, not_entered: &[] });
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

/// 200,000 folders on a network disk are not listed to the end, and what lies at the top is known all the same.
#[test]
fn a_walk_ends_at_its_cap_of_folders_and_has_the_files_of_the_top() {
    let dir = fixture("pkg-walk-folders", &[("d0/a.txt", "a"), ("d1/a.txt", "a"), ("d2/a.txt", "a"), ("d3/a.txt", "a"), ("d4/a.txt", "a"), ("d5/a.txt", "a"), ("z.html", "z")]);
    let all = walk(dir.path(), DEFAULT_WALK).unwrap();
    assert_eq!((all.files.len(), all.capped), (7, false));
    let some = walk(dir.path(), WalkLimits { max_folders: 3, ..DEFAULT_WALK }).unwrap();
    assert_eq!((some.files.iter().map(|file| file.path.as_str()).collect::<Vec<_>>(), some.capped), (vec!["d0/a.txt", "d1/a.txt", "z.html"], true));
    let exact = walk(dir.path(), WalkLimits { max_folders: 7, ..DEFAULT_WALK }).unwrap();
    assert!(!exact.capped, "the cap is the most that are listed");
}

#[cfg(unix)]
#[test]
fn a_name_with_a_control_character_is_left_out_and_shown() {
    let dir = fixture("pkg-walk-control", &[("a.php", "a"), ("b\n\u{1b}[2J.php", "b"), ("c\u{7}/d.php", "d")]);
    let tree = walk(dir.path(), DEFAULT_WALK).unwrap();
    assert_eq!(tree.files.iter().map(|file| file.path.as_str()).collect::<Vec<_>>(), ["a.php"]);
    assert_eq!(tree.skipped, [("b\\u{a}\\u{1b}[2J.php".to_string(), "a control character in the name"), ("c\\u{7}".to_string(), "a control character in the name")]);
}

/// Somebody who may write in the repository puts a link in the place of a file while it is packaged: what it leads to is not read as a file of the site.
#[cfg(unix)]
#[test]
fn a_file_that_became_a_link_after_the_walk_is_not_read() {
    let dir = fixture("pkg-walk-swap", &[("a.php", "a"), ("b.php", "b")]);
    let elsewhere = fixture("pkg-walk-elsewhere", &[("key", "secret")]);
    let tree = walk(dir.path(), DEFAULT_WALK).unwrap();
    fs::remove_file(dir.path().join("a.php")).unwrap();
    std::os::unix::fs::symlink(elsewhere.path().join("key"), dir.path().join("a.php")).unwrap();
    assert!(tree.open("a.php").is_none() && tree.read("a.php").is_none());
    assert_eq!(tree.read("b.php").unwrap(), b"b");
}
