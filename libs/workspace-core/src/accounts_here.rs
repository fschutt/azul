//! The accounts this computer knows, for the page that signs in: what the person calls each of them, and when it was
//! last used. The file [`FILE`] lies in the home folder of the workspaces on this computer (`~/.azlin`). It holds no secret, it goes to
//! no server and into no copy: a name is a note for the person at this computer, and it names the entry of the
//! account's key in the keyring, so that the question of the system says it.
//!
//! Each account has a workspace of its own, in a folder of its own: the first one has the home folder itself, every other
//! one `accounts/<id>` in it ([`Known::dir_in`]). So a second account never opens the workspace of the first.
//!
//! An account that is being removed is marked first ([`AccountsHere::removes`]). It is not listed any more, and the next start of the
//! program goes on where the last one was cut off.

use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};

use crate::{
    account::{self, AccountFile, ACCOUNT_KEY_NAME},
    limits::Limits,
    record::{Header, Kind, SUITE_PLAIN},
    words::{Outcome, Words},
};

/// The file in the home folder of the workspaces on this computer.
pub const FILE: &str = "accounts-here.json";
/// The entry of the keyring which says that somebody signed in on this computer. It holds no secret. [`FILE`] says the same with names, but a file is
/// deleted easily, and the SSH keys of the servers stay in the keyring then. The entry stays too, also when the last account is removed.
pub const SOMEBODY: &str = "azworkspace.somebody";
/// The folder of the workspaces of every account but the first.
pub const FOLDERS: &str = "accounts";
const VERSION: u8 = 1;
/// The most characters of a name.
pub const MOST_NAME: usize = 40;
/// The most accounts that are kept, and the most bytes of the file that are read.
const MOST_ACCOUNTS: usize = 50;
const MOST_BYTES: u64 = 4 << 20;

/// How far the removal of an account from this computer is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Removal {
    /// Nobody removes it.
    #[default]
    None,
    /// The person removed it, and what is left of it goes. It is not listed.
    Going,
    /// The person showed that it is his and said yes, and the keyring did not say whether the key went. It is listed. When its key is not there at
    /// the next try, that is no reason to refuse: the key went with this removal, and nobody could show it once more.
    KeyMayBeGone,
}

/// An account this computer knows.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Known {
    /// The public half: "Log in" checks the key against it.
    pub account: AccountFile,
    /// What the person calls it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// The name that stands in the label of its entry in the keyring.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub labelled: Option<String>,
    /// The entry of its key in the keyring.
    pub entry: String,
    /// It was made on this computer (not brought back with the recovery code).
    #[serde(default)]
    pub made_here: bool,
    /// The last sign-in, in seconds since 1970.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_used: Option<u64>,
    /// Its workspace has a folder of its own, not the home folder.
    #[serde(default)]
    pub is_apart: bool,
    #[serde(default)]
    pub removal: Removal,
}

impl Known {
    /// The id of the account.
    #[must_use]
    pub fn id(&self) -> &str {
        self.account.key_id()
    }

    /// The folder of its workspace.
    #[must_use]
    pub fn dir_in(&self, home: &Path) -> PathBuf {
        if self.is_apart { folder_of(home, self.id()) } else { home.to_path_buf() }
    }
}

/// The folder an account beside the first one has in `home`.
#[must_use]
pub fn folder_of(home: &Path, id: &str) -> PathBuf {
    home.join(FOLDERS).join(id)
}

/// The ids of the folders in `home` that are an account's.
pub(crate) fn folders(home: &Path) -> Vec<String> {
    let Ok(folders) = std::fs::read_dir(home.join(FOLDERS)) else { return Vec::new() };
    let mut ids: Vec<String> = folders.flatten().filter_map(|entry| entry.file_name().into_string().ok()).filter(|id| account::is_id(id)).collect();
    ids.sort();
    ids
}

/// The same, with an error when the folder cannot be read: for a caller that must not miss an account.
///
/// # Errors
///
/// The folder is there and cannot be read.
pub(crate) fn read_folders(home: &Path) -> std::io::Result<Vec<String>> {
    let read = match std::fs::read_dir(home.join(FOLDERS)) {
        Ok(read) => read,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(error),
    };
    let mut ids = Vec::new();
    for entry in read {
        // a name that is no text is no account's id
        if let Ok(name) = entry?.file_name().into_string() {
            if account::is_id(&name) {
                ids.push(name);
            }
        }
    }
    ids.sort();
    Ok(ids)
}

/// `keys()` compares the id with the keys: a line that somebody wrote by hand is nobody else's account.
fn is_sound(known: &Known) -> bool {
    account::is_id(known.id()) && known.account.public.keys().is_ok() && (known.entry == ACCOUNT_KEY_NAME || known.entry == account::own_entry(known.id()))
}

/// What the page that signs in says once on this computer.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Told {
    /// The window signs out by itself when the person is not at it.
    LocksByItself,
}

