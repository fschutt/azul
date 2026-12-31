//! Where the entries of the Azlin programs lie in the system's keyring: one service for each purpose, and the plain
//! words the system shows when it asks about an entry. This is the one list of both; a gate
//! (`libs/srcgate/tests/keyring_service_gate.rs`) reads the sources for a service named anywhere else.
//!
//! The programs name an entry as they always did (`azul-storage/s3/<drive>`, `azlin-workspace-account`);
//! [`place_of`] says which service it is in. An entry is read, written and removed there and nowhere else: what an earlier
//! version left in another service stays as it is, and nothing asks the person about it.
//!
//! Two accounts can share one computer. What belongs to one of them has its id in the name of the entry: Anna's SSH key is
//! `account/<her id>/azlin-workspace-ssh-vps1-…`, and the workspace of Ben asks for `account/<his id>/…` and finds none
//! ([`entry_of`]). Everything else is the computer's: the drives, the mailboxes of AzMail, the keys that azproxy uses.

use crate::keyring::KeyringError;

/// The service of an entry that [`place_of`] does not know, and the name of the folder of the locks.
pub const OTHERS: &str = "io.azlin.shared";

/// The service of the keys that sign pages and the settings of servers (`azlin_sdt::custody`), which azproxy and
/// AzWorkspace share.
pub const SERVERS: &str = "io.azlin.azproxy";

/// The service of the secrets of builds (`azlin_secrets::KEYRING_SERVICE`), which azci and AzWorkspace share.
pub const BUILDS: &str = "io.azlin.ci";

/// What an entry is for. Each purpose has its own service, named so that a person knows what the system asks about.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Purpose {
    /// The identity of the person in the workspace: the account key and what belongs to it.
    Workspace,
    /// SSH keys and logins.
    Ssh,
    /// The passwords of mailboxes, calendars and contacts, and the keys that sign mail.
    Mail,
    /// The drives: their sessions and keys.
    Storage,
    /// The sign-ins at git hosts.
    Git,
    /// The access to hosting providers: servers, DNS, domains, pages.
    Hosting,
    /// The keys of AI services.
    Ai,
}

impl Purpose {
    /// Every purpose.
    pub const ALL: [Purpose; 7] = [Purpose::Workspace, Purpose::Ssh, Purpose::Mail, Purpose::Storage, Purpose::Git, Purpose::Hosting, Purpose::Ai];

    /// The service of the purpose.
    #[must_use]
    pub const fn service(self) -> &'static str {
        match self {
            Purpose::Workspace => "io.azlin.workspace",
            Purpose::Ssh => "io.azlin.ssh",
            Purpose::Mail => "io.azlin.mail",
            Purpose::Storage => "io.azlin.storage",
            Purpose::Git => "io.azlin.git",
            Purpose::Hosting => "io.azlin.hosting",
            Purpose::Ai => "io.azlin.ai",
        }
    }
}

/// Where an entry is and what it is called.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Place {
    /// The service it lies in.
    pub service: &'static str,
    /// The words the system shows for it.
    pub label: String,
    /// What it holds never changes while a program runs: it is read from the system once and then remembered.
    pub steady: bool,
    /// A second one would lock the person out of what the first one opens: it is made anew over a copy ([`Placed::remake`]).
    pub never_twice: bool,
}

/// The key of the first account of a computer; the one of every other account is called [`ACCOUNT_KEY_OF`] and its id.
const ACCOUNT_KEY: &str = "azlin-workspace-account";
const ACCOUNT_KEY_OF: &str = "azlin-workspace-account-";

/// What the entry of an account begins with: `account/<id of the account>/<name>`.
const OF_ACCOUNT: &str = "account/";
/// What stands before the name of a key that lies beside a newer one of the same account: `account/<id>/older/<name>`.
const OLDER: &str = "older/";

