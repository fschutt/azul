//! Where the mail server of a team is, so that nobody has to type it.
//!
//! Example: Anna's laptop writes "the mail server of example.org is mail.example.org" ([`ThisDevice::tells_mail_address`]). Bob opens AzMail and
//! types his address and his password, and nothing else ([`ThisDevice::mail_address`]).
//!
//! It stands in the team log. A file in a space would not do: each person has a first space of his own, so Bob would not see Anna's. Every member
//! may write such an entry, and AzMail sends a password to the server that it names. So only what an owner or an admin has written counts
//! ([`TeamLog::told_by_an_admin`]), and a program shows a new server to the person before a password goes there. What came from a device that
//! was taken out as lost does not count any more.
//!
//! The servers of the storage read the log. So the entry has the domain and the server, and no mailbox.
//!
//! ```text
//! {"format":1,"domain":"example.org",
//!  "send":{"host":"mail.example.org","port":465,"security":"tls"},
//!  "read":{"host":"mail.example.org","port":993,"security":"tls"}}
//! ```

use std::fmt;

use azlin_client::{enroll::tell_the_team, signed_in::TeamLog};
use azlin_seams::OsEntropy;
use azlin_teamlog::AppName;
use serde::{Deserialize, Serialize};

use super::{change::Sends, fault::Fault, this_device::ThisDevice};

/// Under this name the log has it.
const NAME: &str = "mail";
/// The number of the form.
const FORMAT: u32 = 1;
/// Mail is sent here, encrypted from the first byte (RFC 8314).
const SEND: u16 = 465;
/// Mail is read here with IMAP, encrypted from the first byte.
const READ: u16 = 993;
/// The longest name of a computer in the DNS, and the longest part of one.
const MOST_NAME: usize = 253;
const MOST_LABEL: usize = 63;

/// The mail server of the addresses of one domain.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MailAddress {
    /// The part of the addresses behind the @.
    pub domain: String,
    pub send: MailDoor,
    pub read: MailDoor,
}

/// One door of the server.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MailDoor {
    pub host: String,
    pub port: u16,
    pub security: MailSecurity,
}

/// How a connection is encrypted. There is no word for one that is not.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MailSecurity {
    /// From the first byte on.
    Tls,
    /// It begins without, and both sides change before anything is said.
    Starttls,
}

/// What the log says about the mail server.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AddressIs {
    /// The team has none, or has none any more.
    Nowhere,
    At(MailAddress),
    /// There is one, and this program cannot use it.
    NotReadable(BadAddress),
}

/// Why an address cannot be used.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BadAddress {
    /// A later version of our programs has written it.
    Newer { format: u32 },
    /// It is no text of this form.
    NoAddress,
    /// This is no name of a computer in the DNS.
    NoHost(String),
    NoPort,
}

impl fmt::Display for BadAddress {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            BadAddress::Newer { .. } => f.write_str("a newer version of the program has written it; update this one"),
            BadAddress::NoAddress => f.write_str("it is no address of a mail server"),
            BadAddress::NoHost(name) => write!(f, "{name:?} is no name of a computer (a name like mail.example.org, in letters a to z)"),
            BadAddress::NoPort => f.write_str("the port is 0"),
        }
    }
}

impl std::error::Error for BadAddress {}

/// The text as it stands in the log. The number is read alone first, for a later form has other fields.
#[derive(Serialize, Deserialize)]
struct Written {
    format: u32,
    #[serde(flatten)]
    address: MailAddress,
}

#[derive(Deserialize)]
struct Form {
    format: u32,
}

impl MailAddress {
    /// The server `host` for the addresses of `domain`, with the doors that a mail server of ours has. Without a host it is `mail.<domain>`.
    ///
    /// # Errors
    ///
    /// One of the two is no name in the DNS.
    pub fn of(domain: &str, host: Option<&str>) -> Result<MailAddress, BadAddress> {
        let domain = lower(domain);
        let host = host.map_or_else(|| format!("mail.{domain}"), lower);
        let door = |port| MailDoor {
            host: host.clone(),
            port,
            security: MailSecurity::Tls,
        };
        let address = MailAddress {
            send: door(SEND),
            read: door(READ),
            domain,
        };
        address.checked()
    }

