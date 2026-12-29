//! The handle and what it does with secrets.

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

use zeroize::Zeroizing;

use crate::{
    check_name,
    connect::token_item,
    seal,
    seen::Seen,
    sql::{Database, Sealed},
    stores::StoreList,
    vault::Vault,
    Access, Builtin, Caps, JobScope, Keyring, Result, Scope, SecretsError, StoreEntry,
    StoreKind, Transport,
};

/// The most secrets one job can name.
pub const SECRETS_PER_JOB: usize = 64;
/// Characters of a value that [`Secrets::rotate`] makes: letters and digits, 238 bits.
const ROTATED_CHARS: usize = 40;

/// A secret without its value.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SecretInfo {
    pub name: String,
    pub scope: Scope,
    /// The newest.
    pub version: u64,
    /// When the newest version was written, in seconds since 1970.
    pub created_at: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VersionInfo {
    pub version: u64,
    pub created_at: u64,
}

/// What a store has of one secret.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Versions {
    /// The scope in the letters of the store. They can differ from the ones that were asked for: a repository has small letters.
    pub scope: Scope,
    /// The newest first; empty when there is no such secret.
    pub all: Vec<VersionInfo>,
}

/// What a kind of store does.
pub(crate) trait Backend {
    /// Makes what a first write needs.
    fn prepare(&self) -> Result<()>;
    /// The newest version of every secret, at most `most`.
    fn list(&self, most: usize) -> Result<Vec<SecretInfo>>;
    /// Newest first; empty if there is no such secret.
    fn versions(&self, scope: &Scope, name: &str) -> Result<Vec<VersionInfo>>;
    /// The newest version and its value.
    fn read(&self, scope: &Scope, name: &str) -> Result<Option<(u64, Zeroizing<String>)>>;
    /// Saves `value` as the next version if the newest one is still `current` (0: there is
    /// none), in one step. `None`: it is not, and nothing was written.
    fn write(&self, scope: &Scope, name: &str, current: u64, value: &str) -> Result<Option<u64>>;
    /// Removes every version and says how many there were. `NotFound`: there was no such secret.
    fn delete(&self, scope: &Scope, name: &str) -> Result<u64>;
    fn access(&self) -> Result<Access>;
}

/// The stores of a user and everything that can be done with them. It owns the list of
/// stores, the keyring and the transport.
pub struct Secrets {
    pub(crate) root: PathBuf,
    pub(crate) list: StoreList,
    pub(crate) keyring: Box<dyn Keyring>,
    pub(crate) transport: Box<dyn Transport>,
    pub caps: Caps,
}

/// A write that failed because the token may only read says so.
fn writing<T>(backend: &dyn Backend, result: Result<T>) -> Result<T> {
    result.map_err(|why| match why {
        SecretsError::Other(_) | SecretsError::TokenRejected
            if backend.access() == Ok(Access::ReadOnly) =>
        {
            SecretsError::ReadOnly
        }
        why => why,
    })
}

fn random_value() -> Result<Zeroizing<String>> {
    const SET: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789";
    let mut value = Zeroizing::new(String::new());
    let mut bytes = Zeroizing::new([0u8; 64]);
    while value.len() < ROTATED_CHARS {
        seal::random(&mut *bytes)
            .ok_or_else(|| SecretsError::Other("no random numbers".into()))?;
        // bytes past the last whole set are skipped, so every character is as likely
        let whole = 256 - 256 % SET.len();
        for byte in bytes.iter().map(|b| usize::from(*b)).filter(|b| *b < whole) {
            if value.len() < ROTATED_CHARS {
                value.push(char::from(SET[byte % SET.len()]));
            }
        }
    }
    Ok(value)
}

impl Secrets {
    /// `root` is the folder of the list of stores, usually `~/.azlin/ci`.
    pub fn open(root: &Path, keyring: Box<dyn Keyring>) -> Result<Secrets> {
        Secrets::open_with(root, keyring, Box::new(Builtin))
    }

    /// [`Secrets::open`] with another way to reach servers and the local database.
    pub fn open_with(
        root: &Path,
        keyring: Box<dyn Keyring>,
        transport: Box<dyn Transport>,
    ) -> Result<Secrets> {
        Ok(Secrets {
            root: root.to_path_buf(),
            list: StoreList::load(root)?,
            keyring,
            transport,
            caps: Caps::default(),
        })
    }

