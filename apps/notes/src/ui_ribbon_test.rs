//! Which tab is selected, and what a click on a tab does to File's page.

use super::*;

#[test]
fn file_is_the_selected_pill_while_its_page_is_the_body_and_home_when_the_page_is_gone() {
    assert_eq!(active_tab(true, 3), FILE_TAB, "the page is File's, whatever tab was chosen last");
    assert_eq!(active_tab(false, FILE_TAB), HOME_TAB, "File left chosen with its page gone shows Home");
    assert_eq!(active_tab(false, 2), 2);
    assert_eq!(active_tab(false, 9), 3, "a tab past the last is the last");
}

#[test]
fn a_click_on_file_opens_its_page_and_a_click_on_another_tab_closes_it() {
    assert_eq!(tab_choice(FILE_TAB), (FILE_TAB, true));
    assert_eq!(tab_choice(HOME_TAB), (HOME_TAB, false));
    assert_eq!(tab_choice(3), (3, false));
    assert_eq!(tab_choice(7), (3, false));
}
