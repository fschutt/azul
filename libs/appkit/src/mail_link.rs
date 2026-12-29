//! The link that opens the person's mail program with one receiver.
//!
//! An address in a contact card, a document or a message was written by somebody else. A `mailto:` link has more than the receiver in it:
//! `service@bank.example?bcc=evil@evil.example` adds a second one that the person may not see, `&body=` a text, and a comma another
//! receiver. So the address is read first, and what is not plain in it goes into the link as `%3F`.

use crate::abuse::{encode, misleads};

/// What an address is as a link.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MailLink {
    /// The link, with this one address as its receiver.
    To(String),
    /// The text is no mail address, or more than one.
    NotOneAddress,
}

/// The `mailto:` link of `address`.
#[must_use]
pub fn mail_link(address: &str) -> MailLink {
    let address = address.trim();
    // the signs that part one address from the next, or its name from it, in a mail program's field
    let parts = |c: char| c.is_whitespace() || c.is_control() || misleads(c) || ",;:<>()[]\"\\".contains(c);
    match address.split_once('@') {
        Some((name, host)) if !name.is_empty() && !host.is_empty() && !host.contains('@') && !address.contains(parts) => {
            MailLink::To(format!("mailto:{}@{}", encode(name), encode(host)))
        }
        _ => MailLink::NotOneAddress,
    }
}

#[cfg(test)]
#[path = "mail_link_test.rs"]
mod mail_link_test;
