use std::fs;

use super::*;
use crate::hostile::{write, Bed};

fn open(at: &Path) -> Repository {
    Repository::around(at).unwrap_or_else(|why| panic!("{}: {why}", at.display()))
}

#[test]
fn the_branches_are_those_that_git_lists() {
    let bed = Bed::new();
    let top = bed.repository("shop", &[("a", "")]);
    for branch in ["old", "feature/one", "feature/two"] {
        bed.git(&top, &["branch", branch]);
    }
    bed.git(&top, &["pack-refs", "--all"]);
    // newer than the packed one, and one that was never packed
    bed.git(&top, &["commit", "-q", "--allow-empty", "-m", "second"]);
    bed.git(&top, &["branch", "new"]);
    let listed = bed.git(&top, &["for-each-ref", "--format=%(refname:short) %(objectname)", "refs/heads"]);
    let ours: Vec<String> = open(&top).branches().map(|(name, commit)| format!("{name} {commit}")).collect();
    assert_eq!(ours.join("\n"), listed);
}

#[test]
fn the_head_is_a_branch_a_commit_or_a_branch_without_commits() {
    let bed = Bed::new();
    let top = bed.repository("shop", &[("a", "")]);
    let commit = bed.git(&top, &["rev-parse", "HEAD"]);
    let repository = open(&top);
    assert_eq!(repository.head, Head::Branch { name: "main".to_string(), commit: commit.clone() });
    assert_eq!((repository.head.branch(), repository.head.commit()), (Some("main"), Some(commit.as_str())));
    bed.git(&top, &["checkout", "-q", "--detach"]);
    assert_eq!(open(&top).head, Head::Commit(commit.clone()));
    bed.git(&top, &["checkout", "-q", "--orphan", "fresh/one"]);
    assert_eq!(open(&top).head, Head::Unborn("fresh/one".to_string()));
    // a worktree has its own head, and its branches are those of all
    bed.git(&top, &["worktree", "add", "-q", "-b", "second", "../second", "main"]);
    let second = open(&bed.path().join("second"));
    assert_eq!((second.head.branch(), second.branch("main")), (Some("second"), Some(commit.as_str())));
}

#[test]
fn a_head_that_is_none_is_an_error_with_its_name() {
    let bed = Bed::new();
    let top = bed.repository("shop", &[("a", "")]);
    for text in ["", "ref: ../../secret", "ref: refs/heads/../../x", "ref: refs/heads/a b", "main", "ref:"] {
        write(&top, ".git/HEAD", text);
        assert!(matches!(Repository::around(&top), Err(NoPlace::Broken { at, .. }) if at == top.join(".git/HEAD")), "{text:?}");
    }
}

#[test]
fn a_remote_is_named_with_its_address() {
    let bed = Bed::new();
    let top = bed.repository("shop", &[("a", "")]);
    assert_eq!(open(&top).remote(), None);
    bed.git(&top, &["remote", "add", "copy", "https://example.org/copy"]);
    assert_eq!(open(&top).remote().map(|remote| remote.name), Some("copy".to_string()));
    bed.git(&top, &["remote", "add", "origin", "https://example.org/shop"]);
    bed.git(&top, &["remote", "set-url", "--add", "origin", "https://example.org/second"]);
    let repository = open(&top);
    assert_eq!(repository.remote(), Some(Remote { name: "origin".to_string(), address: "https://example.org/shop".to_string() }));
    assert_eq!(repository.remotes().len(), 2);
}

#[test]
fn the_followed_branch_is_the_one_that_git_says() {
    let bed = Bed::new();
    bed.repository("from", &[("a", "")]);
    bed.git(&bed.path(), &["clone", "-q", "from", "shop"]);
    let top = bed.path().join("shop");
    let theirs = |top: &Path| bed.git(top, &["rev-parse", "--abbrev-ref", "@{upstream}"]);
    let commit = bed.git(&top, &["rev-parse", "HEAD"]);
    assert_eq!(open(&top).upstream(), Some((theirs(&top), Some(commit.as_str()))));
    // a branch that follows another one of the same repository
    bed.git(&top, &["checkout", "-q", "-b", "part", "--track", "main"]);
    assert_eq!(open(&top).upstream(), Some((theirs(&top), Some(commit.as_str()))));
    bed.git(&top, &["checkout", "-q", "--no-track", "-b", "alone"]);
    assert_eq!(open(&top).upstream(), None);
    // it was taken away on the other side
    bed.git(&top, &["checkout", "-q", "main"]);
    bed.git(&top, &["update-ref", "-d", "refs/remotes/origin/main"]);
    assert_eq!(open(&top).upstream(), Some(("origin/main".to_string(), None)));
}

#[test]
fn a_rule_of_a_fetch_moves_a_name() {
    for (rule, name, to) in [
        ("+refs/heads/*:refs/remotes/origin/*", "refs/heads/a/b", Some("refs/remotes/origin/a/b")),
        ("refs/heads/main:refs/remotes/o/m", "refs/heads/main", Some("refs/remotes/o/m")),
        ("refs/heads/main:refs/remotes/o/m", "refs/heads/other", None),
        ("+refs/heads/x*y:refs/remotes/o/*", "refs/heads/xy", Some("refs/remotes/o/")),
        ("+refs/heads/xx*xx:refs/remotes/o/*", "refs/heads/xxx", None),
        ("refs/heads/*", "refs/heads/main", None),
        ("+refs/heads/*:refs/remotes/o/m", "refs/heads/main", None),
    ] {
        assert_eq!(by_rule(rule, name).as_deref(), to, "{rule} {name}");
    }
}

#[cfg(unix)]
#[test]
fn a_ref_that_is_a_link_or_a_pipe_is_left_out() {
    let bed = Bed::new();
    let top = bed.repository("shop", &[("a", "")]);
    write(&bed.path(), "secret", &"a".repeat(40));
    let heads = top.join(".git/refs/heads");
    std::os::unix::fs::symlink(bed.path().join("secret"), heads.join("link")).unwrap();
    std::os::unix::fs::symlink(bed.path(), heads.join("folder")).unwrap();
    assert!(std::process::Command::new("mkfifo").arg(heads.join("pipe")).status().unwrap().success());
    fs::write(heads.join("large"), "a".repeat(100_000)).unwrap();
    assert_eq!(open(&top).branches().map(|(name, _)| name).collect::<Vec<_>>(), ["main"]);
}

#[test]
fn a_repository_that_says_it_is_bare_has_no_files() {
    let bed = Bed::new();
    let top = bed.repository("shop", &[("a", "")]);
    bed.git(&top, &["config", "core.bare", "true"]);
    assert_eq!(open(&top).place.top, None);
    // `core.worktree` of a repository of its own counts for nobody: it can name any folder of the person
    bed.git(&top, &["config", "core.bare", "false"]);
    bed.git(&bed.path(), &["config", "-f", "shop/.git/config", "core.worktree", "/"]);
    assert_eq!(open(&top).place.top, Some(top));
}

#[test]
fn refs_that_lead_in_a_circle_come_to_an_end() {
    let bed = Bed::new();
    let top = bed.repository("shop", &[("a", "")]);
    write(&top, ".git/refs/heads/one", "ref: refs/heads/two\n");
    write(&top, ".git/refs/heads/two", "ref: refs/heads/one\n");
    write(&top, ".git/refs/heads/three", "ref: refs/heads/main\n");
    assert_eq!(open(&top).branches().map(|(name, _)| name).collect::<Vec<_>>(), ["main", "three"]);
}
