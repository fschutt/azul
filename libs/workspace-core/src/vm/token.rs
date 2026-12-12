//! The user's token at a provider: pasted once, kept in the keyring of the system, read back for
//! each order. It is never in a file, a log line, a problem or a command line. The app asks the
//! user for the smallest permission that lets it make and delete servers ([`scope_words`]).
//!
//! Call the vault from a worker thread: a keyring read may wait for the system's unlock prompt.

use azul_storage::keyring::KeyringStore;

use super::{api::TOKEN_MAX, model::ProviderId};
use crate::{
    stalwart_plan::Secret,
    words::{Outcome, Words},
};

/// The entry name of a provider's token in the keyring.
#[must_use]
pub fn entry_name(provider: ProviderId) -> String {
    format!("azworkspace/vm-token/{}", provider.as_str())
}

/// The text typed or pasted as a token, or why it cannot be one: no spaces, no control
/// characters, printable ASCII, at most [`TOKEN_MAX`] characters.
///
/// # Errors
///
/// `azworkspace-vm-token-shape`.
pub fn token_of(text: &str) -> Outcome<Secret> {
    let text = text.trim();
    let fine = !text.is_empty() && text.len() <= TOKEN_MAX && text.bytes().all(|b| b.is_ascii_graphic());
    if fine {
        Ok(Secret::new(text))
    } else {
        Err(Words::new("azworkspace-vm-token-shape").arg("max", TOKEN_MAX))
    }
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

    /// Keeps the token of `provider`, replacing the old one.
    ///
    /// # Errors
    ///
    /// `azworkspace-vm-token-keyring` when the keyring does not take it: the token is then not
    /// kept anywhere, and the user pastes it again next time.
    pub fn save(&self, provider: ProviderId, token: &Secret) -> Outcome<()> {
        self.keyring.set(&entry_name(provider), token.expose()).map_err(|_| Words::new("azworkspace-vm-token-keyring").arg("provider", provider.display()))
    }

    /// The token of `provider`, when one is kept.
    ///
    /// # Errors
    ///
    /// `azworkspace-vm-token-keyring` when the keyring cannot be read.
    pub fn load(&self, provider: ProviderId) -> Outcome<Option<Secret>> {
        let read = self.keyring.get(&entry_name(provider)).map_err(|_| Words::new("azworkspace-vm-token-keyring").arg("provider", provider.display()))?;
        Ok(read.filter(|text| !text.is_empty()).map(|text| Secret::new(&text)))
    }

    /// Forgets the token of `provider`.
    ///
    /// # Errors
    ///
    /// `azworkspace-vm-token-keyring` when the keyring cannot remove it.
    pub fn forget(&self, provider: ProviderId) -> Outcome<()> {
        self.keyring.delete(&entry_name(provider)).map_err(|_| Words::new("azworkspace-vm-token-keyring").arg("provider", provider.display()))
    }
}

/// The sentence that tells the user which permission to give the token.
#[must_use]
pub fn scope_words(provider: ProviderId) -> Words {
    let key = match provider {
        ProviderId::Hetzner => "azworkspace-vm-scope-hetzner",
        ProviderId::Vultr => "azworkspace-vm-scope-vultr",
        ProviderId::DigitalOcean => "azworkspace-vm-scope-digitalocean",
        ProviderId::Linode => "azworkspace-vm-scope-linode",
        ProviderId::BuyVm => "azworkspace-vm-scope-none",
    };
    Words::new(key).arg("provider", provider.display())
}
