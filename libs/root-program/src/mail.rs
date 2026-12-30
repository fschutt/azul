//! The orders about the mail server on a server (Stalwart). It is a program of its own: `azlin-root` talks to it as its administrator.

pub mod program;
pub mod relays;
pub mod ways;

use std::collections::BTreeSet;

use azlin_orders::{Attached, Does, Role, SecretText};
use serde::{Deserialize, Serialize};

use self::{
    relays::{OldRelays, Relays},
    ways::{EndedWays, Mailboxes, Named, WholeServer},
};
use crate::Seen;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
pub enum Order {
    /// Makes a mailbox. One that is there already stays as it is, with its password.
    AddMailbox { address: Address, password: NewPassword },
    /// Gives a mailbox a new password that the server makes, and ends what was signed in with the old one.
    NewPassword { address: Address, others: Others },
    /// Locks the mailbox of somebody who is gone. Every way into it ends, nobody is told its new password, and nothing sends its mail elsewhere any more.
    /// The mail stays, and the copy of it into the drive goes on.
    LockMailbox { address: Address },
    /// The mailboxes from this number on, with what lets a program into each and what sends its mail elsewhere. Nothing is changed.
    ListMailboxes { from: u32 },
    /// The registered programs, and what sends mail elsewhere for the whole server. Nothing is changed.
    ListServer,
    /// Ends these ways in. The passwords of the mailboxes stay.
    EndWays { ways: BTreeSet<Named> },
    /// Gives the administrator of the mail server a new password that no person sees, and ends every sign-in from before. All programs that read or send
    /// mail here sign in again.
    NewAdministrator,
    /// The mail of these domains goes through their relays from now on, and the mail of all others goes directly. A relay that is not in the list goes,
    /// with its password.
    SetRelays { relays: Relays },
    /// How much mail a program may put into a mailbox in an hour. The mail server starts again with it.
    SetUploads { uploads: Uploads },
    /// Sends a message to the mailbox, looks for it there with this password, and deletes it.
    TryMailbox {
        address: Address,
        #[serde(with = "azlin_orders::secret")]
        password: SecretText,
    },
    /// Something about the program of the mail server itself.
    Program(program::Order),
}

/// The limit for mail that is put into a mailbox and did not come over the network.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Uploads {
    /// The one from before [`Uploads::Many`].
    Usual,
    /// So much that a whole mailbox can come back at once.
    Many,
}

/// What a new password does to the other ways into the mailbox: app passwords, API keys and passkeys.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Others {
    End,
    Keep,
}

/// Where the password of a mailbox comes from.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
pub enum NewPassword {
    /// The server makes it, and its answer has it once.
    FromServer,
    /// A person typed it.
    Is {
        #[serde(with = "azlin_orders::secret")]
        password: SecretText,
    },
}

/// The address of a mailbox, for example `anna@example.org`, in small letters.
///
/// It becomes the name of a file and stands in requests, so it holds only letters, digits and `. _ % + -`, and no part of it can lead out of a folder.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct Address {
    local: String,
    domain: String,
}

/// Why a text is no address of a mailbox.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NoAddress;

impl std::fmt::Display for NoAddress {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("no address of a mailbox")
    }
}

impl std::error::Error for NoAddress {}

impl TryFrom<String> for Address {
    type Error = NoAddress;

    fn try_from(text: String) -> Result<Address, NoAddress> {
        let (local, domain) = text.split_once('@').ok_or(NoAddress)?;
        let part = |part: &str, more: &[u8]| {
            let first_and_last = [part.bytes().next(), part.bytes().next_back()];
            first_and_last.iter().all(|byte| byte.is_some_and(|byte| byte.is_ascii_alphanumeric() || byte == b'_'))
                && !part.contains("..")
                && part.bytes().all(|byte| byte.is_ascii_alphanumeric() || byte == b'.' || byte == b'-' || more.contains(&byte))
        };
        if text.len() > 254 || local.len() > 64 || !part(local, b"_%+") || !part(domain, b"") {
            return Err(NoAddress);
        }
        Ok(Address { local: local.to_ascii_lowercase(), domain: domain.to_ascii_lowercase() })
    }
}

impl From<Address> for String {
    fn from(address: Address) -> String {
        address.to_string()
    }
}

impl std::fmt::Display for Address {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}@{}", self.local, self.domain)
    }
}

impl Address {
    #[must_use]
    pub fn local(&self) -> &str {
        &self.local
    }

