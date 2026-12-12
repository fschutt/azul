//! A folder of projects: which of its folders are repositories, and how a repository's files get their keys.

use std::path::{Path, PathBuf};

use super::*;

/// A folder of its own under the system's temp folder, empty.
fn fresh(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("azcode-git-repos-{name}-{}", std::process::id()));
    let _gone = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("a folder to try in");
    dir
}

/// A folder `rel` under `base`, made into a repository by a `.git` folder when `repo`.
fn folder(base: &Path, rel: &str, repo: bool) {
    let dir = base.join(rel);
    std::fs::create_dir_all(&dir).expect("a folder");
    if repo {
        std::fs::create_dir_all(dir.join(".git")).expect("a .git folder");
    }
}

#[test]
fn the_repositories_one_and_two_levels_down_are_found_sorted() {
    let base = fresh("levels");
    folder(&base, "zeta", true);
    folder(&base, "alpha", true);
    folder(&base, "group/inner", true);
    folder(&base, "group/notes", false);
    folder(&base, "loose", false);
    assert_eq!(find_repos(&base), vec!["alpha", "group/inner", "zeta"]);
}

#[test]
fn a_repository_is_not_looked_into() {
    let base = fresh("nested");
    folder(&base, "outer", true);
    folder(&base, "outer/vendored", true);
    assert_eq!(find_repos(&base), vec!["outer"]);
}

#[test]
fn hidden_and_build_folders_are_skipped() {
    let base = fresh("skipped");
    folder(&base, ".cache/thing", true);
    folder(&base, "node_modules/pkg", true);
    folder(&base, "target/x", true);
    folder(&base, "real", true);
    assert_eq!(find_repos(&base), vec!["real"]);
}

#[test]
fn three_levels_down_is_too_deep() {
    let base = fresh("deep");
    folder(&base, "a/b/c", true);
    assert!(find_repos(&base).is_empty());
}

#[test]
fn a_folder_without_repositories_or_that_is_missing_has_none() {
    let base = fresh("none");
    folder(&base, "docs", false);
    assert!(find_repos(&base).is_empty());
    assert!(find_repos(&base.join("missing")).is_empty());
}

#[test]
fn a_worktrees_git_file_makes_a_repository() {
    let base = fresh("worktree");
    folder(&base, "wt", false);
    std::fs::write(base.join("wt/.git"), "gitdir: ../elsewhere/.git/worktrees/wt\n").expect("a .git file");
    assert_eq!(find_repos(&base), vec!["wt"]);
}

#[test]
fn only_so_many_repositories_are_listed() {
    let base = fresh("many");
    for i in 0..(MAX_REPOS + 5) {
        folder(&base, &format!("r{i:03}"), true);
    }
    assert_eq!(find_repos(&base).len(), MAX_REPOS);
}

#[test]
fn a_file_of_a_repository_has_its_key_under_the_repositorys_folder() {
    assert_eq!(scoped_key("", "src/main.rs"), "src/main.rs");
    assert_eq!(scoped_key("tools/cli", "src/main.rs"), "tools/cli/src/main.rs");
    assert_eq!(scoped_key("tools/cli/", "a.rs"), "tools/cli/a.rs");
}

#[test]
fn a_folder_of_repositories_is_not_a_repository_and_lists_them() {
    let base = fresh("status");
    folder(&base, "one", true);
    // there may be no git on the machine that runs the test: then the answer is "unavailable", not a list
    match status(&base) {
        Status::Repositories(list) => {
            assert_eq!(list.len(), 1);
            assert_eq!(list[0].path, "one");
            assert_eq!(list[0].changes, 0, "a .git folder with nothing in it lists no changes");
        }
        Status::Unavailable(_) | Status::NoRepository => {}
        Status::Repository { .. } => panic!("the temp folder lies in no repository"),
    }
}
