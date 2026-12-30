//! The orders about the program of the mail server: its file, its service, its first settings and its certificate.
//!
//! ```text
//! LookAtMachine                       is it large enough?
//! Bring 1.4.0 + the archive           the program lies on the server, and nothing runs it yet
//! SetUp 1.4.0 example.org             its account, its files, its service, its first settings
//! crate::Order::OpenPort 25, ...      only now can anybody reach it
//! GetCertificate                      when the names of the domain lead to this server
//!
//! Bring 1.5.0 + the archive
//! Upgrade 1.5.0                       goes on after the answer. Look says how far it is
//! ```
//!
//! The server fetches nothing itself. The app gets the archive, compares it with the list that Azlin signed, and sends it with the order. The order names
//! the digest and is signed with the key of the workspace.

use std::{collections::BTreeSet, net::Ipv4Addr};

use azlin_orders::{send::Processor, Attached, Digest, Does, Role, SecretText};
use serde::{Deserialize, Serialize};

use super::Address;
pub use crate::names::Version;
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
    ///
    /// This version changes the mail of an older one that was taken away, so that mail is copied first. A service on the server does it, because it takes
    /// long with much mail: the answer is [`Done::CopyBegun`], [`Stand::older_mail`] says how far it is, and then this order is given once more.
    SetUp { version: Version, domain: DnsName, host: DnsName },
    /// Begins to put this version in the place of the one that runs. The rest is done by a service on the server, whatever becomes of the connection, and
    /// [`Stand::upgrade`] says how far it is. The new version works on the data only after there is a copy of them, and nobody else reaches it until it was
    /// compared with the old one. When it is worse, the old version comes back with the copy.
    Upgrade { to: Version },
    /// The mail server gets a certificate for the domain by itself from now on, and a new one before it ends. The authority writes to `contact` when
    /// something is wrong with it.
    GetCertificate { domain: DnsName, contact: Address },
    Restart,
    /// Deletes what upgrades left on the disk ([`Stand::old_data`]). It cannot be taken back.
    DeleteOldData,
    /// The name and the password of the administrator of the mail server.
    ShowAdministrator,
    /// Stops the mail server, also at the next start of the machine. The mail and the settings stay on the disk, and [`Order::SetUp`] brings it back.
    TakeAway,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Done {
    Machine(Machine),
    Looked(Stand),
    Brought,
    /// How the mail server stands now.
    SetUp(Stand),
    /// The mail of an older version is copied, and nothing is set up yet ([`Order::SetUp`]).
    CopyBegun,
    /// It has begun, and [`Order::Look`] shows how far it is.
    UpgradeBegun,
    /// It asks for the certificate by itself. That takes a moment, and [`Order::Look`] shows when it is there.
    CertificateAsked,
    Restarted,
    OldDataDeleted,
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
    pub processor: Processor,
    /// Bytes.
    pub memory: Seen<u64>,
    /// Bytes that are free where the mail will lie.
    pub free: Seen<u64>,
    /// The address with which it talks to others. Behind a router it is one of the network there.
    pub address: Seen<Ipv4Addr>,
    /// The version of its OpenSSH as its package calls it, `1:10.0p1-7`.
    pub openssh: Seen<Shown>,
    pub waiting: Seen<Waiting>,
    /// The mail server that is there already.
    pub program: Program,
}

/// How many packages have a newer version that is not installed.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Waiting {
    pub all: u64,
    /// Those among them that close a hole.
    pub security: u64,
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
    pub upgrade: Upgrade,
    pub older_mail: OlderMail,
    /// The bytes that upgrades left on the disk: the data as they were before, and those of a version that went again. No mail server uses them.
    /// [`Seen::NotKnown`] while an upgrade works or older mail is copied.
    pub old_data: Seen<u64>,
}

/// The copy that [`Order::SetUp`] makes of the mail of an older version.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum OlderMail {
    /// No copy is made: there is no older mail, or it was copied and the new version can be set up.
    None,
    /// It goes on by itself, also when the server starts anew. While it does, every order that changes the mail server is refused with [`No::Upgrading`].
    Copies { of: Version, to: Version },
    /// The mail could not be read or the copy could not be written. The mail is as it was, and [`Order::SetUp`] begins again.
    NotCopied { of: Version },
    NotKnown,
}

