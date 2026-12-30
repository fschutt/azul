//! What the workspace keeps: the servers, the domains, the people, how far the first setup got.
//!
//! This is the SAVED model, one JSON file (`workspace.json` in the Azlin folder). It holds nothing
//! the user is typing right now (the app keeps those drafts itself) and nothing secret: a server
//! names its key FILE ([`KeyRef`]), never the key; a person has no password; an install keeps the
//! words of what went wrong, never the output of a command.
//!
//! The model has no clock and no network. A caller passes the time where one is needed. Every
//! change that can be refused returns the words that say why ([`Words`]); every text is held to
//! its cap ([`Limits`]) and a text that was cut says so.

use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};

use crate::{
    checks::Check,
    dns::normalize_name,
    groups::Groups,
    pages::Pages,
    runners::Runners,
    server_orders::{accounts::Opens, Known},
    dns_records::{mail_records, mail_today, DkimAlgorithm, DkimKey, DmarcPolicy, Expected, MailMove, MailSpec, MailToday, State},
    limits::{cap_text, Limits},
    policy::PeerRule,
    record::{Header, Kind, SUITE_PLAIN},
    ssh::{valid_host, HostKey, HostKeyRecord},
    ssh_keys::KeyRef,
    stalwart_plan::{Release, StepId, StepState},
    wants::Wants,
    words::{Outcome, Words},
};

/// The version of the saved file's layout. A file with a higher number is not read (an older
/// build must not write over what a newer one saved).
pub const FORMAT: u32 = 1;
/// The saved file.
pub const FILE: &str = "workspace.json";

/// Something the model hands out ids for.
pub type Id = String;

/// What a server is for. A server can have several.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ServerRole {
    /// Mail (Stalwart).
    Mail,
    /// Serves pages.
    Pages,
    /// Runs the company's builds.
    Runner,
}

/// How far one install step got.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum StepStatus {
    Pending,
    Running,
    /// Done; the step either changed something or found it as wanted.
    Done(StepState),
    /// Stopped, with the reason in words.
    Failed(Words),
}

/// The state of the install of one server: one record per step.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Install {
    pub steps: Vec<(StepId, StepStatus)>,
    /// The versions the last set-up asked for. A server that had others keeps them: `version` says what runs.
    pub release: Release,
    /// The version the server reports.
    pub version: Option<String>,
    /// Differences the user chose to keep ("Keep it"): the codes of the look, per step. A look that
    /// shows only these is not drift any more; a new difference is.
    #[serde(default)]
    pub accepted: Vec<(StepId, Vec<String>)>,
}

impl Default for Install {
    fn default() -> Install {
        Install { steps: StepId::ALL.iter().map(|&s| (s, StepStatus::Pending)).collect(), release: Release::default(), version: None, accepted: Vec::new() }
    }
}

impl Install {
    /// The status of `step`.
    #[must_use]
    pub fn status(&self, step: StepId) -> &StepStatus {
        self.steps.iter().find(|(s, _)| *s == step).map_or(&StepStatus::Pending, |(_, status)| status)
    }

    /// Sets the status of `step`.
    pub fn set(&mut self, step: StepId, status: StepStatus) {
        match self.steps.iter_mut().find(|(s, _)| *s == step) {
            Some(entry) => entry.1 = status,
            None => self.steps.push((step, status)),
        }
    }

    /// Keeps the differences of `step` that a look found: they are the wanted state from now on.
    /// The codes are the sorted `AZ-DRIFT=` lines; an empty list forgets the choice.
    pub fn accept_drift(&mut self, step: StepId, codes: &[String]) {
        let mut sorted = codes.to_vec();
        sorted.sort();
        sorted.dedup();
        self.accepted.retain(|(s, _)| *s != step);
        if !sorted.is_empty() {
            self.accepted.push((step, sorted));
        }
    }

    /// The differences kept for `step`.
    #[must_use]
    pub fn accepted_for(&self, step: StepId) -> &[String] {
        self.accepted.iter().find(|(s, _)| *s == step).map_or(&[], |(_, codes)| codes.as_slice())
    }

    /// The four steps of the mail to the drive are part of this install (the user gave the drive's
    /// inputs).
    #[must_use]
    pub fn has_storage(&self) -> bool {
        crate::stalwart_flow::STORAGE_STEPS.iter().any(|step| self.steps.iter().any(|(s, _)| s == step))
    }

    /// Puts the four steps of the mail to the drive into the install, each `Pending` when it was not
    /// there (`true`), or takes them out (`false`; what is on the server stays there).
    pub fn set_storage(&mut self, on: bool) {
        for step in crate::stalwart_flow::STORAGE_STEPS {
            if on {
                if !self.steps.iter().any(|(s, _)| *s == step) {
                    self.steps.push((step, StepStatus::Pending));
                }
            } else {
                self.steps.retain(|(s, _)| *s != step);
            }
        }
    }

    /// The first of the four steps of the mail to the drive that is part of the install and not done.
    #[must_use]
    pub fn next_storage_step(&self) -> Option<StepId> {
        crate::stalwart_flow::STORAGE_STEPS
            .iter()
            .copied()
            .find(|&step| self.steps.iter().any(|(s, _)| *s == step) && !matches!(self.status(step), StepStatus::Done(_)))
    }

    /// The first step that is not done, in order: where a resumed install goes on.
    #[must_use]
    pub fn next_to_run(&self) -> Option<StepId> {
        StepId::ALL.iter().copied().find(|&s| !matches!(self.status(s), StepStatus::Done(_)))
    }

    /// Runs the four steps of the mail to the drive once more when all of them are done: a server gets the program and the
    /// files of today, and a step that finds them there changes nothing. While one is open the run goes on at that one.
    pub fn storage_again(&mut self) {
        if self.has_storage() && self.next_storage_step().is_none() {
            for step in crate::stalwart_flow::STORAGE_STEPS {
                self.set(step, StepStatus::Pending);
            }
        }
    }

    /// Every step is done.
    #[must_use]
    pub fn finished(&self) -> bool {
        self.next_to_run().is_none()
    }

    /// A step that was running or failed goes back to pending (a new start after a stop).
    pub fn reset_unfinished(&mut self) {
        for (_, status) in &mut self.steps {
            if matches!(status, StepStatus::Running | StepStatus::Failed(_)) {
                *status = StepStatus::Pending;
            }
        }
    }
}

/// A server of the company.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Server {
    pub id: Id,
    pub name: String,
    pub host: String,
    pub port: u16,
    pub user: String,
    /// The private key's file and what is known of its public half. Never the key.
    pub key: Option<KeyRef>,
    /// The fingerprint the user confirmed (`SHA256:...`); the server is pinned to it.
    pub host_key: Option<String>,
    /// The same key as a record with both fingerprints (SHA-256 and SHA-384) under the header every
    /// record has.
    #[serde(default)]
    pub host_key_record: Option<HostKeyRecord>,
    /// The exception for this server's key exchange, if the user made one (see [`crate::policy`]).
    #[serde(default)]
    pub kex_rule: Option<PeerRule>,
    pub roles: Vec<ServerRole>,
    /// The server's public IPv4 address, once the host check found it.
    pub ipv4: Option<String>,
    pub install: Install,
    /// What the last look found, and when (seconds since 1970; 0: never).
    pub checks: Vec<Check>,
    pub checked_at: u64,
    /// The programs of the pages and the runners (azproxy, azci) that were put on the server, one record each. Old files have none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub programs: Vec<crate::installs::ProgramRecord>,
    /// The Ed25519 key the server had before it moved to the hybrid key (see
    /// [`crate::ssh_upgrade`]): its line is on the server until the person removes it. Never the key.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub classical_key: Option<KeyRef>,
    /// The OpenSSH version the last look read on the server (`OpenSSH_9.6p1`); empty: not known.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub openssh: String,
    /// The number of the order this server came from, when an earlier version ordered it ([`crate::vm::ordered::VmIntent::seq`]). An address can
    /// belong to another server later, this number cannot.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub order: Option<u64>,
    /// What was done on it from this app, the newest first.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub history: Vec<Done>,
    /// Whether it takes orders from this computer.
    #[serde(default)]
    pub orders: TakesOrders,
}

/// Whether a server takes the signed orders of this workspace ([`crate::server_orders`]). Each computer keeps this for itself.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum TakesOrders {
    /// The program for them was not put there from this computer.
    #[default]
    NotYet,
    Yes {
        known: Known,
        lock: Lock,
        /// What the SSH key of this computer opens there.
        #[serde(default)]
        opens: KeyOpens,
    },
}

