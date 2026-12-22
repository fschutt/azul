//! The accounts this computer knows, for the page that signs in: what the person calls each of them, and when it was
//! last used. The file [`FILE`] lies in the folder of the workspace on this computer. It holds no secret, it goes to
//! no server and into no copy: a name is a note for the person at this computer, and it names the entry of the
//! account's key in the keyring, so that the question of the system says it.

use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::{
    account::{AccountFile, ACCOUNT_KEY_NAME},
    limits::Limits,
    record::{Header, Kind, SUITE_PLAIN},
    words::{Outcome, Words},
};

/// The file in the folder of the workspace on this computer.
pub const FILE: &str = "accounts-here.json";
const VERSION: u8 = 1;
/// The most characters of a name.
pub const MOST_NAME: usize = 40;
/// The most accounts that are kept, and the most bytes of the file that are read.
const MOST_ACCOUNTS: usize = 50;
const MOST_BYTES: u64 = 4 << 20;

/// An account this computer knows.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Known {
    /// The public half: "Sign in" checks the key against it.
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
}

impl Known {
    /// The id of the account.
    #[must_use]
    pub fn id(&self) -> &str {
        self.account.key_id()
    }
}

/// The accounts, the one that was used last first.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AccountsHere {
    header: Header,
    accounts: Vec<Known>,
    /// The file is of a newer version: it is not written over.
    #[serde(skip)]
    is_newer: bool,
}

impl Default for AccountsHere {
    fn default() -> AccountsHere {
        AccountsHere { header: Header::plain(Kind::File, VERSION), accounts: Vec::new(), is_newer: false }
    }
}

impl AccountsHere {
    /// The list of `dir`; without a file an empty one. A file that is no list is put aside (`.broken`), never written over: it names the
    /// entries of the keys in the keyring.
    #[must_use]
    pub fn load(dir: &Path) -> AccountsHere {
        let path = dir.join(FILE);
        let is_small = std::fs::metadata(&path).is_ok_and(|about| about.len() <= MOST_BYTES);
        let read = if is_small { std::fs::read(&path).ok() } else { None };
        let list = read.and_then(|bytes| serde_json::from_slice::<AccountsHere>(&bytes).ok());
        match list {
            Some(list) if list.header.fmt_ver > VERSION => AccountsHere { is_newer: true, ..AccountsHere::default() },
            Some(list) if list.header.accepted(Kind::File, VERSION, &[SUITE_PLAIN]).is_ok() => list,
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
        if self.is_newer {
            return Ok(());
        }
        crate::account::write_json(dir, FILE, self, limits)
    }

    /// The accounts, the one that was used last first.
    #[must_use]
    pub fn all(&self) -> &[Known] {
        &self.accounts
    }

    /// The account `id`.
    #[must_use]
    pub fn get(&self, id: &str) -> Option<&Known> {
        self.accounts.iter().find(|known| known.id() == id)
    }

    fn get_mut(&mut self, id: &str) -> Option<&mut Known> {
        self.accounts.iter_mut().find(|known| known.id() == id)
    }

    /// The entry of the key of the account `id`; one this computer has no note of is the account's own entry.
    #[must_use]
    pub fn entry_of(&self, id: &str) -> &str {
        self.get(id).map_or(ACCOUNT_KEY_NAME, |known| &known.entry)
    }

    /// This computer knows `account`, whose key is the entry `entry`. What was noted of it stays.
    pub fn know(&mut self, account: &AccountFile, entry: &str, made_here: bool) {
        // an entry holds one key: whoever was noted under it is not there any more
        self.accounts.retain(|known| known.entry != entry || known.id() == account.key_id());
        if let Some(known) = self.get_mut(account.key_id()) {
            known.account = account.clone();
            known.entry = entry.to_string();
        } else if self.accounts.len() < MOST_ACCOUNTS {
            self.accounts.push(Known { account: account.clone(), name: None, labelled: None, entry: entry.to_string(), made_here, last_used: None });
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
        if let Some(known) = self.get_mut(id) {
            known.last_used = Some(now);
        }
        self.accounts.sort_by_key(|known| std::cmp::Reverse(known.last_used));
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
        if !name.is_empty() && self.accounts.iter().any(same) {
            return Err(Words::new("azworkspace-login-name-taken").arg("name", name));
        }
        if let Some(known) = self.get_mut(id) {
            known.name = (!name.is_empty()).then_some(name);
        }
        Ok(())
    }

    /// The label of the entry of the account `id` says `name` now.
    pub fn labelled(&mut self, id: &str, name: Option<String>) {
        if let Some(known) = self.get_mut(id) {
            known.labelled = name;
        }
    }

    /// This computer forgets the account `id`.
    pub fn forget(&mut self, id: &str) {
        self.accounts.retain(|known| known.id() != id);
    }
}

#[cfg(test)]
#[path = "accounts_here_test.rs"]
mod accounts_here_test;
