//! What the server looks at to which somebody sends a change, before the group hears of it:
//!
//! - the signatures of the wrapped keys. A change has up to 1,000 of them, and that takes about half a second. In the order itself every
//!   server of the group would do it, and nobody else could write meanwhile;
//! - whether a new account may be opened. Whoever opens one has no credential yet, so without this anybody could fill the log of the group.
//!   And the secret of an invitation stands in the order, so one that opens nothing should not get there. Example: Anna's app has a fault
//!   and signs with the wrong key. Then nobody else has seen her secret, and she can try again.
//!
//! All the rest is looked at in the order, by the newest entries, and the order looks at the new account once more.

use azlin_regbase::{document_verifier, AccountId, DayStart, DeviceId, LeaderTime};
use azlin_teamlog::{
    admit, check_change, verify_signatures, EntryCodec, Op, PublicKeys, RawEntry, TeamState,
    TrustedKeys,
};
use azlin_wire::ids::Voucher;
use azlin_wire::verbs::WhyUnsound;

use super::new_account::lies_under;
use super::outside::who_seals;
use super::refused::{InvitationSays, RuleSays};
use super::state::{team_now, NoTeam, TeamStates};
use super::{read, AddsAs, Append, NotAdded};
use crate::account::AccountRefusal;
use crate::dispatch::spaces::sealed::{Sealer, Unsound};
use crate::error::StoreError;
use crate::restore::history::Floors;
use crate::store::RegistryRead;

/// What the look at a change finds.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AtTheDoor {
    /// The group can have it. Whether it takes the change is its own question.
    Fine,
    /// The group would refuse it, and this server says so at once.
    Refused(NotAdded),
    /// The signature of a wrapped key does not hold.
    Unsound(Unsound),
    /// The device that sealed the keys stands in no entry that this server has read. Another server may know it.
    Behind,
}

/// Looks at a new account, and at the signatures of the wrapped keys.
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
    teams: &dyn TeamStates,
    change: &Append,
    now: LeaderTime,
) -> Result<AtTheDoor, StoreError> {
    let entries: Vec<RawEntry> = match read(change) {
        Ok(sent) => sent.into_iter().map(|one| one.raw).collect(),
        Err(why) => return Ok(AtTheDoor::Refused(why)),
    };
    if let AddsAs::First { invitation } = &change.by {
        let mut nobody = TeamState::empty(change.account);
        Floors::read(rows)?.raise_to_the_newest(&mut nobody)?;
        if let Err(why) = opens(&nobody, &entries, now) {
            return Ok(AtTheDoor::Refused(why));
        }
        if let Err(why) = may_have_storage(rows, &change.account, invitation.as_ref(), now)? {
            return Ok(AtTheDoor::Refused(why));
        }
    }
    let wraps = change.change.keys.as_slice();
    let Some(first) = wraps.first() else {
        return Ok(AtTheDoor::Fine);
    };
    let Some(device) = who_seals(&entries) else {
        return Ok(AtTheDoor::Unsound(Unsound {
            epoch: first.epoch,
            why: WhyUnsound::Signer,
        }));
    };
    let sealer = match brought(&entries, &device) {
        Some(keys) => Sealer::with(device, keys),
        None => match team_now(rows, teams, &change.account, now) {
            Ok(team) if team.device(&device).is_some() => Sealer::of(&team, device),
            Ok(_) | Err(NoTeam::NotBegun) => return Ok(AtTheDoor::Behind),
            Err(NoTeam::Unreadable(why)) => return Err(why),
        },
    };
    Ok(match sealer.signed_all(wraps) {
        Ok(()) => AtTheDoor::Fine,
        Err(wrong) => AtTheDoor::Unsound(wrong),
    })
}

/// Whether the first entry opens this account: its number was made from the key that signs.
///
/// `nobody` is the account before its first entry. After a restore of the storage that entry names the restore, like every other.
fn opens(nobody: &TeamState, entries: &[RawEntry], now: LeaderTime) -> Result<(), NotAdded> {
    check_change(nobody, entries, now)?;
    let first = entries.first().ok_or(NotAdded::NoEntry)?;
    let trusted = TrustedKeys::new(Vec::new());
    verify_signatures(nobody, first, &document_verifier(), &trusted, &EntryCodec)
        .and_then(|proposal| admit(nobody, &proposal, now))
        .map(|_| ())
        .map_err(|why| NotAdded::Rules(RuleSays::from(&why)))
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