/// The last upgrade of the mail server.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Upgrade {
    /// There was none.
    None,
    /// It goes on by itself. While it does, every order that changes the mail server is refused with [`No::Upgrading`].
    Works {
        from: Version,
        to: Version,
        step: Step,
        /// Why the last try of this step did not work. It is tried again once a minute.
        trouble: BTreeSet<Trouble>,
    },
    Done {
        from: Version,
        to: Version,
        /// The folder with the data as they were before it.
        copy: Shown,
    },
    /// The new version was worse, so the old one runs again.
    WentBack {
        from: Version,
        to: Version,
        why: BTreeSet<Trouble>,
        /// What is worse than before although the old version runs.
        now: BTreeSet<Trouble>,
        data: Data,
    },
    NotKnown,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Step {
    /// The mail server is off, and its data are copied.
    Copies,
    /// The new version runs, and nobody else reaches it.
    Tests,
    /// The new version is as good as the old one, and everybody reaches it again.
    Opens,
    /// The old version gets its place back.
    GoesBack,
}

/// What became of the data when the old version came back.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Data {
    /// The new version never ran.
    Untouched,
    /// The copy is in use again. The data of the new version lie in this folder.
    FromTheCopy { new: Shown },
}

/// What went wrong in an upgrade, or is worse than before it.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Trouble {
    DoesNotStop,
    /// The data could not be copied.
    NoCopy,
    /// The data could not be put back.
    NotPutBack,
    /// A file of the service could not be written.
    NotWritten,
    /// systemd did not take the service.
    NotAtStart,
    /// Others could not be kept away from the new version, or let in again.
    Firewall,
    DoesNotStart,
    DoesNotAnswer,
    /// It listened here before.
    PortClosed(u16),
    PortsNotKnown,
    DomainGone(Shown),
    /// The key with this selector.
    KeyGone(Shown),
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
    /// The pages of its administration. When they are on, it fetches them from the internet, at the start and later again, without a look at who made them.
    Pages,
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
    /// The owner of the server closed `/opt` for all accounts but root, so the mail server could not start its program there.
    FolderClosed,
    /// This version was not brought to the server.
    NotBrought,
    /// Another version runs here. [`Order::Upgrade`] replaces it by a newer one.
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
    /// An upgrade works on the mail server, or older mail is copied for it.
    Upgrading,
    /// The file that says whether an upgrade works cannot be read.
    UpgradeNotKnown,
    /// This version runs already, or a newer one.
    NotNewer,
    /// The data are on a disk of their own or behind a link, so they cannot be changed for a copy in one step.
    DataElsewhere,
    /// Nobody can say how large the data are, or how much is free.
    RoomNotKnown,
    /// The mail on the server is from this version, which is newer. An older one cannot read it.
    OlderThanData(Version),
    /// There is mail on the server, and nobody knows from which version.
    DataNotKnown,
}

impl Order {
    #[must_use]
    pub fn word(&self) -> &'static str {
        match self {
            Order::LookAtMachine => "mail-look-at-machine",
            Order::Look { .. } => "mail-look",
            Order::Bring { .. } => "mail-bring",
            Order::SetUp { .. } => "mail-set-up",
            Order::Upgrade { .. } => "mail-upgrade",
            Order::GetCertificate { .. } => "mail-get-certificate",
            Order::Restart => "mail-restart",
            Order::DeleteOldData => "mail-delete-old-data",
            Order::ShowAdministrator => "mail-show-administrator",
            Order::TakeAway => "mail-take-away",
        }
    }

    #[must_use]
    pub fn does(&self) -> Does {
        match self {
            Order::LookAtMachine | Order::Look { .. } | Order::ShowAdministrator => Does::Looks,
            Order::Bring { .. }
            | Order::SetUp { .. }
            | Order::Upgrade { .. }
            | Order::GetCertificate { .. }
            | Order::Restart
            | Order::DeleteOldData
            | Order::TakeAway => Does::Changes,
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
            Order::SetUp { .. } | Order::Upgrade { .. } | Order::Restart | Order::TakeAway => Role::Admin,
            // there may be no other copy of the mail
            Order::DeleteOldData => Role::Owner,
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
            | Order::Upgrade { .. }
            | Order::GetCertificate { .. }
            | Order::Restart
            | Order::DeleteOldData
            | Order::ShowAdministrator
            | Order::TakeAway => Attached::Nothing,
        }
    }
}

#[cfg(test)]
#[path = "program_test.rs"]
mod program_test;