/// What belongs to one account of a computer, for a window that names it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AccountKey {
    /// Signs the settings of the servers.
    Signing,
    Ssh,
    /// The key in the private link of a page.
    PageLink,
    MailRelay,
    /// Access to the DNS of one domain.
    ZoneToken,
    Cloudflare,
    /// Access to Cloudflare that also buys domains.
    Registrar,
    Provider,
    /// Access to the servers at a provider.
    Servers,
    Support,
}

/// Whose an entry is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Whose {
    /// Every account of the computer uses the same one, or its name says already which account it is of.
    Computer,
    Account(AccountKey),
}

/// How the name of an entry is recognised.
enum Name {
    Is(&'static str),
    Starts(&'static str),
}

struct Row {
    name: Name,
    purpose: Purpose,
    /// The words for the entry; `{}` is what follows the start of the name, made readable.
    label: &'static str,
    steady: bool,
    never_twice: bool,
    whose: Whose,
}

const fn row(name: Name, purpose: Purpose, label: &'static str) -> Row {
    Row { name, purpose, label, steady: false, never_twice: false, whose: Whose::Computer }
}

impl Row {
    const fn steady(mut self) -> Row {
        self.steady = true;
        self
    }

    const fn never_twice(mut self) -> Row {
        self.never_twice = true;
        self
    }

    const fn of_an_account(mut self, key: AccountKey) -> Row {
        self.whose = Whose::Account(key);
        self
    }

    /// What follows the start of the name of this row in `entry`; `None`: it is another one's.
    fn rest<'a>(&self, entry: &'a str) -> Option<&'a str> {
        match self.name {
            Name::Is(name) => (entry == name).then_some(""),
            Name::Starts(start) => entry.strip_prefix(start),
        }
    }
}

/// The entries, the longer name before the shorter one it starts with.
static ROWS: [Row; 32] = [
    row(Name::Is(ACCOUNT_KEY), Purpose::Workspace, "Azlin: account key").steady().never_twice(),
    row(Name::Starts(ACCOUNT_KEY_OF), Purpose::Workspace, "Azlin: account key {id}").steady().never_twice(),
    row(Name::Is("azworkspace.recovery.newest"), Purpose::Workspace, "Azlin: date of your recovery code"),
    row(Name::Starts("azworkspace.recovery.newest-"), Purpose::Workspace, "Azlin: date of the recovery code of account {id}"),
    row(Name::Is("azworkspace.somebody"), Purpose::Workspace, "Azlin: somebody signed in on this computer"),
    row(Name::Is("azlin-workspace-runner-settings-signing"), Purpose::Workspace, "Azlin: key that signs the settings of your servers").steady().never_twice().of_an_account(AccountKey::Signing),
    // the keys that a computer had before it made the one of today
    row(Name::Starts("azlin-workspace-runner-settings-signing-before-"), Purpose::Workspace, "Azlin: earlier key that signed the settings of your servers")
        .steady()
        .never_twice()
        .of_an_account(AccountKey::Signing),
    row(Name::Starts("azlin-workspace-ssh-"), Purpose::Ssh, "Azlin: SSH key {key}").steady().of_an_account(AccountKey::Ssh),
    row(Name::Starts("azlin-workspace-page-"), Purpose::Hosting, "Azlin: key of the private link of a page").of_an_account(AccountKey::PageLink),
    row(Name::Starts("azworkspace.relay."), Purpose::Mail, "Azlin: password for sending mail of {}").of_an_account(AccountKey::MailRelay),
    row(Name::Starts("azworkspace.cloudflare.zone-token."), Purpose::Hosting, "Azlin: access to the DNS of {}").of_an_account(AccountKey::ZoneToken),
    row(Name::Starts("azworkspace.cloudflare."), Purpose::Hosting, "Azlin: access to Cloudflare").of_an_account(AccountKey::Cloudflare),
    row(Name::Is("azworkspace.registrar.cloudflare"), Purpose::Hosting, "Azlin: access to Cloudflare, to buy domains").of_an_account(AccountKey::Registrar),
    row(Name::Starts("azworkspace.provider."), Purpose::Hosting, "Azlin: access to {}").of_an_account(AccountKey::Provider),
    row(Name::Starts("azworkspace/vm-token/"), Purpose::Hosting, "Azlin: access to the servers at {}").of_an_account(AccountKey::Servers),
    row(Name::Starts("azworkspace/ticket-key/"), Purpose::Hosting, "Azlin: access to the support of {}").of_an_account(AccountKey::Support),
    row(Name::Starts("AzMail/"), Purpose::Mail, "Azlin: mailbox {mail}"),
    row(Name::Is("AzulBridge/password"), Purpose::Mail, "Azlin: password for mail programs on this computer"),
    row(Name::Starts("azlin-dav/"), Purpose::Mail, "Azlin: password of a calendar and contacts account"),
    row(Name::Starts("forge/"), Purpose::Git, "Azlin: sign-in at {git}"),
    row(Name::Starts("ai-remote/"), Purpose::Ai, "Azlin: key for the AI service {}"),
    row(Name::Starts("azul-storage/s3/"), Purpose::Storage, "Azlin: sign-in of the drive {drive}"),
    row(Name::Starts("azul-storage/azlin/"), Purpose::Storage, "Azlin: sign-in of the drive {drive}"),
    row(Name::Starts("azul-storage/link-device"), Purpose::Storage, "Azlin: this computer's sign-in for shared links"),
    row(Name::Starts("azul-storage/spaces/"), Purpose::Storage, "Azlin: keys of your shared folders"),
    row(Name::Starts("azul-storage/contact-key/"), Purpose::Storage, "Azlin: key you keep for somebody else's recovery").never_twice(),
    // changes with a rotation
    row(Name::Starts("azul-storage/"), Purpose::Storage, "Azlin: key of the drive {kind}").never_twice(),
    // `azlin-account/<number of the account>/device`: the keys of this computer in an account on Azlin servers
    row(Name::Starts("azlin-account/"), Purpose::Storage, "Azlin: this computer's keys of the storage account {id}").never_twice(),
    row(Name::Is("azcloud/checkouts"), Purpose::Storage, "Azlin: storage you are buying"),
    row(Name::Is("azcloud/operators"), Purpose::Storage, "Azlin: storage services you trust"),
    row(Name::Starts("azcloud/price-signer/"), Purpose::Storage, "Azlin: key that signed the last prices you saw"),
    row(Name::Starts("azcloud/"), Purpose::Storage, "Azlin: key of the saved sign-ins of your drives"),
];

