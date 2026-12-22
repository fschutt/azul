//! The accounts of this device: which server, which name, which address books and calendars are chosen. A
//! folder for each, `<accounts>/<account id>/account.json`, with the local copies of its collections beside
//! it ([`crate::shelf`]). AzContacts and AzCalendar share the accounts: added in one, an account can be
//! chosen from in the other.
//!
//! The password is in the system's keyring ([`password_key`]) and in no file.
//!
//! The folder is this device's own, beside the data folder of the Azlin apps and not in it
//! ([`accounts_dir`]): AzDrive carries the data folder from device to device, and two devices that share one
//! state of a sync would send every change twice.

use std::{
    fmt, io,
    path::{Path, PathBuf},
    time::Duration,
};

use azul_storage::{
    durable::{self, Mode},
    ids,
    keyring::{KeyringError, KeyringStore},
    lock::LockDir,
};
use serde::{Deserialize, Serialize};

use crate::{
    client::{About, Kind},
    discover::Found,
    limits::COLLECTIONS_MAX,
    shelf::{uuid_of, Shelf},
    url::Url,
};

const FORMAT: &str = "azlin.dav.account";
const VERSION: u32 = 1;
const FILE: &str = "account.json";
/// The most bytes of an account's file.
const FILE_MAX: u64 = 32 * 1024 * 1024;
/// The most folders of collections and the most mail addresses an account keeps.
const HOMES_MAX: usize = 50;
/// The most accounts that are read.
const ACCOUNTS_MAX: usize = 100;
/// The folder of the accounts, beside the data folder of the Azlin apps.
pub const ACCOUNTS_DIR: &str = "AzlinAccounts";

/// An address book or a calendar of an account.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Collection {
    /// A UUID made of the account and the address; it names the folder and, in AzCalendar, the calendar.
    pub id: String,
    pub kind: Kind,
    pub url: String,
    pub name: String,
    /// `#rrggbb`, as the server has it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub colour: Option<String>,
    pub writable: bool,
    /// It is somebody else's.
    #[serde(default)]
    pub shared: bool,
    #[serde(default)]
    pub vcard_4: bool,
    /// The person wants it here.
    pub chosen: bool,
    /// The server does not have it any more; the local copy is still here.
    #[serde(default)]
    pub gone: bool,
    /// Where the server has it now, when it sends every request for `url` there. The entries here keep the names they
    /// have by `url`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub moved_to: Option<String>,
}

impl Collection {
    fn new(account: &str, kind: Kind, about: &About, chosen: bool) -> Option<Collection> {
        let url = about.url.as_ref()?;
        let mut out = Collection {
            id: uuid_of(&["collection", account, &url.origin(), &url.key()]),
            kind,
            url: url.to_string(),
            name: String::new(),
            colour: None,
            writable: true,
            shared: false,
            vcard_4: false,
            chosen,
            gone: false,
            moved_to: None,
        };
        out.now_is(about);
        Some(out)
    }

    /// Takes over what the collection says of itself now; whether anything is new.
    pub fn now_is(&mut self, about: &About) -> bool {
        let old = self.clone();
        // a collection without a name is called as its folder
        self.name = if about.name.is_empty() {
            Url::parse(&self.url).ok().and_then(|u| u.key().rsplit('/').next().map(str::to_string)).unwrap_or_default()
        } else {
            about.name.clone()
        };
        self.colour = about.colour.clone();
        self.writable = about.writable;
        self.shared = about.shared;
        self.vcard_4 = about.vcard_4;
        self.gone = false;
        if let Some(url) = &about.url {
            let is_here = self.at().is_some_and(|own| own.key() == url.key());
            self.moved_to = (!is_here).then(|| url.to_string());
        }
        *self != old
    }

    /// Whether it is what the server lists at `url`.
    fn is_at(&self, url: &Url) -> bool {
        let moved = self.moved_to.as_deref().and_then(|to| Url::parse(to).ok());
        self.at().into_iter().chain(moved).any(|own| own.key() == url.key())
    }

    /// Its address.
    #[must_use]
    pub fn at(&self) -> Option<Url> {
        Url::parse(&self.url).ok()
    }
}