/// What the SSH key of this computer opens on a server, as this computer wrote it down last.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum KeyOpens {
    /// As a new key does, and one of which nothing was written down.
    #[default]
    Shell,
    OnlyOrders,
    /// A shell for one script of this app, and only orders again after it. It is written down with the start of the script. When the app ends in between, the
    /// next look at the server closes the shell.
    ShellForAScript,
}

impl From<Opens> for KeyOpens {
    fn from(opens: Opens) -> KeyOpens {
        match opens {
            Opens::Shell => KeyOpens::Shell,
            Opens::OnlyOrders => KeyOpens::OnlyOrders,
        }
    }
}

/// Whether a server was locked down.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Lock {
    Open,
    /// At this time (seconds since 1970), or that is when this computer saw that it was.
    Down { at: u64 },
}

/// How work on a server went.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Went {
    Well,
    Wrong,
}

/// Something that was done on a server, and when (seconds since 1970).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Done {
    pub at: u64,
    pub went: Went,
    pub words: Words,
}

/// How many entries the history of a server keeps.
pub const HISTORY_MAX: usize = 100;

/// What the user gives to add a server.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NewServer {
    pub name: String,
    pub host: String,
    pub port: u16,
    pub user: String,
    pub roles: Vec<ServerRole>,
}

impl Server {
    /// A server of which nothing is known but its place.
    pub(crate) fn named(id: &str, name: &str, host: &str, port: u16, user: &str) -> Server {
        Server {
            id: id.to_string(),
            name: name.to_string(),
            host: host.to_string(),
            port,
            user: user.to_string(),
            key: None,
            host_key: None,
            host_key_record: None,
            kex_rule: None,
            roles: Vec::new(),
            ipv4: None,
            install: Install::default(),
            checks: Vec::new(),
            checked_at: 0,
            programs: Vec::new(),
            classical_key: None,
            openssh: String::new(),
            order: None,
            history: Vec::new(),
            orders: TakesOrders::NotYet,
        }
    }

    /// Puts something that was done into the history: the newest first, the oldest one goes.
    pub fn note(&mut self, at: u64, went: Went, words: Words) {
        self.history.insert(0, Done { at, went, words });
        self.history.truncate(HISTORY_MAX);
    }
}

/// How the domain's records get to the name provider.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ConnectPath {
    /// Not decided yet.
    Undecided,
    /// The provider's page adds the lines.
    Connect,
    /// The user copies the lines.
    Checklist,
}

/// A domain of the company.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Domain {
    pub name: String,
    /// The mail server of the domain.
    pub mail_server: Option<Id>,
    /// Who looks after the domain's names, when known (`GoDaddy`, `Cloudflare`).
    pub provider: Option<String>,
    pub path: ConnectPath,
    pub dmarc: DmarcPolicy,
    /// The keys the mail server signs with.
    pub dkim: Vec<DkimKey>,
    /// The records the domain has to hold, with what the last look found.
    pub records: Vec<Expected>,
    pub checked_at: u64,
    /// What the relay that sends the mail of the domain wants in the SPF line (`mailgun.org`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spf_include: Option<String>,
    /// Whether the mail may be taken from where it arrives today. Of this computer alone: whoever presses the button writes the lines.
    #[serde(default)]
    pub mail_move: MailMove,
}

/// What stands before the id of an account that is none of the people.
pub static ACCOUNT: &str = "account:";

/// What the id of a person starts with.
static PERSON: &str = "person";

/// Whether `text` can stand before the `@` of an address.
fn is_local_part(text: &str, limits: &Limits) -> bool {
    !text.is_empty()
        && text.chars().count() <= limits.local_part_chars
        && !text.starts_with('.')
        && !text.ends_with('.')
        && !text.contains("..")
        && text.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-' | b'+'))
}

/// The answer to "can the mail of this domain be moved to our server?".
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MayMove {
    Yes,
    /// Nobody has a mailbox at the domain.
    NoMailbox,
    /// These addresses have no mailbox yet.
    Without(Vec<String>),
}

impl Domain {
    /// The lines of [`Workspace::lines_to_have`].
    #[must_use]
    pub fn lines_to_have(&self) -> Vec<Expected> {
        crate::dns_records::to_have(&self.records, self.mail_move)
    }

    /// Where the mail arrives while nobody has said that it may be moved; `None` when it is not at somebody else, or may be.
    #[must_use]
    pub fn mail_waits_at(&self) -> Option<String> {
        match (mail_today(&self.records), self.mail_move) {
            (MailToday::Elsewhere(found), MailMove::NotYet) => Some(found),
            (MailToday::Elsewhere(_), MailMove::Now) | (MailToday::NotKnown | MailToday::Nowhere | MailToday::Here, _) => None,
        }
    }

    /// Whether the required ones of these lines are there. While the mail waits at somebody else there may be none of them.
    #[must_use]
    pub fn lines_ready(&self) -> bool {
        let lines = self.lines_to_have();
        !lines.is_empty() && lines.iter().filter(|line| line.need == crate::dns_records::Need::Required).all(|line| line.state == State::Found)
    }

    /// A domain of which nothing is decided yet.
    pub(crate) fn named(name: &str) -> Domain {
        Domain { name: name.to_string(), mail_server: None, provider: None, path: ConnectPath::Undecided, dmarc: DmarcPolicy::Quarantine, dkim: Vec::new(), records: Vec::new(), checked_at: 0, spf_include: None, mail_move: MailMove::NotYet }
    }
}

/// What a person may do in the workspace. One role per person.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum Role {
    Guest,
    Member,
    Admin,
    Owner,
}

/// Things a role may or may not do.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Action {
    /// Read the shared files and mail of the workspace.
    Read,
    /// Write shared files.
    Write,
    /// Add and remove people.
    ManagePeople,
    /// Add and change servers and domains.
    ManageServers,
    /// Change who is an owner, and remove the workspace.
    ManageOwners,
}

/// The least role that may do an action: the permission table, read-only in the first version.
pub static PERMISSIONS: [(Action, Role); 5] = [
    (Action::Read, Role::Guest),
    (Action::Write, Role::Member),
    (Action::ManagePeople, Role::Admin),
    (Action::ManageServers, Role::Admin),
    (Action::ManageOwners, Role::Owner),
];

impl Role {
    /// Whether this role may do `action`.
    #[must_use]
    pub fn allows(self, action: Action) -> bool {
        PERMISSIONS.iter().any(|(a, least)| *a == action && self >= *least)
    }
}

/// Whether the mailbox of a person exists on the mail server.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Mailbox {
    /// Not made yet.
    No,
    /// Made.
    Yes,
    /// Could not be made, with the reason.
    Failed(Words),
}

/// The domain of a mail address. An address can be written down before there is one ([`crate::half`]).
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(from = "Option<String>", into = "Option<String>")]
pub enum MailDomain {
    /// Nobody said which one: the only domain of the workspace is taken by itself, of several a person picks one.
    NotChosen,
    /// This one. It need not be in the list of the workspace: then the address waits for it.
    Of(String),
}

impl MailDomain {
    /// The name, once there is one.
    #[must_use]
    pub fn name(&self) -> Option<&str> {
        match self {
            MailDomain::NotChosen => None,
            MailDomain::Of(name) => Some(name),
        }
    }

    /// What somebody typed as an address, taken apart: `anna` has no domain yet, `anna@example.org` names it.
    #[must_use]
    pub fn typed(text: &str) -> (&str, MailDomain) {
        match text.trim().split_once('@') {
            Some((local, domain)) => (local, MailDomain::from(domain)),
            None => (text.trim(), MailDomain::NotChosen),
        }
    }
}

impl From<Option<String>> for MailDomain {
    fn from(name: Option<String>) -> MailDomain {
        name.map_or(MailDomain::NotChosen, |name| MailDomain::from(name.as_str()))
    }
}

impl From<MailDomain> for Option<String> {
    fn from(domain: MailDomain) -> Option<String> {
        domain.name().map(str::to_string)
    }
}

/// The text of a field: an empty one names none.
impl From<&str> for MailDomain {
    fn from(name: &str) -> MailDomain {
        if name.trim().is_empty() { MailDomain::NotChosen } else { MailDomain::Of(name.trim().to_string()) }
    }
}

impl From<&String> for MailDomain {
    fn from(name: &String) -> MailDomain {
        MailDomain::from(name.as_str())
    }
}

/// The mail address a person has, and whether its mailbox is there.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PersonMail {
    /// The part of the address before the `@`.
    pub local_part: String,
    /// The domain of the address.
    pub domain: MailDomain,
    pub mailbox: Mailbox,
}