/// Whose the keys are that an earlier version kept without the name of an account: SSH keys, the access to Cloudflare and to providers.
#[must_use]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum OldKeys {
    /// This computer never knew more than one account: they are its.
    #[default]
    OfTheOnlyAccount,
    /// The person says whose they are. Example: Anna's account was removed, and Ben is the only one left. Her SSH keys are still in the keyring, and
    /// they do not become his because he signs in next.
    NeedAnAnswer,
}

/// The accounts, the one that was used last first.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AccountsHere {
    header: Header,
    accounts: Vec<Known>,
    /// What was said already.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    told: BTreeSet<Told>,
    #[serde(default)]
    old_keys: OldKeys,
}

impl Default for AccountsHere {
    fn default() -> AccountsHere {
        AccountsHere { header: Header::plain(Kind::File, VERSION), accounts: Vec::new(), told: BTreeSet::new(), old_keys: OldKeys::default() }
    }
}

impl AccountsHere {
    /// The list of the home folder `home`; without a file an empty one. The account whose file lies in `home` is always in it. A file that is
    /// no list of this version is put aside (`.broken`), never written over: it names the entries of the keys in the keyring. The accounts are found
    /// again by their folders then, without their names.
    #[must_use]
    pub fn load(home: &Path) -> AccountsHere {
        let mut here = AccountsHere::read(home);
        let file = account::load_file(home);
        if let Some(file) = &file {
            if !here.accounts.iter().any(|known| known.id() == file.key_id()) {
                // it signed in before there was a list
                here.know(file, ACCOUNT_KEY_NAME, false, false);
            }
        }
        here.home_is_one_accounts(file.as_ref().map(AccountFile::key_id));
        // the list was lost: the folders name their accounts
        for id in folders(home) {
            if !here.accounts.iter().any(|known| known.id() == id) {
                if let Some(file) = account::load_file(&folder_of(home, &id)).filter(|file| file.key_id() == id) {
                    here.know(&file, &account::own_entry(&id), false, true);
                }
            }
        }
        if here.accounts.len() > 1 {
            here.old_keys = OldKeys::NeedAnAnswer;
        }
        here
    }

    /// The home folder is the workspace of the account whose file lies in it (`owner`). A list of an earlier version does not say which one
    /// that is, and the removal of another one would take the files of this one.
    fn home_is_one_accounts(&mut self, owner: Option<&str>) {
        let at_home = || self.accounts.iter().filter(|known| !known.is_apart);
        let by_entry = || at_home().find(|known| known.entry == ACCOUNT_KEY_NAME).or_else(|| at_home().next());
        let Some(owner) = owner.or_else(|| by_entry().map(Known::id)).map(str::to_string) else { return };
        for other in self.accounts.iter_mut().filter(|known| known.id() != owner) {
            other.is_apart = true;
        }
    }

    fn read(dir: &Path) -> AccountsHere {
        let path = dir.join(FILE);
        let is_small = std::fs::metadata(&path).is_ok_and(|about| about.len() <= MOST_BYTES);
        let read = if is_small { std::fs::read(&path).ok() } else { None };
        let list = read.and_then(|bytes| serde_json::from_slice::<AccountsHere>(&bytes).ok());
        match list {
            Some(mut list) if list.header.accepted(Kind::File, VERSION, &[SUITE_PLAIN]).is_ok() => {
                // a line that somebody changed by hand names no folder and no entry that is not an account's
                list.accounts.retain(is_sound);
                list
            }
            _ => {
                let _not_there = std::fs::rename(&path, dir.join(format!("{FILE}.broken")));
                AccountsHere::default()
            }
        }
    }

    /// Writes the list into `dir`.
    ///
    /// # Errors
    ///
    /// `azworkspace-login-save-failed` when it cannot be written.
    pub fn save(&self, dir: &Path, limits: &Limits) -> Outcome<()> {
        account::write_json(dir, FILE, self, limits)
    }

    /// The accounts, the one that was used last first.
    pub fn all(&self) -> impl Iterator<Item = &Known> {
        self.accounts.iter().filter(|known| known.removal != Removal::Going)
    }

    /// The account `id`.
    #[must_use]
    pub fn get(&self, id: &str) -> Option<&Known> {
        self.all().find(|known| known.id() == id)
    }

    /// The accounts that were removed and of which something may be left.
    pub fn going(&self) -> impl Iterator<Item = &Known> {
        self.accounts.iter().filter(|known| known.removal == Removal::Going)
    }

    /// Whether the home folder is the workspace of an account.
    #[must_use]
    pub fn has_home(&self) -> bool {
        self.accounts.iter().any(|known| !known.is_apart)
    }

    /// The account `id` goes: it is not listed any more. Written before the first thing of it is removed.
    pub fn removes(&mut self, id: &str) {
        if let Some(known) = self.get_mut(id) {
            known.removal = Removal::Going;
        }
    }

