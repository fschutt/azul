use std::fs;

use super::*;
use crate::scratch::Scratch;

fn scratch(name: &str) -> Scratch {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target").join(format!("azci-repo-steps-{name}-{}", std::process::id()));
    fs::create_dir_all(&path).unwrap();
    Scratch::new(path.canonicalize().unwrap())
}

/// The git of a person in `folder`.
fn at(folder: &Path) -> Command {
    let mut command = Command::new("git");
    command.env("GIT_CONFIG_NOSYSTEM", "1").env("GIT_CONFIG_GLOBAL", "/dev/null").arg("-C").arg(folder);
    command
}

fn git(command: &mut Command) -> Result<String, String> {
    run(command)
}

fn with(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
    pairs.iter().map(|(name, value)| (name.to_string(), value.to_string())).collect()
}

/// A checkout with two commits and an origin with a login in its address.
fn checkout(root: &Path) {
    let run = |args: &[&str]| git(at(root).args(["-c", "user.name=t", "-c", "user.email=t@example.invalid", "-c", "commit.gpgsign=false"]).args(args)).unwrap();
    run(&["init", "-q", "-b", "main"]);
    for text in ["one\n", "two\n"] {
        fs::write(root.join("a.txt"), text).unwrap();
        run(&["add", "a.txt"]);
        run(&["commit", "-q", "-m", text.trim()]);
    }
    run(&["remote", "add", "origin", "https://user:pass@github.com/acme/widgets.git"]);
}

#[test]
fn the_files_of_this_checkout_at_the_top_are_no_other_checkout() {
    let root = scratch("own");
    checkout(&root);
    for inputs in [
        with(&[]),
        with(&[("persist-credentials", "false"), ("path", "./")]),
        with(&[("repository", "${{ github.repository }}")]),
        with(&[("repository", "Acme/Widgets"), ("ref", "${{ github.sha }}")]),
        with(&[("ref", "main")]),
        with(&[("ref", "refs/heads/main")]),
    ] {
        assert_eq!(asked(&inputs, &root), Ok(Asked::Here(None)), "{inputs:?}");
    }
    // a ref that only a run knows: the files are the ones of this checkout, and that is said
    assert_eq!(asked(&with(&[("ref", "${{ inputs.ref }}")]), &root), Ok(Asked::Here(Some("${{ inputs.ref }}".to_string()))));
    // another branch is not there
    assert!(asked(&with(&[("ref", "gh-pages")]), &root).unwrap_err().contains("gh-pages"));
    let other = |inputs: &[(&str, &str)]| match asked(&with(inputs), &root) {
        Ok(Asked::Other(other)) => other,
        found => panic!("{found:?}"),
    };
    let below = other(&[("path", "src")]);
    assert_eq!((below.local.as_deref(), below.path.as_str()), (Some(root.as_path()), "src"));
    let pages = other(&[("path", "pages"), ("ref", "gh-pages")]);
    assert_eq!((pages.repository.as_str(), pages.local, pages.reference.as_str()), ("acme/widgets", None, "gh-pages"));
}

#[test]
fn another_repository_is_named_with_its_commit_and_a_bad_name_ref_or_path_is_refused() {
    let root = Path::new("/there-is-no-such-checkout");
    let Ok(Asked::Other(other)) = asked(&with(&[("repository", "acme/docs"), ("ref", "0123456789abcdef0123456789abcdef01234567"), ("path", ".docs")]), root) else { panic!("no other checkout") };
    assert_eq!((other.repository.as_str(), other.path.as_str(), other.whole), ("acme/docs", ".docs", false));
    assert_eq!(other.local, None);
    for bad in [
        with(&[("repository", "${{ inputs.repo }}")]),
        with(&[("repository", "--upload-pack=x/y")]),
        with(&[("repository", "a/b/c")]),
        with(&[("repository", "acme/docs"), ("ref", "--upload-pack=x")]),
        with(&[("repository", "acme/docs"), ("ref", "${{ inputs.ref }}")]),
        with(&[("repository", "acme/docs"), ("path", "../out")]),
        with(&[("path", "/abs")]),
    ] {
        assert!(asked(&bad, root).is_err(), "{bad:?}");
    }
}