/// An account.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Account {
    format: String,
    version: u32,
    pub id: String,
    /// What it is called: the address the person typed.
    pub name: String,
    /// The name it signs in with.
    pub user: String,
    /// The hosts its password goes to.
    pub hosts: Vec<String>,
    /// The hosts the person allowed an older encryption for.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub older_encryption: Vec<String>,
    /// The person's mail addresses, as the server knows them.
    #[serde(default)]
    pub emails: Vec<String>,
    /// Where its collections are listed.
    #[serde(default)]
    pub homes: Vec<(Kind, String)>,
    pub collections: Vec<Collection>,
    /// When the last sync of each kind was complete (Unix time).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub synced_contacts: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub synced_events: Option<u64>,
}

impl Account {
    /// The collections of `kind`.
    pub fn of(&self, kind: Kind) -> impl Iterator<Item = &Collection> {
        self.collections.iter().filter(move |c| c.kind == kind)
    }

    /// The chosen collections of `kind`.
    pub fn chosen(&self, kind: Kind) -> impl Iterator<Item = &Collection> {
        self.of(kind).filter(|c| c.chosen)
    }

    /// When the last sync of `kind` was complete.
    #[must_use]
    pub fn synced(&self, kind: Kind) -> Option<u64> {
        match kind {
            Kind::Contacts => self.synced_contacts,
            Kind::Events => self.synced_events,
        }
    }
}

/// Why an account is not read or kept.
#[derive(Debug)]
pub enum AccountError {
    Io(io::Error),
    Keyring(KeyringError),
    /// There is one with this name at this server.
    Twice,
    Missing,
}

impl fmt::Display for AccountError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            AccountError::Io(e) => e.fmt(f),
            AccountError::Keyring(e) => e.fmt(f),
            AccountError::Twice => f.write_str("the account is here already"),
            AccountError::Missing => f.write_str("the account is not there"),
        }
    }
}

impl std::error::Error for AccountError {}

impl From<io::Error> for AccountError {
    fn from(e: io::Error) -> AccountError {
        AccountError::Io(e)
    }
}

impl From<KeyringError> for AccountError {
    fn from(e: KeyringError) -> AccountError {
        AccountError::Keyring(e)
    }
}

/// The folder of the accounts: `AzlinAccounts` in the user's data folder. A program started on another data
/// folder than the usual one (a test, a second profile) has accounts of its own there.
#[must_use]
pub fn accounts_dir(user_data: Option<PathBuf>, data_root: &Path) -> PathBuf {
    let usual = user_data.unwrap_or_else(|| PathBuf::from("."));
    let dir = usual.join(ACCOUNTS_DIR);
    if data_root == usual.join("Azlin") {
        dir
    } else {
        dir.join(uuid_of(&["profile", &data_root.to_string_lossy()]))
    }
}

/// The name of the account's password in the keyring.
#[must_use]
pub fn password_key(account: &str) -> String {
    format!("azlin-dav/{account}")
}

/// The accounts of this device.
#[derive(Debug, Clone)]
pub struct Accounts {
    dir: PathBuf,
    locks: LockDir,
}

impl Accounts {
    /// The accounts in `dir` ([`accounts_dir`]).
    #[must_use]
    pub fn new(dir: impl Into<PathBuf>) -> Accounts {
        let dir = dir.into();
        Accounts { locks: LockDir::new(dir.join("locks")), dir }
    }

    fn folder(&self, id: &str) -> io::Result<PathBuf> {
        if ids::is_uuid(id) {
            Ok(self.dir.join(id))
        } else {
            Err(io::Error::new(io::ErrorKind::InvalidInput, "not an account's id"))
        }
    }

