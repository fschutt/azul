//! The orders about the copy of the mail in the drive.
//!
//! The program `azdrive` makes the copy. It runs as two services with two accounts, so that neither can do everything: one reads the new mail, seals it
//! and signs it, and has no key for the storage. The other brings the sealed mail to the storage and cannot open it.
//!
//! ```text
//! Bring 0.5.0 + the program     its accounts, its folders and both services are there. None of them runs yet
//! ShowSender                    the public key with which this server signs each mail
//!                               (a computer of the team lets that key into the drive, and gives the rest: `azdrive cloud mail-server`)
//! SetDrive, SetRules            where the copies go, and of which mailboxes
//! GiveKey                       the key with which this server signs in at the storage. Now both services start
//! ```
//!
//! An order has values and no settings file: the program for root builds the files of both services from it (`server::drive`).

use std::collections::BTreeMap;

use azlin_orders::{Attached, Digest, Does, Role, SecretText};
use serde::{Deserialize, Serialize};

pub use crate::names::Version;
use crate::{mail::Address, Seen, Shown};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
pub enum Order {
    /// What both services do. Nothing is changed.
    Look,
    /// Puts `azdrive` on the server, with the accounts, the folders and the files of both services. The program follows the order as a file. A service that
    /// runs goes on with it, and none is started. A newer program that is there stays. Given again, the order changes nothing.
    Bring { version: Version, sha384: Digest, bytes: u64 },
    /// The public key with which this server signs each mail. It is made when there is none, and stays the same from then on.
    ShowSender,
    /// Where the drive is, and the public key that each copy is sealed to. The services start with it when the server has its key for the storage.
    SetDrive { drive: Drive },
    /// Which mailboxes are copied, and what happens to the mail on the server afterwards. A mailbox that is not in the list is not copied any more.
    SetRules { rules: Rules },
    /// The key with which this server signs in at the storage. It is tried first, and only one that the storage takes is kept.
    GiveKey { key: Key },
    /// Takes that key off the server. The copying stops, and the mail stays where it is.
    TakeKey,
    /// Nothing of this mailbox is deleted on the server until [`Order::GoOnDeleting`], whatever its rule says.
    StopDeleting { address: Address },
    GoOnDeleting { address: Address },
    /// Puts copies back into this mailbox. They follow the order as a file. One that is in the mailbox already is left alone, so the order can be given
    /// again when its answer was lost.
    BringBack { address: Address, sha384: Digest, bytes: u64 },
}

/// The largest file of an order here, 64 MiB. An app sends the mail of a large mailbox with several orders.
pub const FILE_MOST: u64 = 64 << 20;

/// A value that is not what its name says, for example an address of a storage without `azlin://`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Unfit;

impl std::fmt::Display for Unfit {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("not a value for this order")
    }
}

impl std::error::Error for Unfit {}

/// Whether the text has at most `most` characters, and only letters, digits and the ones in `more`.
fn only(text: &str, most: usize, more: &[u8]) -> bool {
    (1..=most).contains(&text.len()) && text.bytes().all(|byte| byte.is_ascii_alphanumeric() || more.contains(&byte))
}

/// A text that was looked at with `$is_fit` when it came.
macro_rules! checked_text {
    ($(#[$about:meta])* $name:ident, $is_fit:expr) => {
        $(#[$about])*
        #[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
        #[serde(try_from = "String", into = "String")]
        pub struct $name(String);

        impl TryFrom<String> for $name {
            type Error = Unfit;

            fn try_from(text: String) -> Result<$name, Unfit> {
                let is_fit: fn(&str) -> bool = $is_fit;
                if is_fit(&text) { Ok($name(text)) } else { Err(Unfit) }
            }
        }

        impl From<$name> for String {
            fn from(text: $name) -> String {
                text.0
            }
        }

        impl $name {
            #[must_use]
            pub fn as_str(&self) -> &str {
                &self.0
            }
        }
    };
}

/// Whether the text has exactly `len` digits, `0` to `9` and `a` to `f`.
fn digits(text: &str, len: usize) -> bool {
    text.len() == len && text.bytes().all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
}

checked_text!(
    /// The address of a storage: `azlin://203.0.113.7:12611/<key of a server>?map=<name of the root key>`. The program that uses it reads it again.
    StorageText,
    |text| text.strip_prefix("azlin://").is_some_and(|rest| only(rest, 1024, b"-._:/[]?=") && rest.starts_with(|first: char| first.is_ascii_alphanumeric() || first == '['))
);

checked_text!(
    /// The name of a storage at its operator, for example `eu1`.
    Cluster,
    |text| (1..=32).contains(&text.len()) && text.bytes().all(|byte| matches!(byte, b'a'..=b'z' | b'0'..=b'9' | b'-'))
);

checked_text!(
    /// The number of a team, a member, a space or a file request, in 32 digits.
    Number,
    |text| digits(text, 32)
);

checked_text!(
    /// The name of the root key of a storage, in 96 digits. What tells two storages with one name apart.
    Root,
    |text| digits(text, 96)
);

checked_text!(
    /// Bytes as base64. The public key of a file request has 1667 bytes today, and the one of a sender 2691.
    Base64,
    |text| only(text, 8192, b"+/=")
);

/// Where the copies go: into one file request of one space. Whoever has the request can put sealed mail there, and cannot read it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Drive {
    pub storage: StorageText,
    pub cluster: Cluster,
    pub root: Root,
    pub space: Number,
    pub request: Number,
    /// The public key of the request, with the number of its kind in front. Only a computer of the team can open what is sealed to it.
    pub seal_to: Base64,
}

/// What is copied, by mailbox.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "BTreeMap<Address, Then>", into = "BTreeMap<Address, Then>")]
pub struct Rules(BTreeMap<Address, Then>);

/// What becomes of the mail on the server after it was copied.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
pub enum Then {
    Stays,
    /// It is deleted when this time is over, counted from the moment in which the storage gave the copy back whole.
    Goes { after: Seconds, old: OldMail },
}

/// The mail that was in the mailbox before the copying began. It is copied in any case.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum OldMail {
    Stays,
    /// It is deleted like new mail.
    Goes,
}

