//! Whether the key that signed a credential is one the group uses (planning/architecture.md section 2.4:
//! "each node also checks each connection against its replicated copy of the registry"; build unit S9,
//! lane W1-S9f).
//!
//! `verify_credential` proves that an identity key of the group certified the credential key. That is not
//! enough by itself. An example: a voter is removed, and it remembers the identity key. It can certify a
//! key of its own with any number and sign credentials with it, and every signature is good. What it cannot
//! do is write a row into the registry. So a node asks here as well: does the group have a key with this
//! number, is it this very key, and is it in use? A number without a row is a refusal.
//!
//! The row alone is not enough either. An example: key 5 was stolen and revoked, then the registry is restored
//! from a copy of the day before. Its row of key 5 says "active" again, on every server, until a leader has
//! made a new key. So the node also compares the row with the numbers it keeps outside the database
//! ([`KeyPins`](super::KeyPins)). Without them it lets nobody in.

use azlin_regbase::{KeyEpoch, LeaderTime, MetaGroupId, SignerId};

use super::custody::KeyRows;
use super::pins::{PinFault, Pinned};
use crate::error::StoreError;
use crate::rows::{KeyKind, KeyState};
use crate::store::{KeyEpochKey, PageLimit, RegistryRead};

/// What this server can say about the key of a credential.
///
/// Caller: REGCHECK's check of a connection; only [`KeyStanding::Good`] lets it go on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeyStanding {
    /// The active key, or the one before it while its last credentials live.
    Good,
    /// This server's registry has no key with this number.
    Unknown,
    /// The group's key with this number is another one: somebody certified a key of their own. An ALARM.
    AnotherKey,
    /// The key waits and signs nothing yet. A server that is a moment behind sees this right after a change
    /// of keys: the new key signs already, and its own copy of the registry does not say so yet.
    NotInUse,
    /// The registry says that the key counts, and this server remembers that its time is over: the database was
    /// set back, or it is behind the newest map.
    RowsBehind,
    /// This server does not remember which keys are over, so it cannot tell.
    NoNumbers(PinFault),
    /// The key has ended.
    Ended,
    /// The key was revoked.
    Revoked,
}

impl KeyStanding {
    /// Whether an honest group never shows this: the operator is told.
    pub const fn is_alarm(self) -> bool {
        match self {
            KeyStanding::AnotherKey => true,
            KeyStanding::Good
            | KeyStanding::Unknown
            | KeyStanding::NotInUse
            | KeyStanding::RowsBehind
            | KeyStanding::NoNumbers(_)
            | KeyStanding::Ended
            | KeyStanding::Revoked => false,
        }
    }

    /// Whether the refusal says something about THIS server and not about the credential. The device keeps its
    /// credential then and asks another server. With `false` it needs a new credential.
    ///
    /// Caller: REGCHECK and SESSION, for the code of the refusal.
    pub const fn another_server_may_know_more(self) -> bool {
        match self {
            KeyStanding::Unknown
            | KeyStanding::NotInUse
            | KeyStanding::RowsBehind
            | KeyStanding::NoNumbers(_) => true,
            KeyStanding::Good
            | KeyStanding::AnotherKey
            | KeyStanding::Ended
            | KeyStanding::Revoked => false,
        }
    }
}

/// How the credential key `key` with the number `epoch` stands in `group` at `now`.
///
/// `pins` are this server's own, from outside the database; every server has them, not only a voter.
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
    pins: &Pinned,
    group: MetaGroupId,
    epoch: KeyEpoch,
    key: &SignerId,
    now: LeaderTime,
) -> Result<KeyStanding, StoreError> {
    let pins = match pins.of_group(group) {
        Ok(pins) => pins,
        Err(fault) => return Ok(KeyStanding::NoNumbers(fault)),
    };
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
    let seen = pins.pin(KeyKind::Credential);
    let still_counts = match row.state {
        KeyState::Retired => return Ok(KeyStanding::Ended),
        KeyState::Revoked => return Ok(KeyStanding::Revoked),
        KeyState::Staged | KeyState::Probed => return Ok(KeyStanding::NotInUse),
        KeyState::Active | KeyState::Previous if now >= row.not_after => {
            return Ok(KeyStanding::Ended)
        }
        KeyState::Active => seen.may_sign(epoch),
        // The key before the active one does not sign, so its own number says less. It counts only when the
        // whole table is of today; that is a second read, in the 12 hours after a change of keys.
        KeyState::Previous => pins.counts(epoch) && !KeyRows::read(view, group)?.older_than(seen),
    };
    Ok(if still_counts {
        KeyStanding::Good
    } else {
        KeyStanding::RowsBehind
    })
}