/// Which of the keys of one name an account has.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Age {
    /// The one that is used.
    Newest,
    /// One that lies beside it.
    Older,
}

/// The name of an entry, taken apart.
struct Parts<'a> {
    row: &'static Row,
    /// What follows the start of the name.
    rest: &'a str,
    /// The id of the account the entry is of.
    of: Option<(&'a str, Age)>,
}

/// The row of the name `name`, which has no account in front.
fn row_of(name: &str) -> Option<(&'static Row, &str)> {
    ROWS.iter().find_map(|row| Some((row, row.rest(name)?)))
}

fn parts(entry: &str) -> Option<Parts<'_>> {
    let Some(of_account) = entry.strip_prefix(OF_ACCOUNT) else {
        let (row, rest) = row_of(entry)?;
        return Some(Parts { row, rest, of: None });
    };
    let (id, name) = of_account.split_once('/').filter(|(id, _)| !id.is_empty() && id.bytes().all(|b| b.is_ascii_hexdigit()))?;
    let (name, age) = name.strip_prefix(OLDER).map_or((name, Age::Newest), |name| (name, Age::Older));
    let (row, rest) = row_of(name)?;
    match row.whose {
        Whose::Account(_) => Some(Parts { row, rest, of: Some((id, age)) }),
        // `account/<id>/azcloud/checkouts`: no program writes one
        Whose::Computer => None,
    }
}

/// The place of the entry `entry`; `None` for a name the list does not know: it is in [`OTHERS`].
#[must_use]
pub fn place_of(entry: &str) -> Option<Place> {
    let Parts { row, rest, of } = parts(entry)?;
    let mut label = words(row.label, rest);
    if let Some((id, age)) = of {
        label.push_str(&words(", account {id}", id));
        match age {
            Age::Newest => {}
            Age::Older => label.push_str(", older"),
        }
    }
    Some(Place { service: row.purpose.service(), label, steady: row.steady, never_twice: row.never_twice })
}

