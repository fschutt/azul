//! What the workspace keeps about access: who holds what, the jobs that take it away, what is still
//! open. Saved in `workspace.json` beside the people, no secret in it.

use serde::{Deserialize, Serialize};

pub use crate::access::way::Job;
use crate::{
    admin_model::{Id, Who},
    words::Words,
};

/// The most finished jobs that are kept. The log has all of them.
pub const MAX_FINISHED: usize = 300;
/// The most ways in, places and steps that are open at the same time, in all jobs together. An open one is never dropped: a change
/// that needs more is refused. With this many the saved file stays below its limit
/// ([`crate::limits::Limits::saved_file_bytes`]), else nothing could be saved any more.
pub const MAX_OPEN: usize = 10_000;
/// The most steps of one job.
pub const MAX_STEPS: usize = 2_000;
/// The most ways in of one job. When a place shows more, the job says that it was not read as a whole, and shows the next ones when these are gone.
pub const MAX_WAYS: usize = 2_000;
/// The most marks of locked mailboxes. The oldest go first: an old copy of such a mailbox is then not noticed.
pub const MAX_MARKS: usize = 5_000;
/// The most answers that were given on the sheet and wait for the first reading.
pub const MAX_DECIDED: usize = MAX_WAYS;
/// The most things people are known to hold.
pub const MAX_HOLDINGS: usize = 20_000;
/// The most things taken away that are remembered, so that one that comes back is noticed.
pub const MAX_GONE: usize = 5_000;
/// The most accounts with stopped programs that are remembered. The oldest is dropped first, and its server still has the list.
pub const MAX_STOPPED: usize = 100;
/// The most names in one list of names.
pub const MAX_OUTSIDE: usize = 100;
/// The most things one look reports. A system with more was read only in part ([`Seen::part`]), and nothing is proven by it.
pub const MAX_REFS: usize = 20_000;

/// A place that lets people in.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum Place {
    /// The mailboxes of a mail server (a server id).
    Mail { server: Id },
    /// The administrator's password of a mail server.
    MailAdmin { server: Id },
    /// The visitors of a site that asks for a sign-in.
    Site { host: String, network: String },
    /// The preview links of a site.
    Previews { host: String, network: String },
    /// The ssh login of a server.
    Shell { server: Id },
    /// The machines of the runners.
    Mesh,
    /// The devices of a drive.
    Drive { id: String },
    /// The people whose pages go live: the keys they sign with, on every server of the pages.
    Pages,
    /// The keys that a CI job deploys a site with. Whoever made one may have a copy of it.
    DeployKeys { host: String, network: String },
    /// The shared workspace: its members, their computers and the open invitations.
    Shared,
}

impl Place {
    /// When it is this place's turn: the administration (whoever has it undoes the rest), sign-ins and
    /// tokens, then keys, then memberships.
    #[must_use]
    pub fn phase(&self) -> Phase {
        match self {
            Place::MailAdmin { .. } => Phase::Administration,
            // a version that is on its way goes live at any minute, and a member of the shared workspace can change what all the others see
            Place::Mail { .. } | Place::Site { .. } | Place::Previews { .. } | Place::Pages | Place::Shared => Phase::Sessions,
            Place::Shell { .. } | Place::DeployKeys { .. } => Phase::Keys,
            Place::Mesh | Place::Drive { .. } => Phase::Memberships,
        }
    }

    /// The localization key of the kind of place.
    #[must_use]
    pub fn label(&self) -> &'static str {
        match self {
            Place::Mail { .. } => "azworkspace-access-place-mail",
            Place::MailAdmin { .. } => "azworkspace-access-place-mail-admin",
            Place::Site { .. } => "azworkspace-access-place-site",
            Place::Previews { .. } => "azworkspace-access-place-previews",
            Place::Shell { .. } => "azworkspace-access-place-shell",
            Place::Mesh => "azworkspace-access-place-mesh",
            Place::Drive { .. } => "azworkspace-access-place-drive",
            Place::Pages => "azworkspace-access-place-pages",
            Place::DeployKeys { .. } => "azworkspace-site-keys-title",
            Place::Shared => "azworkspace-access-place-shared",
        }
    }
}

/// The order of the work.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum Phase {
    /// The administration of a server.
    Administration,
    Sessions,
    /// The keys that may give orders to a server. They go before the SSH keys: an order puts an SSH key into the file of an account.
    OrderKeys,
    Keys,
    /// What is still open or runs at a server after the keys are gone.
    Programs,
    Memberships,
    /// New keys for what is shared, after the person is out.
    Rekey,
    /// What only a person can do.
    ByHand,
}

