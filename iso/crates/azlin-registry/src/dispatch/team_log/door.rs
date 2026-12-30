//! What the server looks at to which somebody sends a change, before the group hears of it:
//!
//! - the signatures of the wrapped keys. A change has up to 1,000 of them, and that takes about half a second. In the order itself every
//!   server of the group would do it, and nobody else could write meanwhile;
//! - whether a new account may be opened. Whoever opens one has no credential yet, so without this anybody could fill the log of the group.
//!   And the secret of an invitation stands in the order, so one that opens nothing should not get there. Example: Anna's app has a fault
//!   and signs with the wrong key. Then nobody else has seen her secret, and she can try again.
//!
//! All the rest is looked at in the order, by the newest entries, and the order looks at the new account once more.

use azlin_regbase::{AccountId, DayStart, DeviceId, LeaderTime};
use azlin_teamlog::{
    admit, apply, check_change, verify_signatures, EntryCodec, Op, PublicKeys, RawEntry, TeamState,
    TrustedKeys,
};
use azlin_wire::ids::Voucher;
use azlin_wire::verbs::WhyUnsound;

use super::new_account::lies_under;
use super::outside::who_seals;
use super::refused::{InvitationSays, RuleSays};
use super::state::{team_now, NoTeam};
use super::{read, AddsAs, Append, NotAdded};
use crate::account::AccountRefusal;
use crate::dispatch::spaces::sealed::{Sealer, Unsound};
use crate::dispatch::Checks;
use crate::error::StoreError;
use crate::store::RegistryRead;

/// Why a change does not go to the group.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Stays {
    /// The group would refuse it, and this server says so at once.
    Refused(NotAdded),
    /// The signature of a wrapped key does not hold.
    Unsound(Unsound),
    /// The device that sealed the keys stands in no entry that this server has read. Another server may know it.
    Behind,
}

impl From<NotAdded> for Stays {
    fn from(why: NotAdded) -> Stays {
        Stays::Refused(why)
    }
}

/// The device whose signatures are still to be looked at. That needs no rows any more, and nobody has to wait for it who wants to read some.
#[must_use]
pub struct Signatures(Option<Sealer>);

impl Signatures {
    /// Whether the device has signed every wrapped key of the change. It takes half a millisecond for each.
    ///
    /// # Errors
    ///
    /// The first one that it has not signed as it is.
    pub fn hold(&self, change: &Append) -> Result<(), Stays> {
        let signed = |sealer: &Sealer| sealer.signed_all(change.change.keys.as_slice());
        self.0
            .as_ref()
            .map_or(Ok(()), signed)
            .map_err(Stays::Unsound)
    }
}

/// Looks at a new account, and finds the keys of the device that has sealed the wrapped keys.
///
/// The keys of the device come out of the log. For a device that comes with the change itself they come out of its entry: the group refuses
/// an entry that brings a device with an id that is there already.
///
/// # Errors
///
/// The rows cannot be read.
///
/// Caller: the server that somebody sends `team_log_append` or `device_remove` to.
pub fn look_at(
    rows: &(impl RegistryRead + ?Sized),
    checks: &Checks<'_>,
    change: &Append,
    now: LeaderTime,
) -> Result<Result<Signatures, Stays>, StoreError> {
    let entries: Vec<RawEntry> = match read(change) {
        Ok(sent) => sent.into_iter().map(|one| one.raw).collect(),
        Err(why) => return Ok(Err(why.into())),
    };
    if let AddsAs::First { invitation } = &change.by {
        if let Err(why) = opens(&change.account, &entries, checks, now) {
            return Ok(Err(why.into()));
        }
        if let Err(why) = may_have_storage(rows, &change.account, invitation.as_ref(), now)? {
            return Ok(Err(why.into()));
        }
    }
    let Some(first) = change.change.keys.as_slice().first() else {
        return Ok(Ok(Signatures(None)));
    };
    let Some(device) = who_seals(&entries) else {
        return Ok(Err(Stays::Unsound(Unsound {
            epoch: first.epoch,
            why: WhyUnsound::Signer,
        })));
    };
    let sealer = match brought(&entries, &device) {
        Some(keys) => Sealer::with(device, keys),
        None => match team_now(rows, checks.teams, &change.account, now) {
            Ok(team) if team.device(&device).is_some() => Sealer::of(&team, device),
            Ok(_) | Err(NoTeam::NotBegun) => return Ok(Err(Stays::Behind)),
            Err(NoTeam::Unreadable(why)) => return Err(why),
        },
    };
    Ok(Ok(Signatures(Some(sealer))))
}

/// Whether these entries open this account: its number was made from the key that signs, and nobody of another account has a part in it. No row
/// is needed for that, because nobody is in the account yet.
fn opens(
    account: &AccountId,
    entries: &[RawEntry],
    checks: &Checks<'_>,
    now: LeaderTime,
) -> Result<(), NotAdded> {
    let mut team = TeamState::empty(*account);
    check_change(&team, entries, now)?;
    let trusted = TrustedKeys::new(Vec::new()).with_passkeys_of(checks.passkeys.clone());
    for entry in entries {
        let admitted = verify_signatures(&team, entry, checks.signatures, &trusted, &EntryCodec)
            .and_then(|proposal| admit(&team, &proposal, now))
            .map_err(|why| NotAdded::Rules(RuleSays::from(&why)))?;
        apply(&mut team, admitted);
    }
    Ok(())
}

/// Whether somebody has paid for this account, or an invitation waits for whoever shows this secret.
fn may_have_storage(
    rows: &(impl RegistryRead + ?Sized),
    account: &AccountId,
    secret: Option<&Voucher>,
    now: LeaderTime,
) -> Result<Result<(), NotAdded>, StoreError> {
    if rows.account(account)?.is_some() {
        return Ok(Ok(()));
    }
    let Some(secret) = secret else {
        return Ok(Err(NotAdded::NoAccount));
    };
    let row = match lies_under(secret) {
        Some(hash) => rows.invitation(&hash)?,
        None => None,
    };
    let says = match row {
        None => InvitationSays::Unknown,
        Some(row) if row.used_by.is_some() => InvitationSays::Used,
        Some(row) if row.over_from <= DayStart::of(now) => {
            InvitationSays::DoesNotCount(AccountRefusal::InvitationOver)
        }
        Some(_) => return Ok(Ok(())),
    };
    Ok(Err(NotAdded::Invitation(says)))
}

/// The public keys of a device that comes with these entries.
fn brought<'e>(entries: &'e [RawEntry], id: &DeviceId) -> Option<&'e PublicKeys> {
    entries.iter().find_map(|entry| match &entry.op {
        Op::Genesis {
            device,
            device_keys,
            ..
        }
        | Op::MemberJoin {
            device,
            device_keys,
            ..
        } => (device == id).then_some(device_keys),
        Op::DeviceAdd { device, keys, .. } => (device == id).then_some(keys),
        _ => None,
    })
}

#[cfg(test)]
#[path = "door_test.rs"]
mod tests;
