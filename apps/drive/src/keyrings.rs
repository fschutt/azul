//! AzDrive's keyrings, behind ONE gate.
//!
//! A normal start of AzDrive does no keyring operation: no read, no write, no delete, no quiet
//! read. The system's keychain asks for a password on the first one, and nobody has asked for
//! anything yet. So the app makes its keyrings once, at its root, behind a closed
//! [`KeyringGate`], and every worker thread, timer and dialog gets a clone of them. A closed gate
//! answers [`azul_storage::keyring::KeyringError::Deferred`] without calling the system.
//!
//! The gate opens on the person's first action that needs a credential ([`crate::DriveState::open_keyring`]):
//! Unlock, Sync now, opening a drive that waits for its keys, a drive added or bought, a claim code
//! picked up, "Check again", a recovery operation. Opening is idempotent. The first opening starts
//! the background work that waited for it ([`crate::lifecycle`]).
//!
//! Two handles, both behind the gate. [`Keyrings::user`] may show the system's prompt: the jobs
//! of the person's actions use it. [`Keyrings::background`] never does: where the system would
//! have to ask, it answers a refusal. The timers of the work that runs after the gate opened (the
//! claims, the periods, the sync's polls) use it, so a timer never raises a dialog. The gate
//! makes the quiet handle necessary, not pointless: it keeps the start silent, and the quiet
//! handle keeps what comes after it silent too.
//!
//! A third handle, [`Keyrings::owner`], is the keyring of the service `io.azlin.azproxy`, where the owner's
//! key of the pages is kept (the same entry the azproxy command line reads). It is the person's too: only
//! "Package as website" and `/deploy` use it, and they open the gate first ([`crate::jobs::KeyringUse`]).
//!
//! Nothing else makes a keyring: [`azul_storage_azul::azul_keyring::azlin_keyring`] and
//! [`azul_storage_azul::azul_keyring::azlin_keyring_of`] are called here and in the worker code that is handed
//! these keyrings ([`Keyrings::store`]). The source gate `keyring_lazy_gate` fails on any other construction.

use std::sync::Arc;

use azcloud_kit::SharedKeyring;
use azul_storage::keyring::{Asking, KeyringGate, KeyringNamespace, KeyringStore};
use azul_storage_azul::azul_keyring::{azlin_keyring, azlin_keyring_of};

/// The app's keyrings and the gate they are behind. Cheap to clone: the clones share the gate.
#[derive(Clone)]
pub(crate) struct Keyrings {
    gate: KeyringGate,
    user: SharedKeyring,
    background: SharedKeyring,
    /// The owner's key of the pages (service `io.azlin.azproxy`), behind the same gate.
    owner: Arc<dyn KeyringStore>,
    /// The storage operators the workers read, for the window that opens their drives.
    operators: crate::way::KnownOperators,
    /// The accounts whose spaces are drives here. A worker opens them, with their keys out of these keyrings.
    #[cfg(feature = "encryption")]
    accounts: crate::accounts::Accounts,
}

impl Keyrings {
    /// This computer's keyrings, the Azlin apps' shared one, behind a closed gate: the state of
    /// the app at its start.
    pub(crate) fn closed() -> Keyrings {
        Keyrings::behind(&KeyringGate::closed())
    }

    /// This computer's keyrings behind `gate`.
    pub(crate) fn behind(gate: &KeyringGate) -> Keyrings {
        let make = |asking: Asking| {
            SharedKeyring::new(
                Arc::new(azlin_keyring(gate, asking)),
                KeyringNamespace::azlin_shared(),
            )
        };
        Keyrings {
            gate: gate.clone(),
            user: make(Asking::User),
            background: make(Asking::Never),
            owner: Arc::new(azlin_keyring_of(gate, azlin_sdt::custody::OWNER_SERVICE, Asking::User)),
            operators: crate::way::KnownOperators::default(),
            #[cfg(feature = "encryption")]
            accounts: crate::accounts::Accounts::beside(None),
        }
    }

    /// These keyrings, with the accounts that are kept beside the drives file.
    #[cfg(feature = "encryption")]
    #[must_use]
    pub(crate) fn with_accounts(self, accounts: crate::accounts::Accounts) -> Keyrings {
        Keyrings { accounts, ..self }
    }

    /// Keyrings made of `user` and `background` (a test's, over a counting map), behind `gate`,
    /// with their locks under `root`.
    #[cfg(test)]
    pub(crate) fn over(
        gate: &KeyringGate,
        user: Arc<dyn KeyringStore>,
        background: Arc<dyn KeyringStore>,
        root: &std::path::Path,
    ) -> Keyrings {
        use azul_storage::keyring::GatedKeyring;
        let make = |store: Arc<dyn KeyringStore>| {
            SharedKeyring::with_lock_root(
                Arc::new(GatedKeyring::new(store, gate.clone())),
                KeyringNamespace::azlin_shared(),
                root,
            )
        };
        Keyrings {
            gate: gate.clone(),
            owner: Arc::new(GatedKeyring::new(user.clone(), gate.clone())),
            user: make(user),
            background: make(background),
            operators: crate::way::KnownOperators::default(),
            #[cfg(feature = "encryption")]
            accounts: crate::accounts::Accounts::beside(None),
        }
    }

    /// The gate: closed until the person's first action that needs a credential.
    pub(crate) fn gate(&self) -> &KeyringGate {
        &self.gate
    }

    /// The keyring of what the person asked for: it may show the system's prompt.
    pub(crate) fn user(&self) -> &SharedKeyring {
        &self.user
    }

    /// The keyring of work that runs by itself after the gate opened: it never shows a prompt.
    pub(crate) fn background(&self) -> &SharedKeyring {
        &self.background
    }

    /// The storage operators whose cards were read with these keyrings since the start.
    pub(crate) fn operators(&self) -> &crate::way::KnownOperators {
        &self.operators
    }

    /// The accounts of this window.
    #[cfg(feature = "encryption")]
    pub(crate) fn accounts(&self) -> &crate::accounts::Accounts {
        &self.accounts
    }

    /// The keyring of the owner's key of the pages: it may show the system's prompt, so only the work of
    /// the person's action holds it.
    pub(crate) fn owner(&self) -> &dyn KeyringStore {
        &*self.owner
    }

    /// Whether `keyring` is the background keyring of this app (a job that holds it is background
    /// work: it never opens the gate).
    pub(crate) fn is_background(&self, keyring: &SharedKeyring) -> bool {
        Arc::ptr_eq(&self.background.store_arc(), &keyring.store_arc())
    }

    /// The same keyrings as plain stores for a worker thread's code that keeps one
    /// (`asking`: whether it may show the prompt).
    pub(crate) fn store(&self, asking: Asking) -> Arc<dyn KeyringStore> {
        match asking {
            Asking::User => self.user.store_arc(),
            Asking::Never => self.background.store_arc(),
        }
    }
}

/// The keyrings of a test over the process's map (the build's `memory-keyring`), behind a gate that
/// is open: a test of what a job does with the entries, not of the gate.
#[cfg(test)]
pub(crate) fn test_keyrings() -> Keyrings {
    Keyrings::behind(&KeyringGate::opened_for("a test of the entries"))
}

/// A keyring over the process's map, behind an open gate, for a test that reads and writes the
/// entries itself.
#[cfg(test)]
pub(crate) fn test_keyring(
    asking: Asking,
) -> azul_storage::keyring::GatedKeyring<azul_storage_azul::azul_keyring::AzulKeyring> {
    azlin_keyring(&KeyringGate::opened_for("a test of the entries"), asking)
}