impl PersonMail {
    /// `anna@example.org`. `None`: its domain is not chosen yet, and there is no address without one.
    #[must_use]
    pub fn address(&self) -> Option<String> {
        self.domain.name().map(|domain| format!("{}@{domain}", self.local_part))
    }

    /// Whether the address is at the domain `name`.
    #[must_use]
    pub fn is_at(&self, name: &str) -> bool {
        self.domain.name().is_some_and(|domain| domain.eq_ignore_ascii_case(name))
    }
}

/// A person as others name one: this workspace by the id, a mail server or a site by the mail address.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Who {
    /// [`Person::id`].
    pub id: Id,
    /// The mail address, for a person who has one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub address: Option<String>,
}

impl Who {
    /// Whether `named`, an id or a mail address, is this person.
    #[must_use]
    pub fn is(&self, named: &str) -> bool {
        !named.is_empty() && (self.id == named || self.address.as_deref().is_some_and(|address| address.eq_ignore_ascii_case(named)))
    }
}

/// A person of the company: a name, a role, and an account once they have joined. A mail address is a thing they can have.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Person {
    /// `person-7`: what groups, signed lines, the access book and invitations call this person. It is never given to anybody else, and there is no
    /// `@` in it: no id is a mail address.
    #[serde(default)]
    pub id: Id,
    pub name: String,
    pub role: Role,
    /// `None`: no mail in this workspace.
    #[serde(flatten)]
    pub mail: Option<PersonMail>,
    /// The id of the key of this person's account (`crate::account`). `None`: this person has not opened the workspace.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account: Option<String>,
    /// The id of the member this person is in the space of a workspace that several people share (`crate::team`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub member: Option<String>,
    /// Another owner wants this owner out, or in a lower role: it can be done from this time on, in seconds since 1970 (`crate::leaving`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub leaves_at: Option<u64>,
}

impl Person {
    /// The mail address, for a person who has a whole one.
    #[must_use]
    pub fn address(&self) -> Option<String> {
        self.mail.as_ref().and_then(PersonMail::address)
    }

    /// The person as this workspace and the systems outside name them.
    #[must_use]
    pub fn who(&self) -> Who {
        Who { id: self.id.clone(), address: self.address() }
    }

    /// Whether the mailbox was made.
    #[must_use]
    pub fn has_mailbox(&self) -> bool {
        self.mail.as_ref().is_some_and(|mail| mail.mailbox == Mailbox::Yes)
    }

    /// Whether there may be a mailbox: it was made, or making it did not end well.
    #[must_use]
    pub fn may_have_mailbox(&self) -> bool {
        self.mail.as_ref().is_some_and(|mail| mail.mailbox != Mailbox::No)
    }

    /// Whether `named`, an id or a mail address, is this person.
    #[must_use]
    pub fn is(&self, named: &str) -> bool {
        self.who().is(named.trim())
    }
}

/// The pages of the first setup, in order. The numbers are the ones the user sees ("step 4 of 10").
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum Page {
    /// The first page. A file of an earlier version may stand on one of the three pages that were before it.
    #[serde(alias = "Welcome", alias = "Goal", alias = "Storage")]
    WebAddress,
    Server,
    Key,
    Fingerprint,
    HostCheck,
    Install,
    DnsLines,
    Waiting,
    FirstAddress,
    Done,
}

impl Page {
    /// Every page, in order.
    pub const ALL: [Page; 10] = [
        Page::WebAddress,
        Page::Server,
        Page::Key,
        Page::Fingerprint,
        Page::HostCheck,
        Page::Install,
        Page::DnsLines,
        Page::Waiting,
        Page::FirstAddress,
        Page::Done,
    ];

    /// The number the user sees, from 1.
    #[must_use]
    pub fn number(self) -> usize {
        Page::ALL.iter().position(|&p| p == self).map_or(1, |i| i + 1)
    }

    /// The page with the number `n` (1 to 10); out of range gives the nearest page.
    #[must_use]
    pub fn from_number(n: usize) -> Page {
        Page::ALL[n.clamp(1, Page::ALL.len()) - 1]
    }

    /// The chapter of the left rail the page belongs to.
    #[must_use]
    pub const fn chapter(self) -> Chapter {
        match self {
            Page::WebAddress => Chapter::Address,
            Page::Server | Page::Key | Page::Fingerprint | Page::HostCheck => Chapter::Server,
            Page::Install => Chapter::SetUp,
            Page::DnsLines | Page::Waiting => Chapter::Connect,
            Page::FirstAddress | Page::Done => Chapter::FirstMail,
        }
    }
}

/// The chapters of the left rail.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Chapter {
    Address,
    Server,
    SetUp,
    Connect,
    FirstMail,
}

impl Chapter {
    /// Every chapter, in order.
    pub const ALL: [Chapter; 5] = [Chapter::Address, Chapter::Server, Chapter::SetUp, Chapter::Connect, Chapter::FirstMail];
}

/// Where the backup of the mail goes: what Settings, Storage location has. Both fields may stay empty; there is no size and no medium.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct StorageAnswer {
    pub server: String,
    pub drive: String,
}

/// The most characters kept of one typed line.
const TYPED_MAX: usize = 253;

/// What was typed about the server of the setup before it is in the list, and the key that was made or pasted for it. No secret: the key is
/// named, and it stays where it is.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TypedServer {
    pub name: String,
    pub host: String,
    pub port: String,
    pub user: String,
    pub key: Option<KeyRef>,
}

impl TypedServer {
    /// The lines as they stand in the fields, each one cut at 253 characters.
    #[must_use]
    pub fn of(name: &str, host: &str, port: &str, user: &str, key: Option<KeyRef>) -> TypedServer {
        let line = |text: &str| text.trim().chars().take(TYPED_MAX).collect::<String>();
        TypedServer { name: line(name), host: line(host), port: line(port), user: line(user), key }
    }

    /// Whether there is an answer in it. The port and the user do not count: the page fills them in by itself.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.name.is_empty() && self.host.is_empty() && self.key.is_none()
    }
}

/// How far the first setup got, with every answer, so a stop is not a loss.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Onboarding {
    /// The page the user is on.
    pub page: Page,
    /// The furthest page reached (the rail lets the user go back to every page up to it).
    pub furthest: Page,
    pub storage: StorageAnswer,
    /// The web address typed on page 1.
    pub domain: String,
    /// The server of pages 2 to 6.
    pub server: Option<Id>,
    /// What was typed on pages 2 and 3 while there is no server yet.
    #[serde(default, skip_serializing_if = "TypedServer::is_empty")]
    pub typed: TypedServer,
    /// The first address of page 9 (the part before the `@`).
    pub first_address: String,
    /// The user stopped for now.
    pub stopped: bool,
    pub finished: bool,
}

impl Default for Onboarding {
    fn default() -> Onboarding {
        Onboarding {
            page: Page::WebAddress,
            furthest: Page::WebAddress,
            storage: StorageAnswer::default(),
            domain: String::new(),
            server: None,
            typed: TypedServer::default(),
            first_address: String::new(),
            stopped: false,
            finished: false,
        }
    }
}

impl Onboarding {
    /// To the next page (the last page stays). The setup is finished as soon as its last page opens: the mailbox is made, and whoever
    /// closes the window there has not left anything half done.
    pub fn next(&mut self) {
        self.page = Page::from_number(self.page.number() + 1);
        self.furthest = self.furthest.max(self.page);
        self.stopped = false;
        self.finished |= self.page == Page::Done;
    }

    /// Back one page (the first page stays).
    pub fn back(&mut self) {
        self.page = Page::from_number(self.page.number().saturating_sub(1));
        self.stopped = false;
    }

    /// To a page the user has already reached.
    pub fn go_to(&mut self, page: Page) {
        if page <= self.furthest {
            self.page = page;
            self.stopped = false;
        }
    }

    /// "Stop for now": every answer stays.
    pub fn stop(&mut self) {
        self.stopped = true;
    }

    /// The page "Welcome back" offers to continue at: set when the setup was begun and not
    /// finished.
    #[must_use]
    pub fn resume_page(&self) -> Option<Page> {
        (!self.finished && self.furthest > Page::WebAddress).then_some(self.page)
    }

    /// "Start again": the answers go. Servers and domains made so far stay, and so does the storage: it is a setting of the mail backup.
    pub fn restart(&mut self) {
        *self = Onboarding { storage: std::mem::take(&mut self.storage), ..Onboarding::default() };
    }
}