/// At most 30 days.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "u64", into = "u64")]
pub struct Seconds(u64);

impl Seconds {
    pub const MOST: u64 = 30 * 24 * 60 * 60;
}

impl TryFrom<u64> for Seconds {
    type Error = Unfit;

    fn try_from(seconds: u64) -> Result<Seconds, Unfit> {
        if seconds <= Seconds::MOST { Ok(Seconds(seconds)) } else { Err(Unfit) }
    }
}

impl From<Seconds> for u64 {
    fn from(seconds: Seconds) -> u64 {
        seconds.0
    }
}

impl Rules {
    /// `azdrive` takes no more.
    pub const MOST: usize = 1000;

    pub fn iter(&self) -> impl Iterator<Item = (&Address, &Then)> {
        self.0.iter()
    }
}

impl TryFrom<BTreeMap<Address, Then>> for Rules {
    type Error = Unfit;

    fn try_from(rules: BTreeMap<Address, Then>) -> Result<Rules, Unfit> {
        if rules.len() <= Rules::MOST { Ok(Rules(rules)) } else { Err(Unfit) }
    }
}

impl From<Rules> for BTreeMap<Address, Then> {
    fn from(rules: Rules) -> BTreeMap<Address, Then> {
        rules.0
    }
}

/// The key with which a server signs in at the storage. There it is a program of the team, and all that it may do is put files into its request.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Key {
    /// The team.
    pub account: Number,
    /// The number under which the team has this server.
    pub member: Number,
    /// In digits, as the file of `azdrive` has it.
    #[serde(with = "azlin_orders::secret")]
    pub key: SecretText,
}

impl Key {
    /// The most digits. A key has 132 today.
    pub const MOST: usize = 1024;

    /// Whether these can be the digits of a key: two for each byte.
    ///
    /// # Errors
    ///
    /// They are not.
    pub fn check(&self) -> Result<(), Unfit> {
        let key = self.key.expose();
        if (2..=Key::MOST).contains(&key.len()) && key.len() % 2 == 0 && digits(key, key.len()) { Ok(()) } else { Err(Unfit) }
    }
}

impl Order {
    /// For the record of the orders on the server.
    #[must_use]
    pub fn word(&self) -> &'static str {
        match self {
            Order::Look => "drive-look",
            Order::Bring { .. } => "drive-bring",
            Order::ShowSender => "drive-show-sender",
            Order::SetDrive { .. } => "drive-set",
            Order::SetRules { .. } => "drive-set-rules",
            Order::GiveKey { .. } => "drive-give-key",
            Order::TakeKey => "drive-take-key",
            Order::StopDeleting { .. } => "drive-stop-deleting",
            Order::GoOnDeleting { .. } => "drive-go-on-deleting",
            Order::BringBack { .. } => "drive-bring-back",
        }
    }

    #[must_use]
    pub fn attached(&self) -> Attached {
        match self {
            Order::Bring { sha384, bytes, .. } | Order::BringBack { sha384, bytes, .. } => Attached::File { sha384: *sha384, bytes: *bytes },
            Order::Look
            | Order::ShowSender
            | Order::SetDrive { .. }
            | Order::SetRules { .. }
            | Order::GiveKey { .. }
            | Order::TakeKey
            | Order::StopDeleting { .. }
            | Order::GoOnDeleting { .. } => Attached::Nothing,
        }
    }

    /// Who may give it at least.
    #[must_use]
    pub fn least(&self) -> Role {
        match self {
            // reads. The answer names mailboxes and counts, and has no mail and no key
            Order::Look => Role::Admin,
            // the file is a program, and it reads the mail of everybody
            Order::Bring { .. } => Role::Owner,
            // the answer is a public key. It opens nothing before a computer of the team lets it in
            Order::ShowSender => Role::Admin,
            // whoever names the drive and its public key can read the copies. An admin can read the mailboxes themselves already
            Order::SetDrive { .. } => Role::Admin,
            // a rule can delete mail on the server, after a copy of it was proven. An admin can delete whole mailboxes in the mail server
            Order::SetRules { .. } | Order::StopDeleting { .. } | Order::GoOnDeleting { .. } => Role::Admin,
            // the key can add copies and nothing else: that is what the storage lets a mail server do
            Order::GiveKey { .. } | Order::TakeKey => Role::Admin,
            // the file is mail, and becomes nothing else. Everybody can send mail to a mailbox
            Order::BringBack { .. } => Role::Admin,
        }
    }

    /// Whether it changes anything on the server.
    #[must_use]
    pub fn does(&self) -> Does {
        match self {
            Order::Look => Does::Looks,
            Order::Bring { .. }
            // the first time it makes the key
            | Order::ShowSender
            | Order::SetDrive { .. }
            | Order::SetRules { .. }
            | Order::GiveKey { .. }
            | Order::TakeKey
            | Order::StopDeleting { .. }
            | Order::GoOnDeleting { .. }
            | Order::BringBack { .. } => Does::Changes,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Done {
    Looked(Looked),
    Brought(Brought),
    /// The public key of [`Order::ShowSender`].
    Sender(Base64),
    DriveSet(Copying),
    RulesSet,
    /// The storage took it, and both services run with it.
    KeyKept,
    /// Both services have stopped, and the key is gone.
    KeyTaken,
    DeletingStopped,
    DeletingGoesOn,
    Back(Back),
}

/// What became of a program that came with an order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Brought {
    /// The program, an account, a folder or the file of a service was made or replaced.
    New,
    /// All of it was there already.
    AsItWas,
}

/// What became of the copies that came with an order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Back {
    pub restored: u64,
    /// They were in the mailbox already.
    pub present: u64,
    pub failed: u64,
    pub copying: Again,
}

