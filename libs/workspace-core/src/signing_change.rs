//! Another signing key for this computer, after the recovery code brought the one of the computer before.
//!
//! The servers take the orders of one key of each computer. Anna's laptop is gone, and with the recovery code her new computer has the key of the laptop
//! again. Whoever has the laptop has that key too, so both can give orders to her servers. Her new computer makes a key of its own ([`change`]), and each
//! server puts it in the place of the old one when it is asked the next time (`OwnedServer::take_orders_since`). A server that was not reached yet still
//! takes the orders of the laptop, and the window says so until it was reached ([`SigningChange::still`]).
//!
//! The code brings the SSH keys of the laptop too, and the laptop signs in to the servers with them. They are replaced after the signing key, and each one
//! is remembered until no server lets it in any more ([`SigningChange::logins`]).
//!
//! No key is deleted: the ones of before lie in the key store under [`SIGNING_KEYS_BEFORE`] and a number.

use std::{fs, io::ErrorKind, path::Path};

use azul_crypto::{
    rng::Rng,
    sig::{self, SigningKeys},
};
use serde::{Deserialize, Serialize};

use crate::{
    admin_model::Id,
    key_store::KeyStore,
    signed_doc::{key_failed, keys_of_text, keys_text, SIGNING_KEY_NAME},
    stalwart_plan::Secret,
    words::{Outcome, Words},
};

/// What the names of the keys of before begin with; a number follows, the oldest key has 0.
pub const SIGNING_KEYS_BEFORE: &str = "azlin-workspace-runner-settings-signing-before-";
/// This file in the folder of the workspace says that the recovery code brought the signing key here, and that the person was not asked about it yet. It is
/// there before the key is, so a window that ends in between asks the next time.
pub const CAME_BACK: &str = "signing-key-came-back";
/// The most of them that are kept.
pub const MOST_BEFORE: usize = 16;

/// How far the change is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Step {
    /// The key is the one of this computer alone, as far as it knows.
    #[default]
    Settled,
    /// The key came with the recovery code, and the person was not asked yet.
    Waits,
    /// This computer has a key of its own now. The servers of [`SigningChange::still`] do not know it.
    Changed,
}

/// What the workspace remembers of it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SigningChange {
    pub step: Step,
    /// The servers that still take the orders of the computer before.
    pub still: Vec<Id>,
    /// The SSH keys that came with the code, by their id in the list of keys. The computer before has them too.
    #[serde(default)]
    pub logins: Vec<String>,
}

impl SigningChange {
    /// Whether there is anything to remember. By reference: serde asks so.
    #[must_use]
    pub fn is_over(&self) -> bool {
        self.is_settled() && self.logins.is_empty()
    }

    /// Whether every server takes the key of this computer. The SSH keys are not counted.
    #[must_use]
    pub fn is_settled(&self) -> bool {
        self.step == Step::Settled
    }

    /// The key of another computer came with the recovery code, and the SSH keys `logins` with it. `servers` take its orders.
    pub fn came_back(&mut self, servers: Vec<Id>, logins: Vec<String>) {
        *self = SigningChange { step: Step::Waits, still: servers, logins };
    }

    /// This computer has its own key now.
    pub fn changed(&mut self) {
        self.step = if self.still.is_empty() { Step::Settled } else { Step::Changed };
    }

    /// The server went out of the list.
    pub fn gone(&mut self, server: &str) {
        self.still.retain(|id| id != server);
        match self.step {
            Step::Waits | Step::Settled => {}
            Step::Changed => self.changed(),
        }
    }

    fn note(&mut self, server: &str) {
        if !self.still.iter().any(|id| id == server) {
            self.still.push(server.to_string());
        }
    }

    /// The server takes only a key of before.
    pub fn keeps(&mut self, server: &str) {
        self.note(server);
        match self.step {
            Step::Waits | Step::Changed => {}
            Step::Settled => self.step = Step::Changed,
        }
    }

    /// The server took an order of the key of today.
    pub fn takes(&mut self, server: &str) {
        match self.step {
            Step::Settled => {}
            // the key of today is the one that the computer before has too
            Step::Waits => self.note(server),
            Step::Changed => self.gone(server),
        }
    }
}

/// Whether the folder of a workspace has the file [`CAME_BACK`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Noted {
    No,
    CameBack,
}

/// Writes [`CAME_BACK`] into the folder `dir`.
///
/// # Errors
///
/// `azworkspace-new-key-not-noted`.
pub fn note(dir: &Path) -> Outcome<()> {
    fs::create_dir_all(dir).and_then(|()| fs::write(dir.join(CAME_BACK), [])).map_err(|error| Words::new("azworkspace-new-key-not-noted").arg("reason", error))
}

#[must_use]
pub fn noted(dir: &Path) -> Noted {
    match fs::symlink_metadata(dir.join(CAME_BACK)) {
        Ok(_) => Noted::CameBack,
        Err(error) if error.kind() == ErrorKind::NotFound => Noted::No,
        // one question too many does no harm
        Err(_) => Noted::CameBack,
    }
}

/// The computer has its own key now.
pub fn forget(dir: &Path) {
    // drop: a file that stays makes the window ask once more
    let _ = fs::remove_file(dir.join(CAME_BACK));
}

/// The names under which the keys of before can lie.
pub fn names_before() -> impl Iterator<Item = String> {
    (0..MOST_BEFORE).map(|n| format!("{SIGNING_KEYS_BEFORE}{n}"))
}

/// Puts `key` among the keys of before, once.
///
/// # Errors
///
/// The words of the store, or `azworkspace-new-key-full` when there is no place left.
pub fn put_aside(store: &dyn KeyStore, key: &Secret) -> Outcome<()> {
    for name in names_before() {
        match store.get(&name)? {
            Some(there) if there == *key => return Ok(()),
            Some(_) => {}
            None => {
                store.put(&name, key)?;
                // the caller writes another key over the only other place where this one is
                return if store.get(&name)?.as_ref() == Some(key) { Ok(()) } else { Err(Words::new("azworkspace-key-store-failed").arg("name", name)) };
            }
        }
    }
    Err(Words::new("azworkspace-new-key-full"))
}

/// The keys of before, the newest first.
///
/// # Errors
///
/// The words of the store, or `azworkspace-runners-sign-failed` for an entry that holds no key.
pub fn keys_before(store: &dyn KeyStore) -> Outcome<Vec<SigningKeys>> {
    let mut keys = Vec::new();
    for name in names_before() {
        let Some(text) = store.get(&name)? else { break };
        keys.push(keys_of_text(&text)?);
    }
    keys.reverse();
    Ok(keys)
}

/// Makes a new signing key. The one of before is put aside first, so it is never lost, wherever this ends.
///
/// # Errors
///
/// As [`put_aside`], and `azworkspace-runners-sign-failed` when no key can be made.
pub fn change(store: &dyn KeyStore, rng: &mut dyn Rng) -> Outcome<()> {
    if let Some(now) = store.get(SIGNING_KEY_NAME)? {
        put_aside(store, &now)?;
    }
    let (_public, keys) = sig::sig_keygen(sig::default_suite(false), rng).map_err(|error| key_failed(error.code()))?;
    store.put(SIGNING_KEY_NAME, &keys_text(&keys))
}

#[cfg(test)]
#[path = "signing_change_test.rs"]
mod signing_change_test;