/// The whole saved workspace.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Workspace {
    /// The header every record starts with (kind, version, suite, key id). The first member of the
    /// saved file.
    #[serde(default = "workspace_header")]
    pub header: Header,
    pub format: u32,
    pub name: String,
    pub servers: Vec<Server>,
    pub domains: Vec<Domain>,
    pub people: Vec<Person>,
    /// The id of the key of the account that made the workspace, as long as none of the people has it: whoever has just made a workspace is its
    /// owner. Old files have none ([`Workspace::claim`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub maker: Option<String>,
    /// The groups and who is in them. Old files have none: they get "everyone" only.
    #[serde(default)]
    pub groups: Groups,
    /// What the company decided about its runners. Old files have nothing: every runner has the defaults.
    #[serde(default)]
    pub runners: Runners,
    /// The pages the company publishes, how each is served, and their versions. Old files have none.
    #[serde(default)]
    pub pages: Pages,
    /// The networks of machines (Pages VMs, runners) and who is in them. Old files have none. Left out of the file while there are none.
    #[serde(default, skip_serializing_if = "crate::networks::Networks::is_empty")]
    pub networks: crate::networks::Networks,
    /// The databases a provider hosts and the workspace is connected to. Old files have none. Left out of the file while there never was one.
    #[serde(default, skip_serializing_if = "crate::databases::Databases::is_empty")]
    pub databases: crate::databases::Databases,
    /// What the person at this account wants to do: what the window shows from the start. Left out of the file until the question is answered.
    #[serde(default, skip_serializing_if = "Wants::is_open")]
    pub wants: Wants,
    /// The folders that wait for a web server ([`crate::half::SentFolder`]). Left out of the file while there are none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sent: Vec<crate::half::SentFolder>,
    /// The DNS names that pointed to a deleted server ([`crate::vm::leftover`]). An empty list is left out of the saved file.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub leftovers: Vec<crate::vm::leftover::Leftover>,
    pub onboarding: Onboarding,
    /// The folder on this computer that several people write to, such as `//server/company`: the groups file goes there, and it is offered
    /// wherever the app asks for a folder. Empty and left out of the file until one is given.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub folder: String,
    /// What the user gave for the steps that copy mail to the drive (bucket, region, drop key). Old files have none.
    #[serde(default, skip_serializing_if = "crate::drive_setup::DriveSetup::is_empty")]
    pub drive: crate::drive_setup::DriveSetup,
    /// The next number for an id.
    pub counter: u64,
    /// What the monitor keeps: settings, the user's dashboards, the alert state. Left out of the file while it holds nothing.
    #[serde(default, skip_serializing_if = "crate::metrics::saved::Monitor::is_default")]
    pub monitor: crate::metrics::saved::Monitor,
    /// The keys moved into the keyring and the agent's policies. Left out while it holds nothing.
    #[serde(default, skip_serializing_if = "crate::ssh_vault::SshVault::is_empty")]
    pub ssh: crate::ssh_vault::SshVault,
    /// Another signing key for this computer, after the recovery code brought the one of the computer before. Left out while there is nothing to do.
    #[serde(default, skip_serializing_if = "crate::signing_change::SigningChange::is_over")]
    pub signing: crate::signing_change::SigningChange,
    /// Who holds what, the access that is being taken away and what is still open. Left out while it holds nothing.
    #[serde(default, skip_serializing_if = "crate::access::Book::is_empty")]
    pub access: crate::access::Book,
    /// Up to which line of the signed list ([`crate::team::Team::read`]) this has what the others changed. When it says another line than the
    /// list beside it, one of the two files comes out of a backup, or was not saved with the other one: nobody took away what is missing in it.
    /// Left out while one person has the workspace.
    #[serde(default, skip_serializing_if = "is_first")]
    pub list_read: u64,
}

/// Whether no line of a list is in the workspace. By reference: serde asks so.
#[allow(clippy::trivially_copy_pass_by_ref)]
const fn is_first(line: &u64) -> bool {
    *line == 0
}

/// The header of the saved workspace: a plain file, nothing secret in it.
fn workspace_header() -> Header {
    // FORMAT is a small number: it always fits
    Header::plain(Kind::File, u8::try_from(FORMAT).unwrap_or(u8::MAX))
}

impl Default for Workspace {
    fn default() -> Workspace {
        Workspace { header: workspace_header(), format: FORMAT, name: String::new(), servers: Vec::new(), domains: Vec::new(), people: Vec::new(), maker: None, groups: Groups::default(), runners: Runners::default(), pages: Pages::default(), networks: crate::networks::Networks::default(), databases: crate::databases::Databases::default(), wants: Wants::default(), sent: Vec::new(), leftovers: Vec::new(), onboarding: Onboarding::default(), folder: String::new(), drive: crate::drive_setup::DriveSetup::default(), counter: 1, monitor: crate::metrics::saved::Monitor::default(), ssh: crate::ssh_vault::SshVault::default(), signing: crate::signing_change::SigningChange::default(), access: crate::access::Book::default(), list_read: 0 }
    }
}

/// The result of adding something: its id and what was cut on the way.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Added {
    pub id: Id,
    pub notes: Vec<Words>,
}

fn key_for_limit(what: &str) -> &'static str {
    match what {
        "servers" => "azworkspace-limit-servers",
        "domains" => "azworkspace-limit-domains",
        _ => "azworkspace-limit-people",
    }
}

impl Workspace {
    fn next_id(&mut self, prefix: &str) -> Id {
        let id = format!("{prefix}-{}", self.counter);
        self.counter += 1;
        id
    }

    /// The server with the id.
    #[must_use]
    pub fn server(&self, id: &str) -> Option<&Server> {
        self.servers.iter().find(|s| s.id == id)
    }

    /// The server with the id, to change.
    pub fn server_mut(&mut self, id: &str) -> Option<&mut Server> {
        self.servers.iter_mut().find(|s| s.id == id)
    }

    /// Puts something that was done on the server `id` into its history. One that is gone has none.
    pub fn note_done(&mut self, id: &str, at: u64, went: Went, words: Words) {
        if let Some(server) = self.server_mut(id) {
            server.note(at, went, words);
        }
    }

    /// The domain with the name.
    #[must_use]
    pub fn domain(&self, name: &str) -> Option<&Domain> {
        self.domains.iter().find(|d| d.name.eq_ignore_ascii_case(name.trim()))
    }

    /// The domain with the name, to change.
    pub fn domain_mut(&mut self, name: &str) -> Option<&mut Domain> {
        self.domains.iter_mut().find(|d| d.name.eq_ignore_ascii_case(name.trim()))
    }

    /// Adds a server.
    ///
    /// # Errors
    ///
    /// The address or user is not usable, the port is 0, the same server is there already
    /// (`azworkspace-model-server-exists`), or there are too many (`azworkspace-limit-servers`).
    pub fn add_server(&mut self, new: NewServer, limits: &Limits) -> Outcome<Added> {
        if self.servers.len() >= limits.servers {
            return Err(Words::new(key_for_limit("servers")).arg("max", limits.servers));
        }
        let host = new.host.trim().to_ascii_lowercase();
        let user = new.user.trim().to_string();
        crate::ssh::validate(
            &crate::ssh::Target { host: host.clone(), port: new.port, user: user.clone(), key_path: PathBuf::new(), known_hosts: PathBuf::new() },
            limits,
        )?;
        if self.servers.iter().any(|s| s.host == host && s.port == new.port && s.user == user) {
            return Err(Words::new("azworkspace-model-server-exists").arg("host", &host));
        }
        let mut notes = Vec::new();
        let (name, cut) = cap_text(new.name.trim(), limits.name_chars, "azworkspace-limit-name");
        notes.extend(cut);
        let name = if name.is_empty() { host.clone() } else { name };
        let mut roles = new.roles;
        roles.dedup();
        if roles.is_empty() {
            roles.push(ServerRole::Mail);
        }
        if roles.contains(&ServerRole::Runner) {
            self.can_add_runner(limits)?;
        }
        let id = self.next_id("srv");
        self.servers.push(Server { roles, ..Server::named(&id, &name, &host, new.port, &user) });
        Ok(Added { id, notes })
    }

    /// Pins the host key the user confirmed: the fingerprint and the record with both of them.
    ///
    /// # Errors
    ///
    /// `azworkspace-model-unknown` (no such server), or `azworkspace-ssh-key-invalid` when the key line holds no key.
    pub fn pin_host_key(&mut self, id: &str, key: &HostKey) -> Outcome<()> {
        let record = HostKeyRecord::from_host_key(key)?;
        let server = self.servers.iter_mut().find(|s| s.id == id).ok_or_else(|| Words::new("azworkspace-model-unknown").arg("what", id))?;
        server.host_key = Some(key.fingerprint.clone());
        server.host_key_record = Some(record);
        Ok(())
    }

