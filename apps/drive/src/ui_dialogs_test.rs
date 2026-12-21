//! The File pages of AzDrive: their order, their stable ids.

use super::*;

#[test]
fn the_pages_are_options_about_close_each_with_a_stable_id() {
    let found: Vec<String> = PAGES.iter().map(|(_, _, word)| ids::backstage_page(word).as_str().to_string()).collect();
    assert_eq!(found, ["__azdrive_backstage-options", "__azdrive_backstage-about", "__azdrive_backstage-close"]);
    assert_eq!(PAGES[PAGE_OPTIONS].2, "options");
    assert_eq!(PAGES[PAGE_ABOUT].2, "about");
    assert_eq!(PAGES[PAGE_CLOSE].2, "close");
    assert_eq!(PAGES.len() - 1, PAGE_CLOSE, "Close is the last row");
}

/// Enter in a dialog's field did nothing: the user had to leave the keyboard for the button.
#[test]
fn enter_is_the_return_key_and_the_keypads() {
    assert!(is_enter(Some(VirtualKeyCode::Return)));
    assert!(is_enter(Some(VirtualKeyCode::NumpadEnter)));
    assert!(!is_enter(Some(VirtualKeyCode::Space)));
    assert!(!is_enter(None));
}
