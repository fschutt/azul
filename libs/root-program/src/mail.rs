//! The orders about the mail server on a server (Stalwart). It is a program of its own: `azlin-root` talks to it as its administrator.

use azlin_orders::SecretText;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
pub enum Order {
    /// Makes a mailbox. One that is there already stays as it is, with its password.
    AddMailbox { address: Address, password: NewPassword },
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
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Done {
    Added(Password),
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
    /// It did not want to make the mailbox, for example because the password is too weak for its rules.
    Refused,
    /// The system gives no random bytes for a password.
    NoRandom,
    /// The password from the order is empty, very long, or has a character in it that no keyboard types, for example the end of a line.
    NoPassword,
    /// The password could not be written down for the program that copies the mail into the drive, so no mailbox was made.
    NotStored,
}

#[cfg(test)]
#[path = "mail_test.rs"]
mod mail_test;