/// What a thing is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum RefKind {
    /// A mailbox. The id is the address.
    Mailbox,
    /// An app password on a mailbox. The id is `account/credential/made`, for example `c7/2/2026-12-01T10:00:00Z`, or `c7/2/-` when the mail server does not
    /// say when it was made.
    AppPassword,
    /// An API key on a mailbox. The id is `account/credential/made`.
    ApiKey,
    /// The fingerprint reader of a laptop or a security key that opens a mailbox. The id is `account/credential/made`.
    Passkey,
    /// An app that somebody registered at the mail server. The id is `app/made`.
    MailApp,
    /// A sign-in of an app or a device on a mailbox (an OAuth grant). The id is `account/grant/made`.
    MailGrant,
    /// What sends mail elsewhere: a rule of a mailbox, a relay, a mailing list with an address of another domain. The id is the hash of all that the mail
    /// server says about it, so a changed one is another one.
    MailSends,
    /// What a mailbox may do that not every one may, for example administer the mail server. The id is the address and the hash of the rights.
    MailRights,
    /// The administrator's password, and with it every token of the server. The id has 16 digits that are others for each password.
    AdminPassword,
    /// A member of the team of a site. The id is the member's.
    SiteMember,
    /// A preview link of a site. The id is `version/end`.
    #[serde(alias = "PreviewLinks")]
    Preview,
    /// A public key that may sign in. The id is its fingerprint.
    SshKey,
    /// A machine of the runners. The id is its name.
    Machine,
    /// A device of a drive. The id is the member name.
    DriveMember,
    /// A key that signs pages. The id is the publisher in digits, the label the name it was compared under.
    PageSender,
    /// A deploy key of a site. The id is the one on the list of the servers, the label its name and its last use.
    DeployKey,
    /// All programs and services of an account on a server. The id is the account name, for example `deploy`. No place lists it: a person says that
    /// everything of this account ends.
    ServerAccount,
    /// A key that may give orders to a server: to the program there that runs as root. The id is the short form of the key, the label the name that the
    /// computer with the key gave itself, for example `Clara, laptop`.
    OrderKey,
    /// An open SSH session of a server. The id is `account/start of the server/name`, for example `deploy/8c1f.../session-12.scope`.
    Session,
    /// Something of an account of a server that runs or starts by itself, also when nobody signs in: a service, a crontab. The id is `account/kind/name`,
    /// for example `deploy/job/var/spool/cron/crontabs/deploy`.
    Starts,
    /// A way into a server without a line in a key file, for example certificates of an authority, or a line that this program cannot read. The id is a
    /// hash of it.
    KeySource,
    /// A server takes passwords. The id is empty.
    PasswordSignIn,
    /// A member of the shared workspace. The id is the member's.
    Member,
    /// A computer of a member of the shared workspace. The id is the computer's, the label its name.
    Computer,
    /// An open invitation into the shared workspace. The id is the invitation's.
    Invitation,
}

impl RefKind {
    /// When it is its turn. Whoever has the administration undoes the rest, so that goes first. The key for orders goes before the SSH key, because an order
    /// puts an SSH key back. Sessions go after the keys, because somebody could sign in again with the key.
    #[must_use]
    pub fn phase(self) -> Phase {
        match self {
            RefKind::AdminPassword => Phase::Administration,
            RefKind::Mailbox
            | RefKind::AppPassword
            | RefKind::ApiKey
            | RefKind::Passkey
            | RefKind::MailApp
            | RefKind::MailGrant
            | RefKind::MailSends
            | RefKind::MailRights
            | RefKind::SiteMember
            | RefKind::Preview
            | RefKind::PageSender
            | RefKind::Member
            | RefKind::Computer
            | RefKind::Invitation => Phase::Sessions,
            RefKind::OrderKey => Phase::OrderKeys,
            RefKind::SshKey | RefKind::DeployKey | RefKind::KeySource | RefKind::PasswordSignIn => Phase::Keys,
            RefKind::Session | RefKind::Starts | RefKind::ServerAccount => Phase::Programs,
            RefKind::Machine | RefKind::DriveMember => Phase::Memberships,
        }
    }

    /// Whether another thing can have the same id later. A machine of the runners and a device of a drive are known by a name, and somebody else's can have it
    /// by now. One that is there again is asked about and does not go by itself.
    #[must_use]
    pub fn comes_again(self) -> bool {
        match self {
            RefKind::Machine | RefKind::DriveMember => true,
            RefKind::Mailbox
            | RefKind::AppPassword
            | RefKind::ApiKey
            | RefKind::Passkey
            | RefKind::MailApp
            | RefKind::MailGrant
            | RefKind::MailSends
            | RefKind::MailRights
            | RefKind::AdminPassword
            | RefKind::SiteMember
            | RefKind::Preview
            | RefKind::SshKey
            | RefKind::PageSender
            | RefKind::DeployKey
            | RefKind::ServerAccount
            | RefKind::OrderKey
            | RefKind::Session
            | RefKind::Starts
            | RefKind::KeySource
            | RefKind::PasswordSignIn
            | RefKind::Member
            | RefKind::Computer
            | RefKind::Invitation => false,
        }
    }

