//! The kinds of changes, each with a letter and a name of its own; and a change's path as a workspace key.

use super::*;

#[test]
fn each_thing_that_can_happen_to_a_file_is_a_kind_of_change() {
    let one = |how: How, between: Between| changes::Change { path: String::from("a"), between, how };
    let found = listed(vec![
        one(How::OtherKind, Between::IndexAndFiles),
        one(How::Conflict, Between::IndexAndFiles),
        one(How::New, Between::IndexAndFiles),
        one(How::Copied { from: String::from("b") }, Between::CommitAndIndex),
    ]);
    let short: Vec<_> = found.iter().map(|c| (c.kind, c.staged, c.from.as_deref())).collect();
    assert_eq!(
        short,
        [(ChangeKind::Modified, false, None), (ChangeKind::Conflicted, false, None), (ChangeKind::Untracked, false, None), (ChangeKind::Copied, true, Some("b"))]
    );
}

#[test]
fn the_letters_and_the_names_of_the_kinds_are_each_their_own() {
    let kinds = [
        ChangeKind::Modified,
        ChangeKind::Added,
        ChangeKind::Deleted,
        ChangeKind::Renamed,
        ChangeKind::Copied,
        ChangeKind::Untracked,
        ChangeKind::Conflicted,
    ];
    let mut letters: Vec<&str> = kinds.iter().map(|k| k.letter()).collect();
    letters.sort_unstable();
    letters.dedup();
    assert_eq!(letters.len(), kinds.len());
    let mut names: Vec<&str> = kinds.iter().map(|k| k.name()).collect();
    names.sort_unstable();
    names.dedup();
    assert_eq!(names.len(), kinds.len(), "each kind names its own words");
}

#[test]
fn a_changes_path_is_a_workspace_key_when_it_lies_in_the_workspaces_folder() {
    assert_eq!(workspace_key("src/main.rs", ""), Some("src/main.rs"), "the workspace is the repository's root");
    assert_eq!(workspace_key("examples/app/src/lib.rs", "examples/app/"), Some("src/lib.rs"));
    assert_eq!(workspace_key("README.md", "examples/app/"), None, "outside the workspace's folder");
    assert_eq!(workspace_key("examples/app/", "examples/app/"), None, "the folder itself is no file of it");
}
