//! Where the mail servers of a team are, so that nobody has to type them.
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
//! {"format":1,"servers":[
//!  {"domain":"example.org",
//!   "send":{"host":"mail.example.org","port":465,"security":"tls"},
//!   "read":{"host":"mail.example.org","port":993,"security":"tls"}}]}
//! ```
//!
//! A new entry takes the place of the one before, so it has the servers of all domains of the team ([`MailChange`]).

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

/// What the log says about the mail servers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AddressIs {
    /// The team has none, or has none any more.
    Nowhere,
    /// One for each domain, in the order of the domains. There is at least one.
    At(Vec<MailAddress>),
    /// There is one, and this program cannot use it.
    NotReadable(BadAddress),
}

/// What an owner or an admin changes about the mail servers of the team.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MailChange {
    /// This server has the addresses of its domain. The one that stood there for them goes.
    At(MailAddress),
    /// There is no server for the addresses of this domain any more.
    Not(String),
    /// There is no server any more.
    None,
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
    /// The server is not at the domain of the addresses. No program sends a password there because of an entry.
    Elsewhere { host: String, domain: String },
    NoPort,
}

impl fmt::Display for BadAddress {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            BadAddress::Newer { .. } => f.write_str("a newer version of the program has written it; update this one"),
            BadAddress::NoAddress => f.write_str("it is no address of a mail server"),
            BadAddress::NoHost(name) => write!(f, "{name:?} is no name of a computer (a name like mail.example.org, in letters a to z)"),
            BadAddress::Elsewhere { host, domain } => write!(
                f,
                "{host} is not at {domain}, so AzMail would give no password to it. Give the server a name like mail.{domain} in the DNS"
            ),
            BadAddress::NoPort => f.write_str("the port is 0"),
        }
    }
}

impl std::error::Error for BadAddress {}

/// The text as it stands in the log. The number is read alone first, for a later form has other fields.
#[derive(Serialize, Deserialize)]
struct Written {
    format: u32,
    servers: Vec<MailAddress>,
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
    /// One of the two is no name in the DNS, or the server is not at the domain.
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
        let address = address.checked()?;
        let (host, domain) = (&address.send.host, &address.domain);
        let is_there = host == domain || host.strip_suffix(domain.as_str()).is_some_and(|below| below.ends_with('.'));
        if !is_there {
            return Err(BadAddress::Elsewhere { host: host.clone(), domain: domain.clone() });
        }
        Ok(address)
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
}

impl AddressIs {
    fn of(servers: Vec<MailAddress>) -> AddressIs {
        if servers.is_empty() {
            AddressIs::Nowhere
        } else {
            AddressIs::At(servers)
        }
    }

    fn read(body: &[u8]) -> AddressIs {
        match servers_in(body) {
            Ok(servers) => AddressIs::of(servers),
            Err(why) => AddressIs::NotReadable(why),
        }
    }

    /// The body of the entry. An empty one says that there is no server.
    ///
    /// # Errors
    ///
    /// What stands there now cannot be used, so this program does not write it either.
    fn written(&self) -> Result<Vec<u8>, BadAddress> {
        let servers = match self {
            AddressIs::Nowhere => return Ok(Vec::new()),
            AddressIs::At(servers) => servers.clone(),
            AddressIs::NotReadable(why) => return Err(why.clone()),
        };
        let written = Written {
            format: FORMAT,
            servers,
        };
        serde_json::to_vec(&written).map_err(|_| BadAddress::NoAddress)
    }

    /// What stands there after the change.
    ///
    /// # Errors
    ///
    /// A later version of our programs has written the servers. This one would lose those of the other domains.
    fn with(self, change: &MailChange) -> Result<AddressIs, BadAddress> {
        let domain = match change {
            MailChange::None => return Ok(AddressIs::Nowhere),
            MailChange::At(server) => server.domain.clone(),
            MailChange::Not(domain) => lower(domain),
        };
        let mut servers = match self {
            AddressIs::Nowhere => Vec::new(),
            AddressIs::At(servers) => servers,
            AddressIs::NotReadable(why @ BadAddress::Newer { .. }) => return Err(why),
            // Nobody can use it, so nothing is lost with it.
            AddressIs::NotReadable(
                BadAddress::NoAddress | BadAddress::NoHost(_) | BadAddress::Elsewhere { .. } | BadAddress::NoPort,
            ) => Vec::new(),
        };
        servers.retain(|server| server.domain != domain);
        if let MailChange::At(server) = change {
            servers.push(server.clone());
        }
        servers.sort_by(|one, other| one.domain.cmp(&other.domain));
        Ok(AddressIs::of(servers))
    }
}

fn servers_in(body: &[u8]) -> Result<Vec<MailAddress>, BadAddress> {
    if body.is_empty() {
        return Ok(Vec::new());
    }
    let Form { format } = serde_json::from_slice(body).map_err(|_| BadAddress::NoAddress)?;
    if format != FORMAT {
        return Err(BadAddress::Newer { format });
    }
    let written: Written = serde_json::from_slice(body).map_err(|_| BadAddress::NoAddress)?;
    written.servers.into_iter().map(MailAddress::checked).collect()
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
    told.map_or(AddressIs::Nowhere, AddressIs::read)
}

/// `None` does not happen: the word is fixed, and the tests read it.
fn name() -> Option<AppName> {
    AppName::new(NAME).ok()
}

impl ThisDevice {
    /// Where the mail servers of the team are.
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

    /// Writes where the mail servers are, for the programs of everybody in the team. What stands there already is not written again, for an entry
    /// stays in the log for good. The answer says what stands there now.
    ///
    /// # Errors
    ///
    /// The person of this computer is neither an owner nor an admin, or the change was not made.
    pub fn tells_mail_address(&self, change: &MailChange) -> Result<AddressIs, Fault> {
        let not_so = |why: BadAddress| Fault::Computer(why.to_string());
        let is = self.mail_address()?;
        if is.clone().with(change).map_err(not_so)? == is {
            return Ok(is);
        }
        let name = AppName::new(NAME).map_err(|why| Fault::Computer(why.to_string()))?;
        self.changes(Sends::New, |inside, team| {
            // From the log as it is now: another admin can have written the server of another domain a moment ago.
            let body = address_in(team).with(change).and_then(|then| then.written());
            Ok(tell_the_team(inside, &name, body.map_err(not_so)?, &mut OsEntropy)?)
        })?;
        Ok(self.mail_address_as_read())
    }
}

#[cfg(test)]
#[path = "mail_address_test.rs"]
mod tests;