    /// Whether several machines have it, for example the servers of a site. A list from which one of them is missing says nothing about that one, so the thing
    /// is taken away again until all of them answer.
    #[must_use]
    pub fn is_on_many(self) -> bool {
        match self {
            RefKind::SiteMember | RefKind::Preview | RefKind::DeployKey | RefKind::PageSender | RefKind::Machine => true,
            RefKind::Mailbox
            | RefKind::AppPassword
            | RefKind::ApiKey
            | RefKind::Passkey
            | RefKind::MailApp
            | RefKind::MailGrant
            | RefKind::MailSends
            | RefKind::MailRights
            | RefKind::AdminPassword
            | RefKind::SshKey
            | RefKind::DriveMember
            | RefKind::ServerAccount
            | RefKind::OrderKey
            | RefKind::Session
            | RefKind::Starts
            | RefKind::KeySource
            | RefKind::PasswordSignIn
            | RefKind::Member
            | RefKind::Computer
            | RefKind::Invitation => false,
        }
    }

    /// Whether it is remembered after it was taken away, so that one that is there again is noticed, for example because a server came back from an old copy.
    /// A locked mailbox is known by its mark ([`Mark`]). The rest is made new and not taken away, or never has the same id again.
    #[must_use]
    pub fn is_remembered(self) -> bool {
        match self {
            RefKind::AppPassword
            | RefKind::ApiKey
            | RefKind::Passkey
            | RefKind::MailApp
            | RefKind::MailGrant
            | RefKind::SiteMember
            | RefKind::SshKey
            | RefKind::Machine
            | RefKind::DriveMember
            | RefKind::PageSender
            | RefKind::OrderKey
            | RefKind::Member
            | RefKind::Computer => true,
            RefKind::Mailbox
            | RefKind::MailSends
            | RefKind::MailRights
            | RefKind::AdminPassword
            | RefKind::Preview
            | RefKind::DeployKey
            | RefKind::ServerAccount
            | RefKind::Session
            | RefKind::Starts
            | RefKind::KeySource
            | RefKind::PasswordSignIn
            | RefKind::Invitation => false,
        }
    }

    /// Whether the sheet asks about it before the removal begins: something that may work for others, on a mailbox or in a CI job. The other questions come
    /// when the person has no way in any more, because until then the answer could change.
    #[must_use]
    pub fn is_asked_first(self) -> bool {
        match self {
            RefKind::AppPassword | RefKind::ApiKey | RefKind::Passkey | RefKind::MailApp | RefKind::DeployKey => true,
            RefKind::Mailbox
            | RefKind::MailGrant
            | RefKind::MailSends
            | RefKind::MailRights
            | RefKind::AdminPassword
            | RefKind::SiteMember
            | RefKind::Preview
            | RefKind::SshKey
            | RefKind::Machine
            | RefKind::DriveMember
            | RefKind::PageSender
            | RefKind::ServerAccount
            | RefKind::OrderKey
            | RefKind::Session
            | RefKind::Starts
            | RefKind::KeySource
            | RefKind::PasswordSignIn
            | RefKind::Member
            | RefKind::Computer
            | RefKind::Invitation => false,
        }
    }
}

/// How an account on a server is used.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum AccountUse {
    /// Exactly one key can sign in, and all its programs belong to ssh sessions. Example: `clara`, used only by Clara.
    OnePerson,
    /// It has more than one key, or runs services, timers, cron jobs or other background programs. Example: `deploy`, which runs a website.
    /// Also used when the server could not answer this question.
    Shared,
    /// Root, or the login that AzWorkspace itself uses. Ending its programs would cut our own connection, so that is never offered.
    Ours,
}

/// Names that a server listed.
#[derive(Clone, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum Names {
    /// The list could not be read. The page says so.
    #[default]
    NotKnown,
    Of(Vec<String>),
}

/// What stops when all programs of an account are ended, by name. The page shows it before the click.
#[derive(Clone, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct Stops {
    /// Services, and the timers and sockets that start them: `site.service`, `site.timer`.
    pub services: Names,
    /// The crontab and the at jobs of the account: `/var/spool/cron/crontabs/deploy`.
    pub jobs: Names,
    /// Cron files of root that start programs as this account: `/etc/cron.d/site`. They stay, and a person has to change them.
    pub root_jobs: Names,
    /// Websites that azproxy serves from this account: `example.org`.
    pub sites: Names,
}

/// Things that a place listed.
#[derive(Clone, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum Refs {
    #[default]
    NotKnown,
    Of(Vec<Ref>),
}

/// An account on a server that has a key in its `authorized_keys` file, or had one that was taken out.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct Account {
    pub name: String,
    pub usage: AccountUse,
    /// The fingerprints of its keys.
    pub keys: Vec<String>,
    /// The fingerprints of the keys that were taken out of it because somebody left. Whoever had one could leave something in the account.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub had: Vec<String>,
    pub stops: Stops,
    /// What runs there or starts by itself ([`RefKind::Starts`]).
    #[serde(skip)]
    pub starts: Refs,
}

