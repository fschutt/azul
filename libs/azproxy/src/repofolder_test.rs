//! A repository brings links, and what they lead to stays as it was.

use std::{
    fs,
    os::unix::fs::{symlink, MetadataExt, PermissionsExt},
    path::Path,
};

use azul_storage::testing::TempDir;

use super::*;

/// `repo`, the folder of the site, and `ann`, a folder of the person with the file `own`.
fn world(what: &str) -> (TempDir, RepoFolder) {
    let dir = TempDir::new(what);
    for name in ["repo", "ann"] {
        fs::create_dir(dir.path().join(name)).unwrap();
    }
    fs::write(dir.path().join("ann/own"), "of Ann").unwrap();
    let repo = RepoFolder::open(&dir.path().join("repo")).unwrap();
    (dir, repo)
}

fn names(folder: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(folder).unwrap().map(|entry| entry.unwrap().file_name().into_string().unwrap()).collect();
    names.sort();
    names
}

#[track_caller]
fn ann_is_as_she_was(dir: &TempDir) {
    assert_eq!(names(&dir.path().join("ann")), ["own"]);
    assert_eq!(fs::read_to_string(dir.path().join("ann/own")).unwrap(), "of Ann");
}

#[test]
fn a_link_in_the_place_of_a_folder_ends_every_step_and_is_named() {
    let (dir, repo) = world("repofolder-way");
    symlink(dir.path().join("ann"), dir.path().join("repo/out")).unwrap();
    fs::write(dir.path().join("repo/mine"), "x").unwrap();
    let failures = [
        repo.folder("out").unwrap_err(),
        repo.folder("out/new").unwrap_err(),
        repo.write("out/own", b"x", Readers::Everybody).unwrap_err(),
        repo.write_new("out/new", b"x").unwrap_err(),
        repo.read("out/own").unwrap_err(),
        repo.kind("out/own").unwrap_err(),
        repo.clear("out/own").unwrap_err(),
        repo.copy(&repo, "mine", "out/own").unwrap_err(),
        repo.copy(&repo, "out/own", "mine").unwrap_err(),
    ];
    for failure in failures {
        assert_eq!((failure.exit, failure.code.as_str()), (exit::REFUSED, "folder-link"), "{}", failure.message);
        assert!(failure.message.starts_with(&format!("{} is a link", dir.path().join("repo/out").display())) && failure.message.lines().count() == 1, "{}", failure.message);
    }
    ann_is_as_she_was(&dir);
}

#[test]
fn a_link_with_the_name_of_a_file_is_replaced_or_removed() {
    let (dir, repo) = world("repofolder-file");
    let own = dir.path().join("ann/own");
    for name in ["written", "copied", "removed", "read", "new"] {
        symlink(&own, dir.path().join("repo").join(name)).unwrap();
    }
    symlink(dir.path().join("ann"), dir.path().join("repo/folder")).unwrap();
    fs::write(dir.path().join("repo/source"), "source").unwrap();
    assert_eq!(repo.read("read").unwrap_err().code, "folder-link", "the text of another file is not read either");
    assert_eq!(repo.copy(&repo, "read", "to").unwrap_err().code, "folder-link");
    assert_eq!(repo.write_new("new", b"x").unwrap(), Made::WasThere);
    repo.write("written", b"report", Readers::Everybody).unwrap();
    repo.copy(&repo, "source", "copied").unwrap();
    repo.clear("removed").unwrap();
    repo.clear("folder").unwrap();
    assert_eq!((repo.text("written").unwrap().as_deref(), repo.text("copied").unwrap().as_deref()), (Some("report"), Some("source")));
    assert_eq!((repo.kind("removed").unwrap(), repo.kind("folder").unwrap(), repo.kind("new").unwrap()), (None, None, Some(Kind::Link)));
    ann_is_as_she_was(&dir);
}

