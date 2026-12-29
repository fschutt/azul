use std::fs;

use super::*;
use crate::{
    git::Repository,
    git_wire::tests::{commit, git, word, Bed},
};

fn reader(at: &Path) -> Reader {
    Reader::of(&at.join(".git"), Some(at)).unwrap()
}

fn id(text: &str) -> Id {
    Id::read(text).unwrap()
}

#[test]
fn an_empty_one_is_a_repository_for_git() {
    let bed = Bed::new("made-empty");
    for (made, format) in [(Made::ForFiles, Format::Sha1), (Made::Bare, Format::Sha1), (Made::ForFiles, Format::Sha256), (Made::Bare, Format::Sha256)] {
        let at = bed.folder(&format!("{made:?}-{format:?}"));
        init(&at, made, format).unwrap();
        assert_eq!(word(&at, &["rev-parse", "--is-bare-repository"]), (made == Made::Bare).to_string());
        assert_eq!(word(&at, &["rev-parse", "--show-object-format"]), if format == Format::Sha256 { "sha256" } else { "sha1" });
        assert_eq!(word(&at, &["symbolic-ref", "HEAD"]), "refs/heads/main");
        assert_eq!(word(&at, &["fsck", "--strict"]), "");
        if made == Made::ForFiles {
            commit(&at, &[("a", "b")]);
            assert_eq!(word(&at, &["status", "--porcelain"]), "");
        }
    }
    // the one that is there is not taken over
    assert!(init(&bed.folder("ForFiles-Sha1"), Made::ForFiles, Format::Sha1).is_err());
}

#[test]
fn a_ref_with_a_bad_name_is_written_nowhere() {
    let bed = Bed::new("made-refs");
    let new = init(&bed.folder("a"), Made::ForFiles, Format::Sha1).unwrap();
    let some = id("09723a514ca0a1908283d5c160e6d0596942d8c2");
    for name in ["refs/tags/../../config", "refs/../HEAD", "config", "refs/heads/a.lock", "refs/heads/", "/refs/heads/a", "refs/heads/a\nb", "refs/heads/a:b", "refs/heads/..", "refs/tags/a\\..\\b"] {
        assert!(new.point(name, some).is_err(), "{name:?}");
        assert!(new.on_branch(name).is_err(), "{name:?}");
    }
    new.point("refs/tags/v1/x", some).unwrap();
    assert_eq!(fs::read_to_string(new.folder().join("refs/tags/v1/x")).unwrap(), format!("{some}\n"));
}

/// Loose objects, packed ones, and differences whose base is in the pack or is left out of it.
#[test]
fn a_commit_is_taken_with_all_that_belongs_to_it_and_nothing_else() {
    let bed = Bed::new("made-take");
    let from = bed.folder("from");
    let long: String = (0..2_000).map(|n| format!("line {n}\n")).collect();
    let first = commit(&from, &[("long.txt", &long), ("sub/a", "a"), ("old", "only in the first commit")]);
    git(&from, &["rm", "-q", "old"], b"");
    let second = commit(&from, &[("long.txt", &format!("{long}more\n"))]);
    for packed in [false, true] {
        if packed {
            git(&from, &["repack", "-adfq"], b"");
        }
        for (depth, wanted) in [(Depth::One, 1), (Depth::Whole, 2)] {
            let to = bed.folder(&format!("to-{packed}-{wanted}"));
            let new = init(&to, Made::ForFiles, Format::Sha1).unwrap();
            new.take(&reader(&from), &[id(&second)], depth).unwrap();
            new.on_commit(id(&second)).unwrap();
            assert_eq!(word(&to, &["rev-list", "--count", "HEAD"]), wanted.to_string());
            assert_eq!(word(&to, &["fsck", "--full", "--strict"]), "");
            assert_eq!(word(&to, &["cat-file", "blob", "HEAD:long.txt"]), format!("{long}more").trim());
            let all = word(&to, &["cat-file", "--batch-all-objects", "--batch-check=%(objectname)"]);
            assert_eq!(all.contains(&first), depth == Depth::Whole);
            // a commit, two folders and two files; before it a commit, a folder and two files more
            assert_eq!(all.lines().count(), if depth == Depth::Whole { 9 } else { 5 }, "{all}");
        }
    }
}