impl Account {
    /// The item that ends all programs of this account. `None` for [`AccountUse::Ours`].
    #[must_use]
    pub fn everything(&self) -> Option<Ref> {
        match self.usage {
            AccountUse::OnePerson | AccountUse::Shared => Some(Ref::new(RefKind::ServerAccount, self.name.as_str(), "")),
            AccountUse::Ours => None,
        }
    }
}

/// The ssh sessions that are open at a server.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Sessions {
    /// The place is not a server.
    #[default]
    NotAsked,
    /// The server could not say which sessions there are.
    NotKnown,
    /// Without the session of AzWorkspace itself.
    Of(Vec<Session>),
}

/// An open ssh session.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Session {
    /// A [`RefKind::Session`].
    pub item: Ref,
    pub account: String,
    pub by: SessionBy,
}

/// How a session was opened.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SessionBy {
    /// With the key that has this fingerprint.
    Key(String),
    /// With a password.
    Password,
    /// The log of the server has no line about it, or it was a certificate: its name does not say whose it is.
    NotKnown,
    /// It began before these keys were taken out of its account, and should have ended with them.
    Old(Vec<String>),
}

/// The most letters of a label. A label can be a whole line about a relay or a mailing list, with the addresses that get the mail.
const LABEL_LETTERS: usize = 120;

/// One thing that lets somebody in.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct Ref {
    pub kind: RefKind,
    pub id: String,
    /// What to show: the comment of a key, the name of a machine. From another machine: shown as
    /// plain text, capped.
    #[serde(default)]
    pub label: String,
}

impl Ref {
    #[must_use]
    pub fn new(kind: RefKind, id: impl Into<String>, label: impl Into<String>) -> Ref {
        let label: String = label.into();
        Ref { kind, id: id.into(), label: crate::mesh::clean_text(&label, LABEL_LETTERS) }
    }

    /// The same key opens one more account of the server: `clara: ssh-ed25519 clara@laptop` becomes `clara, deploy: ssh-ed25519 clara@laptop`.
    /// The accounts stand in front, because a long label loses its end, and who takes the key away has to read all of them.
    pub(crate) fn opens_too(&mut self, account: &str) {
        // without `: ` the accounts alone fill the label, and its end says that there are more
        if let Some((accounts, key)) = self.label.split_once(": ").filter(|(accounts, _)| !accounts.split(", ").any(|known| known == account)) {
            *self = Ref::new(self.kind, self.id.as_str(), format!("{accounts}, {account}: {key}"));
        }
    }

    /// The same thing, whatever its label says now.
    #[must_use]
    pub fn same(&self, other: &Ref) -> bool {
        self.kind == other.kind && self.id.eq_ignore_ascii_case(&other.id)
    }

    /// Whether another thing can have the same id later. Besides the kinds that [`RefKind::comes_again`] names, this is a thing of a mail server that does not
    /// say when it was made: the server gives the number of one that ended to a new one.
    #[must_use]
    pub fn comes_again(&self) -> bool {
        self.kind.comes_again() || (matches!(self.kind, RefKind::AppPassword | RefKind::ApiKey | RefKind::Passkey | RefKind::MailApp | RefKind::MailGrant) && self.id.ends_with("/-"))
    }

    /// The account of a server that this belongs to: `deploy` for `deploy/unit/site.service`. `None` for a thing that belongs to no account.
    #[must_use]
    pub fn account(&self) -> Option<&str> {
        match self.kind {
            RefKind::Session | RefKind::Starts => self.id.split_once('/').map(|(account, _)| account),
            RefKind::ServerAccount => Some(&self.id),
            _ => None,
        }
    }
}

/// Something of a place, with what the place says about it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub item: Ref,
    /// The address the place itself names for it, when it names one.
    pub person: Option<String>,
    /// When it was made (seconds since 1970), when the place knows.
    pub made_at: Option<u64>,
    /// Who made it for somebody else: the one who wrote an invitation.
    pub maker: Option<String>,
}

impl Entry {
    /// A thing of which the place says no more than what it is.
    #[must_use]
    pub fn of(item: Ref) -> Entry {
        Entry { item, person: None, made_at: None, maker: None }
    }
}

/// What a look at a place found.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct Seen {
    pub entries: Vec<Entry>,
    /// The keys of this computer. They are not in [`Seen::entries`], because no list of keys to take away may offer them.
    pub own: Vec<Ref>,
    /// Why this look does not show everybody who gets in here. Empty: it does. For example a server of a site that gave no answer, or a list with more
    /// entries than one look reports. Nothing is proven to be gone by such a look.
    pub part: Vec<Words>,
    /// How long a sign-in lasts here, in hours.
    pub hours: Option<u64>,
    /// People get in here in a way that no list of people names (a passkey, a company login).
    pub open_mode: Option<String>,
    /// The accounts on a server that have a key or had one.
    pub accounts: Vec<Account>,
    pub sessions: Sessions,
}

