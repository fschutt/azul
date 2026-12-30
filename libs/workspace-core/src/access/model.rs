//! What the workspace keeps about access: who holds what, the jobs that take it away, what is still
//! open. Saved in `workspace.json` beside the people, no secret in it.

use serde::{Deserialize, Serialize};

use crate::{
    admin_model::{Id, Who},
    words::Words,
};

/// The most finished jobs that are kept. The log has all of them.
pub const MAX_FINISHED: usize = 300;
/// The most steps that are open at the same time, in all jobs together. An open one is never dropped: a change
/// that needs more is refused. With this many the saved file stays below its limit
/// ([`crate::limits::Limits::saved_file_bytes`]), else nothing could be saved any more.
pub const MAX_OPEN: usize = 10_000;
/// The most steps of one job.
pub const MAX_STEPS: usize = 2_000;
/// The most things people are known to hold.
pub const MAX_HOLDINGS: usize = 20_000;
/// The most things taken away that are remembered, so that one that comes back is noticed.
pub const MAX_GONE: usize = 5_000;
/// The most accounts with stopped programs that are remembered. The oldest is dropped first, and its server still has the list.
pub const MAX_STOPPED: usize = 100;
/// The most things of [`Seen::outside`] that are named.
pub const MAX_OUTSIDE: usize = 100;
/// The most things one look reports. A system with more is [`Seen::cut`], and nothing is proven by it.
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
}

impl Place {
    /// When it is this place's turn: the administration (whoever has it undoes the rest), sign-ins and
    /// tokens, then keys, then memberships.
    #[must_use]
    pub fn phase(&self) -> Phase {
        match self {
            Place::MailAdmin { .. } => Phase::Administration,
            // a version that is on its way goes live at any minute
            Place::Mail { .. } | Place::Site { .. } | Place::Previews { .. } | Place::Pages => Phase::Sessions,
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
        }
    }
}

/// The order of the work.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum Phase {
    /// The administration of a server.
    Administration,
    Sessions,
    Keys,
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
    /// An app password on a mailbox. The id is `account/credential`.
    AppPassword,
    /// An API key on a mailbox. The id is `account/credential`.
    ApiKey,
    /// An app that somebody registered at the mail server. The id is the server's.
    MailApp,
    /// A sign-in of an app or a device on a mailbox (an OAuth grant). The id is `account/grant`.
    MailGrant,
    /// The administrator's password, and with it every token of the server. The id is empty.
    AdminPassword,
    /// A member of the team of a site. The id is the member's.
    SiteMember,
    /// The preview links of a site.
    PreviewLinks,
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
    /// All programs and services of an account on a server ([`Ends::EverythingOf`]). The id is the account name, for example `deploy`.
    /// It is listed next to the ssh keys that are removed.
    ServerAccount,
    /// A key that may give orders to a server: to the program there that runs as root. The id is the short form of the key, the label the name that the
    /// computer with the key gave itself, for example `Clara, laptop`.
    OrderKey,
}

/// What is ended on a server when an ssh key is removed from the `authorized_keys` file of an account.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Ends {
    /// The ssh sessions that were opened with this key. Services of the account and sessions of other keys keep running.
    SessionsOfKey,
    /// All programs and services of the named account.
    EverythingOf(String),
}

impl Ends {
    /// The [`Ends`] of an item: an ssh key ends its sessions, a server account ends everything. `None` for all other kinds, such as mailboxes.
    #[must_use]
    pub fn of(item: &Ref) -> Option<Ends> {
        match item.kind {
            RefKind::SshKey => Some(Ends::SessionsOfKey),
            RefKind::ServerAccount => Some(Ends::EverythingOf(item.id.clone())),
            RefKind::Mailbox
            | RefKind::AppPassword
            | RefKind::ApiKey
            | RefKind::MailApp
            | RefKind::MailGrant
            | RefKind::AdminPassword
            | RefKind::SiteMember
            | RefKind::PreviewLinks
            | RefKind::Machine
            | RefKind::DriveMember
            | RefKind::PageSender
            | RefKind::DeployKey
            | RefKind::OrderKey => None,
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

/// What stops when all programs of an account are ended ([`Ends::EverythingOf`]), by name. The page shows it before the click.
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

/// An account on a server that has at least one key in its `authorized_keys` file.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct Account {
    pub name: String,
    pub usage: AccountUse,
    /// The fingerprints of its keys.
    pub keys: Vec<String>,
    pub stops: Stops,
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
    /// The place is not a server, or its ssh log could not be used to match sessions to keys.
    #[default]
    NotKnown,
    /// One entry per open session: the fingerprint of its key, `by-password` for a password, `-` when the log has no entry for it.
    /// The session of AzWorkspace itself is left out.
    Of(Vec<String>),
}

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
        Ref { kind, id: id.into(), label: crate::mesh::clean_text(&label, 80) }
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
}

/// Something of a place, with what the place says about it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub item: Ref,
    /// The address the place itself names for it, when it names one.
    pub person: Option<String>,
    /// When it was made (seconds since 1970), when the place knows.
    pub made_at: Option<u64>,
}

