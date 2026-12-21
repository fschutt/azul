//! What is being written, kept on disk while its message window is open: a crash, a killed app (a
//! phone puts it to sleep and ends it) or a power cut loses at most the last few seconds.
//!
//! The copy is a draft's message file in `<AzMail folder>/<account>/recovery/`, beside the Outbox and
//! outside the mail folders, so no Send/Receive ever puts a half written line on a server. It goes when
//! the message is saved, sent or discarded. A copy that is there at the next start is what a crash
//! left: [`restore`] files it in Drafts.

use std::{
    sync::{Arc, Mutex, PoisonError},
    time::{Duration, Instant},
};

use crate::{
    account, compose,
    store::{DriveFolder, MailStore},
};

/// The folder of the copies in an account's folder.
pub(crate) const RECOVERY_DIR: &str = "recovery";
/// How often a message window looks whether its message changed since the last copy.
pub(crate) const RECOVERY_EVERY: Duration = Duration::from_secs(10);

/// The copy of one message window: where it is, and whether it may still be written.
#[derive(Clone)]
pub(crate) struct Recovery {
    store: MailStore,
    key: String,
    /// `false` once the message is saved, sent or discarded for good: a write that is still on its
    /// thread then writes nothing, so a sent mail never comes back as a draft.
    open: Arc<Mutex<bool>>,
}

impl Recovery {
    /// The copy of the message window `id` of this run (`run`: anything no other run uses) that writes
    /// as the account `account_id`.
    #[must_use]
    pub(crate) fn create(root: &DriveFolder, account_id: &str, run: &str, id: u64) -> Recovery {
        Recovery {
            store: MailStore::new(account::account_dir(root, account_id)),
            key: format!("{RECOVERY_DIR}/{run}-{id}.eml"),
            open: Arc::new(Mutex::new(true)),
        }
    }

    /// Writes `bytes` as the copy (blocking), unless the message is done with.
    ///
    /// # Errors
    ///
    /// The file could not be written.
    pub(crate) fn write(&self, bytes: &[u8]) -> std::io::Result<()> {
        let open = self.open.lock().unwrap_or_else(PoisonError::into_inner);
        if *open {
            self.store.put(&self.key, bytes)?;
        }
        Ok(())
    }

    /// The message is safe elsewhere for now (saved as a draft, handed to the Outbox): the copy goes,
    /// and a later change writes a new one.
    pub(crate) fn clear(&self) {
        let _open = self.open.lock().unwrap_or_else(PoisonError::into_inner);
        self.remove();
    }

    /// The message window is done: the copy goes and none is written any more.
    pub(crate) fn finish(&self) {
        let mut open = self.open.lock().unwrap_or_else(PoisonError::into_inner);
        *open = false;
        self.remove();
    }

    fn remove(&self) {
        match self.store.delete(&self.key) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
                eprintln!("[azmail] the copy of a message being written could not be removed: {e}");
            }
            _ => {}
        }
    }
}

/// Whether a message window looks at its message now: `last` is when it looked before.
#[must_use]
pub(crate) fn due(last: Instant, now: Instant) -> bool {
    now.saturating_duration_since(last) >= RECOVERY_EVERY
}

/// Files the copies a crash left in the account's folder as drafts under `store_root` (its mail
/// folder), and returns how many. A copy goes only after its draft is filed; one that cannot be read or
/// filed stays for the next start.
pub(crate) fn restore(root: &DriveFolder, account_id: &str, store_root: &DriveFolder, now: i64) -> usize {
    let copies = MailStore::new(account::account_dir(root, account_id));
    let mut restored = 0;
    for key in copies.keys(RECOVERY_DIR) {
        if !key.ends_with(".eml") {
            continue;
        }
        let filed = copies
            .get(&key)
            .and_then(|bytes| compose::save_draft(store_root, None, &bytes, now));
        match filed {
            Ok(_) => {
                restored += 1;
                if let Err(e) = copies.delete(&key) {
                    eprintln!("[azmail] {key} is a draft now, but could not be removed: {e}");
                }
            }
            Err(e) => eprintln!("[azmail] {key} could not be filed in Drafts: {e}"),
        }
    }
    restored
}

#[cfg(test)]
#[path = "recovery_test.rs"]
mod recovery_test;
