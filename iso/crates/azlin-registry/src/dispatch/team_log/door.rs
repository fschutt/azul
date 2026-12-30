//! What the server looks at to which somebody sends a change, before the group hears of it: the signatures of the wrapped keys.
//!
//! A change has up to 1,000 of them, and that takes about half a second. In the order itself every server of the group would do it, and
//! nobody else could write meanwhile. All the rest is looked at in the order, by the newest entries ([`keys`](super::keys)).

use azlin_regbase::{DeviceId, LeaderTime};
use azlin_teamlog::{Op, PublicKeys, RawEntry};
use azlin_wire::verbs::WhyUnsound;

use super::outside::who_seals;
use super::state::{team_now, NoTeam, TeamStates};
use super::{read, Append, NotAdded};
use crate::dispatch::spaces::sealed::{Sealer, Unsound};
use crate::error::StoreError;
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

/// Looks at the signatures of the wrapped keys.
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
    let wraps = change.change.keys.as_slice();
    let Some(first) = wraps.first() else {
        return Ok(AtTheDoor::Fine);
    };
    let entries: Vec<RawEntry> = match read(change) {
        Ok(sent) => sent.into_iter().map(|one| one.raw).collect(),
        Err(why) => return Ok(AtTheDoor::Refused(why)),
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
    let wrong = wraps.iter().find_map(|wrap| {
        let why = sealer.signed(wrap).err()?;
        Some(Unsound {
            epoch: wrap.epoch,
            why,
        })
    });
    Ok(wrong.map_or(AtTheDoor::Fine, AtTheDoor::Unsound))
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
