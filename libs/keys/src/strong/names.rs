//! The key with which the names in the team log are sealed (planning/architecture.md section 5.9, `sealed`).
//!
//! *Example.* Anna opens the account "Schmidt", and Bob comes in. The log says "member 0c9e…" and "member 51aa…", and
//! every server can read that. That 51aa is Bob stands beside the entry, sealed with this key. Anna's device makes the
//! key once and seals it to her, and whoever lets Bob in seals it to him. A guest does not get it.
//!
//! An account keeps this key for life. Who leaves has read the names up to that day, and afterwards no server gives
//! him an entry. When the account is erased, the key goes, and no name can be read any more.
//!
//! The first entry of the log names the id of the key, and the device that opens the account has signed it. So nobody has
//! to ask who sealed an envelope: a server can draw a key of its own and seal it to Bob, and his device sees that it is
//! another one. If it took that key, Bob would seal names with it that the server reads.

use azul_crypto::kem::{KemPublic, KemSecret};
use azul_crypto::policy::Policy;
use zeroize::Zeroizing;

use super::{unseal, wrap, Ctx, Holds, KeyError, Signer, StrongEnvelope, StrongError, Target};
use crate::derive::{derive_public, NAMES_KEY_ID};
use crate::error::EntropyError;
use crate::ids::{AccountId, Epoch, KeyId};
use crate::seam::Entropy;
use crate::secret::Secret;

/// The key of the names of one account.
///
/// Caller: the first device of an account, which makes it; every device of the people in it.
#[derive(Debug)]
pub struct NamesKey {
    account: AccountId,
    secret: Secret<32>,
}

impl NamesKey {
    /// Draws the key of a new account.
    ///
    /// # Errors
    ///
    /// No random numbers.
    ///
    /// Caller: the device that signs the first entry.
    pub fn generate(account: &AccountId, ent: &mut dyn Entropy) -> Result<NamesKey, EntropyError> {
        Ok(NamesKey { account: *account, secret: Secret::generate(ent)? })
    }

    /// The key that was kept. An account is opened in several steps, and the power can go off between two of them.
    ///
    /// Caller: the device that opens the account.
    pub fn of(account: &AccountId, secret: Secret<32>) -> NamesKey {
        NamesKey { account: *account, secret }
    }

    /// The account whose names it opens.
    pub fn account(&self) -> &AccountId {
        &self.account
    }

    /// The key itself, for the field of an entry.
    ///
    /// Caller: the client, which seals and opens the names.
    pub fn secret(&self) -> &Secret<32> {
        &self.secret
    }

    /// The id that the first entry of the log names: a hash over the number of the account, the number 1 and the key, made
    /// like the one of a space key. Nobody finds the key with it.
    pub fn id(&self) -> KeyId {
        let mut material = Zeroizing::new(Vec::with_capacity(AccountId::LEN + 4 + 32));
        material.extend_from_slice(self.account.as_bytes());
        material.extend_from_slice(&Epoch::FIRST.get().to_be_bytes());
        material.extend_from_slice(self.secret.expose());
        KeyId::from_bytes(derive_public(&NAMES_KEY_ID, &material))
    }

    /// What an envelope with this key says about itself.
    pub fn ctx(&self) -> Ctx {
        names_ctx(&self.account, &self.id())
    }
}

/// What an envelope with the key of the names of `account` says about itself. An account has one such key for life, so
/// the number is always 1.
///
/// Caller: this module; a server, for [`StrongEnvelope::check`]. `key` is the id in the first entry of the log.
pub fn names_ctx(account: &AccountId, key: &KeyId) -> Ctx {
    Ctx { of: Holds::Names(*account), epoch: Epoch::FIRST, key: *key }
}

/// Seals the key of the names to the key of a person.
///
/// # Errors
///
/// As [`wrap`].
///
/// Caller: the device that opens the account, whoever lets a person in, and a device that brings a missing one
/// (`keys_add`).
pub fn wrap_names_key(
    policy: &Policy,
    key: &NamesKey,
    to: &KemPublic,
    signer: &Signer<'_>,
    ent: &mut dyn Entropy,
) -> Result<StrongEnvelope, StrongError> {
    wrap(policy, &Target { to, ctx: &key.ctx() }, key.secret.expose(), signer, ent)
}

/// Opens the key of the names of `account`. `named` is its id, from the first entry of the log.
///
/// # Errors
///
/// `CtxMismatch`: the envelope says that it holds another key. `Key(BundleMismatch)`: it says the right one and has
/// another inside. `Malformed`, `Crypto`: there is no key in it, or it does not open with `me`.
///
/// Caller: every device of a person in the account.
pub fn open_names_key(
    policy: &Policy,
    envelope: &StrongEnvelope,
    account: &AccountId,
    named: &KeyId,
    me: &KemSecret,
) -> Result<NamesKey, StrongError> {
    let inside = unseal(policy, envelope, &names_ctx(account, named), me)?;
    let secret = Secret::from_slice(&inside).ok_or(StrongError::Malformed("names-key"))?;
    let key = NamesKey { account: *account, secret };
    if key.id() == *named {
        Ok(key)
    } else {
        Err(StrongError::Key(KeyError::BundleMismatch))
    }
}
