//! The counts of the branch chip against its upstream: the arrows are icons of the icon font, not
//! the characters U+2191 and U+2193 (no face an app bundles draws them, and a text that holds one
//! makes the layout wait for the system's fonts).

use std::path::PathBuf;

use super::*;
use crate::git_repo::{Changes, RepoInfo};

fn info(ahead_behind: Option<Apart>) -> RepoInfo {
    RepoInfo {
        head: Head::Branch {
            name: String::from("main"),
            commit: "a".repeat(40),
        },
        work_dir: Some(PathBuf::from("/work")),
        git_dir: PathBuf::from("/work/.git"),
        common_dir: PathBuf::from("/work/.git"),
        linked_worktree: false,
        changes: Changes::Clean,
        upstream: Some(String::from("origin/main")),
        ahead_behind,
    }
}

/// What each node of `dom` is, as the debug text of its type, in drawing order.
fn kinds(dom: &Dom, out: &mut Vec<String>) {
    out.push(format!("{:?}", dom.root.node_type));
    for child in dom.children.as_slice() {
        kinds(child, out);
    }
}

/// The nodes of the counts that are icons, by the name of the icon.
fn icons_of(counts: &Dom) -> Vec<&'static str> {
    let mut all = Vec::new();
    kinds(counts, &mut all);
    all.iter()
        .filter(|k| k.starts_with("Icon"))
        .map(|k| {
            ["arrow_upward", "arrow_downward"]
                .into_iter()
                .find(|name| k.contains(name))
                .unwrap_or("another icon")
        })
        .collect()
}

#[test]
fn the_counts_of_a_chip_are_arrow_icons_and_hold_no_u2191_or_u2193() {
    let counts = chip_counts(&info(Some(Apart { ahead: 1, behind: 2, capped: false }))).expect("counts");
    assert_eq!(icons_of(&counts), ["arrow_upward", "arrow_downward"]);
    let mut all = Vec::new();
    kinds(&counts, &mut all);
    for kind in &all {
        assert!(
            !kind.contains('\u{2191}') && !kind.contains('\u{2193}'),
            "an arrow is drawn as the character: {kind:?}"
        );
    }
    // The numbers are texts of their own, beside the icons.
    let drawn = all.join(" ");
    assert!(drawn.contains('1') && drawn.contains('2'), "{drawn}");
    // A cap says "at least".
    let capped = chip_counts(&info(Some(Apart { ahead: 1, behind: 3, capped: true }))).expect("counts");
    assert_eq!(icons_of(&capped), ["arrow_upward", "arrow_downward"]);
    let mut all = Vec::new();
    kinds(&capped, &mut all);
    assert!(all.join(" ").contains("3+"), "{all:?}");
}

#[test]
fn only_the_side_that_is_apart_has_an_arrow() {
    let ahead = chip_counts(&info(Some(Apart { ahead: 4, behind: 0, capped: false }))).expect("counts");
    assert_eq!(icons_of(&ahead), ["arrow_upward"]);
    let behind = chip_counts(&info(Some(Apart { ahead: 0, behind: 5, capped: false }))).expect("counts");
    assert_eq!(icons_of(&behind), ["arrow_downward"]);
}

#[test]
fn a_chip_with_nothing_apart_or_no_upstream_has_no_counts() {
    assert!(chip_counts(&info(None)).is_none());
    assert!(chip_counts(&info(Some(Apart { ahead: 0, behind: 0, capped: false }))).is_none());
}
