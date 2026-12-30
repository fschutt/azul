//! The orders about the program of the mail server: its file, its service, its first settings and its certificate.
//!
//! ```text
//! LookAtMachine                       is it large enough?
//! Bring 1.4.0 + the archive           the program lies on the server, and nothing runs it yet
//! SetUp 1.4.0 example.org             its account, its files, its service, its first settings
//! crate::Order::OpenPort 25, ...      only now can anybody reach it
//! GetCertificate                      when the names of the domain lead to this server
//! ```
//!
//! The server fetches nothing itself. The app gets the archive, compares it with the list that Azlin signed, and sends it with the order. The order names
//! the digest and is signed with the key of the workspace.

use std::{collections::BTreeSet, net::Ipv4Addr};

use azlin_orders::{Attached, Digest, Does, Role, SecretText};
use serde::{Deserialize, Serialize};

use super::Address;
use crate::{names::DnsName, Seen, Shown};

/// The largest archive, 128 MiB. The one of 1.4.0 has 72 MB.
pub const FILE_MOST: u64 = 128 << 20;

/// The ports of a mail server that others reach, in the order in which a person reads them.
pub static PORTS: [u16; 6] = [25, 587, 465, 993, 80, 443];

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
pub enum Order {
    /// What the server is made of. Nothing is changed.
    LookAtMachine,
    /// How the mail server stands, compared with what [`Order::SetUp`] makes for these names. Nothing is changed.
    Look { domain: DnsName, host: DnsName },
    /// Puts this version beside the one that runs. The archive follows the order as a file. Nothing starts it.
    Bring { version: Version, sha384: Digest, bytes: u64 },
    /// Makes everything that is missing, and leaves alone what is as it should be. It needs the firewall of this program: from the first moment on nobody
    /// reaches the mail server who was not let in.
    SetUp { version: Version, domain: DnsName, host: DnsName },
    /// The mail server gets a certificate for the domain by itself from now on, and a new one before it ends. The authority writes to `contact` when
    /// something is wrong with it.
    GetCertificate { domain: DnsName, contact: Address },
    Restart,
    /// The name and the password of the administrator of the mail server.
    ShowAdministrator,
    /// Stops the mail server, also at the next start of the machine. The mail and the settings stay on the disk, and [`Order::SetUp`] brings it back.
    TakeAway,
}

/// A version of the mail server, `1.4.0`. It is the name of a folder, and holds only numbers and dots.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct Version {
    pub major: u16,
    pub minor: u16,
    pub patch: u16,
}

/// A text that is no version.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NoVersion;

impl std::fmt::Display for NoVersion {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("no version")
    }
}

impl std::error::Error for NoVersion {}

impl std::fmt::Display for Version {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}.{}.{}", self.major, self.minor, self.patch)
    }
}

impl From<Version> for String {
    fn from(version: Version) -> String {
        version.to_string()
    }
}

impl TryFrom<&str> for Version {
    type Error = NoVersion;

    fn try_from(text: &str) -> Result<Version, NoVersion> {
        let mut parts = text.split('.').map(|part| part.parse::<u16>().map_err(|_| NoVersion));
        let mut next = || parts.next().ok_or(NoVersion)?;
        let version = Version { major: next()?, minor: next()?, patch: next()? };
        // `01.4.0`, `+1.4.0` and `1.4.0.0` are other texts for it, and a version has one name only
        if version.to_string() == text { Ok(version) } else { Err(NoVersion) }
    }
}

impl TryFrom<String> for Version {
    type Error = NoVersion;

    fn try_from(text: String) -> Result<Version, NoVersion> {
        Version::try_from(text.as_str())
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Done {
    Machine(Machine),
    Looked(Stand),
    Brought,
    /// How the mail server stands now.
    SetUp(Stand),
    /// It asks for the certificate by itself. That takes a moment, and [`Order::Look`] shows when it is there.
    CertificateAsked,
    Restarted,
    Administrator {
        user: String,
        #[serde(with = "azlin_orders::secret")]
        password: SecretText,
    },
    TakenAway,
}

/// What the server is made of.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Machine {
    /// How the system calls itself, `Debian GNU/Linux 13 (trixie)`.
    pub system: Seen<Shown>,
    /// Bytes.
    pub memory: Seen<u64>,
    /// Bytes that are free where the mail will lie.
    pub free: Seen<u64>,
    /// The address with which it talks to others. Behind a router it is one of the network there.
    pub address: Seen<Ipv4Addr>,
}

/// How the mail server stands.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Stand {
    pub program: Program,
    /// The versions that lie on the server, whether one of them runs or not.
    pub brought: Seen<BTreeSet<Version>>,
    pub runs: Seen<Runs>,
    /// Whether it answers to its administrator.
    pub answers: Answers,
    /// The ports of [`PORTS`] at which it listens.
    pub ports: Seen<BTreeSet<u16>>,
    /// What [`Order::SetUp`] would make or change. The settings are missing here when the mail server does not answer.
    pub differs: Vec<Difference>,
    /// How much of the disk with the mail is in use, in percent.
    pub used: Seen<u8>,
    pub certificate: Seen<Certificate>,
    pub domains: Seen<Vec<Domain>>,
}

