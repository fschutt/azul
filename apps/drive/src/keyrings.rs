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
//! Nothing else makes a keyring: [`azul_storage_azul::azul_keyring::azlin_keyring`] is called here
//! and in the worker code that is handed these keyrings ([`Keyrings::store`]). The source gate
//! `keyring_lazy_gate` fails on any other construction.

use std::sync::Arc;

use azcloud_kit::SharedKeyring;
use azul_storage::keyring::{Asking, KeyringGate, KeyringNamespace, KeyringStore};
use azul_storage_azul::azul_keyring::azlin_keyring;

/// The app's keyrings and the gate they are behind. Cheap to clone: the clones share the gate.
#[derive(Clone)]
pub(crate) struct Keyrings {
    gate: KeyringGate,
    user: SharedKeyring,
    background: SharedKeyring,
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
        }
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
            user: make(user),
            background: make(background),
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
