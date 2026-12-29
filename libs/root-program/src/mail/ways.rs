//! What lets a program into a mailbox without the password of its owner, and what sends mail elsewhere.
//!
//! ```text
//! ListMailboxes { from: 0 }      the first mailboxes with their app passwords, API keys and signed-in programs. next: At(200)
//! ListMailboxes { from: 200 }    the ones behind them. next: End
//! ListServer                     the registered programs, and what the server itself sends elsewhere
//! EndWays { ways: [...] }        ends these, looks again, and answers with the ones that are still there
//! ```
//!
//! Which of them belong to a person who leaves is decided in the app.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use super::Mark;
use crate::Seen;

/// An id that the mail server gave to something. It goes back to the mail server in a request, so it is a plain word: letters, digits and `-_.`.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct Id(String);

/// A text that is no such id.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NoId;

impl std::fmt::Display for NoId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("no id of the mail server")
    }
}

impl std::error::Error for NoId {}

impl TryFrom<String> for Id {
    type Error = NoId;

    fn try_from(text: String) -> Result<Id, NoId> {
        let plain = !text.is_empty() && text.len() <= 128 && text.bytes().all(|byte| byte.is_ascii_alphanumeric() || b"-_.".contains(&byte));
        if plain { Ok(Id(text)) } else { Err(NoId) }
    }
}

impl From<Id> for String {
    fn from(id: Id) -> String {
        id.0
    }
}

impl Id {
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// Words that somebody else wrote, for example the name of an app password. They are shown as text and trusted with nothing. A longer text is cut after
/// 254 characters, and a control character is a space.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(from = "String", into = "String")]
pub struct Shown(String);

impl From<String> for Shown {
    fn from(text: String) -> Shown {
        Shown(text.chars().take(254).map(|letter| if letter.is_control() { ' ' } else { letter }).collect())
    }
}

impl From<&str> for Shown {
    fn from(text: &str) -> Shown {
        Shown::from(text.to_string())
    }
}

impl From<Shown> for String {
    fn from(shown: Shown) -> String {
        shown.0
    }
}

impl Shown {
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// One thing that lets a program in.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
pub enum Way {
    AppPassword { mailbox: Id, id: Id },
    ApiKey { mailbox: Id, id: Id },
    /// A program or a device that is signed in without a password of its own (OAuth).
    Program { mailbox: Id, id: Id },
    /// A program that an administrator registered. When it goes, every sign-in ends that any mailbox gave it.
    Registered { id: Id },
}

/// A way in, with what the mail server says about it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Found {
    pub way: Way,
    pub name: Shown,
    /// As the mail server writes it, for example `2026-12-01T10:00:00Z`.
    pub made: Seen<Shown>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Mailbox {
    pub address: Shown,
    pub lock: Lock,
    /// Its app passwords, API keys and signed-in programs. Its password is not among them, and neither are its passkeys.
    pub ways: Seen<Vec<Found>>,
    pub sends: Seen<Vec<Sends>>,
}

/// Whether [`super::Order::LockMailbox`] was done with a mailbox.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Lock {
    None,
    With(Mark),
}

/// Something in a mailbox that is on and can send its mail elsewhere.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Sends {
    /// A rule sends mail to these addresses, which are not on this server.
    Rule { to: Vec<Shown> },
    /// A script. Where it sends mail is not read here.
    Script { name: Shown },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Mailboxes {
    pub list: Vec<Mailbox>,
    pub next: Next,
}

/// Where the list goes on.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Next {
    At(u32),
    End,
}

/// What belongs to no single mailbox.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WholeServer {
    pub registered: Seen<Vec<Registered>>,
    pub sends: BTreeMap<Kind, Seen<Vec<Sender>>>,
}

/// A program that an administrator registered, so that people can sign in to it with their mailbox.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Registered {
    pub id: Id,
    pub name: Shown,
    /// The addresses of the people whom one asks about it.
    pub contacts: Vec<Shown>,
    pub made: Seen<Shown>,
}

/// What a mail server has that can send mail elsewhere.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Kind {
    /// An address that gets the mail for all names that a domain does not have.
    CatchAll,
    /// A mailing list with addresses that are not on this server.
    List,
    /// Another program that sees each mail while it comes in (MTA hook).
    Hook,
    /// The same, over the older protocol `milter`.
    Milter,
    /// An address on the web that is told what happens on the server.
    WebHook,
    /// A script that runs for all mail.
    Script,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Sender {
    pub name: Shown,
    /// Addresses or servers. Empty for a script.
    pub to: Vec<Shown>,
}

/// What came of [`super::Order::EndWays`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct EndedWays {
    /// What still lets a program in. A sign-in that is left of a registered program is here as [`Way::Program`], also when the order did not name it.
    /// Not known: the mail server could not be asked again afterwards.
    pub still: Seen<BTreeSet<Way>>,
}

#[cfg(test)]
#[path = "ways_test.rs"]
mod ways_test;