    #[must_use]
    pub fn domain(&self) -> &str {
        &self.domain
    }
}

impl Order {
    /// For the record of the orders on the server.
    #[must_use]
    pub fn word(&self) -> &'static str {
        match self {
            Order::AddMailbox { .. } => "mail-add-mailbox",
            Order::NewPassword { .. } => "mail-new-password",
            Order::LockMailbox { .. } => "mail-lock-mailbox",
            Order::ListMailboxes { .. } => "mail-list-mailboxes",
            Order::ListServer => "mail-list-server",
            Order::EndWays { .. } => "mail-end-ways",
            Order::NewAdministrator => "mail-new-administrator",
            Order::SetRelays { .. } => "mail-set-relays",
            Order::SetUploads { .. } => "mail-set-uploads",
            Order::TryMailbox { .. } => "mail-try-mailbox",
            Order::Program(order) => order.word(),
        }
    }

    /// Whether it changes the server.
    #[must_use]
    pub fn does(&self) -> Does {
        match self {
            Order::ListMailboxes { .. } | Order::ListServer => Does::Looks,
            Order::AddMailbox { .. }
            | Order::NewPassword { .. }
            | Order::LockMailbox { .. }
            | Order::EndWays { .. }
            | Order::NewAdministrator
            | Order::SetRelays { .. }
            | Order::SetUploads { .. }
            // a message comes and goes
            | Order::TryMailbox { .. } => Does::Changes,
            Order::Program(order) => order.does(),
        }
    }

    /// Who may give it at least. Admins manage the people of a workspace, and mailboxes are a part of that.
    #[must_use]
    pub fn least(&self) -> Role {
        match self {
            // read. No answer holds a password
            Order::ListMailboxes { .. } | Order::ListServer => Role::Admin,
            // an admin can give anybody a new password, also an owner, and read their mail with it. The mail server lets its administrator do the same,
            // and somebody has to help a person who forgot the password. It gives no right on this server
            Order::AddMailbox { .. } | Order::NewPassword { .. } => Role::Admin,
            // take ways away
            Order::LockMailbox { .. } | Order::EndWays { .. } => Role::Admin,
            // the new password goes into a file of root, and no answer has it
            Order::NewAdministrator => Role::Admin,
            // a relay reads the mail that leaves through it. An admin can read the mailboxes themselves already
            Order::SetRelays { .. } => Role::Admin,
            // one of two limits, for people who can sign in
            Order::SetUploads { .. } => Role::Admin,
            // whoever gives it has the password already
            Order::TryMailbox { .. } => Role::Admin,
            Order::Program(order) => order.least(),
        }
    }

    #[must_use]
    pub fn attached(&self) -> Attached {
        match self {
            Order::Program(order) => order.attached(),
            Order::AddMailbox { .. }
            | Order::NewPassword { .. }
            | Order::LockMailbox { .. }
            | Order::ListMailboxes { .. }
            | Order::ListServer
            | Order::EndWays { .. }
            | Order::NewAdministrator
            | Order::SetRelays { .. }
            | Order::SetUploads { .. }
            | Order::TryMailbox { .. } => Attached::Nothing,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Done {
    Added(Password),
    Renewed(Renewed),
    Locked(Locked),
    Mailboxes(Mailboxes),
    WholeServer(WholeServer),
    EndedWays(EndedWays),
    NewAdministrator,
    Relays(OldRelays),
    Uploads(Uploads),
    Tried(Tried),
    Program(program::Done),
}

/// What became of the message to a mailbox. The time is the one from the moment when the mail server took it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Tried {
    /// The mailbox has another password. Nothing was sent.
    NotLetIn,
    /// The mail server did not take the message.
    NotTaken,
    /// It took the message, which was not in the mailbox after this time.
    Late { seconds: u64 },
    Arrived { seconds: u64 },
}

/// What a lock did. The old password is out in any case, also when another part could not be done.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Locked {
    pub mark: Mark,
    /// Not known: an app password, an API key or a passkey may still be there.
    pub ways_in: Seen<WaysIn>,
    /// Not known: a program may still be signed in.
    pub programs: Seen<usize>,
    /// Not known: an address may still be told about new mail.
    pub notices: Seen<usize>,
    /// How many rules, scripts and vacation answers were on and are off now. Not known: one may still send the mail elsewhere.
    pub sends: Seen<usize>,
    pub copy: DriveCopy,
}