#[test]
fn a_file_that_the_clone_lacks_is_an_error_and_leaves_no_pack() {
    let bed = Bed::new("made-lack");
    let from = bed.folder("from");
    let head = commit(&from, &[("a", "content")]);
    let blob = word(&from, &["rev-parse", "HEAD:a"]);
    fs::remove_file(from.join(".git/objects").join(&blob[..2]).join(&blob[2..])).unwrap();
    let to = bed.folder("to");
    let new = init(&to, Made::ForFiles, Format::Sha1).unwrap();
    assert_eq!(new.take(&reader(&from), &[id(&head)], Depth::One), Err(Trouble::Read(NotRead::Missing(id(&blob)))));
    assert_eq!(fs::read_dir(to.join(".git/objects/pack")).unwrap().count(), 0);
}

#[test]
fn the_index_shows_the_changes_that_git_sees() {
    let bed = Bed::new("made-index");
    let from = bed.folder("from");
    let head = commit(&from, &[("same", "same\n"), ("other", "one\n"), ("gone", "x\n"), ("sub/deep", "y\n"), ("ends.txt", "a\nb\n"), (".gitattributes", "ends.txt text\n")]);
    let to = bed.folder("to");
    let new = init(&to, Made::ForFiles, Format::Sha1).unwrap();
    new.take(&reader(&from), &[id(&head)], Depth::One).unwrap();
    new.on_commit(id(&head)).unwrap();
    fs::create_dir(to.join("sub")).unwrap();
    for (name, text) in [("same", "same\n"), ("other", "two\n"), ("sub/deep", "y\n"), ("ends.txt", "a\r\nb\r\n"), (".gitattributes", "ends.txt text\n"), ("new", "")] {
        fs::write(to.join(name), text).unwrap();
    }
    new.list(&to, id(&head), Files::AreUnknown).unwrap();
    let said = String::from_utf8(git(&to, &["status", "--porcelain"], b"")).unwrap();
    assert_eq!(said, " D gone\n M other\n?? new\n");
    // git needs not read what is the same: its size stands there
    let sizes = word(&to, &["ls-files", "--debug", "same", "other"]);
    assert_eq!(sizes.lines().filter(|line| line.contains("size: 5")).count(), 1, "{sizes}");
}

#[test]
fn an_index_names_all_files_without_their_content() {
    let bed = Bed::new("made-names");
    let at = bed.folder("at");
    fs::create_dir_all(at.join("a/b")).unwrap();
    fs::create_dir_all(at.join("empty")).unwrap();
    for (name, text) in [(".gitignore", "a/b/*\n"), ("a/b/ignored", "x"), ("a.b", ""), ("a/z", "z")] {
        fs::write(at.join(name), text).unwrap();
    }
    #[cfg(unix)]
    std::os::unix::fs::symlink("a/z", at.join("link")).unwrap();
    let new = init(&at, Made::ForFiles, Format::Sha1).unwrap();
    new.name_all(&at).unwrap();
    let mine = git(&at, &["ls-files", "--stage", "--debug"], b"");
    // the same that git writes, but for nothing
    fs::rename(at.join(".git/index"), bed.0.join("mine")).unwrap();
    git(&at, &["add", "--intent-to-add", "--force", "."], b"");
    assert_eq!(String::from_utf8_lossy(&mine), String::from_utf8_lossy(&git(&at, &["ls-files", "--stage", "--debug"], b"")));
    let files = Repository::at(&at).unwrap().files(crate::git_checkout::Which::Tracked).unwrap();
    assert_eq!(files.iter().filter(|name| *name != "link").map(String::as_str).collect::<Vec<_>>(), [".gitignore", "a.b", "a/b/ignored", "a/z"]);
}