/// What `name` is when each account of a computer has its own, and the part of the name a person can read (`vps1` of the SSH key
/// `azlin-workspace-ssh-vps1-…`). `None`: all accounts share it, or `name` says already whose it is.
#[must_use]
pub fn account_key(name: &str) -> Option<(AccountKey, String)> {
    let (row, rest) = row_of(name)?;
    match row.whose {
        Whose::Account(key) => {
            let mark = row.label.find('{').map_or("", |from| &row.label[from..]);
            let mark = mark.find('}').map_or("", |to| &mark[..=to]);
            Some((key, if mark.is_empty() { String::new() } else { words(mark, rest) }))
        }
        Whose::Computer => None,
    }
}

/// The entry in which the account with the id `account` has its `name`. A name that all accounts share stays as it is.
#[must_use]
pub fn entry_of(account: &str, name: &str) -> String {
    match account_key(name) {
        Some(_) => format!("{OF_ACCOUNT}{account}/{name}"),
        None => name.to_string(),
    }
}

/// The id of the account in the name of the entry `entry`; `None`: no account is in front of it.
#[must_use]
pub fn account_of(entry: &str) -> Option<&str> {
    entry.strip_prefix(OF_ACCOUNT)?.split_once('/').map(|(id, _)| id)
}

/// The entry for an older key that comes to the account `account` when its [`entry_of`] holds a newer one of the same name. No program reads it:
/// it is there so that the key is not lost.
#[must_use]
pub fn older_entry_of(account: &str, name: &str) -> String {
    format!("{OF_ACCOUNT}{account}/{OLDER}{name}")
}

/// The label of the entry `entry` of `service`, for a service whose entries are not in the list of the Azlin programs.
#[must_use]
pub fn label_in(service: &str, entry: &str) -> String {
    match (service, entry) {
        (SERVERS, "owner-key") => String::from("Azlin: key that signs your pages"),
        (SERVERS, "control-key") => String::from("Azlin: key that controls your servers"),
        (SERVERS, _) => format!("Azlin: key for your servers ({entry})"),
        (BUILDS, _) => format!("Azlin: secret for builds ({})", entry.rsplit('/').next().unwrap_or(entry)),
        _ => format!("{service}: {entry}"),
    }
}

/// Whether what the entry `entry` holds never changes while a program runs ([`Place::steady`]).
#[must_use]
pub fn is_steady(entry: &str) -> bool {
    parts(entry).is_some_and(|parts| parts.row.steady)
}

/// Whether `entry` is the key of an account, or the copy of one that a rebuild left when it was cut off: whoever holds it is signed in.
#[must_use]
pub fn is_account_key(entry: &str) -> bool {
    entry.strip_prefix(ACCOUNT_KEY).is_some_and(|rest| rest.is_empty() || rest.starts_with('.')) || entry.starts_with(ACCOUNT_KEY_OF)
}

/// The label with the readable part of the name in it.
fn words(label: &str, rest: &str) -> String {
    let readable = |mark: &str| match mark {
        // the first groups of an account's letters, as the window shows them
        "{id}" => rest.chars().take(4).collect(),
        // `vps1-<id of the key>`
        "{key}" => rest.rsplit_once('-').map_or(rest, |(name, _)| name).to_string(),
        // `<account>/imap`
        "{mail}" => rest.split('/').next().unwrap_or(rest).to_string(),
        // `<account>/grant`
        "{git}" => rest.strip_suffix("/grant").unwrap_or(rest).to_string(),
        // `<drive>` or `<drive>/device-key`
        "{drive}" => rest.split('/').next().unwrap_or(rest).to_string(),
        // `drive-key/<drive>`
        "{kind}" => rest.split_once('/').map_or(rest, |(_, drive)| drive).to_string(),
        _ => rest.to_string(),
    };
    match (label.find('{'), label.find('}')) {
        (Some(from), Some(to)) if from < to => format!("{}{}{}", &label[..from], readable(&label[from..=to]), &label[to + 1..]),
        _ => label.to_string(),
    }
}