    /// Whether this server has the mailbox `address`. The case of the letters does not count.
    #[must_use]
    pub fn has(&self, address: &str) -> bool {
        address
            .trim()
            .rsplit_once('@')
            .is_some_and(|(_, domain)| domain.eq_ignore_ascii_case(&self.domain))
    }

    fn checked(self) -> Result<MailAddress, BadAddress> {
        for name in [&self.domain, &self.send.host, &self.read.host] {
            if !is_host(name) {
                return Err(BadAddress::NoHost(name.clone()));
            }
        }
        if self.send.port == 0 || self.read.port == 0 {
            return Err(BadAddress::NoPort);
        }
        Ok(self)
    }

    fn written(&self) -> Result<Vec<u8>, BadAddress> {
        let written = Written {
            format: FORMAT,
            address: self.clone(),
        };
        serde_json::to_vec(&written).map_err(|_| BadAddress::NoAddress)
    }

    fn read(body: &[u8]) -> Result<MailAddress, BadAddress> {
        let Form { format } = serde_json::from_slice(body).map_err(|_| BadAddress::NoAddress)?;
        if format != FORMAT {
            return Err(BadAddress::Newer { format });
        }
        let written: Written = serde_json::from_slice(body).map_err(|_| BadAddress::NoAddress)?;
        written.address.checked()
    }
}

fn lower(name: &str) -> String {
    name.trim().trim_end_matches('.').to_ascii_lowercase()
}

/// A name with at least one dot, in small letters. The address of a computer in numbers is none: its certificate would name nobody.
fn is_host(name: &str) -> bool {
    let is_label = |label: &str| {
        let letters = label
            .bytes()
            .all(|b| matches!(b, b'a'..=b'z' | b'0'..=b'9' | b'-'));
        letters && (1..=MOST_LABEL).contains(&label.len()) && !label.starts_with('-') && !label.ends_with('-')
    };
    let last = name.rsplit('.').next().unwrap_or_default();
    name.len() <= MOST_NAME
        && name.contains('.')
        && name.split('.').all(is_label)
        && last.bytes().any(|b| b.is_ascii_lowercase())
}

/// What the log says, as far as it was read.
fn address_in(team: &TeamLog) -> AddressIs {
    let told = name().and_then(|name| team.told_by_an_admin(&name));
    match told.map(|body| (body.is_empty(), MailAddress::read(body))) {
        None | Some((true, _)) => AddressIs::Nowhere,
        Some((false, Ok(address))) => AddressIs::At(address),
        Some((false, Err(why))) => AddressIs::NotReadable(why),
    }
}

/// `None` does not happen: the word is fixed, and the tests read it.
fn name() -> Option<AppName> {
    AppName::new(NAME).ok()
}

impl ThisDevice {
    /// Where the mail server of the team is.
    ///
    /// # Errors
    ///
    /// The log could not be read.
    pub fn mail_address(&self) -> Result<AddressIs, Fault> {
        Ok(address_in(&self.team()?))
    }

    /// The same as far as this computer has read the log. It asks nobody, so it is for a program that has read the lists a moment ago.
    #[must_use]
    pub fn mail_address_as_read(&self) -> AddressIs {
        address_in(&self.team_as_read())
    }

    /// Writes where the mail server is, for the programs of everybody in the team. `None`: there is none any more. An address that stands there
    /// already is not written again, for an entry stays in the log for good.
    ///
    /// # Errors
    ///
    /// The person of this computer is neither an owner nor an admin, or the change was not made.
    pub fn tells_mail_address(&self, address: Option<&MailAddress>) -> Result<(), Fault> {
        let is = address.map_or(AddressIs::Nowhere, |address| AddressIs::At(address.clone()));
        if self.mail_address()? == is {
            return Ok(());
        }
        let body = address.map_or(Ok(Vec::new()), MailAddress::written);
        let body = body.map_err(|why| Fault::Computer(why.to_string()))?;
        let name = AppName::new(NAME).map_err(|why| Fault::Computer(why.to_string()))?;
        self.changes(Sends::New, |inside, _team| {
            Ok(tell_the_team(inside, &name, body.clone(), &mut OsEntropy)?)
        })
    }
}

#[cfg(test)]
#[path = "mail_address_test.rs"]
mod tests;