    /// Sets or takes away the exception for a server's key exchange.
    ///
    /// # Errors
    ///
    /// `azworkspace-model-unknown` (no such server).
    pub fn set_kex_rule(&mut self, id: &str, rule: Option<PeerRule>) -> Outcome<()> {
        let server = self.servers.iter_mut().find(|s| s.id == id).ok_or_else(|| Words::new("azworkspace-model-unknown").arg("what", id))?;
        server.kex_rule = rule;
        Ok(())
    }

    /// Changes the name, the address, the port and the user of a server. Another address or port is another machine until its host key
    /// was confirmed, so the key and what was found there are forgotten. Answers whether it is.
    ///
    /// # Errors
    ///
    /// No server has `id`; the address, the user or the port is not usable; another server is there already
    /// (`azworkspace-model-server-exists`); azproxy or azci was installed there with the old address (`azworkspace-model-server-programs`).
    pub fn change_server(&mut self, id: &str, name: &str, host: &str, port: u16, user: &str, limits: &Limits) -> Outcome<bool> {
        let (host, user) = (host.trim().to_ascii_lowercase(), user.trim().to_string());
        crate::ssh::validate(&crate::ssh::Target { host: host.clone(), port, user: user.clone(), key_path: PathBuf::new(), known_hosts: PathBuf::new() }, limits)?;
        if self.servers.iter().any(|s| s.id != id && s.host == host && s.port == port && s.user == user) {
            return Err(Words::new("azworkspace-model-server-exists").arg("host", &host));
        }
        let server = self.servers.iter_mut().find(|s| s.id == id).ok_or_else(|| Words::new("azworkspace-model-unknown").arg("what", id))?;
        let moved = server.host != host || server.port != port;
        if (moved || server.user != user) && !server.programs.is_empty() {
            return Err(Words::new("azworkspace-model-server-programs").arg("name", &server.name));
        }
        let (name, _) = cap_text(name.trim(), limits.name_chars, "azworkspace-limit-name");
        server.name = if name.is_empty() { host.clone() } else { name };
        (server.host, server.port, server.user) = (host, port, user);
        if moved {
            server.kex_rule = None;
            server.host_key = None;
            server.host_key_record = None;
            server.ipv4 = None;
            server.checks.clear();
            server.checked_at = 0;
            server.openssh.clear();
            server.orders = TakesOrders::NotYet;
            self.signing.gone(id);
            self.plan_lines_of(id);
        }
        Ok(moved)
    }

    /// Plans the lines of every domain whose mail server this is: they name its address. While the address is not known there is no line with
    /// an old one that a look could find.
    pub fn plan_lines_of(&mut self, server: &str) {
        let domains: Vec<String> = self.domains.iter().filter(|d| d.mail_server.as_deref() == Some(server)).map(|d| d.name.clone()).collect();
        for domain in domains {
            let _planned = self.plan_mail_records(&domain, server);
        }
    }

    /// Takes a server away. The domains that used it as their mail server lose it, and the DNS records that named it; the mailboxes that were
    /// made on it are to be made again where the mail goes next.
    pub fn remove_server(&mut self, id: &str) -> bool {
        let before = self.servers.len();
        self.remember_names_of(id);
        // its keys stay in the keyring: they go into the list, where they can be deleted
        let left: Vec<(crate::ssh_keys::KeyRef, String)> = self.servers.iter().filter(|s| s.id == id).flat_map(|s| s.key.iter().chain(&s.classical_key).filter(|key| key.store_name().is_some()).map(|key| (key.clone(), s.name.clone()))).collect();
        for (key, name) in left {
            // a full list has room again as soon as a key is deleted; the server goes in any case
            let _in_the_list = self.ssh.keep(&key, crate::ssh_vault::Name::Fixed(name), None);
        }
        self.servers.retain(|s| s.id != id);
        for domain in self.domains.iter_mut().filter(|domain| domain.mail_server.as_deref() == Some(id)) {
            (domain.mail_server, domain.checked_at) = (None, 0);
            domain.dkim.clear();
            domain.records.clear();
            for mail in self.people.iter_mut().filter_map(|person| person.mail.as_mut()).filter(|mail| mail.is_at(&domain.name)) {
                mail.mailbox = Mailbox::No;
            }
        }
        if self.onboarding.server.as_deref() == Some(id) {
            self.onboarding.server = None;
        }
        self.forget_server_in_pages(id);
        self.ssh.forget_server(id);
        self.signing.gone(id);
        self.access.stopped.retain(|one| one.server != id);
        self.servers.len() != before
    }

    /// Adds a domain.
    ///
    /// # Errors
    ///
    /// The name is no domain name or only a top-level name, the domain is there already
    /// (`azworkspace-model-domain-exists`), or there are too many (`azworkspace-limit-domains`).
    pub fn add_domain(&mut self, name: &str, limits: &Limits) -> Outcome<Added> {
        if self.domains.len() >= limits.domains {
            return Err(Words::new(key_for_limit("domains")).arg("max", limits.domains));
        }
        let name = normalize_name(name, limits)?;
        if !name.contains('.') {
            return Err(Words::new("azworkspace-dc-no-zone").arg("name", &name));
        }
        if self.domain(&name).is_some() {
            return Err(Words::new("azworkspace-model-domain-exists").arg("name", &name));
        }
        self.domains.push(Domain::named(&name));
        Ok(Added { id: name, notes: Vec::new() })
    }

    /// Takes a domain out of the list. Nothing changes at its registrar and in its DNS. Whoever has an address there keeps it, and the address
    /// waits for the domain ([`crate::half`]).
    ///
    /// # Errors
    ///
    /// The domain is not there.
    pub fn remove_domain(&mut self, name: &str) -> Outcome<()> {
        let at = self.domains.iter().position(|d| d.name.eq_ignore_ascii_case(name)).ok_or_else(|| Words::new("azworkspace-model-unknown").arg("what", name))?;
        self.domains.remove(at);
        if self.onboarding.domain.eq_ignore_ascii_case(name) {
            self.onboarding.domain.clear();
        }
        Ok(())
    }

    /// Makes `server` the mail server of `domain` and builds the list of records the domain has
    /// to hold from what is known (the server's address, the keys the server made). A record
    /// that was checked before keeps its state when it is still wanted as it was.
    ///
    /// # Errors
    ///
    /// No such domain or server (`azworkspace-model-unknown`).
    pub fn plan_mail_records(&mut self, domain: &str, server: &str) -> Outcome<()> {
        let ipv4 = self.server(server).ok_or_else(|| Words::new("azworkspace-model-unknown").arg("what", server))?.ipv4.clone();
        let entry = self.domain_mut(domain).ok_or_else(|| Words::new("azworkspace-model-unknown").arg("what", domain))?;
        entry.mail_server = Some(server.to_string());
        let spec = MailSpec { domain: entry.name.clone(), server_ip: ipv4, dkim: entry.dkim.clone(), dmarc: entry.dmarc };
        let mut next = mail_records(&spec);
        crate::mail_relay::with_relay_spf(&mut next, &entry.spf_include.as_deref().into_iter().collect::<Vec<_>>());
        for record in &mut next {
            if let Some(old) = entry.records.iter().find(|o| o.fqdn == record.fqdn && o.kind == record.kind && o.value == record.value) {
                record.state = old.state.clone();
            }
        }
        entry.records = next;
        Ok(())
    }

    /// The lines `domain` has to have, as they are copied and written ([`crate::dns_records::to_have`]).
    #[must_use]
    pub fn lines_to_have(&self, domain: &str) -> Vec<Expected> {
        self.domain(domain).map(Domain::lines_to_have).unwrap_or_default()
    }

    /// Whether the mail of `domain` can be moved to our server now. Everybody with an address there needs a mailbox first: mail to an address
    /// without one is refused from then on.
    #[must_use]
    pub fn may_move_mail(&self, domain: &str) -> MayMove {
        let without = self.people.iter().filter_map(|person| person.mail.as_ref()).filter(|mail| mail.is_at(domain) && mail.mailbox != Mailbox::Yes);
        let without: Vec<String> = without.filter_map(PersonMail::address).collect();
        if !self.has_mailboxes_at(domain) {
            MayMove::NoMailbox
        } else if without.is_empty() {
            MayMove::Yes
        } else {
            MayMove::Without(without)
        }
    }