/// Whether sshd on a server accepts passwords.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Passwords {
    /// The place is not a server.
    #[default]
    NotAsked,
    Taken,
    KeysOnly,
    /// The settings of sshd could not be read. The paths of its key files are then unknown too.
    NotKnown,
}

/// What a look at a place found.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct Seen {
    pub entries: Vec<Entry>,
    /// The list was cut: nothing may be proven with it.
    pub cut: bool,
    /// How long a sign-in lasts here, in hours.
    pub hours: Option<u64>,
    /// People get in here in a way that no list of people names (a passkey, a company login).
    pub open_mode: Option<String>,
    /// Whether the server accepts passwords besides keys.
    pub passwords: Passwords,
    /// Only a part of the place could be read: the keys of one login of a server, without the others.
    pub partial: bool,
    /// What else lets somebody in or sends something out, by name: a mailing list with an address of another
    /// domain, a hook, a program that hands out keys. A person has to look at these.
    pub outside: Vec<String>,
    /// The accounts on a server that have at least one key.
    pub accounts: Vec<Account>,
    pub sessions: Sessions,
    /// Machines of the place that gave no answer or have an older list, by name: a server of a site, a member of the runners. They may still let in
    /// whoever is not in `entries`.
    pub missed: Vec<String>,
}

impl Seen {
    /// Why this look does not show everybody who gets in here. None: it does.
    #[must_use]
    pub fn unread(&self) -> Vec<Words> {
        let part = (self.cut || self.partial).then(|| Words::new("azworkspace-access-read-part"));
        let missed = (!self.missed.is_empty()).then(|| Words::new("azworkspace-access-open-missed").arg("names", outside_names(self.missed.clone()).join(", ")));
        part.into_iter().chain(missed).collect()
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

/// What no program can take away.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum Hand {
    /// Things at a place that belong to nobody the workspace knows.
    Unassigned { place: Place, count: usize },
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
    /// The place of a shared workspace, where the person could write.
    SharedPlace,
    /// A server that takes passwords.
    ServerPassword { server: Id },
    /// A server on which the settings of sshd could not be read.
    ServerSettings { server: Id },
    /// A site whose visitors are not in a list.
    SiteSignIn { host: String, mode: String },
    /// The links of meeting and chat rooms.
    Rooms,
    /// Links to files, which end by themselves on a day.
    FileLinks { until: u64 },
    /// A new key for a drive, which gives every other device a new invitation.
    DriveKey { id: String },
    /// Forwarding that somebody who ran a mail server may have set up for others.
    MailForwarding { server: Id, found: Vec<String> },
    /// Keys and apps on other people's mailboxes that were found after the person was removed.
    Foreign { place: Place, items: Vec<Ref> },
    /// Things that were taken away and are there again, where it is not sure that they should go: the person is
    /// here, or somebody else has a machine of that name now.
    Back { place: Place, items: Vec<Ref> },
    /// Something that the person left and that lets nobody in: the versions of a page that went live before a server knew that the person is out.
    LeftBehind { place: Place, what: Words },
    /// Only one login of a server could be read.
    ServerPartial { server: Id },
    /// The mailbox on a device that is lost.
    DeviceMail { address: String },
    /// Other ways to sign in that are set up on a server, besides its lists of keys.
    ServerWays { server: Id, found: Vec<String> },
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
    /// A person says whether named things stay. For example an entry that belongs to nobody: it is not the one who left who has it.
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
            Hand::ServerPassword { .. } | Hand::ServerSettings { .. } | Hand::ServerPartial { .. } | Hand::DeviceMail { .. } => EndsBy::System,
            // the server listed nothing by name, and somebody has to look there
            Hand::MailForwarding { found, .. } if found.is_empty() => EndsBy::Task,
            Hand::Unassigned { .. } | Hand::Foreign { .. } | Hand::Back { .. } | Hand::LeftBehind { .. } | Hand::MailForwarding { .. } | Hand::ServerWays { .. } => EndsBy::Answer,
            Hand::SigningKeys
            | Hand::BucketKey { .. }
            | Hand::Provider { .. }
            | Hand::Database { .. }
            | Hand::RunnerSecret { .. }
            | Hand::SharedPlace
            | Hand::SiteSignIn { .. }
            | Hand::Rooms
            | Hand::DriveKey { .. }
            | Hand::Devices { .. }
            | Hand::CompanyLogin { .. } => EndsBy::Task,
            Hand::FileLinks { .. } => EndsBy::Day,
        }
    }

    /// The place whose look shows it, so that the next look says how it stands.
    #[must_use]
    pub fn shown_at(&self) -> Option<Place> {
        match self {
            Hand::Unassigned { place, .. } => Some(place.clone()),
            Hand::ServerPassword { server } | Hand::ServerSettings { server } | Hand::ServerPartial { server } | Hand::ServerWays { server, .. } => Some(Place::Shell { server: server.clone() }),
            Hand::MailForwarding { server, .. } => Some(Place::Mail { server: server.clone() }),
            Hand::SigningKeys
            | Hand::BucketKey { .. }
            | Hand::Provider { .. }
            | Hand::Database { .. }
            | Hand::RunnerSecret { .. }
            | Hand::SharedPlace
            | Hand::SiteSignIn { .. }
            | Hand::Rooms
            | Hand::FileLinks { .. }
            | Hand::DriveKey { .. }
            | Hand::Foreign { .. }
            | Hand::Back { .. }
            | Hand::LeftBehind { .. }
            | Hand::DeviceMail { .. }
            | Hand::Devices { .. }
            | Hand::CompanyLogin { .. } => None,
        }
    }

    /// Whether both say the same kind of thing of one place, for example what else lets somebody in at the server `web1`.
    #[must_use]
    pub fn is_about_the_same(&self, other: &Hand) -> bool {
        match (self, other) {
            (Hand::LeftBehind { place, .. }, Hand::LeftBehind { place: at, .. }) => place == at,
            (one, other) => one.shown_at().is_some() && one.shown_at() == other.shown_at() && std::mem::discriminant(one) == std::mem::discriminant(other),
        }
    }

    /// Whether the answer to this one is an answer to `new` too: it names nothing that this one did not.
    #[must_use]
    pub fn covers(&self, new: &Hand) -> bool {
        match (self, new) {
            (Hand::Unassigned { count, .. }, Hand::Unassigned { count: now, .. }) => self.is_about_the_same(new) && now <= count,
            (Hand::ServerWays { found, .. }, Hand::ServerWays { found: now, .. }) | (Hand::MailForwarding { found, .. }, Hand::MailForwarding { found: now, .. }) => {
                self.is_about_the_same(new) && now.iter().all(|name| found.contains(name))
            }
            (one, other) => one == other,
        }
    }

    /// What to do, in words.
    #[must_use]
    pub fn words(&self) -> Words {
        match self {
            Hand::Unassigned { count, .. } => Words::new("azworkspace-access-hand-unassigned").arg("count", count),
            Hand::SigningKeys => Words::new("azworkspace-access-hand-signing"),
            Hand::BucketKey { bucket } => Words::new("azworkspace-access-hand-bucket").arg("name", bucket),
            Hand::Provider { name } => Words::new("azworkspace-access-hand-provider").arg("name", name),
            Hand::Database { name } => Words::new("azworkspace-access-hand-database").arg("name", name),
            Hand::RunnerSecret { name } => Words::new("azworkspace-access-hand-runner-secret").arg("name", name),
            Hand::SharedPlace => Words::new("azworkspace-access-hand-shared-place"),
            Hand::ServerPassword { .. } => Words::new("azworkspace-access-hand-server-password"),
            Hand::ServerSettings { .. } => Words::new("azworkspace-access-hand-server-settings"),
            Hand::SiteSignIn { host, mode } => Words::new("azworkspace-access-hand-site").arg("host", host).arg("mode", mode),
            Hand::Rooms => Words::new("azworkspace-access-hand-rooms"),
            Hand::FileLinks { .. } => Words::new("azworkspace-access-hand-links"),
            Hand::DriveKey { id } => Words::new("azworkspace-access-hand-drive-key").arg("name", id),
            Hand::MailForwarding { .. } => Words::new("azworkspace-access-hand-forwarding"),
            Hand::ServerWays { .. } => Words::new("azworkspace-access-hand-ways"),
            Hand::Foreign { place: Place::DeployKeys { .. }, .. } => Words::new("azworkspace-access-keys-ask"),
            Hand::Foreign { items, .. } => Words::new("azworkspace-access-hand-foreign").arg("count", items.len()),
            Hand::Back { items, .. } => Words::new("azworkspace-access-hand-back").arg("count", items.len()),
            Hand::LeftBehind { what, .. } => what.clone(),
            Hand::ServerPartial { .. } => Words::new("azworkspace-access-hand-partial"),
            Hand::DeviceMail { address } => Words::new("azworkspace-access-hand-device-mail").arg("address", address),
            Hand::Devices { count, max } => Words::new("azworkspace-access-hand-devices").arg("count", count).arg("max", max),
            Hand::CompanyLogin { host } => Words::new("azworkspace-access-hand-company-login").arg("host", host),
        }
    }
}