    fn read(&self, id: &str) -> io::Result<Option<Account>> {
        let path = self.folder(id)?.join(FILE);
        match std::fs::metadata(&path) {
            Ok(meta) if meta.len() > FILE_MAX => return Err(io::Error::new(io::ErrorKind::InvalidData, "the file is too large")),
            Ok(_) => {}
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e),
        }
        let bad = |why: &str| io::Error::new(io::ErrorKind::InvalidData, why.to_string());
        let account: Account = serde_json::from_slice(&std::fs::read(&path)?).map_err(|e| bad(&e.to_string()))?;
        if account.format != FORMAT || account.id != id {
            return Err(bad("not an account's file"));
        }
        if account.version > VERSION {
            return Err(bad("written by a newer version"));
        }
        Ok(Some(account))
    }

    fn write(&self, account: &Account) -> io::Result<()> {
        let bytes = serde_json::to_vec_pretty(account).map_err(io::Error::other)?;
        if bytes.len() as u64 > FILE_MAX {
            // never a file that cannot be read again
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "the account is too large"));
        }
        durable::replace(&self.folder(&account.id)?.join(FILE), &bytes, Mode::Private)
    }

    fn lock(&self) -> io::Result<azul_storage::lock::HeldLock> {
        self.locks
            .lock_best_effort("accounts", Duration::from_secs(20))
            .map_err(|e| io::Error::other(e.to_string()))
    }

    /// Every account that can be read, by name; and the folders of those that cannot, with why.
    #[must_use]
    pub fn load(&self) -> (Vec<Account>, Vec<String>) {
        let (mut accounts, mut problems) = (Vec::new(), Vec::new());
        let Ok(entries) = std::fs::read_dir(&self.dir) else {
            return (accounts, problems);
        };
        for entry in entries.flatten() {
            let id = entry.file_name().to_string_lossy().into_owned();
            if !ids::is_uuid(&id) || accounts.len() >= ACCOUNTS_MAX {
                continue;
            }
            match self.read(&id) {
                Ok(Some(account)) => accounts.push(account),
                // the folder of another profile, or one whose account was taken away
                Ok(None) => {}
                Err(e) => problems.push(format!("{id}: {e}")),
            }
        }
        accounts.sort_by(|a, b| (a.name.to_lowercase(), &a.id).cmp(&(b.name.to_lowercase(), &b.id)));
        (accounts, problems)
    }

    /// Keeps a new account: the password in the keyring first (without it the account is of no use), then
    /// the file. Collections of its own are chosen, shared ones are not, unless `choose` says otherwise.
    ///
    /// # Errors
    ///
    /// The account is there already, the keyring does not take the password, the file cannot be written.
    pub fn add(
        &self,
        name: &str,
        found: &Found,
        older_encryption: &[String],
        password: &str,
        keyring: &dyn KeyringStore,
        choose: impl Fn(Kind, &About) -> bool,
    ) -> Result<Account, AccountError> {
        let _held = self.lock()?;
        let same = |a: &Account| a.user.eq_ignore_ascii_case(&found.user) && a.hosts.iter().any(|h| found.hosts.contains(h));
        if self.load().0.iter().any(same) {
            return Err(AccountError::Twice);
        }
        let id = ids::new_uuid();
        let account = Account {
            format: FORMAT.to_string(),
            version: VERSION,
            name: name.trim().to_string(),
            user: found.user.clone(),
            hosts: found.hosts.clone(),
            older_encryption: older_encryption.to_vec(),
            emails: found.emails.iter().take(HOMES_MAX).cloned().collect(),
            homes: found.homes.iter().take(HOMES_MAX).map(|(kind, url)| (*kind, url.to_string())).collect(),
            collections: found
                .collections
                .iter()
                .filter_map(|(kind, about)| Collection::new(&id, *kind, about, choose(*kind, about)))
                .take(COLLECTIONS_MAX)
                .collect(),
            synced_contacts: None,
            synced_events: None,
            id,
        };
        let key = password_key(&account.id);
        keyring.set(&key, password)?;
        if let Err(e) = self.write(&account) {
            // no account, no password left behind
            let _ = keyring.delete(&key);
            return Err(e.into());
        }
        Ok(account)
    }

    /// Changes an account as it is on disk now.
    ///
    /// # Errors
    ///
    /// It is not there, or cannot be read or written.
    pub fn update(&self, id: &str, change: impl FnOnce(&mut Account)) -> Result<Account, AccountError> {
        let _held = self.lock()?;
        let old = self.read(id)?.ok_or(AccountError::Missing)?;
        let mut new = old.clone();
        change(&mut new);
        if new != old {
            self.write(&new)?;
        }
        Ok(new)
    }

    /// Takes over the list the server has of the collections of `kind` now: new ones are there to be chosen,
    /// one that is missing is marked as gone. The local copies are left alone.
    ///
    /// # Errors
    ///
    /// As [`Accounts::update`].
    pub fn listed(&self, id: &str, kind: Kind, now: &[About]) -> Result<Account, AccountError> {
        self.update(id, |account| {
            for collection in account.collections.iter_mut().filter(|c| c.kind == kind) {
                let there = now.iter().find(|a| a.url.as_ref().is_some_and(|url| collection.is_at(url)));
                match there {
                    Some(about) => {
                        collection.now_is(about);
                    }
                    None => collection.gone = true,
                }
            }
            for about in now {
                if let Some(new) = Collection::new(&account.id, kind, about, false) {
                    let is_known = |c: &Collection| c.id == new.id || (c.kind == kind && about.url.as_ref().is_some_and(|url| c.is_at(url)));
                    if account.collections.len() < COLLECTIONS_MAX && !account.collections.iter().any(is_known) {
                        account.collections.push(new);
                    }
                }
            }
            // gone, and nothing of it is here
            account.collections.retain(|c| c.kind != kind || !c.gone || c.chosen);
        })
    }

    /// The local copy of a collection.
    ///
    /// # Errors
    ///
    /// The id is none.
    pub fn shelf(&self, account: &str, collection: &Collection) -> io::Result<Shelf> {
        if !ids::is_uuid(&collection.id) {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "not a collection's id"));
        }
        Ok(Shelf::new(&self.folder(account)?, &collection.id, collection.kind))
    }

    /// Chooses a collection, or takes it from this device: its local copy goes, on the server nothing
    /// changes. Changes that wait there are lost: the app asks before ([`Shelf::waiting`]).
    ///
    /// # Errors
    ///
    /// A sync of it runs, or the files cannot be changed.
    pub fn choose(&self, account: &str, collection: &str, chosen: bool) -> Result<Account, AccountError> {
        let old = self.read(account)?.ok_or(AccountError::Missing)?;
        let entry = old.collections.iter().find(|c| c.id == collection).ok_or(AccountError::Missing)?;
        if !chosen {
            self.clear(account, entry)?;
        }
        self.update(account, |account| {
            for c in account.collections.iter_mut().filter(|c| c.id == collection) {
                c.chosen = chosen;
            }
        })
    }

    /// Takes the local copy of a collection away.
    fn clear(&self, account: &str, collection: &Collection) -> io::Result<()> {
        let shelf = self.shelf(account, collection)?;
        let _sync = shelf.lock_sync().map_err(|e| io::Error::other(e.to_string()))?;
        shelf.clear()
    }

    /// Takes the `kind` of an account from this device: its collections are not chosen any more and their
    /// local copies go. When nothing of the other kind is chosen either, the account and its password go.
    /// On the server nothing changes.
    ///
    /// # Errors
    ///
    /// The files or the keyring cannot be changed; the account is still there then.
    pub fn remove(&self, id: &str, kind: Kind, keyring: &dyn KeyringStore) -> Result<(), AccountError> {
        let account = self.read(id)?.ok_or(AccountError::Missing)?;
        for collection in account.of(kind) {
            self.clear(id, collection)?;
        }
        let account = self.update(id, |account| {
            for c in account.collections.iter_mut().filter(|c| c.kind == kind) {
                c.chosen = false;
            }
            match kind {
                Kind::Contacts => account.synced_contacts = None,
                Kind::Events => account.synced_events = None,
            }
        })?;
        if account.collections.iter().any(|c| c.chosen) {
            return Ok(());
        }
        let _held = self.lock()?;
        keyring.delete(&password_key(id))?;
        std::fs::remove_file(self.folder(id)?.join(FILE))?;
        Ok(())
    }
}

#[cfg(test)]
#[path = "account_test.rs"]
pub(crate) mod account_test;