    /// Nothing of the account `id` went: it is listed as before.
    pub fn keeps(&mut self, id: &str) {
        if let Some(known) = self.get_mut(id) {
            known.removal = Removal::None;
        }
    }

    /// The account `id` is listed again, and its key may be gone ([`Removal::KeyMayBeGone`]).
    pub fn key_may_be_gone(&mut self, id: &str) {
        if let Some(known) = self.get_mut(id) {
            known.removal = Removal::KeyMayBeGone;
        }
    }

    fn get_mut(&mut self, id: &str) -> Option<&mut Known> {
        self.accounts.iter_mut().find(|known| known.id() == id)
    }

    /// The entry of the key of the account `id`; one this computer has no note of is the account's own entry.
    #[must_use]
    pub fn entry_of(&self, id: &str) -> &str {
        self.get(id).map_or(ACCOUNT_KEY_NAME, |known| &known.entry)
    }

    /// This computer knows `account`, whose key is the entry `entry` and whose workspace is the home folder, or one of its own (`is_apart`).
    /// What was noted of it stays.
    pub fn know(&mut self, account: &AccountFile, entry: &str, made_here: bool, is_apart: bool) {
        if self.accounts.iter().any(|known| known.id() != account.key_id()) {
            self.old_keys = OldKeys::NeedAnAnswer;
        }
        // an entry holds one key: whoever was noted under it is not there any more
        self.accounts.retain(|known| known.entry != entry || known.id() == account.key_id());
        for other in self.accounts.iter_mut().filter(|other| !is_apart && other.id() != account.key_id()) {
            // the home folder is one account's
            other.is_apart = true;
        }
        if let Some(known) = self.get_mut(account.key_id()) {
            known.account = account.clone();
            known.entry = entry.to_string();
            known.is_apart = is_apart;
            known.removal = Removal::None;
        } else if self.accounts.len() < MOST_ACCOUNTS {
            self.accounts.push(Known { account: account.clone(), name: None, labelled: None, entry: entry.to_string(), made_here, last_used: None, is_apart, removal: Removal::None });
        }
    }

    /// The key of the account `id` is the entry `entry` from now on (another account's key took its place).
    pub fn put_aside(&mut self, id: &str, entry: &str) {
        if let Some(known) = self.get_mut(id) {
            known.entry = entry.to_string();
        }
    }

    /// The account `id` signed in at `now`.
    pub fn used(&mut self, id: &str, now: u64) {
        if let Some(at) = self.accounts.iter().position(|known| known.id() == id) {
            let mut known = self.accounts.remove(at);
            known.last_used = Some(now);
            self.accounts.insert(0, known);
        }
    }

    /// The person calls the account `id` `name`; an empty one takes the name away.
    ///
    /// # Errors
    ///
    /// `azworkspace-login-name-taken` when another account has the name, `azworkspace-login-name-long` for more than
    /// [`MOST_NAME`] characters.
    pub fn call(&mut self, id: &str, name: &str) -> Outcome<()> {
        let name: String = name.chars().map(|c| if c.is_control() { ' ' } else { c }).collect();
        let name = name.split_whitespace().collect::<Vec<_>>().join(" ");
        if name.chars().count() > MOST_NAME {
            return Err(Words::new("azworkspace-login-name-long").arg("most", MOST_NAME));
        }
        let same = |other: &Known| other.id() != id && other.name.as_ref().is_some_and(|other| other.to_lowercase() == name.to_lowercase());
        if !name.is_empty() && self.all().any(same) {
            return Err(Words::new("azworkspace-login-name-taken").arg("name", name));
        }
        if let Some(known) = self.get_mut(id) {
            known.name = (!name.is_empty()).then_some(name);
        }
        Ok(())
    }

    /// `what` is said now. Answers whether it is the first time.
    #[must_use]
    pub fn tells(&mut self, what: Told) -> bool {
        self.told.insert(what)
    }

    /// The label of the entry of the account `id` says `name` now.
    pub fn labelled(&mut self, id: &str, name: Option<String>) {
        if let Some(known) = self.get_mut(id) {
            known.labelled = name;
        }
    }

    /// Whose the keys without the name of an account are ([`OldKeys`]).
    pub const fn old_keys(&self) -> OldKeys {
        self.old_keys
    }

    /// From now on the person says whose they are, also when there is one account: it was made a moment ago, so what was here before is not its.
    pub fn asks_whose_the_old_keys_are(&mut self) {
        self.old_keys = OldKeys::NeedAnAnswer;
    }

    /// This computer forgets the account `id`.
    pub fn forget(&mut self, id: &str) {
        self.accounts.retain(|known| known.id() != id);
    }
}

#[cfg(test)]
#[path = "accounts_here_test.rs"]
mod accounts_here_test;
