use std::cell::RefCell;

use super::{copy_label, start, Outcome};

const ADDRESS: &str = "http://127.0.0.1:41000/?key=0123456789abcdef0123456789abcdef";

#[test]
fn an_address_the_browser_takes_is_opened_and_needs_no_window() {
    let asked = RefCell::new(Vec::new());
    let outcome = start(Some(ADDRESS.to_string()), &|address| {
        asked.borrow_mut().push(address.to_string());
        true
    });
    assert_eq!(outcome, Outcome::Opened(ADDRESS.to_string()));
    assert_eq!(*asked.borrow(), [ADDRESS], "the browser was asked for the very address the engine gave");
    assert_eq!(outcome.notice(), None);
}

#[test]
fn an_address_no_browser_takes_is_shown_in_a_window_for_the_user_to_copy() {
    let outcome = start(Some(ADDRESS.to_string()), &|_| false);
    assert_eq!(outcome, Outcome::NoBrowser(ADDRESS.to_string()));
    let notice = outcome.notice().expect("the user has to be told");
    assert_eq!(notice.address.as_deref(), Some(ADDRESS), "the window carries the address, key and all");
    assert!(notice.text.contains("could not open your browser"), "{}", notice.text);
}

#[test]
fn a_library_without_the_debug_server_is_said_in_plain_words_and_never_opens_the_browser() {
    let outcome = start(None, &|_| panic!("there is nothing to open"));
    assert_eq!(outcome, Outcome::NoServer);
    let notice = outcome.notice().expect("a silent half-working window is the one thing this must not be");
    assert_eq!(notice.address, None);
    assert!(notice.text.contains("server for it is not running"), "{}", notice.text);
    assert!(notice.text.contains("built without it, or it could not start"), "{}", notice.text);
    assert_eq!(outcome.line(), None);
}

#[test]
fn a_terminal_gets_the_address_whether_or_not_the_browser_opened() {
    assert_eq!(Outcome::Opened(ADDRESS.to_string()).line(), Some(format!("AzBuilder editor: {ADDRESS}")));
    assert_eq!(Outcome::NoBrowser(ADDRESS.to_string()).line(), Some(format!("AzBuilder editor: {ADDRESS}")));
}

#[test]
fn the_copy_button_says_that_the_link_was_copied() {
    assert_eq!(copy_label(false), "Copy link");
    assert_eq!(copy_label(true), "Link copied");
}