/// The copying stops while mail is put back, so that this mail is not taken for new mail.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Again {
    /// It is as it was before the order.
    AsBefore,
    /// The service did not start again.
    Stands,
}

/// Whether the services were started.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Copying {
    Started,
    /// The server has no key for the storage yet, so they have nowhere to send the copies.
    WaitsForKey,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Looked {
    /// `azdrive` is not on this server.
    NoProgram,
    There(Box<Services>),
}

/// The two services as they say themselves.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Services {
    /// The one that reads the mail and seals it.
    pub reads: Service,
    /// The one that brings the sealed mail to the storage.
    pub sends: Service,
    /// The last lines of the record of the first one: a line of JSON for each step of a message, without its subject and without an address.
    pub record: Seen<String>,
    /// The clock of the server, in seconds since 1970.
    pub now: Seen<u64>,
    /// What `azdrive` says of its version, `azdrive 0.5.0`.
    pub version: Seen<Shown>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Service {
    pub runs: Seen<Runs>,
    /// Its status as JSON, as `azdrive` wrote it. `null` before its first round.
    pub status: Seen<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Runs {
    Yes,
    No,
}

/// Why an order about the copy was not carried out.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum No {
    /// `azdrive` or one of its accounts is not on this server.
    NoProgram,
    /// It could not be read how it is on the server.
    NotRead,
    NotWritten,
    /// systemd did not start the services with what is new.
    NotStarted,
    /// `azdrive` answered that it did not do it, or gave no answer.
    Refused,
    /// These are not the digits of a key.
    KeyUnfit,
    /// This server cannot lock the key up: its systemd is older than version 250.
    NoSeal,
    /// The server does not know where the drive is.
    NoDrive,
    /// systemd did not open the key for the service.
    KeyNotOpened,
    /// `azdrive` is too old: for this app, or for the storage.
    OldProgram,
    /// What the storage said when the key was tried.
    Storage(StorageSays),
    /// The storage took the key, and a service ended by itself with it.
    DidNotStay,
    /// The program that came says of itself that it is another version than the order says.
    OtherVersion,
    /// The program that came does not start here, for example because it is for another processor.
    DoesNotStart,
    /// The one on the server is of this version, which is newer, and stays.
    Newer(Version),
    NoRoom,
    /// An account of the services or one of its folders could not be made.
    NoAccount,
    /// A service did not stop.
    StillRuns,
    /// Why mail did not go back into its mailbox.
    Mailbox(MailboxSays),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum MailboxSays {
    /// It is not copied, so `azdrive` does not know it.
    NoRule,
    /// `azdrive` has no password for it, or the mail server does not take that one.
    Password,
    /// The mail server did not answer.
    Down,
    /// The mail server takes no more mail of this mailbox in this hour.
    TooMuch,
    /// An upgrade works on the mail server. What goes into a mailbox now could go again with the new version.
    Upgrading,
    /// Something that this program has no word for.
    Other,
}

/// What the storage says to a server that signs in with a key.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum StorageSays {
    /// It did not answer.
    Down,
    /// It does not know the key, or not any more. Example: somebody has made a new line for this server since.
    Denied,
    /// It takes no files now: it is full, or nobody has paid for it.
    Full,
    /// Whoever answers is another storage than the one of the drive.
    OtherStorage,
    /// Something that this program has no word for.
    Other,
}

#[cfg(test)]
#[path = "drive_test.rs"]
mod drive_test;