    /// Notes that the mail of `domain` may be moved now.
    ///
    /// # Errors
    ///
    /// Somebody with an address there has no mailbox yet, or nobody has one.
    pub fn move_mail(&mut self, domain: &str) -> Outcome<()> {
        match self.may_move_mail(domain) {
            MayMove::Yes => {}
            MayMove::NoMailbox => return Err(Words::new("azworkspace-move-no-mailbox").arg("domain", domain)),
            MayMove::Without(addresses) => return Err(Words::new("azworkspace-move-without").arg("addresses", addresses.join(", "))),
        }
        self.domain_mut(domain).ok_or_else(|| Words::new("azworkspace-model-unknown").arg("what", domain))?.mail_move = MailMove::Now;
        Ok(())
    }

    /// Notes what a look at the DNS of `domain` found. What is planned stays as it is planned, whatever line was looked for.
    pub fn note_lines(&mut self, domain: &str, looked: Vec<Expected>, at: u64) {
        let Some(entry) = self.domain_mut(domain) else { return };
        let planned = entry.records.iter().find(|record| record.role == crate::dns_records::Role::Spf).map(|record| record.value.clone());
        entry.records = looked;
        for record in entry.records.iter_mut().filter(|record| record.role == crate::dns_records::Role::Spf) {
            record.value = planned.clone().unwrap_or_else(|| std::mem::take(&mut record.value));
        }
        // once it has arrived here, a line that brings it to somebody else is a fault and no question any more
        if mail_today(&entry.records) == MailToday::Here {
            entry.mail_move = MailMove::Now;
        }
        entry.checked_at = at;
    }

    /// The mail of `domain` goes through a relay that wants `include` in the SPF line, or (`None`) through none that wants one: the line is
    /// planned anew. Answers whether something changed.
    pub fn set_spf_include(&mut self, domain: &str, include: Option<&str>) -> bool {
        let Some(entry) = self.domain_mut(domain).filter(|entry| entry.spf_include.as_deref() != include) else { return false };
        entry.spf_include = include.map(str::to_string);
        if let Some(server) = entry.mail_server.clone() {
            let _no_server = self.plan_mail_records(domain, &server);
        }
        true
    }

    /// Adds a person: a name and a role. Two people may have the same name.
    ///
    /// # Errors
    ///
    /// There is no name (`azworkspace-model-person-name`), or there are too many people (`azworkspace-limit-people`).
    pub fn add_person(&mut self, name: &str, role: Role, limits: &Limits) -> Outcome<Added> {
        if self.people.len() >= limits.users {
            return Err(Words::new(key_for_limit("people")).arg("max", limits.users));
        }
        let (name, cut) = cap_text(name.trim(), limits.name_chars, "azworkspace-limit-name");
        if name.is_empty() {
            return Err(Words::new("azworkspace-model-person-name"));
        }
        let id = self.next_id(PERSON);
        self.people.push(Person { id: id.clone(), name, role, mail: None, account: None, member: None, leaves_at: None });
        Ok(Added { id, notes: cut.into_iter().collect() })
    }

    /// Adds a person who has a mail address from the start (and so a mailbox to be made). Without a name the address says one.
    ///
    /// # Errors
    ///
    /// As [`Workspace::add_person`] and [`Workspace::give_mail`]; nothing is added then.
    pub fn add_person_with_mail(&mut self, name: &str, local_part: &str, domain: impl Into<MailDomain>, role: Role, limits: &Limits) -> Outcome<Added> {
        let mail = self.free_mail(None, local_part, domain, limits)?;
        let name = if name.trim().is_empty() { mail.local_part.as_str() } else { name };
        let added = self.add_person(name, role, limits)?;
        if let Some(person) = self.people.last_mut() {
            person.mail = Some(mail);
        }
        Ok(added)
    }

    /// Gives a person a mail address, or another one as long as no mailbox was made for the first. The mailbox is still to be made. The domain
    /// may be missing, or not be in the list yet: the address waits for it ([`crate::half`]).
    ///
    /// # Errors
    ///
    /// The part before the `@` is empty, too long or has characters an address does not, the domain is no name of a domain, the address
    /// is taken (`azworkspace-model-person-exists`) or not free yet ([`Workspace::address_held`]), the person has a mailbox
    /// (`azworkspace-model-has-mailbox`), or there is no such person.
    pub fn give_mail(&mut self, person: &str, local_part: &str, domain: impl Into<MailDomain>, limits: &Limits) -> Outcome<()> {
        let at = self.at(person)?;
        if self.people[at].has_mailbox() {
            return Err(Words::new("azworkspace-model-has-mailbox").arg("name", &self.people[at].name));
        }
        let mail = self.free_mail(Some(at), local_part, domain, limits)?;
        self.people[at].mail = Some(mail);
        Ok(())
    }

    /// The address `local_part@domain` for the person at `whose`, when nobody else has it.
    pub(crate) fn free_mail(&self, whose: Option<usize>, local_part: &str, domain: impl Into<MailDomain>, limits: &Limits) -> Outcome<PersonMail> {
        let local = local_part.trim().to_ascii_lowercase();
        if !is_local_part(&local, limits) {
            return Err(Words::new("azworkspace-model-local-part").arg("max", limits.local_part_chars));
        }
        let domain = match domain.into() {
            MailDomain::NotChosen => MailDomain::NotChosen,
            MailDomain::Of(name) => {
                let name = normalize_name(&name, limits)?;
                if !name.contains('.') {
                    return Err(Words::new("azworkspace-dc-no-zone").arg("name", &name));
                }
                MailDomain::Of(name)
            }
        };
        let mail = PersonMail { local_part: local, domain, mailbox: Mailbox::No };
        // two people who wait for a domain with the same first part have no address in common yet
        let Some(address) = mail.address() else { return Ok(mail) };
        if self.people.iter().enumerate().any(|(at, person)| Some(at) != whose && person.who().is(&address)) {
            return Err(Words::new("azworkspace-model-person-exists").arg("address", address));
        }
        // the mail of the person who had the address must not go to another one
        self.address_held(&address).map_or(Ok(mail), Err)
    }

    /// Where the person `named` (by the id or by the mail address) is in the list.
    fn at(&self, named: &str) -> Outcome<usize> {
        self.people.iter().position(|person| person.is(named)).ok_or_else(|| Words::new("azworkspace-model-unknown").arg("what", named))
    }

    /// Changes a person's role.
    ///
    /// # Errors
    ///
    /// No such person, or the change would leave no owner (`azworkspace-model-last-owner`), or none who can open the workspace
    /// (`azworkspace-model-last-owner-account`).
    pub fn set_role(&mut self, person: &str, role: Role) -> Outcome<()> {
        let at = self.may_have_role(person, role)?;
        let person = &mut self.people[at];
        person.role = role;
        // only an owner has to be asked to go
        person.leaves_at = person.leaves_at.filter(|_| role == Role::Owner);
        Ok(())
    }

    /// Whether [`Workspace::set_role`] would do it, whoever asks: a button that cannot do its work says so before it is pressed.
    ///
    /// # Errors
    ///
    /// As [`Workspace::set_role`].
    pub fn check_role(&self, person: &str, role: Role) -> Outcome<()> {
        self.may_have_role(person, role).map(|_at| ())
    }

    fn may_have_role(&self, person: &str, role: Role) -> Outcome<usize> {
        let at = self.at(person)?;
        if role != Role::Owner {
            self.keeps_an_owner_without(at)?;
        }
        Ok(at)
    }

    /// Whether the workspace still has an owner without the person at `at`: another one, and one who can act when this person can. An owner without
    /// an account of his own cannot open the workspace. The account that made the workspace and has no entry among the people is an owner who can.
    fn keeps_an_owner_without(&self, at: usize) -> Outcome<()> {
        let person = &self.people[at];
        if person.role != Role::Owner || self.maker.is_some() {
            return Ok(());
        }
        let mut others = self.people.iter().enumerate().filter(|(other, p)| *other != at && p.role == Role::Owner).map(|(_, p)| p).peekable();
        if others.peek().is_none() {
            return Err(Words::new("azworkspace-model-last-owner"));
        }
        if person.account.is_some() && !others.any(|p| p.account.is_some()) {
            return Err(Words::new("azworkspace-model-last-owner-account"));
        }
        Ok(())
    }

    /// Takes a person away.
    ///
    /// # Errors
    ///
    /// No such person, or it is the last owner, or the last one who can open the workspace.
    pub fn remove_person(&mut self, person: &str) -> Outcome<()> {
        let at = self.at(person)?;
        self.keeps_an_owner_without(at)?;
        self.people.remove(at);
        Ok(())
    }