/// Whether `entry` is the copy that lies beside an entry while that is made anew ([`Placed::remake`]).
#[must_use]
pub fn is_copy(entry: &str) -> bool {
    entry.ends_with(COPY)
}

/// What the name of such a copy ends with.
const COPY: &str = ".copy";

/// A system's keyring: entries by service and name. Every call may wait for the person.
pub trait Services: Send + Sync {
    /// The text of `entry` in `service`; `None` only when the system says that there is no such entry.
    ///
    /// # Errors
    ///
    /// When the keyring cannot be read, or the person refused.
    fn get(&self, service: &str, entry: &str) -> Result<Option<String>, KeyringError>;

    /// The same, asking the person nothing.
    ///
    /// # Errors
    ///
    /// As [`Services::get`], and when the person would have to be asked.
    fn get_quietly(&self, service: &str, entry: &str) -> Result<Option<String>, KeyringError> {
        self.get(service, entry)
    }

    /// Keeps `secret` as `entry` in `service`, called `label`.
    ///
    /// # Errors
    ///
    /// When the keyring does not take it.
    fn set(&self, service: &str, entry: &str, secret: &str, label: &str) -> Result<(), KeyringError>;

    /// Removes `entry` from `service`; one that is not there is no error.
    ///
    /// # Errors
    ///
    /// When the keyring cannot remove it.
    fn delete(&self, service: &str, entry: &str) -> Result<(), KeyringError>;

    /// Whether `entry` of `service` holds `secret`, asked after it was written. A system that would ask the person for it again
    /// answers from what it says without that.
    fn holds(&self, service: &str, entry: &str, secret: &str) -> bool {
        matches!(self.get(service, entry), Ok(Some(back)) if back == secret)
    }

    /// Whether two services hold two entries of the same name. Android has one keyring for each program and
    /// ignores the service and the label.
    fn are_apart(&self) -> bool {
        true
    }

    /// Runs alone among all programs of the person that write or remove `entry`.
    ///
    /// # Errors
    ///
    /// When somebody else holds the entry for too long.
    fn alone(&self, entry: &str) -> Result<crate::lock::HeldLock, KeyringError>;
}

/// The name of the copy of `entry` while it is made anew ([`Placed::remake`]).
fn copy_of(entry: &str) -> String {
    format!("{entry}{COPY}")
}

/// The entries of the Azlin programs, each in its place.
#[derive(Clone, Debug)]
pub struct Placed<S> {
    services: S,
    /// What the person calls something, for the label of an entry: the name of the account.
    names: Names,
}

/// The names the person gave, by entry ([`Placed::called`]).
#[derive(Clone, Debug, Default)]
struct Names(std::sync::Arc<std::sync::Mutex<std::collections::BTreeMap<String, String>>>);

impl<S: Services> Placed<S> {
    /// The entries in `services`.
    #[must_use]
    pub fn new(services: S) -> Placed<S> {
        Placed { services, names: Names::default() }
    }

    /// The system's keyring below.
    #[must_use]
    pub fn services(&self) -> &S {
        &self.services
    }

