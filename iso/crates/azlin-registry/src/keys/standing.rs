//! Whether the key that signed a credential is one the group uses (planning/architecture.md section 2.4:
//! "each node also checks each connection against its replicated copy of the registry"; build unit S9,
//! lane W1-S9f).
//!
//! `verify_credential` proves that an identity key of the group certified the credential key. That is not
//! enough by itself. An example: a voter is removed, and it remembers the identity key. It can certify a
//! key of its own with any number and sign credentials with it, and every signature is good. What it cannot
//! do is write a row into the registry. So a node asks here as well: does the group have a key with this
//! number, is it this very key, and is it in use? A number without a row is a refusal.

use azlin_regbase::{KeyEpoch, LeaderTime, MetaGroupId, SignerId};

use crate::error::StoreError;
use crate::rows::{KeyKind, KeyState};
use crate::store::{KeyEpochKey, PageLimit, RegistryRead};

/// What the registry says about the key of a credential.
///
/// Caller: REGCHECK's check of a connection; only [`KeyStanding::Good`] lets it go on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeyStanding {
    /// The active key, or the one before it while its last credentials live.
    Good,
    /// The group has no key with this number.
    Unknown,
    /// The group's key with this number is another one: somebody certified a key of their own. An ALARM.
    AnotherKey,
    /// The key waits and signs nothing yet. An ALARM: nobody issues with it.
    NotInUse,
    /// The key has ended.
    Ended,
    /// The key was revoked.
    Revoked,
}

impl KeyStanding {
    /// Whether an honest group never shows this: the operator is told.
    pub const fn is_alarm(self) -> bool {
        match self {
            KeyStanding::AnotherKey | KeyStanding::NotInUse => true,
            KeyStanding::Good
            | KeyStanding::Unknown
            | KeyStanding::Ended
            | KeyStanding::Revoked => false,
        }
    }
}

/// How the credential key `key` with the number `epoch` stands in `group` at `now`.
///
/// Implements planning/architecture.md section 2.4.
///
/// # Errors
///
/// The store's failure: never `Good`, and never `Unknown` either.
///
/// Caller: REGCHECK (`check_connection`), after `verify_credential`: group, number and key are those of the
/// certificate the credential carries.
pub fn credential_key_standing(
    view: &impl RegistryRead,
    group: MetaGroupId,
    epoch: KeyEpoch,
    key: &SignerId,
    now: LeaderTime,
) -> Result<KeyStanding, StoreError> {
    // One row and not the whole table: this runs for each connection. The row is the first one after the
    // number below it, if the group has it.
    let Some(below) = epoch.get().checked_sub(1) else {
        return Ok(KeyStanding::Unknown);
    };
    let wanted = KeyEpochKey {
        group,
        kind: KeyKind::Credential,
        epoch,
    };
    let after = KeyEpochKey {
        epoch: KeyEpoch::new(below),
        ..wanted
    };
    let page = view.key_epochs_page(Some(&after), PageLimit::ONE)?;
    let Some(row) = page.first().filter(|row| KeyEpochKey::of(row) == wanted) else {
        return Ok(KeyStanding::Unknown);
    };
    if row.public.id() != *key {
        return Ok(KeyStanding::AnotherKey);
    }
    Ok(match row.state {
        KeyState::Active | KeyState::Previous if now >= row.not_after => KeyStanding::Ended,
        KeyState::Active | KeyState::Previous => KeyStanding::Good,
        KeyState::Staged | KeyState::Probed => KeyStanding::NotInUse,
        KeyState::Retired => KeyStanding::Ended,
        KeyState::Revoked => KeyStanding::Revoked,
    })
}