    /// The new workspace that the account `account` has just made.
    #[must_use]
    pub fn made_by(account: &str) -> Workspace {
        Workspace { maker: Some(account.to_string()), ..Workspace::default() }
    }

    /// What the actions and the log call the person with the account `account`: the id, or `account:ID` for one that no person has.
    #[must_use]
    pub fn known_as(&self, account: &str) -> String {
        self.people.iter().find(|person| person.account.as_deref() == Some(account)).map_or_else(|| format!("{ACCOUNT}{account}"), |person| person.id.clone())
    }

    /// Whether the workspace names an account: the one that made it, or the one of a person. A file of an earlier version names none.
    #[must_use]
    pub fn names_an_account(&self) -> bool {
        self.maker.is_some() || self.people.iter().any(|person| person.account.is_some())
    }

    /// Whether it names this account.
    #[must_use]
    pub fn names(&self, account: &str) -> bool {
        self.maker.as_deref() == Some(account) || self.people.iter().any(|person| person.account.as_deref() == Some(account))
    }

    /// The account `account` has just made this workspace: nothing is in it, and it names nobody. Whether something changed.
    pub fn claim(&mut self, account: &str) -> bool {
        if self.names_an_account() || !self.is_empty() {
            return false;
        }
        self.maker = Some(account.to_string());
        true
    }

    /// The people (by id) of whom the one at this computer can be one, when the workspace names no account yet: its owners. Without any owner nobody is
    /// named, and the account is the one that made the workspace.
    #[must_use]
    pub fn owners(&self) -> Vec<String> {
        self.people.iter().filter(|person| person.role == Role::Owner).map(|person| person.id.clone()).collect()
    }

    /// The person at this computer said that the workspace of an earlier version is his: `account` is the one of the owner `person`, or, where there
    /// is no owner, the one that made the workspace. Once: a workspace that names an account goes to no other one.
    ///
    /// # Errors
    ///
    /// `azworkspace-own-taken` for a workspace that names an account, `azworkspace-model-unknown` for somebody who is no owner.
    pub fn own(&mut self, account: &str, person: Option<&str>) -> Outcome<()> {
        if self.names_an_account() {
            return Err(Words::new("azworkspace-own-taken"));
        }
        let owners = self.owners();
        match person {
            Some(id) if owners.iter().any(|owner| owner == id) => {
                for person in self.people.iter_mut().filter(|person| person.id == id) {
                    person.account = Some(account.to_string());
                }
            }
            None if owners.is_empty() => self.maker = Some(account.to_string()),
            _ => return Err(Words::new("azworkspace-model-unknown").arg("what", person.unwrap_or_default())),
        }
        Ok(())
    }

    /// The account that made the workspace gets its own entry among the people: an owner with this name. Whoever else is added is somebody else and
    /// gets neither the role nor the account.
    ///
    /// # Errors
    ///
    /// As [`Workspace::add_person`]; `azworkspace-own-taken` when the account has an entry already.
    pub fn add_maker(&mut self, name: &str, limits: &Limits) -> Outcome<Added> {
        if self.maker.is_none() {
            return Err(Words::new("azworkspace-own-taken"));
        }
        let added = self.add_person(name, Role::Member, limits)?;
        self.maker_is(&added.id)?;
        Ok(added)
    }

    /// [`Workspace::add_maker`] with a mail address from the start.
    ///
    /// # Errors
    ///
    /// As [`Workspace::add_person_with_mail`]; `azworkspace-own-taken` when the account has an entry already.
    pub fn add_maker_with_mail(&mut self, name: &str, local_part: &str, domain: impl Into<MailDomain>, limits: &Limits) -> Outcome<Added> {
        if self.maker.is_none() {
            return Err(Words::new("azworkspace-own-taken"));
        }
        let added = self.add_person_with_mail(name, local_part, domain, Role::Member, limits)?;
        self.maker_is(&added.id)?;
        Ok(added)
    }

    /// The account that made the workspace is this person from now on, an owner.
    ///
    /// # Errors
    ///
    /// `azworkspace-model-unknown` for a person who is not there, `azworkspace-own-taken` when the account has an entry already or the person has an
    /// account of their own.
    pub fn maker_is(&mut self, person: &str) -> Outcome<()> {
        let at = self.at(person)?;
        let person = &mut self.people[at];
        if person.account.is_some() || person.member.is_some() {
            return Err(Words::new("azworkspace-own-taken"));
        }
        let maker = self.maker.take().ok_or_else(|| Words::new("azworkspace-own-taken"))?;
        person.account = Some(maker);
        person.role = Role::Owner;
        Ok(())
    }

    /// The owner with the account `account` says that this entry is somebody else: the account made the workspace and is its owner without an entry
    /// again, and the person stays as a member who has no account. The id of the person.
    ///
    /// # Errors
    ///
    /// `azworkspace-groups-not-allowed` for an account that is no owner's: it would become one. `azworkspace-people-not-me-shared` in a workspace that
    /// several people have, where the signed list says who somebody is.
    pub fn not_me(&mut self, account: &str) -> Outcome<Id> {
        let not_allowed = || Words::new("azworkspace-groups-not-allowed");
        let person = self.people.iter_mut().find(|person| person.account.as_deref() == Some(account)).ok_or_else(not_allowed)?;
        if person.role != Role::Owner || self.maker.is_some() {
            return Err(not_allowed());
        }
        if person.member.is_some() {
            return Err(Words::new("azworkspace-people-not-me-shared"));
        }
        person.role = Role::Member;
        self.maker = person.account.take();
        Ok(person.id.clone())
    }

    /// Gives every person who has none an id, and lets what names them by the mail address name the id. A file of before the ids has such people.
    fn heal_people(&mut self) {
        for at in 0..self.people.len() {
            if !self.people[at].id.is_empty() {
                continue;
            }
            let id = self.next_id(PERSON);
            self.people[at].id = id;
            let who = self.people[at].who();
            let named = self.groups.memberships.iter_mut().flat_map(|one| [&mut one.person, &mut one.added_by]);
            let held = self.access.holdings.iter_mut().map(|one| &mut one.person);
            let kept = self.access.kept.iter_mut().map(|one| &mut one.successor);
            for name in named.chain(held).chain(kept).filter(|name| who.is(name)) {
                name.clone_from(&who.id);
            }
        }
    }

    /// Whether the workspace has nothing in it (a first start).
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.servers.is_empty() && self.domains.is_empty() && self.people.is_empty()
    }

    /// Whether there is nothing in it that anybody would miss: a copy of a workspace may take its place ([`crate::recovery_copy`]).
    #[must_use]
    pub fn has_nothing(&self) -> bool {
        // the timer writes the day of its last look into every workspace
        let has_no_access = crate::access::Book { day: 0, ..self.access.clone() }.is_empty() && self.groups == Groups::default() && self.ssh.is_empty();
        let has_no_service = self.pages.list.is_empty() && self.networks.list.is_empty() && self.databases.is_empty() && self.drive.is_empty() && self.runners == Runners::default();
        self.is_empty() && has_no_access && has_no_service && self.sent.is_empty()
    }
}

/// What reading the saved file gave.
#[derive(Debug)]
pub struct Loaded {
    pub workspace: Workspace,
    /// Something the user should be told: the file was unreadable and was put aside, for example.
    pub notice: Option<Words>,
}

/// The file the workspace is saved in.
#[must_use]
pub fn path_in(dir: &Path) -> PathBuf {
    dir.join(FILE)
}

/// Reads the saved workspace from `dir`. No file is a first start (an empty workspace). A file
/// that cannot be read is put aside as `workspace.json.broken` (never deleted) and the workspace
/// starts empty, with a notice.
///
/// # Errors
///
/// The file was saved by a newer version (`azworkspace-model-newer`), or it is there and cannot be read or put aside
/// (`azworkspace-model-not-read`): it is left as it is and nothing is loaded, so nothing is saved over it.
pub fn load(dir: &Path, limits: &Limits) -> Outcome<Loaded> {
    let path = path_in(dir);
    let bytes = match fs::read(&path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Loaded { workspace: Workspace::default(), notice: None }),
        // it is there and cannot be read now (its rights, a disk that comes later): an empty workspace would be saved over it
        Err(_) => return Err(Words::new("azworkspace-model-not-read").arg("path", path.display())),
    };
    match read_bytes(&bytes, &path, limits) {
        Ok(loaded) => Ok(loaded),
        Err(Unread::Refused(words)) => Err(words),
        Err(Unread::Damaged(why)) => {
            let broken = broken_in(dir);
            if fs::rename(&path, &broken).is_err() {
                return Err(Words::new("azworkspace-model-not-read").arg("path", path.display()));
            }
            Ok(Loaded { workspace: Workspace::default(), notice: Some(Words::new(why).arg("path", broken.display())) })
        }
    }
}