/// A second name of a file of the person (a hard link) is no link that can be seen. The new file is another one.
#[test]
fn a_second_name_of_a_file_is_not_written_through() {
    let (dir, repo) = world("repofolder-hard");
    fs::hard_link(dir.path().join("ann/own"), dir.path().join("repo/report.txt")).unwrap();
    repo.write("report.txt", b"report", Readers::Everybody).unwrap();
    assert_eq!(fs::metadata(dir.path().join("repo/report.txt")).unwrap().nlink(), 1);
    ann_is_as_she_was(&dir);
}

#[test]
fn a_file_is_written_whole_with_the_rights_that_were_asked_for() {
    let (dir, repo) = world("repofolder-write");
    repo.write("a/b/c.txt", b"one", Readers::Everybody).unwrap();
    repo.write("a/b/c.txt", b"two", Readers::Owner).unwrap();
    assert_eq!(repo.read("a/b/c.txt").unwrap().unwrap(), b"two");
    assert_eq!(fs::metadata(dir.path().join("repo/a/b/c.txt")).unwrap().permissions().mode() & 0o777, 0o600);
    assert_eq!(names(&dir.path().join("repo/a/b")), ["c.txt"], "no part of a file is left");
    assert_eq!(repo.write_new("a/new", b"x").unwrap(), Made::New);
    assert_eq!(repo.write_new("a/new", b"y").unwrap(), Made::WasThere);
    assert_eq!(repo.text("a/new").unwrap().as_deref(), Some("x"));
    assert_eq!((repo.read("nothing").unwrap(), repo.kind("a").unwrap()), (None, Some(Kind::Dir)));
    fs::set_permissions(dir.path().join("repo/a/new"), fs::Permissions::from_mode(0o755)).unwrap();
    repo.copy(&repo, "a/new", "b/run").unwrap();
    assert_eq!(fs::metadata(dir.path().join("repo/b/run")).unwrap().permissions().mode() & 0o777, 0o755);
    repo.clear("a").unwrap();
    repo.clear("a").unwrap();
    assert_eq!(names(&dir.path().join("repo")), ["b"]);
    for name in ["../x", "/x", "", "a/../../x", ".git/config", "a/.GIT/hooks/x"] {
        assert_eq!(repo.write(name, b"x", Readers::Everybody).unwrap_err().code, "folder-name", "{name}");
    }
}

#[test]
fn a_folder_that_the_person_reached_by_a_link_of_their_own_is_fine() {
    let (dir, _) = world("repofolder-chosen");
    symlink(dir.path().join("repo"), dir.path().join("site")).unwrap();
    RepoFolder::open(&dir.path().join("site")).unwrap().write("a", b"x", Readers::Everybody).unwrap();
    assert_eq!(names(&dir.path().join("repo")), ["a"]);
}

/// `azproxy package` works in folders that others filled. A call that takes a path would go through their links, so its code has none for writing;
/// what is the person's own (the keys, the clean-up files) lies in the folder of azproxy and is written by `perm::write_file`.
#[test]
fn the_package_command_has_no_other_way_to_write() {
    let calls = ["fs::write(", "fs::copy(", "fs::rename(", "create_dir", "remove_dir", "remove_file", "File::create", "OpenOptions"];
    let mut found = Vec::new();
    for entry in fs::read_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("src/package")).unwrap() {
        let path = entry.unwrap().path();
        let name = path.file_name().unwrap().to_str().unwrap().to_string();
        if !name.ends_with(".rs") || name.ends_with("_test.rs") {
            continue;
        }
        let text = fs::read_to_string(&path).unwrap();
        let code = text.split("#[cfg(test)]").next().unwrap();
        found.extend(code.lines().filter(|line| calls.iter().any(|call| line.contains(call)) && !line.contains("home.dir()")).map(|line| format!("{name}: {}", line.trim())));
    }
    assert!(found.is_empty(), "write through RepoFolder: {found:#?}");
}