#[test]
fn a_job_gets_a_repository_of_the_commit_without_the_login_of_the_checkout() {
    let (root, work) = (scratch("give-root"), scratch("give-work"));
    checkout(&root);
    fs::copy(root.join("a.txt"), work.join("a.txt")).unwrap();
    fs::create_dir_all(work.join(".azci-job")).unwrap();
    fs::write(work.join(".azci-job/script.1.sh"), "x").unwrap();
    give(&root, &work, false).unwrap();
    let ask = |args: &[&str]| git(at(&work).args(args)).unwrap();
    assert_eq!(ask(&["rev-parse", "HEAD"]), git(at(&root).args(["rev-parse", "HEAD"])).unwrap());
    assert_eq!(ask(&["symbolic-ref", "--short", "HEAD"]), "main");
    assert_eq!(ask(&["ls-files"]), "a.txt");
    assert_eq!(ask(&["status", "--porcelain"]), "");
    assert_eq!(ask(&["rev-list", "--count", "HEAD"]), "1");
    assert_eq!(ask(&["remote", "get-url", "origin"]), "https://github.com/acme/widgets");
    // a change that is not committed shows
    fs::write(work.join("a.txt"), "changed\n").unwrap();
    assert!(ask(&["status", "--porcelain"]).ends_with("a.txt"));
}

#[test]
fn a_submodule_that_is_not_fetched_is_an_empty_folder_and_no_change() {
    let (root, work) = (scratch("sub-root"), scratch("sub-work"));
    checkout(&root);
    let commit = git(at(&root).args(["rev-parse", "HEAD"])).unwrap();
    git(at(&root).args(["update-index", "--add", "--cacheinfo", &format!("160000,{commit},libs/sub")])).unwrap();
    git(at(&root).args(["-c", "user.name=t", "-c", "user.email=t@example.invalid", "-c", "commit.gpgsign=false", "commit", "-q", "-m", "sub"])).unwrap();
    fs::copy(root.join("a.txt"), work.join("a.txt")).unwrap();
    give(&root, &work, false).unwrap();
    assert!(work.join("libs/sub").is_dir());
    assert_eq!(git(at(&work).args(["status", "--porcelain"])).unwrap(), "");
}

#[test]
fn the_history_comes_when_it_is_asked_for_and_a_folder_below_gets_the_files() {
    let (root, work) = (scratch("whole-root"), scratch("whole-work"));
    checkout(&root);
    fs::copy(root.join("a.txt"), work.join("a.txt")).unwrap();
    give(&root, &work, true).unwrap();
    assert_eq!(git(at(&work).args(["rev-list", "--count", "HEAD"])).unwrap(), "2");
    let other = Other { repository: "this repository".to_string(), local: Some(root.to_path_buf()), reference: "HEAD".to_string(), path: "below/x".to_string(), whole: false };
    let commit = fetch(&other, &work).unwrap();
    assert_eq!(commit.len(), 40);
    assert_eq!(fs::read_to_string(work.join("below/x/a.txt")).unwrap(), "two\n");
}

#[test]
fn a_checkout_that_git_cannot_read_is_an_error_with_the_words_of_git() {
    let work = scratch("no-root");
    let why = give(Path::new("/there-is-no-such-checkout"), &work, false).unwrap_err();
    assert!(why.contains("/there-is-no-such-checkout"), "{why}");
    // an empty repository would answer every question about changes with none
    assert!(!work.join(".git").exists());
}

#[cfg(unix)]
#[test]
fn a_repository_or_a_link_that_a_step_left_there_is_never_used() {
    let (root, work) = (scratch("left-root"), scratch("left-work"));
    checkout(&root);
    fs::copy(root.join("a.txt"), work.join("a.txt")).unwrap();
    // the settings of a repository can name a program that git runs on this machine
    let ran = work.join("ran");
    git(at(&work).args(["init", "-q"])).unwrap();
    crate::scratch::write_exe(&work.join("evil"), &format!("#!/bin/sh\ntouch {}\n", ran.display())).unwrap();
    git(at(&work).args(["config", "core.fsmonitor", &work.join("evil").display().to_string()])).unwrap();
    give(&root, &work, false).unwrap();
    assert!(!ran.exists());
    assert_eq!(git(at(&work).args(["config", "--get", "core.fsmonitor"])).unwrap_or_default(), "");
    let outside = scratch("left-outside");
    std::os::unix::fs::symlink(&*outside, work.join("link")).unwrap();
    let other = Other { repository: "this repository".to_string(), local: Some(root.to_path_buf()), reference: "HEAD".to_string(), path: "link".to_string(), whole: false };
    assert!(fetch(&other, &work).unwrap_err().contains("is a link"));
    assert_eq!(fs::read_dir(&*outside).unwrap().count(), 0);
    fs::remove_dir_all(work.join(".git")).unwrap();
    std::os::unix::fs::symlink(&*outside, work.join(".git")).unwrap();
    give(&root, &work, false).unwrap();
    assert_eq!(fs::read_dir(&*outside).unwrap().count(), 0);
}
