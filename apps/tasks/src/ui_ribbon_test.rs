//! Which tab is selected, and what a click on a tab does to the FILE pages.

use std::sync::Arc;

use azul_pim::testing::TempDir;
use azul_storage::LocalDrive;

use super::*;

fn state() -> (Tasks, TempDir) {
    let dir = TempDir::create();
    let s = Tasks::new(Arc::new(LocalDrive::new(&dir.0)), dir.0.clone(), View::Smart(Smart::All));
    (s, dir)
}

#[test]
fn file_is_the_selected_pill_while_its_pages_are_the_body_and_home_when_they_are_gone() {
    assert_eq!(active_tab(true, 2), FILE_TAB, "the pages are File's, whatever tab was chosen last");
    assert_eq!(active_tab(false, FILE_TAB), HOME_TAB, "File left chosen with its pages gone shows Home");
    assert_eq!(active_tab(false, 2), 2);
    assert_eq!(active_tab(false, HOME_TAB), HOME_TAB);
}

#[test]
fn a_click_on_file_opens_the_settings_and_a_click_on_another_tab_closes_the_pages() {
    let (mut s, _dir) = state();
    assert!(s.page.is_none());
    choose_tab(&mut s, FILE_TAB);
    assert_eq!(s.page, Some(Page::Settings));
    // a page that is open stays the page
    s.page = Some(Page::About);
    choose_tab(&mut s, FILE_TAB);
    assert_eq!(s.page, Some(Page::About));
    choose_tab(&mut s, 2);
    assert_eq!(s.page, None);
    assert_eq!(s.ribbon_tab, 2);
}
