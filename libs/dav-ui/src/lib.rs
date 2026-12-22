//! azlin-dav-ui: the accounts page AzContacts and AzCalendar share.
//!
//! An account is an address and a password; the servers are found ([`azlin_dav::discover`]), the person ticks
//! what is wanted, and the page says how each account is, in plain words. The app gives its state a [`DavUi`]
//! and says how it shows an entry ([`Host`]); it starts the page when its window is there ([`start`]), puts
//! [`page`] into its settings, hands the person's changes over ([`DavUi::change`]) and asks before it closes
//! ([`DavUi::holds_close`]).

#![forbid(unsafe_code)]

mod jobs;
pub mod model;
mod view;

pub use jobs::{pump, start, Change, DavUi, Host, NotSaved, Step};
pub use view::{page, section};

/// A resource of an app with the page's words behind its own.
#[must_use]
pub fn with_words(tag: &str, own: &str) -> String {
    format!("{own}\n{}", if tag == "de" { DE } else { EN })
}

/// The page's words in English.
pub const EN: &str = include_str!("../resources/en.ftl");
/// The page's words in German.
pub const DE: &str = include_str!("../resources/de.ftl");

#[cfg(test)]
#[path = "words_test.rs"]
mod words_test;
