use std::cell::RefCell;

use azul::dom::{CopyAnswer, CopyRefusal};

use super::{line, start, Link, LinkCopy, Offer, Outcome};

const ADDRESS: &str = "http://127.0.0.1:41000/?enter=0123456789abcdef0123456789abcdef";

fn link() -> Link {
    Link::To(ADDRESS.to_string())
}

#[test]
fn a_link_the_browser_takes_is_opened_and_needs_no_window() {
    let asked = RefCell::new(Vec::new());
    let outcome = start(link(), &|address| {
        asked.borrow_mut().push(address.to_string());
        true
    });
    assert_eq!(outcome, Outcome::Opened);
    assert_eq!(*asked.borrow(), [ADDRESS], "the browser was asked for the very link the engine made");
    assert_eq!(outcome.notice(), None);
}

/// The window offers the button and shows no address: one that stands there for longer than a minute opens nothing.
#[test]
fn without_a_browser_the_window_offers_a_new_link_and_shows_no_old_one() {
    let notice = start(link(), &|_| false).notice().expect("the user has to be told");
    assert_eq!(notice.offer, Offer::CopyLink);
    assert!(notice.text.contains("could not open your browser"), "{}", notice.text);
    assert!(notice.text.contains("works once, and for one minute"), "{}", notice.text);
    assert!(!format!("{notice:?}").contains("127.0.0.1"), "{notice:?}");
}

#[test]
fn a_library_without_the_debug_server_is_said_in_plain_words_and_never_opens_the_browser() {
    let outcome = start(Link::NoServer, &|_| panic!("there is nothing to open"));
    assert_eq!(outcome, Outcome::NoServer);
    let notice = outcome.notice().expect("a silent half-working window is the one thing this must not be");
    assert_eq!(notice.offer, Offer::Nothing);
    assert!(notice.text.contains("The editor could not start"), "{}", notice.text);
    assert!(notice.text.contains("built without it"), "{}", notice.text);
    assert_eq!(line(&Link::NoServer), None);
}

#[test]
fn a_terminal_gets_a_link() {
    assert_eq!(line(&link()), Some(format!("AzBuilder editor: {ADDRESS}")));
}

#[test]
fn the_copy_button_says_what_became_of_the_link() {
    assert_eq!(LinkCopy::default().label(), "Copy link");
    assert_eq!(LinkCopy::of(CopyAnswer::Accepted).label(), "Link copied");
    for why in [CopyRefusal::Content, CopyRefusal::System] {
        assert_eq!(LinkCopy::of(CopyAnswer::Refused(why)).label(), "Link not copied. Try again");
    }
    assert_eq!(LinkCopy::of(CopyAnswer::NotKnown).label(), "Copy link");
}
