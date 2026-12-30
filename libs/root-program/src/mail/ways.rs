//! What lets a program into a mailbox without the password of its owner, and what sends mail elsewhere.
//!
//! ```text
//! ListMailboxes { page: first }          the first mailboxes with their app passwords, API keys, passkeys and signed-in programs. next: number 199, `c7`
//! ListMailboxes { page: behind 199, c7 } the ones behind it. next: end
//! ListServer                             the registered programs, and what the server itself sends elsewhere: relays and the copies in the drive too
//! EndWays { ways: [...] }                ends these, looks again, and answers with the ones that are still there
//! ```
//!
//! Which of them belong to a person who leaves is decided in the app.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use super::Mark;
use crate::{Seen, Shown};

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

/// One thing that lets a program in.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
pub enum Way {
    AppPassword { mailbox: Id, id: Id },
    ApiKey { mailbox: Id, id: Id },
    /// The fingerprint reader of a laptop or a security key, in the place of the password.
    Passkey { mailbox: Id, id: Id },
    /// A program or a device that is signed in without a password of its own (OAuth).
    Program { mailbox: Id, id: Id },
    /// A program that an administrator registered. When it goes, every sign-in ends that any mailbox gave it.
    Registered { id: Id },
}

/// A way in, as [`super::Order::EndWays`] names it.
///
/// The mail server gives the number of one that ended to a new one. So an order says also when it was made, for example `2026-12-01T10:00:00Z`: when the
/// person who took over made a new app password in the meantime, it can have the number of the old one, and it stays.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Named {
    pub way: Way,
    pub made: Seen<Shown>,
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
    /// Its app passwords, API keys, passkeys and signed-in programs. Its password is not among them: nobody can say who knows it.
    pub ways: Seen<Vec<Found>>,
    /// What it may do on the mail server that not every mailbox may. Empty: nothing.
    pub rights: Seen<BTreeSet<Right>>,
    pub sends: Seen<Vec<Sends>>,
}

/// A right of an account that a new mailbox does not have. Whoever is signed in at it can use it, for example to read the mail of everybody.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Right {
    /// It is an administrator of the mail server.
    Admin,
    /// It has a role that somebody chose for it, with this name.
    Role(Shown),
    /// Somebody gave it one more permission, for example `impersonate`.
    Permission(Shown),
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

/// Which page of the list. Each one has the number of mailboxes that fits into an answer.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
pub enum Page {
    First,
    Behind(Last),
}

/// The last one of a page. The mail server counts its accounts from the beginning at each question. When somebody deletes one in the meantime, the others move
/// up, and the page behind number 199 would miss one. So the next question names the account that has to be there.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Last {
    pub number: u32,
    pub id: Id,
}

/// Where the list goes on.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Next {
    Behind(Last),
    /// Accounts came or went since the page before. This page is empty, and the list has to be read from its beginning.
    Moved,
    End,
}

/// What belongs to no single mailbox.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WholeServer {
    /// Which password the administrator has now: 16 digits that are others for each password. The server makes these passwords itself, with 192 random bits,
    /// so nobody finds one by its digits.
    pub administrator: Seen<Shown>,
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

/// What a mail server has that can send mail elsewhere. The ones of which there can be many are the last ones, so that a long list cuts none of the others off.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Kind {
    /// Another server that the mail of a domain goes out through.
    Relay,
    /// The drive that gets a sealed copy of the mail, and the key that opens the copies.
    Copy,
    /// Another program that sees each mail while it comes in (MTA hook).
    Hook,
    /// The same, over the older protocol `milter`.
    Milter,
    /// An address on the web that is told what happens on the server.
    WebHook,
    /// A script that runs for all mail.
    Script,
    /// An address that gets the mail for all names that a domain does not have.
    CatchAll,
    /// A mailing list with addresses that are not on this server.
    List,
}

impl Kind {
    /// An answer names each of them. One that is missing in it was not looked at, for example by an older server.
    pub const ALL: [Kind; 8] = [Kind::Relay, Kind::Copy, Kind::Hook, Kind::Milter, Kind::WebHook, Kind::Script, Kind::CatchAll, Kind::List];
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Sender {
    pub name: Shown,
    /// Addresses or servers. Empty for a script. For the copies in the drive once the storage and once the key: `key 0123...`.
    pub to: Vec<Shown>,
}

/// What came of [`super::Order::EndWays`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct EndedWays {
    /// What still lets a program in. A sign-in that is left of a registered program is here as [`Way::Program`], also when the order did not name it. One that
    /// was made at another time than the order says is another one, and is not here.
    /// Not known: the mail server could not be asked again afterwards.
    pub still: Seen<BTreeSet<Way>>,
}

#[cfg(test)]
#[path = "ways_test.rs"]
mod ways_test;
