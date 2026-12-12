//! The stores: listing, switching, connecting (the token is checked first), deleting.

use std::path::Path;

use serde_json::Value as Json;
use zeroize::Zeroizing;

use crate::{
    stores::local_file, Result, Secrets, SecretsError, StoreEntry, StoreKind, DEFAULT_KEY_ID,
    LOCAL_STORE,
};

/// What a token may do. A runner needs [`Access::ReadOnly`] at most.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Access {
    ReadOnly,
    ReadWrite,
}

const LONGEST_TOKEN: usize = 8192;

/// The keyring item of a store's token. It names the store and its address: a changed
/// address never gets the token of another server, and two stores on one server (one that
/// writes, one that only reads) keep their own tokens.
pub(crate) fn token_item(store: &StoreEntry) -> String {
    format!("token:{}@{}", store.name, store.address)
}

fn base64url(text: &str) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    let (mut bits, mut have) = (0u32, 0);
    for c in text.trim_end_matches('=').bytes() {
        let six = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'-' | b'+' => 62,
            b'_' | b'/' => 63,
            _ => return None,
        };
        bits = (bits << 6) | u32::from(six);
        have += 6;
        if have >= 8 {
            have -= 8;
            out.push((bits >> have) as u8);
        }
    }
    Some(out)
}

/// Whether this is a Turso account (platform) token and not a database token: both are
/// JSON web tokens, and the account's names an organization (`org_id`).
pub fn is_account_token(token: &str) -> bool {
    let parts: Vec<&str> = token.trim().split('.').collect();
    let [_, claims, _] = parts[..] else {
        return false;
    };
    base64url(claims)
        .and_then(|bytes| serde_json::from_slice::<Json>(&bytes).ok())
        .is_some_and(|claims| claims.get("org_id").is_some())
}

impl Secrets {
    /// `NoKeyring` when there is none, `KeyringDenied` when it does not let us in, and `Other`
    /// (the keyring is not opened yet) when the gate of the app's keyring is still closed
    /// ([`crate::KeyringError::Deferred`]).
    pub fn keyring_status(&self) -> Result<()> {
        self.keyring.get("io.azlin.ci.probe")?;
        Ok(())
    }

    /// Every store. The built-in local one is always there.
    pub fn stores(&self) -> Vec<StoreEntry> {
        self.list.stores.clone()
    }

    /// The name of the active store.
    pub fn active(&self) -> String {
        self.list.active.clone()
    }

    /// Whether a store was ever chosen; if not, the active one is the local default.
    pub fn is_chosen(&self) -> bool {
        self.list.saved
    }

    /// Makes a store the active one.
    pub fn switch(&mut self, name: &str) -> Result<()> {
        let mut list = self.list.clone();
        list.find(name)?;
        list.active = name.to_string();
        list.save()?;
        self.list = list;
        Ok(())
    }

    /// Adds a store after checking it and its token; nothing is saved if a check fails.
    /// The token goes into the keyring. It does not switch to the new store.
    ///
    /// For [`StoreKind::Azlin`] there is no token and `address` is the database file
    /// (`""`: the default one).
    pub fn connect(
        &mut self,
        name: &str,
        kind: StoreKind,
        address: &str,
        token: Option<Zeroizing<String>>,
    ) -> Result<Access> {
        if self.list.find(name).is_ok() {
            return Err(SecretsError::Exists);
        }
        self.reconnect(name, kind, address, token)
    }

    /// [`Secrets::connect`] that replaces a store of the same name (a new token, a new
    /// address).
    pub fn reconnect(
        &mut self,
        name: &str,
        kind: StoreKind,
        address: &str,
        token: Option<Zeroizing<String>>,
    ) -> Result<Access> {
        let default;
        let address = if kind == StoreKind::Azlin && address.is_empty() {
            default = local_file(&self.root).display().to_string();
            &default
        } else {
            address
        };
        let entry = StoreEntry::new(name, kind, address, DEFAULT_KEY_ID, &self.caps)?;
        self.add(entry, token)
    }

    /// A local store with a database file and a keyring item of its own.
    pub fn connect_local(&mut self, name: &str, file: &Path, keyring_id: &str) -> Result<Access> {
        let file = file.to_str().ok_or(SecretsError::BadAddress)?;
        let entry = StoreEntry::new(name, StoreKind::Azlin, file, keyring_id, &self.caps)?;
        self.add(entry, None)
    }

    fn add(&mut self, entry: StoreEntry, token: Option<Zeroizing<String>>) -> Result<Access> {
        if entry.name == LOCAL_STORE {
            return Err(SecretsError::BuiltInStore);
        }
        let mut list = self.list.clone();
        let at = list.stores.iter().position(|s| s.name == entry.name);
        if at.is_none() && list.stores.len() >= self.caps.stores {
            return Err(SecretsError::TooMany { max: self.caps.stores });
        }
        let token = match entry.kind {
            StoreKind::Azlin => None,
            _ => {
                let token = token.ok_or(SecretsError::TokenRejected)?;
                let bad = |c: char| c.is_whitespace() || c.is_control();
                if token.is_empty() || token.len() > LONGEST_TOKEN || token.contains(bad) {
                    return Err(SecretsError::TokenRejected);
                }
                if entry.kind == StoreKind::Libsql && is_account_token(&token) {
                    return Err(SecretsError::AccountToken);
                }
                Some(token)
            }
        };
        // a keyring that is not there is found out before the server is asked
        if token.is_some() {
            self.keyring_status()?;
        }
        let access = self.backend_with(&entry, token.clone())?.access()?;
        let item = token.is_some().then(|| token_item(&entry));
        if let (Some(item), Some(token)) = (&item, &token) {
            self.keyring.put(item, token.as_bytes())?;
        }
        // the token of the store this one replaces
        let old = at
            .map(|at| &list.stores[at])
            .filter(|old| old.kind != StoreKind::Azlin)
            .map(token_item)
            .filter(|old| Some(old) != item.as_ref());
        match at {
            Some(at) => list.stores[at] = entry,
            None => list.stores.push(entry),
        }
        list.save()?;
        self.list = list;
        if let Some(old) = old {
            self.keyring.remove(&old)?;
        }
        Ok(access)
    }

    /// Whether a store can be reached now, and what its token may do.
    pub fn check_store(&self, name: &str) -> Result<Access> {
        self.backend(name)?.access()
    }

    /// Forgets a store: its entry in the list and its token in the keyring. The secrets in
    /// the store stay where they are, and so does the root key that opens them.
    pub fn delete_store(&mut self, name: &str) -> Result<()> {
        if name == LOCAL_STORE {
            return Err(SecretsError::BuiltInStore);
        }
        let gone = self.list.find(name)?.clone();
        if self.list.active == name {
            return Err(SecretsError::ActiveStore);
        }
        let mut list = self.list.clone();
        list.stores.retain(|s| s.name != name);
        list.save()?;
        self.list = list;
        if gone.kind != StoreKind::Azlin {
            self.keyring.remove(&token_item(&gone))?;
        }
        Ok(())
    }
}

#[cfg(test)]
#[path = "connect_test.rs"]
mod tests;