impl Seen {
    /// The machines of the place that gave no answer or have an older list, by name: a server of a site, a member of the runners. They may still let in
    /// whoever is not in [`Seen::entries`].
    #[must_use]
    pub fn missed(names: Vec<String>) -> Option<Words> {
        (!names.is_empty()).then(|| Words::new("azworkspace-access-read-missed").arg("names", outside_names(names).join(", ")))
    }

    /// The place has more than one look reports, or a part of it could not be read.
    #[must_use]
    pub fn cut() -> Words {
        Words::new("azworkspace-access-read-part")
    }
}

/// Something a person holds, when the place itself does not say whose it is.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Holding {
    /// The id of the person.
    pub person: String,
    pub place: Place,
    pub item: Ref,
    /// The device it is on: "Laptop". Empty: not said.
    #[serde(default)]
    pub device: String,
}

/// A place that is for one group only: who leaves the group loses it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Binding {
    pub place: Place,
    pub group: Id,
}

/// Why access is taken away.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Cause {
    /// The person leaves.
    Removed,
    /// The person's groups or role changed, or a rule did.
    Changed,
    /// One device is lost.
    Device(String),
    /// Something that was taken away was there again.
    CameBack,
}

impl Cause {
    /// The localization key of the title of a job.
    #[must_use]
    pub fn label(&self) -> &'static str {
        match self {
            Cause::Removed => "azworkspace-access-cause-removed",
            Cause::Changed => "azworkspace-access-cause-changed",
            Cause::Device(_) => "azworkspace-access-cause-device",
            Cause::CameBack => "azworkspace-access-cause-back",
        }
    }
}

/// What is no way in at a place of the workspace, and what only a person can do.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum Hand {
    /// The keys that sign the pages.
    SigningKeys,
    /// The one access key of a bucket that everybody uses.
    BucketKey { bucket: String },
    /// The login at the company that keeps the names of a domain, and its token.
    Provider { name: String },
    /// The password of a database.
    Database { name: String },
    /// A secret that runners may see.
    RunnerSecret { name: String },
    /// The passwords of the other mailboxes of a server. Whoever ran it could give them, and nobody can read who knows one.
    MailPasswords { server: Id },
    /// A site whose visitors are not in a list.
    SiteSignIn { host: String, mode: String },
    /// The links of meeting and chat rooms.
    Rooms,
    /// Links to files, which end by themselves on a day.
    FileLinks { until: u64 },
    /// A new key for a drive, which gives every other device a new invitation.
    DriveKey { id: String },
    /// Something that the person left and that lets nobody in: the versions of a page that went live before a server knew that the person is out.
    LeftBehind { place: Place, what: Words },
    /// The mailbox on a device that is lost. A new password of the mailbox closes it.
    DeviceMail { address: String },
    /// A rule allows fewer devices than the person has.
    Devices { count: usize, max: u8 },
    /// A rule asks for the company's login, and the site does not use it.
    CompanyLogin { host: String },
}

/// What ends a [`Hand`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EndsBy {
    /// It is a way in, and a system shows whether it is closed. Nobody can say it by hand.
    System,
    /// A person says whether it stays.
    Answer,
    /// A person did something at a system that this workspace cannot read, for example at the company that keeps the names of a domain.
    Task,
    /// The day on which it stops working.
    Day,
}

impl Hand {
    /// What ends it.
    #[must_use]
    pub fn ends(&self) -> EndsBy {
        match self {
            Hand::DeviceMail { .. } => EndsBy::System,
            Hand::LeftBehind { .. } => EndsBy::Answer,
            Hand::SigningKeys
            | Hand::BucketKey { .. }
            | Hand::Provider { .. }
            | Hand::Database { .. }
            | Hand::RunnerSecret { .. }
            | Hand::MailPasswords { .. }
            | Hand::SiteSignIn { .. }
            | Hand::Rooms
            | Hand::DriveKey { .. }
            | Hand::Devices { .. }
            | Hand::CompanyLogin { .. } => EndsBy::Task,
            Hand::FileLinks { .. } => EndsBy::Day,
        }
    }

    /// Whether both are the same question about one place, which can say something new now.
    #[must_use]
    pub fn is_about_the_same(&self, other: &Hand) -> bool {
        match (self, other) {
            (Hand::LeftBehind { place, .. }, Hand::LeftBehind { place: at, .. }) => place == at,
            (one, other) => one == other,
        }
    }

