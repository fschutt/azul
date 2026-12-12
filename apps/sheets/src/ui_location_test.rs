//! The location block of the File tab.

use super::*;

#[test]
fn the_crumb_opens_the_page_of_the_backstage_that_lists_the_workbooks() {
    assert_eq!(BACKSTAGE_ITEMS[open_pane()], "Open");
}