    fn sealed<'a>(&'a self, database: Database, key_id: &str) -> Box<dyn Backend + 'a> {
        Box::new(Sealed {
            database,
            key_id: key_id.to_string(),
            keyring: &*self.keyring,
            transport: &*self.transport,
        })
    }

    /// A store of `entry`, with the token given.
    pub(crate) fn backend_with(
        &self,
        entry: &StoreEntry,
        token: Option<Zeroizing<String>>,
    ) -> Result<Box<dyn Backend + '_>> {
        let url = entry.address.clone();
        Ok(match (entry.kind, token) {
            (StoreKind::Azlin, _) => {
                let file = PathBuf::from(&entry.address);
                self.sealed(Database::File(file), &entry.keyring_id)
            }
            (StoreKind::Libsql, Some(token)) => {
                let seen = Seen::new(&self.root, &url);
                self.sealed(Database::Server { url, token, seen }, &entry.keyring_id)
            }
            (StoreKind::Vault, Some(token)) => {
                Box::new(Vault { url, token, transport: &*self.transport })
            }
            (_, None) => return Err(SecretsError::TokenRejected),
        })
    }

    /// A store of the list; the token of a server comes from the keyring.
    pub(crate) fn backend(&self, store: &str) -> Result<Box<dyn Backend + '_>> {
        let entry = self.list.find(store)?;
        let token = match entry.kind {
            StoreKind::Azlin => None,
            _ => {
                let item = token_item(entry);
                let bytes = self
                    .keyring
                    .get(&item)?
                    .ok_or(SecretsError::MissingKey(item))?;
                let text = std::str::from_utf8(&bytes).map_err(|_| SecretsError::Damaged)?;
                Some(Zeroizing::new(text.to_string()))
            }
        };
        self.backend_with(entry, token)
    }

    /// Checks a name and a scope, and gives the scope as the stores know it.
    fn check(&self, scope: &Scope, name: &str) -> Result<Scope> {
        check_name(name)?;
        if name.len() > self.caps.name_chars {
            return Err(SecretsError::BadName);
        }
        scope.known(&self.caps)
    }

    fn check_value(&self, value: &str) -> Result<()> {
        if value.len() > self.caps.value_bytes {
            return Err(SecretsError::TooLarge { max: self.caps.value_bytes });
        }
        if value.is_empty() || value.contains('\0') {
            return Err(SecretsError::Other("a value is not empty and has no zero byte".into()));
        }
        Ok(())
    }

    /// The newest version of every secret of a store, by name and scope. Never values.
    pub fn list(&self, store: &str) -> Result<Vec<SecretInfo>> {
        let mut secrets = self.backend(store)?.list(self.caps.secrets)?;
        secrets.sort_by(|a, b| (&a.name, &a.scope).cmp(&(&b.name, &b.scope)));
        Ok(secrets)
    }

    /// The versions of a secret, and the scope that they are in. Before a repository had one spelling, a value could be saved for `Alice/Shop`: when there
    /// is one, it is the one that is meant by these letters. Else they mean `alice/shop`.
    pub fn versions(&self, store: &str, scope: &Scope, name: &str) -> Result<Versions> {
        let known = self.check(scope, name)?;
        let backend = self.backend(store)?;
        let all = backend.versions(scope, name)?;
        if all.is_empty() && known != *scope {
            let all = backend.versions(&known, name)?;
            return Ok(Versions { scope: known, all });
        }
        Ok(Versions { scope: scope.clone(), all })
    }

    /// Creates a secret or saves a new version of it. Returns the version.
    pub fn put(&self, store: &str, scope: &Scope, name: &str, value: &str) -> Result<u64> {
        let scope = &self.check(scope, name)?;
        self.check_value(value)?;
        let backend = self.backend(store)?;
        writing(&*backend, backend.prepare())?;
        let all = backend.list(self.caps.secrets)?;
        let here = || all.iter().filter(|s| s.scope == *scope);
        // AzWorkspace takes names that differ in their case only for the same
        if here().any(|s| s.name != name && s.name.eq_ignore_ascii_case(name)) {
            return Err(SecretsError::Exists);
        }
        if all.len() >= self.caps.secrets && !here().any(|s| s.name == name) {
            return Err(SecretsError::TooMany { max: self.caps.secrets });
        }
        // another writer can come between; then try again on top of theirs
        let mut current = 0;
        for _ in 0..4 {
            current = backend.versions(scope, name)?.first().map_or(0, |v| v.version);
            if let Some(version) = writing(&*backend, backend.write(scope, name, current, value))? {
                return Ok(version);
            }
        }
        Err(SecretsError::Conflict { current })
    }

    /// The scope, as the stores know it, for a change of a secret that is there. A value in exactly these other letters is another one.
    fn to_change(&self, store: &str, scope: &Scope, name: &str) -> Result<Scope> {
        let known = self.check(scope, name)?;
        if known != *scope && !self.backend(store)?.versions(scope, name)?.is_empty() {
            return Err(SecretsError::OldLetters);
        }
        Ok(known)
    }

    /// Saves a new random value (40 letters and digits) as a new version, creating the
    /// secret if there is none. Returns the version, not the value.
    pub fn rotate(&self, store: &str, scope: &Scope, name: &str) -> Result<u64> {
        self.put(store, &self.to_change(store, scope, name)?, name, &random_value()?)
    }

    /// The newest version and its value, of the same secret as [`Secrets::versions`]. The caller decides who may see it.
    pub fn get(&self, store: &str, scope: &Scope, name: &str) -> Result<(u64, Zeroizing<String>)> {
        let known = self.check(scope, name)?;
        let backend = self.backend(store)?;
        let found = match backend.read(scope, name)? {
            None if known != *scope => backend.read(&known, name)?,
            found => found,
        };
        found.ok_or(SecretsError::NotFound)
    }

    /// Saves `new_value` only if the newest version is still `expected_version`, the one
    /// the caller read. Otherwise `Conflict` with the version there is now, and nothing is
    /// written.
    pub fn edit(
        &self,
        store: &str,
        scope: &Scope,
        name: &str,
        expected_version: u64,
        new_value: &str,
    ) -> Result<u64> {
        let scope = &self.to_change(store, scope, name)?;
        self.check_value(new_value)?;
        let backend = self.backend(store)?;
        let newest = || -> Result<u64> {
            backend
                .versions(scope, name)?
                .first()
                .map(|v| v.version)
                .ok_or(SecretsError::NotFound)
        };
        let current = newest()?;
        if current != expected_version {
            return Err(SecretsError::Conflict { current });
        }
        match writing(
            &*backend,
            backend.write(scope, name, expected_version, new_value),
        )? {
            Some(version) => Ok(version),
            None => Err(SecretsError::Conflict { current: newest()? }),
        }
    }

    /// Reads the value and replaces it in one go: returns the new version and the OLD
    /// value. If someone else changes the secret in between, `Conflict`, and nothing is
    /// written.
    pub fn exchange(
        &self,
        store: &str,
        scope: &Scope,
        name: &str,
        new_value: &str,
    ) -> Result<(u64, Zeroizing<String>)> {
        let (version, old) = self.get(store, scope, name)?;
        let new = self.edit(store, scope, name, version, new_value)?;
        Ok((new, old))
    }

    /// Removes every version of a secret in this scope and says how many there were. 0: it
    /// was deleted on another machine before, and this one takes that for right from now on.
    /// The scope is the one that [`Secrets::list`] or [`Secrets::versions`] gave, letter by letter. An old value for `Alice/Shop` that is gone already is
    /// `NotFound`, and the one for `alice/shop`, which the jobs get, stays.
    pub fn delete_secret(&self, store: &str, scope: &Scope, name: &str) -> Result<u64> {
        self.check(scope, name)?;
        let backend = self.backend(store)?;
        writing(&*backend, backend.delete(scope, name))
    }

    /// The values of the secrets a job names, each from the narrowest scope that has it.
    /// A job gets nothing it did not name; a name that is nowhere is `NotFound`.
    pub fn for_job(
        &self,
        store: &str,
        names: &[String],
        job: &JobScope,
    ) -> Result<BTreeMap<String, Zeroizing<String>>> {
        if names.len() > SECRETS_PER_JOB {
            return Err(SecretsError::TooMany { max: SECRETS_PER_JOB });
        }
        let scopes = job.scopes();
        let backend = self.backend(store)?;
        let mut values = BTreeMap::new();
        for name in names {
            let mut found = None;
            for scope in &scopes {
                found = backend.read(&self.check(scope, name)?, name)?;
                if found.is_some() {
                    break;
                }
            }
            let (_, value) = found.ok_or(SecretsError::NotFound)?;
            values.insert(name.clone(), value);
        }
        Ok(values)
    }
}

#[cfg(test)]
#[path = "secrets_test.rs"]
mod tests;
