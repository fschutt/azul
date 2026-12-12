//! The pieces of the provider module that are no network: paths, pages, README choice.

use super::*;
use crate::model::TreeKind;

fn entry(path: &str, kind: TreeKind) -> TreeEntry {
    TreeEntry {
        path: path.to_string(),
        kind,
        sha: String::from("x"),
        size: None,
    }
}

#[test]
fn a_repo_path_names_itself() {
    assert_eq!(RepoPath::new("acme", "api").full(), "acme/api");
    assert_eq!(RepoPath::new("group/sub", "api").full(), "group/sub/api");
}

#[test]
fn an_empty_page_has_no_next() {
    let page: Page<u8> = Page::default();
    assert!(page.items.is_empty() && !page.has_next);
}

#[test]
fn the_readme_is_markdown_first_then_the_other_forms() {
    let entries = vec![
        entry("README.rst", TreeKind::File),
        entry("README.md", TreeKind::File),
        entry("readme", TreeKind::File),
    ];
    assert_eq!(pick_readme(&entries).map(|e| e.path.as_str()), Some("README.md"));
    let rst = vec![entry("README", TreeKind::File), entry("Readme.TXT", TreeKind::File)];
    assert_eq!(pick_readme(&rst).map(|e| e.path.as_str()), Some("Readme.TXT"));
    let bare = vec![entry("src", TreeKind::Dir), entry("README", TreeKind::File)];
    assert_eq!(pick_readme(&bare).map(|e| e.path.as_str()), Some("README"));
    let other = vec![entry("README.fr.md", TreeKind::File)];
    assert_eq!(pick_readme(&other).map(|e| e.path.as_str()), Some("README.fr.md"));
}

#[test]
fn a_folder_called_readme_is_no_readme() {
    let entries = vec![entry("README.md", TreeKind::Dir), entry("main.rs", TreeKind::File)];
    assert!(pick_readme(&entries).is_none());
    assert!(pick_readme(&[]).is_none());
}

#[test]
fn the_readme_of_a_subfolder_listing_is_found_by_its_file_name() {
    let entries = vec![entry("docs/README.md", TreeKind::File)];
    assert_eq!(pick_readme(&entries).map(|e| e.path.as_str()), Some("docs/README.md"));
}

#[test]
fn filters_default_to_open_newest_updated() {
    let filter = ItemFilter::default();
    assert_eq!(filter.state, StateFilter::Open);
    assert_eq!(filter.sort, SortBy::Updated);
    assert!(!filter.ascending);
}
