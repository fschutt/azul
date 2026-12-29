use std::fs;

use super::*;
use crate::{
    git::Format,
    git_made::{init, Made},
    git_wire::tests::{commit, git, word, Bed},
};

fn id(text: &str) -> Id {
    Id::read(text).unwrap()
}

/// Brings `dir` to a commit of the clone as `own_lane.rs` does: a new repository each time, and the index kept beside the folder.
fn again(clone: &Path, dir: &Path, commit: &str) -> Vec<PathBuf> {
    fs::create_dir_all(dir).unwrap();
    let list = dir.with_extension("index");
    let last = dir.join(".git").is_dir().then_some(list.as_path());
    crate::own_lane::remove_tree(&dir.join(".git")).unwrap();
    let new = init(dir, Made::ForFiles, Format::Sha1).unwrap();
    new.lean_on(&clone.join(".git")).unwrap();
    let kept = bring(&new, dir, id(commit), last, &|path| path.ends_with("target")).unwrap();
    fs::copy(dir.join(".git/index"), &list).unwrap();
    kept
}

fn time(at: &Path) -> std::time::SystemTime {
    fs::symlink_metadata(at).unwrap().modified().unwrap()
}

#[test]
fn a_folder_that_a_job_has_used_gets_the_files_of_the_commit() {
    let bed = Bed::new("place-used");
    let (clone, dir) = (bed.folder("clone"), bed.0.join("place"));
    let first = commit(&clone, &[("same", "same"), ("changed", "old"), ("sub/deep/a", "a"), ("folder/x", "x"), ("goes", "g")]);
    git(&clone, &["rm", "-q", "goes"], b"");
    let second = commit(&clone, &[("changed", "new"), ("more/y", "y")]);
    assert!(again(&clone, &dir, &first).is_empty());
    assert_eq!(word(&dir, &["status", "--porcelain"]), "");
    let before = time(&dir.join("same"));
    std::thread::sleep(Duration::from_millis(20));
    // what a job leaves
    fs::write(dir.join("sub/deep/a"), "b").unwrap();
    fs::write(dir.join("sub/deep/left"), "left").unwrap();
    fs::remove_dir_all(dir.join("folder")).unwrap();
    fs::write(dir.join("folder"), "a file where a folder was").unwrap();
    fs::create_dir_all(dir.join("own/tree")).unwrap();
    fs::create_dir_all(dir.join("target/x")).unwrap();
    fs::write(dir.join(".gitignore"), "own\n").unwrap();
    assert_eq!(again(&clone, &dir, &second), [PathBuf::from("target")]);
    for (name, text) in [("same", "same"), ("changed", "new"), ("sub/deep/a", "a"), ("folder/x", "x"), ("more/y", "y")] {
        assert_eq!(fs::read_to_string(dir.join(name)).unwrap(), text, "{name}");
    }
    for name in ["goes", "sub/deep/left", "own", ".gitignore"] {
        assert!(!dir.join(name).exists(), "{name}");
    }
    assert_eq!(time(&dir.join("same")), before, "a build tool would take it for a new one");
    assert_eq!(word(&dir, &["rev-parse", "HEAD"]), second);
    assert_eq!(word(&dir, &["status", "--porcelain"]), "?? target/");
}

/// The size and the time that a program can set are those of the commit, and the bytes are not.
#[cfg(unix)]
#[test]
fn a_file_whose_time_was_set_back_is_read() {
    let bed = Bed::new("place-time");
    let (clone, dir) = (bed.folder("clone"), bed.0.join("place"));
    let head = commit(&clone, &[("a", "good"), ("run", "x")]);
    again(&clone, &dir, &head);
    let before = time(&dir.join("a"));
    std::thread::sleep(Duration::from_millis(20));
    fs::write(dir.join("a"), "evil").unwrap();
    fs::File::options().write(true).open(dir.join("a")).unwrap().set_modified(before).unwrap();
    fs::set_permissions(dir.join("run"), std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    again(&clone, &dir, &head);
    assert_eq!(fs::read_to_string(dir.join("a")).unwrap(), "good");
    assert!(!is_program(&fs::metadata(dir.join("run")).unwrap()));
}

#[cfg(unix)]
#[test]
fn a_link_that_a_job_left_leads_nothing_out_of_the_folder() {
    let bed = Bed::new("place-links");
    let (clone, dir, outside) = (bed.folder("clone"), bed.0.join("place"), bed.folder("outside"));
    let head = commit(&clone, &[("sub/a", "a"), ("b", "b")]);
    again(&clone, &dir, &head);
    fs::write(outside.join("a"), "of somebody else").unwrap();
    fs::write(outside.join("b"), "of somebody else").unwrap();
    fs::remove_dir_all(dir.join("sub")).unwrap();
    std::os::unix::fs::symlink(&outside, dir.join("sub")).unwrap();
    fs::remove_file(dir.join("b")).unwrap();
    std::os::unix::fs::symlink(outside.join("b"), dir.join("b")).unwrap();
    again(&clone, &dir, &head);
    assert_eq!((fs::read_to_string(dir.join("sub/a")).unwrap(), fs::read_to_string(dir.join("b")).unwrap()), ("a".to_string(), "b".to_string()));
    assert!(fs::symlink_metadata(dir.join("sub")).unwrap().is_dir() && fs::symlink_metadata(dir.join("b")).unwrap().is_file());
    for name in ["a", "b"] {
        assert_eq!(fs::read_to_string(outside.join(name)).unwrap(), "of somebody else");
    }
}

/// `* text eol=crlf` of a job makes a file with other bytes the same one for git.
#[test]
fn the_rules_for_lines_are_those_of_the_commit() {
    let bed = Bed::new("place-lines");
    let (clone, dir) = (bed.folder("clone"), bed.0.join("place"));
    let first = commit(&clone, &[("a.txt", "one\ntwo\n"), ("b.bat", "x\ny\n")]);
    let second = commit(&clone, &[(".gitattributes", "*.bat text eol=crlf\n")]);
    again(&clone, &dir, &first);
    fs::write(dir.join(".gitattributes"), "* text eol=crlf\n").unwrap();
    fs::write(dir.join("a.txt"), "one\r\ntwo\r\n").unwrap();
    again(&clone, &dir, &first);
    assert_eq!(fs::read(dir.join("a.txt")).unwrap(), b"one\ntwo\n");
    // the file is the same object in both commits, and has other bytes on the disk
    assert_eq!(fs::read(dir.join("b.bat")).unwrap(), b"x\ny\n");
    again(&clone, &dir, &second);
    assert_eq!(fs::read(dir.join("b.bat")).unwrap(), b"x\r\ny\r\n");
    assert_eq!(word(&dir, &["status", "--porcelain"]), "");
}