    /// `entry` belongs to what the person calls `name`: it stands in the label from the next write on.
    pub fn called(&self, entry: &str, name: &str) {
        self.names.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner).insert(entry.to_string(), name.to_string());
    }

    fn place(&self, entry: &str) -> Option<Place> {
        let mut place = place_of(entry)?;
        if let Some(name) = self.names.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner).get(entry).filter(|name| !name.trim().is_empty()) {
            place.label = format!("{} \u{201c}{}\u{201d}", place.label, name.trim());
        }
        Some(place)
    }

    /// The text of `entry`.
    ///
    /// # Errors
    ///
    /// When its place cannot be read: then nobody knows whether there is an entry.
    pub fn get(&self, entry: &str) -> Result<Option<String>, KeyringError> {
        let Some(place) = self.place(entry) else { return self.services.get(OTHERS, entry) };
        let found = self.services.get(place.service, entry)?;
        if found.is_some() || !place.never_twice || !self.services.are_apart() {
            return Ok(found);
        }
        let _alone = self.services.alone(entry)?;
        // another program may have written it while this one waited
        if let Some(secret) = self.services.get(place.service, entry)? {
            return Ok(Some(secret));
        }
        // it was being made anew (`remake`) and the program was ended in the middle
        let copy = self.services.get(place.service, &copy_of(entry))?;
        if let Some(secret) = &copy {
            let _later = self.write(entry, &place, secret);
        }
        Ok(copy)
    }

    /// Writes `secret` as `entry` and reads it back: whether it is there.
    fn write(&self, entry: &str, place: &Place, secret: &str) -> bool {
        self.services.set(place.service, entry, secret, &place.label).is_ok() && self.services.holds(place.service, entry, secret)
    }

    /// Keeps `secret` as `entry` in its place.
    ///
    /// # Errors
    ///
    /// When the keyring does not take it.
    pub fn set(&self, entry: &str, secret: &str) -> Result<(), KeyringError> {
        let Some(place) = self.place(entry) else { return self.services.set(OTHERS, entry, secret, entry) };
        if !self.services.are_apart() {
            return self.services.set(place.service, entry, secret, &place.label);
        }
        let _alone = self.services.alone(entry)?;
        // read back here: the program remembers what it wrote, and would not notice that the system kept nothing
        self.services.set(place.service, entry, secret, &place.label)?;
        if !self.services.holds(place.service, entry, secret) {
            return Err(KeyringError::Failed(String::from("the keyring did not keep the entry")));
        }
        Ok(())
    }

    /// Makes `entry`, which holds `secret`, anew: with the name the person gave ([`Placed::called`]) - the system shows the name an entry was made
    /// with - and with the protection the system has today. A copy lies beside it until the new one was read back.
    ///
    /// The entry has to hold `secret` still: another window may have put another key there since the caller read it. When the
    /// system does not say so without a question, `is_just_read` counts.
    ///
    /// # Errors
    ///
    /// When it holds another key or none, and when the keyring does not take it: the entry is as it was, or [`Placed::get`] finds
    /// the copy.
    pub fn remake(&self, entry: &str, secret: &str, is_just_read: bool) -> Result<(), KeyringError> {
        let Some(place) = self.place(entry).filter(|place| place.never_twice && self.services.are_apart()) else { return Ok(()) };
        let _alone = self.services.alone(entry)?;
        match self.services.get_quietly(place.service, entry) {
            Ok(Some(there)) if there == secret => {}
            Err(_) if is_just_read => {}
            _ => return Err(KeyringError::Failed(String::from("the entry holds something else now"))),
        }
        let copy = copy_of(entry);
        if !self.write(&copy, &place, secret) {
            return Err(KeyringError::Failed(String::from("the copy of the entry could not be read back")));
        }
        self.services.delete(place.service, entry)?;
        if !self.write(entry, &place, secret) {
            // `get` finds the copy
            return Err(KeyringError::Failed(String::from("the entry could not be made with its new name")));
        }
        self.services.delete(place.service, &copy)
    }

    /// Removes `entry`, its copy first: one that stayed would bring it back.
    ///
    /// # Errors
    ///
    /// When the keyring cannot remove it.
    pub fn delete(&self, entry: &str) -> Result<(), KeyringError> {
        let Some(place) = self.place(entry) else { return self.services.delete(OTHERS, entry) };
        if !self.services.are_apart() {
            return self.services.delete(place.service, entry);
        }
        let _alone = self.services.alone(entry)?;
        if place.never_twice {
            self.services.delete(place.service, &copy_of(entry))?;
        }
        self.services.delete(place.service, entry)
    }
}

#[cfg(test)]
#[path = "keyring_places_test.rs"]
mod keyring_places_test;