    /// What to do, in words.
    #[must_use]
    pub fn words(&self) -> Words {
        match self {
            Hand::SigningKeys => Words::new("azworkspace-access-hand-signing"),
            Hand::BucketKey { bucket } => Words::new("azworkspace-access-hand-bucket").arg("name", bucket),
            Hand::Provider { name } => Words::new("azworkspace-access-hand-provider").arg("name", name),
            Hand::Database { name } => Words::new("azworkspace-access-hand-database").arg("name", name),
            Hand::RunnerSecret { name } => Words::new("azworkspace-access-hand-runner-secret").arg("name", name),
            Hand::MailPasswords { server } => Words::new("azworkspace-access-hand-mail-passwords").arg("name", server),
            Hand::SiteSignIn { host, mode } => Words::new("azworkspace-access-hand-site").arg("host", host).arg("mode", mode),
            Hand::Rooms => Words::new("azworkspace-access-hand-rooms"),
            Hand::FileLinks { .. } => Words::new("azworkspace-access-hand-links"),
            Hand::DriveKey { id } => Words::new("azworkspace-access-hand-drive-key").arg("name", id),
            Hand::LeftBehind { what, .. } => what.clone(),
            Hand::DeviceMail { address } => Words::new("azworkspace-access-hand-device-mail").arg("address", address),
            Hand::Devices { count, max } => Words::new("azworkspace-access-hand-devices").arg("count", count).arg("max", max),
            Hand::CompanyLogin { host } => Words::new("azworkspace-access-hand-company-login").arg("host", host),
        }
    }
}

/// What a step does. The ways in are no steps: they are in [`Job::ways`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Work {
    /// A sign-in at a site lasts at most this long.
    Hours { place: Place, hours: u64 },
    /// A person does it.
    Hand(Hand),
}

impl Work {
    #[must_use]
    pub fn phase(&self) -> Phase {
        match self {
            Work::Hours { place, .. } => place.phase(),
            Work::Hand(Hand::DriveKey { .. }) => Phase::Rekey,
            Work::Hand(_) => Phase::ByHand,
        }
    }

    /// The place it is about.
    #[must_use]
    pub fn place(&self) -> Option<&Place> {
        match self {
            Work::Hours { place, .. } | Work::Hand(Hand::LeftBehind { place, .. }) => Some(place),
            Work::Hand(_) => None,
        }
    }
}

/// A name from another machine: plain text, capped.
pub(crate) fn outside_name(text: &str) -> String {
    crate::mesh::clean_text(text, 120)
}

/// Names from other machines. When there are too many, the last one says how many more there are.
pub(crate) fn outside_names(mut lines: Vec<String>) -> Vec<String> {
    if lines.len() > MAX_OUTSIDE {
        let more = lines.len() - MAX_OUTSIDE;
        lines.truncate(MAX_OUTSIDE);
        lines.push(format!("+{more}"));
    }
    lines.iter().map(|line| outside_name(line)).collect()
}

/// How a step stands.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum StepState {
    /// Not tried yet.
    Waiting,
    /// A worker has it. After a restart it is waiting again.
    Running,
    /// Tried, and not done. It is tried again at `next_at` (0: only when a person asks).
    Open { why: Words, next_at: u64 },
    /// `proven`: a system says it. Else a person did a task, or it ended by itself.
    Done { at: u64, proven: bool },
}

/// The words for accounts whose programs write a key back.
#[must_use]
pub fn wrote_back(accounts: &[Account]) -> Words {
    Words::new("azworkspace-access-hand-wrote-back").arg("names", outside_name(&accounts.iter().map(|a| a.name.as_str()).collect::<Vec<_>>().join(", ")))
}

/// One step of a job.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Step {
    pub id: u32,
    pub work: Work,
    pub state: StepState,
    #[serde(default)]
    pub tries: u32,
}

impl Step {
    #[must_use]
    pub fn new(id: u32, work: Work) -> Step {
        Step { id, work, state: StepState::Waiting, tries: 0 }
    }

    #[must_use]
    pub fn is_done(&self) -> bool {
        matches!(self.state, StepState::Done { .. })
    }

    /// Something for a person to do at a system that the workspace does not read, or a thing that stops working on a day. It says nothing about the ways
    /// in at the places of the workspace.
    #[must_use]
    pub fn is_task(&self) -> bool {
        matches!(&self.work, Work::Hand(hand) if matches!(hand.ends(), EndsBy::Task | EndsBy::Day))
    }

    /// Whether it says that somebody can still get in: the mailbox on a lost device.
    #[must_use]
    pub fn is_way_in(&self) -> bool {
        matches!(&self.work, Work::Hand(hand) if hand.ends() == EndsBy::System)
    }
}

/// What was stopped with an account of a server.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Aside {
    /// For example `clara`.
    pub account: String,
    /// For example `site.service`. Not known when there is too much of it.
    pub programs: Names,
}