/// What a step does.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Work {
    /// Takes `items` of the person away at `place`. `whole`: everything the place says is theirs,
    /// also what the look before did not show.
    Take { place: Place, items: Vec<Ref>, whole: bool },
    /// Looks at a place that gave no answer when this was planned, and then plans it: what is there, and what
    /// a person has to do there, is not known before. `items` are known to be theirs already.
    Look { place: Place, items: Vec<Ref> },
    /// A sign-in at a site lasts at most this long.
    Hours { place: Place, hours: u64 },
    /// A person does it.
    Hand(Hand),
}

impl Work {
    #[must_use]
    pub fn phase(&self) -> Phase {
        match self {
            Work::Take { place, .. } | Work::Look { place, .. } | Work::Hours { place, .. } => place.phase(),
            Work::Hand(Hand::DriveKey { .. }) => Phase::Rekey,
            Work::Hand(_) => Phase::ByHand,
        }
    }

    /// The place it is about.
    #[must_use]
    pub fn place(&self) -> Option<&Place> {
        match self {
            Work::Take { place, .. } | Work::Look { place, .. } | Work::Hours { place, .. } | Work::Hand(Hand::Unassigned { place, .. } | Hand::Foreign { place, .. } | Hand::Back { place, .. } | Hand::LeftBehind { place, .. }) => Some(place),
            Work::Hand(_) => None,
        }
    }
}