/// Where [`load`] puts a file that it cannot read.
fn broken_in(dir: &Path) -> PathBuf {
    dir.join(format!("{FILE}.broken"))
}

/// Whether [`load`] put a file aside in `dir` once: a workspace that was saved since does not say what was in the damaged one.
#[must_use]
pub fn was_put_aside(dir: &Path) -> bool {
    broken_in(dir).exists()
}

/// Reads the saved workspace from `dir` and changes nothing on the disk: for a program without a window, which has nobody to tell
/// that a file was put aside. What was repaired in the workspace is no error. No file is an empty workspace, except when one was
/// put aside and none was saved since: then nobody knows what the workspace says.
///
/// # Errors
///
/// The file cannot be read, is too big, or was saved by a newer version. It stays where it is.
pub fn look(dir: &Path, limits: &Limits) -> Outcome<Workspace> {
    let path = path_in(dir);
    let unreadable = |path: &Path| Words::new("azworkspace-model-unreadable").arg("path", path.display());
    match fs::read(&path) {
        Ok(bytes) => match read_bytes(&bytes, &path, limits) {
            Ok(loaded) => Ok(loaded.workspace),
            Err(Unread::Refused(words)) => Err(words),
            Err(Unread::Damaged(why)) => Err(Words::new(why).arg("path", path.display())),
        },
        Err(error) if error.kind() == std::io::ErrorKind::NotFound && !broken_in(dir).exists() => Ok(Workspace::default()),
        Err(_) => Err(unreadable(&path)),
    }
}

/// Why a saved file is no workspace of this version.
enum Unread {
    /// It is damaged, or too big: the key of the words.
    Damaged(&'static str),
    /// It is whole and of a version this one does not know.
    Refused(Words),
}

/// The workspace that is saved as `bytes` in the file `path`.
fn read_bytes(bytes: &[u8], path: &Path, limits: &Limits) -> Result<Loaded, Unread> {
    const UNREADABLE: Unread = Unread::Damaged("azworkspace-model-unreadable");
    if bytes.len() > limits.saved_file_bytes {
        return Err(Unread::Damaged("azworkspace-model-too-big"));
    }
    let value = serde_json::from_slice::<serde_json::Value>(bytes).map_err(|_| UNREADABLE)?;
    if value.get("format").and_then(serde_json::Value::as_u64).is_some_and(|f| f > u64::from(FORMAT)) {
        return Err(Unread::Refused(Words::new("azworkspace-model-newer").arg("path", path.display())));
    }
    // A header of a record this version cannot read is said, never guessed (an unknown suite is an
    // error with its number). A file without a header was written before the header existed.
    if let Some(header) = value.get("header") {
        let header = serde_json::from_value::<Header>(header.clone()).map_err(|_| UNREADABLE)?;
        header.accepted(Kind::File, u8::try_from(FORMAT).unwrap_or(u8::MAX), &[SUITE_PLAIN]).map_err(Unread::Refused)?;
    }
    let mut workspace = serde_json::from_value::<Workspace>(value).map_err(|_| UNREADABLE)?;
    workspace.heal_people();
    // What was repaired in the groups is said, the first thing only: one notice per load.
    let notice = workspace.heal_groups(limits).into_iter().next();
    // A database a hand-edited file holds twice, with a password or over the cap is dropped.
    let _dropped = workspace.heal_databases(limits);
    // work that was cut off by the end of the app waits again
    workspace.heal_access();
    Ok(Loaded { workspace, notice })
}

/// Saves the workspace in `dir`: a new file next to the old one, then the rename, so a crash
/// leaves the old file whole. The file is for its owner only.
///
/// # Errors
///
/// The folder or the file cannot be written (`azworkspace-model-save-failed`), or the workspace is
/// bigger than the cap of a saved file (`azworkspace-model-too-big`).
pub fn save(dir: &Path, workspace: &Workspace, limits: &Limits) -> Outcome<()> {
    let failed = || Words::new("azworkspace-model-save-failed").arg("path", dir.display());
    let json = serde_json::to_vec_pretty(workspace).map_err(|_| failed())?;
    if json.len() > limits.saved_file_bytes {
        return Err(Words::new("azworkspace-model-too-big").arg("path", dir.display()));
    }
    replace(dir, FILE, &json).map_err(|_| failed())
}

/// Writes `bytes` as the file `name` of `dir`: a new private file next to the old one, then the rename.
pub(crate) fn replace(dir: &Path, name: &str, bytes: &[u8]) -> std::io::Result<()> {
    azul_storage::durable::create_private_dirs(dir)?;
    // a name of its own for every save: two that run at once never write into one file
    let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |time| time.as_nanos());
    let temporary = dir.join(format!("{name}.{}-{stamp}.new", std::process::id()));
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(&temporary)?;
    let written = azul_storage::durable::make_file_private(&temporary).and_then(|()| file.write_all(bytes)).and_then(|()| file.sync_all());
    drop(file);
    written.and_then(|()| fs::rename(&temporary, dir.join(name))).inspect_err(|_| drop(fs::remove_file(&temporary)))
}

/// Whether `host` is an address the model accepts for a server (a name or an IP address).
#[must_use]
pub fn host_ok(host: &str, limits: &Limits) -> bool {
    valid_host(host, limits)
}

/// The sample workspace the screenshots and the previews show: a company at `example.org`, with
/// documentation addresses only (RFC 5737) and no secret of any kind.
#[must_use]
pub fn sample() -> Workspace {
    let limits = Limits::default();
    let mut workspace = Workspace { name: "example.org".to_string(), ..Workspace::default() };
    let server = workspace
        .add_server(NewServer { name: "Mail server".to_string(), host: "203.0.113.7".to_string(), port: 22, user: "root".to_string(), roles: vec![ServerRole::Mail] }, &limits)
        .map(|a| a.id)
        .unwrap_or_default();
    let domain = workspace.add_domain("example.org", &limits).map(|a| a.id).unwrap_or_default();
    if let Some(s) = workspace.server_mut(&server) {
        s.host_key = Some("SHA256:k3Fq9vL2mN8xP1rT5wZ7cB4hJ6dY0sA9Xc2uE1vW5nM".to_string());
        s.ipv4 = Some("203.0.113.7".to_string());
        for step in StepId::ALL {
            s.install.set(step, StepStatus::Done(StepState::Changed));
        }
        s.install.version = Some(format!("stalwart {}", s.install.release.stalwart.trim_start_matches('v')));
        s.checked_at = 1_800_000_000;
    }
    if let Some(d) = workspace.domain_mut(&domain) {
        d.provider = Some("Cloudflare".to_string());
        d.path = ConnectPath::Connect;
        d.dkim = vec![
            DkimKey { selector: "v1-ed25519-20261209".to_string(), algorithm: DkimAlgorithm::Ed25519, public_key: "e4EJRGw57q5WFRZ9L9ruOYs3qfbptpUx3HC8KIYjUxA=".to_string() },
            DkimKey { selector: "v1-rsa-20261209".to_string(), algorithm: DkimAlgorithm::Rsa, public_key: "MIIBIjANBgkqhkiG9w0BAQEFAAOCAQ8AMIIBCgKCAQEAxoifQE8pJ9KLIVa".to_string() },
        ];
        d.checked_at = 1_800_000_000;
    }
    let _ = workspace.plan_mail_records(&domain, &server);
    if let Some(d) = workspace.domain_mut(&domain) {
        for record in &mut d.records {
            record.state = State::Found;
        }
    }
    for (name, local, role) in [("Anna Example", "anna", Role::Owner), ("Ben Example", "ben", Role::Member)] {
        if workspace.add_person_with_mail(name, local, &domain, role, &limits).is_ok() {
            if let Some(mail) = workspace.people.last_mut().and_then(|person| person.mail.as_mut()) {
                mail.mailbox = Mailbox::Yes;
            }
        }
    }
    workspace.onboarding.finished = true;
    workspace.onboarding.page = Page::Done;
    workspace.onboarding.furthest = Page::Done;
    workspace.onboarding.domain = domain;
    workspace.onboarding.server = Some(server);
    workspace
}

#[cfg(test)]
#[path = "admin_model_test.rs"]
mod admin_model_test;