/// Programs that a server stopped when it ended an account, and that can start again
/// ([`crate::server_orders::OwnedServer::bring_back`]). The server has the list as well.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Stopped {
    pub server: Id,
    /// For example `clara`.
    pub account: String,
    pub programs: Names,
    /// The id of the person whose access ended with it.
    pub person: String,
    #[serde(skip)]
    pub state: StoppedState,
}

/// Whether somebody pressed "Start again".
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum StoppedState {
    /// Also after a restart of this program: starting twice does no harm.
    #[default]
    Rests,
    /// A worker asks the server now.
    Starts,
}

/// A mailbox whose person left: locked, its mail kept, for the successor.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Kept {
    pub address: String,
    pub name: String,
    pub server: Id,
    pub successor: String,
    pub since: u64,
    /// The successor got a password for it. From then on what is made in it is the successor's.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub is_handed_over: bool,
}

/// What the last lock wrote into a mailbox. A mailbox that has another one is not locked, or it is an old copy that came back.
///
/// The marks belong to the whole workspace and not to one job: the mailbox of somebody who left long ago is still known when its next owner leaves.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Mark {
    pub server: Id,
    pub address: String,
    pub mark: String,
}

/// Something that was taken away. A look that finds it again opens a new job.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Gone {
    pub place: Place,
    pub item: Ref,
    /// The id of the person.
    pub person: String,
    /// Their mail address.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub address: Option<String>,
    pub name: String,
    /// It was on a lost device: it goes again, also when the person should have access here.
    #[serde(default)]
    pub lost: bool,
    /// How often it was there again.
    #[serde(default)]
    pub back: u32,
}

impl Gone {
    /// The person who had it, as the systems name them.
    #[must_use]
    pub fn who(&self) -> Who {
        Who { id: self.person.clone(), address: self.address.clone() }
    }
}

/// Everything the workspace keeps about access.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Book {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub holdings: Vec<Holding>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub bindings: Vec<Binding>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub jobs: Vec<Job>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub kept: Vec<Kept>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub marks: Vec<Mark>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub stopped: Vec<Stopped>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub gone: Vec<Gone>,
    /// Entries of the log that are not in its file yet.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub log: Vec<crate::access::audit::Event>,
    /// The number of the last entry of the log.
    #[serde(default)]
    pub log_seq: u64,
    #[serde(default)]
    pub counter: u64,
    /// The day the memberships were last compared.
    #[serde(default)]
    pub day: u32,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub stored_keys: Vec<StoredKey>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub left_accounts: Vec<LeftAccount>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub needed_keys: Vec<NeededKey>,
}

/// Where the secret half of a deploy key is, so that a new one can take its place. No secret is in it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoredKey {
    /// The id of the deploy key.
    pub key: String,
    /// The store of secrets, and the name there.
    pub store: String,
    pub secret: String,
    /// The repository whose jobs get it; empty for all.
    #[serde(default)]
    pub repository: String,
    /// The id of the key that this one took the place of.
    #[serde(default)]
    pub was: String,
}

/// The account of a person who left: what they made still names it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LeftAccount {
    pub account: String,
    /// The id of the person.
    pub person: Id,
    pub name: String,
}

/// A deploy key that was stopped, and nobody knows where its secret half was used: a CI job needs a new one.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct NeededKey {
    pub host: String,
    pub name: String,
    pub may: String,
    pub until: u64,
    /// The id of the key that was stopped.
    #[serde(default)]
    pub was: String,
}

/// The most rows of each list about deploy keys: the oldest go first.
pub const MAX_KEY_NOTES: usize = 1_000;

fn note<T>(list: &mut Vec<T>, new: T) {
    list.push(new);
    let over = list.len().saturating_sub(MAX_KEY_NOTES);
    list.drain(..over);
}

impl Book {
    /// Where the secret half of the deploy key `key` is, when this workspace put it there.
    #[must_use]
    pub fn stored_key(&self, key: &str) -> Option<&StoredKey> {
        self.stored_keys.iter().find(|one| one.key == key)
    }

    /// The secret half of a deploy key went into a store. It takes the place of what was noted for the same secret.
    pub fn store_key(&mut self, new: StoredKey) {
        self.stored_keys.retain(|one| one.key != new.key && (&one.store, &one.secret, &one.repository) != (&new.store, &new.secret, &new.repository));
        note(&mut self.stored_keys, new);
    }

    /// The deploy key was stopped and no new one went to where it was: the CI of the site needs one.
    pub fn need_key(&mut self, stopped: &str, new: NeededKey) {
        self.stored_keys.retain(|one| one.key != stopped);
        self.needed_keys.retain(|one| (&one.host, &one.name) != (&new.host, &new.name));
        note(&mut self.needed_keys, new);
    }

    /// A key of that name was made for the site, or the person says that none is needed.
    pub fn key_is_there(&mut self, host: &str, name: &str) {
        self.needed_keys.retain(|one| one.host != host || one.name != name);
    }