/// The program that the service starts.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Program {
    /// The server has no mail server of this program.
    None,
    Is(Version),
    /// There is a service with this name that this program did not write.
    Other,
    NotKnown,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Runs {
    Yes,
    No,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Answers {
    Yes,
    No,
}

/// Something that is not as [`Order::SetUp`] makes it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Difference {
    pub part: Part,
    pub is: Is,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Is {
    Missing,
    Different,
    NotKnown,
}

/// What a mail server is made of.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Part {
    /// The account it runs as.
    Account,
    /// The file that says where its data lie.
    Settings,
    /// The file with its name for the web and the hash of the administrator's password.
    Environment,
    /// The file with the administrator's password.
    Administrator,
    Service,
    /// The domain of the mail.
    Domain,
    /// The name of the server, and the domain for an address that has none.
    Names,
    Listener(Listener),
    /// The address to which others send their reports about the domain.
    Postmaster,
    /// The rule that closes its administration to the outside.
    Doors,
    /// The keys that sign the mail of the domain. It makes them itself.
    Keys,
}

/// Where the mail server waits for connections.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Listener {
    Smtp,
    Submission,
    Submissions,
    Imaps,
    Http,
    Https,
    /// Its administration, for this server alone.
    Admin,
}

/// The certificate that it shows to others.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Certificate {
    /// The one that it made itself. Mail programs warn about it.
    Own,
    /// One of an authority.
    Authority {
        /// `2027-03-09T10:00:00Z`
        ends: Shown,
    },
}

/// A domain of the mail server.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Domain {
    pub name: Shown,
    /// The public keys that its mail is signed with, for the DNS.
    pub keys: Vec<PublicKey>,
}

/// A public key of a domain (DKIM, RFC 6376).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PublicKey {
    /// The first part of its name in the DNS.
    pub selector: Shown,
    pub kind: KeyKind,
    /// As it stands in the DNS: Base64.
    pub key: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum KeyKind {
    Rsa,
    Ed25519,
}

/// Why nothing came of an order about the program.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum No {
    /// The file that came is no archive with the mail server in it.
    Archive,
    /// The program in it says that it is another version.
    OtherVersion,
    /// It does not start here, for example because it is built for another processor.
    DoesNotStart,
    /// The disk has no room for it.
    NoRoom,
    /// It could not be written.
    NotWritten,
    /// This version was not brought to the server.
    NotBrought,
    /// Another version runs here. Its data would not fit, so this order does not replace it.
    OtherRuns(Version),
    /// The server has a service with this name that this program did not write.
    OtherService,
    /// Another program listens at a port of the mail server.
    PortTaken(u16),
    PortsNotKnown,
    /// The firewall of this program is not on, so the new mail server could be reached before it is set up.
    NotLockedDown,
    /// The account of the mail server could not be made.
    NoAccount,
    /// systemd did not take the service.
    NotAtStart,
    /// It did not start with its first settings.
    FirstStart,
    /// It did not take one of its settings.
    Setting(Part),
    /// There is no certificate for a domain that it does not have.
    NoDomain,
}

impl Order {
    #[must_use]
    pub fn word(&self) -> &'static str {
        match self {
            Order::LookAtMachine => "mail-look-at-machine",
            Order::Look { .. } => "mail-look",
            Order::Bring { .. } => "mail-bring",
            Order::SetUp { .. } => "mail-set-up",
            Order::GetCertificate { .. } => "mail-get-certificate",
            Order::Restart => "mail-restart",
            Order::ShowAdministrator => "mail-show-administrator",
            Order::TakeAway => "mail-take-away",
        }
    }

    #[must_use]
    pub fn does(&self) -> Does {
        match self {
            Order::LookAtMachine | Order::Look { .. } | Order::ShowAdministrator => Does::Looks,
            Order::Bring { .. } | Order::SetUp { .. } | Order::GetCertificate { .. } | Order::Restart | Order::TakeAway => Does::Changes,
        }
    }

    #[must_use]
    pub fn least(&self) -> Role {
        match self {
            // read, and no answer has a secret in it
            Order::LookAtMachine | Order::Look { .. } => Role::Admin,
            // the only order whose file is started on the server
            Order::Bring { .. } => Role::Owner,
            // the files, the service and the settings are in this program. An order fills in names and picks a version that an owner brought
            Order::SetUp { .. } | Order::Restart | Order::TakeAway => Role::Admin,
            // names of the workspace, and an authority that this program names
            Order::GetCertificate { .. } => Role::Admin,
            // whoever has it can do everything in the mail server, also without this program
            Order::ShowAdministrator => Role::Owner,
        }
    }

    #[must_use]
    pub fn attached(&self) -> Attached {
        match self {
            Order::Bring { sha384, bytes, .. } => Attached::File { sha384: *sha384, bytes: *bytes },
            Order::LookAtMachine
            | Order::Look { .. }
            | Order::SetUp { .. }
            | Order::GetCertificate { .. }
            | Order::Restart
            | Order::ShowAdministrator
            | Order::TakeAway => Attached::Nothing,
        }
    }
}

#[cfg(test)]
#[path = "program_test.rs"]
mod program_test;