/// A name from another machine for [`Seen::outside`]: plain text, capped.
pub(crate) fn outside_name(text: &str) -> String {
    crate::mesh::clean_text(text, 120)
}

/// The lines for [`Seen::outside`]. When there are too many, the last one says how many more there are.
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
    /// Tried, and access is still open. It is tried again at `next_at` (0: only when a person asks). It stays open until a try closes it: nobody can say
    /// by hand that a way in is closed.
    Open {
        why: Words,
        /// The other reasons, and what is still there by name.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        also: Vec<Words>,
        next_at: u64,
        /// The accounts of a server where a key was back in its file a few seconds after it was taken out, because a program of the account writes it
        /// again. A person may end all programs of such an account.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        back: Vec<Account>,
    },
    /// Nothing is left. `proven`: a second look found nothing. Else a person answered a question or did a task, or it ended by itself, or its server is
    /// not in the workspace any more.
    Done { at: u64, proven: bool },
}

/// The words for accounts whose programs write a key back.
#[must_use]
pub fn wrote_back(accounts: &[Account]) -> Words {
    Words::new("azworkspace-access-hand-wrote-back").arg("names", outside_name(&accounts.iter().map(|a| a.name.as_str()).collect::<Vec<_>>().join(", ")))
}

/// The end of a job that takes access away: one reading of all places, which begins after the last thing was taken away. The person is out when it shows
/// nothing of theirs. Each step looks at its own place right after its work; only this says that nothing came back in the meantime, for example a key that
/// a program puts into its file again every minute.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Reading {
    /// Something was taken away since the last one, or there was none.
    #[default]
    Due,
    /// A worker reads. `number` tells it from an earlier one whose answer comes late. `day`: the day by which the lists of the workspace are judged.
    Runs { number: u32, day: u32 },
    /// Something was there. What can be taken away is in the steps again. `unread` are the places where nobody can say who gets in: they count as open. It
    /// is done again at `next_at` (0: only when a person asks).
    Open {
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        unread: Vec<Unread>,
        at: u64,
        next_at: u64,
    },
    /// No place has a way in for the person.
    Clean { at: u64 },
}

