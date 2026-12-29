//! The token of a provider in the keyring of the system. An earlier version kept one to order
//! servers. This version orders nothing, so a token stays only while a server of that time can
//! still be deleted with it ([`sweep`] takes the others away and says so). It is never in a file, a
//! log line, a problem or a command line.
//!
//! Call the vault from a worker thread: a keyring read may wait for the system's unlock prompt.

use azul_storage::keyring::KeyringStore;

use super::{
    model::{ProviderId, PROVIDERS},
    ordered::VmJournalFile,
};
use crate::{
    stalwart_plan::Secret,
    words::{Outcome, Words},
};

/// The entry name of a provider's token in the keyring.
#[must_use]
pub fn entry_name(provider: ProviderId) -> String {
    format!("azworkspace/vm-token/{}", provider.as_str())
}

fn unreadable(provider: ProviderId) -> Words {
    Words::new("azworkspace-vm-token-keyring").arg("provider", provider.display())
}

/// The keyring side of the tokens.
pub struct TokenVault<'a> {
    keyring: &'a dyn KeyringStore,
}

impl<'a> TokenVault<'a> {
    /// A vault over `keyring`.
    #[must_use]
    pub fn new(keyring: &'a dyn KeyringStore) -> TokenVault<'a> {
        TokenVault { keyring }
    }

    /// The token of `provider`, when one is kept.
    ///
    /// # Errors
    ///
    /// `azworkspace-vm-token-keyring` when the keyring cannot be read.
    pub fn load(&self, provider: ProviderId) -> Outcome<Option<Secret>> {
        let read = self.keyring.get(&entry_name(provider)).map_err(|_| unreadable(provider))?;
        Ok(read.filter(|text| !text.is_empty()).map(|text| Secret::new(&text)))
    }

    /// Forgets the token of `provider`.
    ///
    /// # Errors
    ///
    /// `azworkspace-vm-token-keyring` when the keyring cannot remove it.
    pub fn forget(&self, provider: ProviderId) -> Outcome<()> {
        self.keyring.delete(&entry_name(provider)).map_err(|_| unreadable(provider))
    }
}

/// What became of the token of one provider.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Swept {
    /// There was a token and it is out of the keyring now.
    Removed,
    /// There was none.
    Absent,
    /// A server that was ordered with it can still be deleted with it: it stays.
    InUse,
    /// The keyring could not be read or did not let go of it. It may still be there.
    NotRemoved(Words),
}

/// Takes the tokens out of the keyring that were kept for ordering servers only: those of every
/// provider at which no server of `ordered` can still be deleted. One answer for each provider.
///
/// `ordered` has the list of every account of this computer, as it was READ
/// ([`super::ordered::lists_in`]). `keyring` holds the tokens of one account, and still the others
/// count: the token with which Anna ordered a server may be in Ben's keyring, when she gave the keys
/// of an earlier version to both. A list that cannot be read is no list without servers: a caller
/// that misses one does not call this.
#[must_use]
pub fn sweep(ordered: &[VmJournalFile], keyring: &dyn KeyringStore) -> Vec<(ProviderId, Swept)> {
    let used: Vec<ProviderId> = ordered.iter().flat_map(VmJournalFile::providers_in_use).collect();
    let vault = TokenVault::new(keyring);
    let one = |provider: ProviderId| {
        if used.contains(&provider) {
            return Swept::InUse;
        }
        match keyring.get(&entry_name(provider)) {
            Ok(None) => Swept::Absent,
            Ok(Some(_)) => match vault.forget(provider) {
                Ok(()) => Swept::Removed,
                Err(words) => Swept::NotRemoved(words),
            },
            Err(_) => Swept::NotRemoved(unreadable(provider)),
        }
    };
    PROVIDERS.iter().map(|provider| (*provider, one(*provider))).collect()
}