/// What a lock writes in front of the description of a mailbox: `azlin-locked-` and 16 random digits.
///
/// Later it tells the locked mailbox from one that came back from an old copy of the mail server. The numbers of the mail server cannot do that, because
/// it uses them again.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct Mark(String);

/// A text that is no mark.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NoMark;

impl std::fmt::Display for NoMark {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("no mark of a locked mailbox")
    }
}

impl std::error::Error for NoMark {}

impl Mark {
    const BEGINS: &'static str = "azlin-locked-";

    #[must_use]
    pub fn made(random: &[u8; 8]) -> Mark {
        Mark(format!("{}{:016x}", Mark::BEGINS, u64::from_be_bytes(*random)))
    }

    /// The mark at the beginning of a description.
    #[must_use]
    pub fn of(description: &str) -> Option<Mark> {
        Mark::try_from(description.split_whitespace().next()?.to_string()).ok()
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl TryFrom<String> for Mark {
    type Error = NoMark;

    fn try_from(text: String) -> Result<Mark, NoMark> {
        let digits = text.strip_prefix(Mark::BEGINS).ok_or(NoMark)?;
        if digits.len() == 16 && digits.bytes().all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f')) { Ok(Mark(text)) } else { Err(NoMark) }
    }
}

impl From<Mark> for String {
    fn from(mark: Mark) -> String {
        mark.0
    }
}

/// What a new password did. The password is in force in any case, also when another part could not be done.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Renewed {
    #[serde(with = "azlin_orders::secret")]
    pub password: SecretText,
    /// Not known: an app password, an API key or a passkey may still be there.
    pub ways_in: Seen<WaysIn>,
    /// How many programs were signed in without a password of their own (OAuth) and are out now. Not known: one may still be in.
    pub programs: Seen<usize>,
    /// How many addresses were told about new mail (push subscriptions) and are not any more. Not known: one may still be told.
    pub notices: Seen<usize>,
    /// How many rules and scripts of the mailbox are on. They stay, and one of them can send the mail elsewhere.
    pub rules: Seen<usize>,
    pub copy: DriveCopy,
}

/// App passwords, API keys and passkeys: how many ended, and how many stay.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WaysIn {
    pub app_passwords: usize,
    pub api_keys: usize,
    pub passkeys: usize,
    pub kept: usize,
}

/// The password for the program that copies the mail into the drive.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum DriveCopy {
    Written,
    /// The server does not have that program.
    NoCopy,
    /// It has the old password, so it copies nothing until it gets the new one.
    NotWritten,
}

/// The password that the mailbox has now.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Password {
    /// The server made this one. It keeps no copy that a person can read later.
    Made {
        #[serde(with = "azlin_orders::secret")]
        password: SecretText,
    },
    /// The one from the order.
    AsTyped,
}

/// Why an order about the mail server was not carried out.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum No {
    /// There is no mail server here that AzWorkspace set up.
    NotThere,
    /// The file with the password of its administrator could not be read.
    Administrator,
    /// Nobody listens where the mail server is administered, for example because it starts just now.
    NotUp,
    /// Another program than the mail server listens there. It got nothing.
    OtherProgram,
    /// It could not be found out who listens there, so nothing was sent.
    ListenerNotKnown,
    /// The mail server does not take the password of its administrator.
    NotLetIn,
    /// It answered something that this program does not understand.
    Answer,
    /// It has no such domain.
    NoDomain,
    /// There is a mailbox, a group or a list with this address already.
    AddressTaken,
    /// Nobody has this address.
    NoMailbox,
    /// The address belongs to a group or a list, which has no password.
    NotAMailbox,
    /// It did not want to make the mailbox, for example because the password is too weak for its rules.
    Refused,
    /// The system gives no random bytes for a password.
    NoRandom,
    /// The files with the password of its administrator could not be written.
    NotWritten,
    /// It did not start again.
    NotStarted,
    /// Its administrator has a new password. The key of its tokens is the old one, so a sign-in from before can be good for another hour.
    OldTokens,
    /// The password from the order is empty, very long, or has a character in it that no keyboard types, for example the end of a line.
    NoPassword,
    /// The password could not be written down for the program that copies the mail into the drive, so no mailbox was made.
    NotStored,
    /// The mail server has the new settings, and works with the old ones until it starts again.
    NotReloaded,
    Program(program::No),
}

#[cfg(test)]
#[path = "mail_test.rs"]
mod mail_test;