/// A place that a [`Reading`] could not read, or only in part.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Unread {
    pub place: Place,
    pub why: Words,
}

/// One step of a job.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Step {
    pub id: u32,
    pub work: Work,
    pub state: StepState,
    #[serde(default)]
    pub tries: u32,
    /// More was added while a worker had it: it runs once more.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub more: bool,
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

impl Step {
    #[must_use]
    pub fn is_done(&self) -> bool {
        matches!(self.state, StepState::Done { .. })
    }

    /// Whether it takes something away at a place, or looks there to do so.
    #[must_use]
    pub fn takes(&self) -> bool {
        matches!(self.work, Work::Take { .. } | Work::Look { .. })
    }

    /// Something for a person to do at a system that the workspace does not read, or a thing that stops working on a day. It says nothing about the ways
    /// in at the places of the workspace.
    #[must_use]
    pub fn is_task(&self) -> bool {
        matches!(&self.work, Work::Hand(hand) if matches!(hand.ends(), EndsBy::Task | EndsBy::Day))
    }
}

/// Access that is being taken away from one person.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Job {
    pub id: Id,
    pub cause: Cause,
    /// The id. The person may be out of the lists already.
    pub person: String,
    /// The mail address they had: a mail server and a site name them by it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub address: Option<String>,
    /// The name, kept for the screen.
    pub name: String,
    /// Who gets what the person owned.
    #[serde(default)]
    pub successor: Option<String>,
    /// The person ran the servers: what an administrator can leave behind is asked about, also at a place that
    /// answers later.
    #[serde(default)]
    pub admin: bool,
    /// Who pressed.
    pub by: String,
    pub made_at: u64,
    pub steps: Vec<Step>,
    #[serde(default)]
    pub reading: Reading,
    /// How many readings were begun: the number of the next one.
    #[serde(default)]
    pub readings: u32,
    /// The mailboxes that were locked, each with the mark of its lock. One without its mark is an old copy.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub locked: Vec<(String, String)>,
}

impl Job {
    /// The person it is about, as the systems name them.
    #[must_use]
    pub fn who(&self) -> Who {
        Who { id: self.person.clone(), address: self.address.clone() }
    }

    /// Whether it takes something away at a place: then the places are read at the end.
    #[must_use]
    pub fn takes(&self) -> bool {
        self.steps.iter().any(Step::takes)
    }

    /// Whether the last reading showed nothing of the person. A job that only asks a person to do something has none.
    #[must_use]
    pub fn is_read(&self) -> bool {
        !self.takes() || matches!(self.reading, Reading::Clean { .. })
    }

    #[must_use]
    pub fn is_done(&self) -> bool {
        self.steps.iter().all(Step::is_done) && self.is_read()
    }

    /// The places that the last reading could not read.
    #[must_use]
    pub fn unread(&self) -> &[Unread] {
        match &self.reading {
            Reading::Open { unread, .. } => unread,
            Reading::Due | Reading::Runs { .. } | Reading::Clean { .. } => &[],
        }
    }

    /// When the places are to be read (0: now). `None`: something is still to be taken away first, it runs, or nothing is left to read.
    pub(crate) fn read_at(&self) -> Option<u64> {
        if !self.takes() || self.steps.iter().any(|step| step.takes() && !step.is_done()) {
            return None;
        }
        match self.reading {
            Reading::Due => Some(0),
            Reading::Open { next_at, .. } => (next_at > 0).then_some(next_at),
            Reading::Runs { .. } | Reading::Clean { .. } => None,
        }
    }

    /// The steps where access is still open.
    #[must_use]
    pub fn open(&self) -> Vec<&Step> {
        self.steps.iter().filter(|s| !s.is_done()).collect()
    }
}

/// A mailbox whose person left: locked, its mail kept, for the successor.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Kept {
    pub address: String,
    pub name: String,
    pub server: Id,
    pub successor: String,
    pub since: u64,
    /// What the lock wrote into the mailbox. A mailbox without it is an old copy that came back. Empty: it is not
    /// locked yet.
    #[serde(default)]
    pub mark: String,
    /// The successor got a password for it. From then on what is made in it is the successor's.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub is_handed_over: bool,
    /// Keys and apps on other mailboxes that went with it. They come back with an old copy of the server, and
    /// their ids say nothing by themselves: the server uses them again for new ones.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub with: Vec<Ref>,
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
}

#[cfg(test)]
#[path = "model_test.rs"]
mod model_test;