    /// The name of the person who had the account and left.
    #[must_use]
    pub fn left_name(&self, account: &str) -> Option<&str> {
        self.left_accounts.iter().find(|one| one.account == account).map(|one| one.name.as_str())
    }

    /// The name of the person with this id, who left.
    #[must_use]
    pub fn left_person(&self, person: &str) -> Option<&str> {
        let by_account = self.left_accounts.iter().find(|one| one.person == person).map(|one| one.name.as_str());
        by_account.or_else(|| self.jobs.iter().rev().find(|job| job.person == person && !job.name.is_empty()).map(|job| job.name.as_str()))
    }

    pub(crate) fn leave_account(&mut self, new: LeftAccount) {
        self.left_accounts.retain(|one| one.account != new.account);
        note(&mut self.left_accounts, new);
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        *self == Book::default()
    }

    /// The job with this id.
    #[must_use]
    pub fn job(&self, id: &str) -> Option<&Job> {
        self.jobs.iter().find(|j| j.id == id)
    }

    pub(crate) fn step_mut(&mut self, job: &str, step: u32) -> Option<&mut Step> {
        self.jobs.iter_mut().find(|j| j.id == job)?.steps.iter_mut().find(|s| s.id == step)
    }

    pub(crate) fn job_mut(&mut self, id: &str) -> Option<&mut Job> {
        self.jobs.iter_mut().find(|job| job.id == id)
    }

    /// The jobs with something still open, the oldest first.
    #[must_use]
    pub fn open_jobs(&self) -> Vec<&Job> {
        self.jobs.iter().filter(|j| !j.is_done()).collect()
    }

    /// Whose a thing at a place is: the person whom an admin named, else the address that the place names ([`Who::is`] knows both).
    #[must_use]
    pub fn owner_of(&self, place: &Place, entry: &Entry) -> Option<String> {
        self.holdings.iter().find(|h| h.place == *place && h.item.same(&entry.item)).map(|h| h.person.clone()).or_else(|| entry.person.clone())
    }

    /// What a person holds, by the admins' own notes.
    pub fn held_by<'a>(&'a self, person: &'a str) -> impl Iterator<Item = &'a Holding> + 'a {
        self.holdings.iter().filter(move |h| h.person == person)
    }

    /// The devices a person's things are on, each once, in the order they were noted.
    #[must_use]
    pub fn devices_of(&self, person: &str) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for held in self.held_by(person).filter(|h| !h.device.is_empty()) {
            if !out.iter().any(|d| d.eq_ignore_ascii_case(&held.device)) {
                out.push(held.device.clone());
            }
        }
        out
    }

    /// Notes that somebody who is here holds a thing, which a program saw. Nothing is taken away by it, also when they had left before.
    pub fn hold(&mut self, place: &Place, item: Ref, person: &str) {
        if self.holdings.iter().any(|h| h.place == *place && h.item.same(&item)) || self.holdings.len() >= MAX_HOLDINGS {
            return;
        }
        self.gone.retain(|g| !(g.place == *place && g.item.same(&item)));
        self.holdings.push(Holding { person: person.to_string(), place: place.clone(), item, device: String::new() });
    }

    /// Forgets who held the things of this kind that the place does not list any more. A computer with a new key has only that one in the list of a server.
    pub fn forget_unlisted(&mut self, place: &Place, kind: RefKind, listed: &[Ref]) {
        self.holdings.retain(|held| held.place != *place || held.item.kind != kind || listed.iter().any(|item| item.same(&held.item)));
    }

    /// The group a place is for, when it is for one.
    #[must_use]
    pub fn group_of(&self, place: &Place) -> Option<&str> {
        self.bindings.iter().find(|b| b.place == *place).map(|b| b.group.as_str())
    }

    /// The mailbox kept under this address.
    #[must_use]
    pub fn kept(&self, address: &str) -> Option<&Kept> {
        self.kept.iter().find(|k| k.address.eq_ignore_ascii_case(address))
    }

    /// What the last lock wrote into this mailbox.
    #[must_use]
    pub fn mark(&self, server: &str, address: &str) -> Option<&str> {
        self.marks.iter().find(|mark| mark.server == server && mark.address.eq_ignore_ascii_case(address)).map(|mark| mark.mark.as_str())
    }

    pub(crate) fn set_mark(&mut self, server: &str, address: &str, mark: &str) {
        self.forget_mark(server, address);
        self.marks.push(Mark { server: server.to_string(), address: address.to_string(), mark: mark.to_string() });
        let over = self.marks.len().saturating_sub(MAX_MARKS);
        self.marks.drain(..over);
    }

    /// The next reading takes the mailbox for one that is not locked.
    pub(crate) fn forget_mark(&mut self, server: &str, address: &str) {
        self.marks.retain(|mark| !(mark.server == server && mark.address.eq_ignore_ascii_case(address)));
    }
}

#[cfg(test)]
#[path = "model_test.rs"]
mod model_test;
