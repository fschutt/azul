//! The bar's host glue without a window: where a search result is.

use super::*;

#[test]
fn a_result_says_the_folder_it_is_in() {
    assert_eq!(result_folder("docs/notes.txt"), "docs");
    assert_eq!(result_folder("docs/sub/report.md"), "docs/sub");
    assert_eq!(result_folder("notes.txt"), "/", "a file at the root of its drive");
    assert_eq!(result_folder("docs/sub/"), "docs", "a folder's key ends with a slash: it is in its parent");
}

#[test]
fn a_result_of_this_pc_says_its_folder_in_its_drive() {
    let key = crate::find::pc_key("home", "docs/notes.txt");
    assert_eq!(result_folder(&key), "docs", "the drive's id is no part of the folder");
}
