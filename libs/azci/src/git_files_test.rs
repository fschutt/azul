use std::{collections::BTreeMap, fs};

use super::*;
use crate::{
    git_tree::Limits,
    git_wire::tests::{commit, git, id, word, Bed},
};

static TIME: Duration = Duration::from_secs(60);

fn tree(entries: &[(&str, What)]) -> Tree {
    Tree(entries.iter().map(|(path, what)| ((*path).to_string(), what.clone())).collect::<BTreeMap<_, _>>())
}

/// A repository with one file, its objects and the name of the file.
fn one(bed: &Bed) -> (Objects, Id) {
    let from = bed.folder("from");
    commit(&from, &[("a.txt", "hello\n")]);
    let blob = id(&word(&from, &["rev-parse", "HEAD:a.txt"]));
    (Objects::at(&from.join(".git/objects"), 1 << 20).unwrap(), blob)
}

#[test]
fn the_files_are_those_that_git_writes() {
    let bed = Bed::new("files-usual");
    let from = bed.folder("from");
    commit(&from, &[("a.txt", "one\r\ntwo\n"), ("a-b", "x"), ("a/deep/er.txt", ""), ("a/z", "z"), ("run.sh", "#!/bin/sh\n"), (".gitattributes", "* text=auto eol=crlf filter=evil\n")]);
    git(&from, &["update-index", "--chmod=+x", "run.sh"], b"");
    #[cfg(unix)]
    std::os::unix::fs::symlink("deep/er.txt", from.join("a/link")).unwrap();
    #[cfg(unix)]
    git(&from, &["add", "a/link"], b"");
    git(&from, &["update-index", "--add", "--cacheinfo", "160000,09723a514ca0a1908283d5c160e6d0596942d8c2,sub/module"], b"");
    git(&from, &["commit", "-q", "-m", "b"], b"");
    let head = id(&word(&from, &["rev-parse", "HEAD"]));
    let objects = Objects::at(&from.join(".git/objects"), 1 << 20).unwrap();
    let to = bed.0.join("to");
    write(&objects, &Tree::of(&objects, head, &Limits::default()).unwrap(), &to, TIME).unwrap();
    // `text=auto` made one kind of line end of it when it was added, and `eol=crlf` makes no other one of it here
    assert_eq!(fs::read(to.join("a.txt")).unwrap(), b"one\ntwo\n");
    assert!(to.join("sub/module").is_dir());
    // git sees no change. Its index is a new one: the old one has the sizes of the files in `from`, and git takes another size for a change without
    // a look at the content (`a.txt` has 9 bytes there and 8 here)
    fs::rename(from.join(".git/index"), bed.0.join("old-index")).unwrap();
    let there = |words: &[&str]| git(&bed.0, &[&["--git-dir", from.join(".git").to_str().unwrap(), "--work-tree", to.to_str().unwrap(), "-c", "core.autocrlf=false"], words].concat(), b"");
    there(&["read-tree", "HEAD"]);
    there(&["update-index", "-q", "--refresh"]);
    let said = there(&["diff-files", "--raw"]);
    #[cfg(unix)]
    assert!(said.is_empty(), "{}", String::from_utf8_lossy(&said));
    let _ = said;
}

#[test]
fn a_folder_that_is_there_is_left_alone() {
    let bed = Bed::new("files-taken");
    let (objects, blob) = one(&bed);
    let to = bed.folder("to");
    fs::write(to.join("mine"), "x").unwrap();
    assert_eq!(write(&objects, &tree(&[("a", What::File(blob))]), &to, TIME), Err(NotWritten::Taken(to.clone())));
    assert!(to.join("mine").is_file());
}

/// The judgement of [`Tree`] is left out here: this file holds by itself.
#[test]
fn a_list_that_nobody_judged_writes_only_below_its_folder() {
    let bed = Bed::new("files-hostile");
    let (objects, blob) = one(&bed);
    let outside = bed.folder("outside");
    let target = outside.to_str().unwrap().to_string();
    let to = bed.0.join("to");
    let file = || What::File(blob);
    for (entries, what) in [
        (tree(&[("../outside/x", file())]), "a name that leads up"),
        (tree(&[("a/../../outside/x", file())]), "one in the middle"),
        (tree(&[("/tmp/x", file())]), "a whole path"),
        (tree(&[(".git/config", file())]), "the repository"),
        (tree(&[("sub/.GIT/hooks/x", file())]), "the repository of a submodule"),
        (tree(&[("a", What::Link(target.clone())), ("a/x", file())]), "a file behind a link"),
        (tree(&[("a", What::Link(target.clone())), ("a/b", What::Link("x".to_string()))]), "a link behind a link"),
        (tree(&[("a", What::Link(target.clone())), ("a/b/c", What::Module(blob))]), "a submodule behind a link"),
    ] {
        assert!(write(&objects, &entries, &to, TIME).is_err(), "{what}");
        assert!(!to.exists(), "{what}");
        assert_eq!(fs::read_dir(&outside).unwrap().count(), 0, "{what}");
    }
}

#[cfg(unix)]
#[test]
fn a_folder_that_becomes_a_link_meanwhile_is_not_followed() {
    let bed = Bed::new("files-swap");
    let outside = bed.folder("outside");
    let top = bed.folder("top");
    let open = place::Folder::open(&top).unwrap();
    open.make("a").unwrap();
    let a = open.enter("a").unwrap();
    fs::rename(top.join("a"), top.join("b")).unwrap();
    std::os::unix::fs::symlink(&outside, top.join("a")).unwrap();
    // the open folder is still the one that was made
    a.file("x", b"1", place::Starts::No).unwrap();
    assert!(top.join("b/x").is_file());
    assert!(open.enter("a").is_err());
    assert!(open.file("a", b"1", place::Starts::No).is_err());
    assert_eq!(fs::read_dir(&outside).unwrap().count(), 0);
}

#[test]
fn a_missing_object_leaves_no_half_folder() {
    let bed = Bed::new("files-lacks");
    let (objects, blob) = one(&bed);
    let to = bed.0.join("to");
    let gone = id("09723a514ca0a1908283d5c160e6d0596942d8c2");
    let why = write(&objects, &tree(&[("a", What::File(blob)), ("b", What::File(gone))]), &to, TIME).unwrap_err();
    assert_eq!(why, NotWritten::Object(Refused::Lacks { id: gone, path: "b".to_string() }));
    assert!(!to.exists());
    assert!(matches!(write(&objects, &tree(&[("a", What::File(blob))]), &to, Duration::ZERO), Err(NotWritten::TooLate(_))));
}
