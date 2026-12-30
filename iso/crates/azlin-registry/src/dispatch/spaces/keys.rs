//! The wrapped keys that come with a change of a member list.
//!
//! The group keeps every key sealed and can open none. It sees to whom a key is wrapped, for which space and with which number. That is enough
//! to refuse a change that would shut somebody out without a word. Example: a manager makes a new key and forgets Bob. Bob could not read
//! anything new, and nobody would know why. So the change needs a key for everybody who stays, and says for whom one is missing.
//!
//! [`check`] runs on every server of the group, in the step that takes the change: exactly the needed keys, each to the newest public key of
//! whoever should get it. What the envelopes themselves say is in [`super::sealed`].

use std::collections::{BTreeMap, BTreeSet};

use azlin_seams::{DeviceId, Epoch, KeyId, SpaceId};
use azlin_spaces::{Grantee, SpaceEffects, SpaceState};
use azlin_teamlog::{KeysNow, NewestKey, PublicKeys, SealsTo, TeamState};
use azlin_wire::limits::ENVELOPES_MOST;
use azlin_wire::verbs::{KeyOf, WrapKind, WrapPlace, WrappedKey};

use super::sealed::{Inside, Unsound};
use crate::damaged::Called;
use crate::space_rows::{KeyFor, KeyRow};

/// Whose public key a key for this one is sealed to.
///
/// `None`: somebody of another account has his key in the log of that account, and whoever has a link has it in the link.
#[must_use]
pub const fn seals_to(to: &Grantee) -> Option<SealsTo> {
    match to {
        Grantee::Member(member) => Some(SealsTo::Member(*member)),
        Grantee::Group(group) => Some(SealsTo::Group(*group)),
        Grantee::External { .. } | Grantee::Capability(_) => None,
    }
}

/// The last public key that the team log names for somebody, also when nothing may be sealed to it any more.
pub(super) fn last_public_key(team: &TeamState, of: SealsTo) -> Option<KeyId> {
    match of {
        SealsTo::Member(member) => team.member(&member)?.keys.as_ref().map(id_of),
        SealsTo::Group(group) => {
            let newest = team.head()?.seq;
            let key = team.group_key_at(&group, newest).ok()??;
            let public = &key.key.public;
            Some(KeyId::of_sealing(public.suite(), public.keys()))
        }
    }
}

/// The id of the key to which somebody seals for a person or a device.
pub(super) fn id_of(keys: &PublicKeys) -> KeyId {
    let columns = keys.columns();
    KeyId::of_sealing(columns.suite(), columns.kem_pub())
}

/// What is wrong with the keys of a change.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum KeyRefused {
    /// This one is missing: a key for somebody who stays, or the key before, for whoever may read what is older. The device makes this one and sends the
    /// change again.
    #[error("no key came for {to:?} at {place:?}")]
    NotThere {
        space: SpaceId,
        to: KeyFor,
        place: WrapPlace,
    },
    /// It came twice, or this change has no place for it.
    #[error("a key {epoch} came that this change does not need")]
    NotNeeded { epoch: Epoch },
    #[error("a key {epoch} is named as the one of another space, a group or a person")]
    OfSomethingElse { epoch: Epoch },
    /// His key lies in the log of another account, or nowhere.
    #[error("this account has no public key of {0:?}")]
    NoPublicKey(Grantee),
    /// His time in the team or in the group is over, or a new public key of his is due.
    #[error("{0:?} gets no key any more")]
    NotAnyMore(Grantee),
    /// The change makes this key, and nobody could open it. Example: only the group "sales" manages the space, and its own key is due since somebody was
    /// taken out of it this morning. The new key of the space would be lost with the device that made it, and without it nobody can make the next one.
    /// The group gets its key first.
    #[error("nobody could open the new key {epoch}")]
    NobodyOpens { epoch: Epoch },
    /// The envelope itself says something else than the entry.
    #[error(transparent)]
    Envelope(#[from] Unsound),
}

/// Checks that exactly the needed keys came, and says which rows they are. `list` is the list with the change in it, and `signer` the device that
/// signed the change: it made the keys too.
///
/// Whoever has no good public key at the moment is left out. Example: somebody was taken out of the group "sales" this morning, and nobody has
/// made its new key yet. A new key of the space that is sealed to the old key of "sales" could be opened by the one who left. So the space gets
/// its key without "sales", and the wrap for "sales" comes later with `keys_add`. A removal never waits for the key of a group.
///
/// Whoever has left the team keeps his row in the list of the space until a manager takes it out. He gets no key either.
///
/// When everybody is left out, the change is refused ([`KeyRefused::NobodyOpens`]).
///
/// A change has room for 1,000 keys. A space with more people gets the first 1,000 with the change and the others with `keys_add` as well.
///
/// # Errors
///
/// One is missing, one is too many, or one is for something else.
pub(super) fn check(
    list: &SpaceState,
    signer: &DeviceId,
    keys: &[WrappedKey],
    effects: &SpaceEffects,
    newest: Epoch,
    team: &TeamState,
    now: &KeysNow<'_>,
) -> Result<Vec<KeyRow>, KeyRefused> {
    let space = list.id();
    let mut wanted: BTreeMap<WrapPlace, Vec<(Grantee, Inside)>> = BTreeMap::new();
    let mut left_out: BTreeMap<KeyId, Grantee> = BTreeMap::new();
    for need in &effects.wraps {
        let inside = Inside::Key(need.epoch);
        let whom = match need.to {
            // Whoever has a link has the key in the link. Example: a folder has a link that is open to everybody, and Bob is taken out. The new key has to
            // come all the same, or Bob would keep the only one there is.
            Grantee::Capability(_) => continue,
            Grantee::Member(_) | Grantee::Group(_) | Grantee::External { .. } => {
                seals_to(&need.to).ok_or(KeyRefused::NoPublicKey(need.to))?
            }
        };
        match now.of(whom) {
            NewestKey::Good { id } => {
                let whose = wanted.entry(inside.place(id)).or_default();
                whose.push((need.to, inside));
            }
            NewestKey::Due | NewestKey::NoneYet | NewestKey::Nobody => {
                left_out.extend(last_public_key(team, whom).map(|old| (old, need.to)));
            }
        }
    }
    let made_now = list.epoch_record(newest).map(|record| record.seq);
    if wanted.is_empty() && made_now == list.chain_head().map(|head| head.seq) {
        return Err(KeyRefused::NobodyOpens { epoch: newest });
    }
    let mut links: BTreeSet<Epoch> = effects.chain_wraps.iter().map(|link| link.of).collect();
    let mut rows = Vec::new();
    for key in keys {
        let epoch = key.epoch;
        if key.of != (KeyOf::Space { space }) {
            return Err(KeyRefused::OfSomethingElse { epoch });
        }
        let whose: Vec<(KeyFor, Inside)> = match key.kind {
            WrapKind::SpaceKey => {
                let whose = wanted.remove(&key.place());
                let whose = whose.ok_or_else(|| match left_out.get(&key.recipient) {
                    Some(to) => KeyRefused::NotAnyMore(*to),
                    None => KeyRefused::NotNeeded { epoch },
                })?;
                let whose = whose.into_iter();
                whose
                    .map(|(to, inside)| (KeyFor::Somebody(to), inside))
                    .collect()
            }
            WrapKind::Older => {
                if !links.remove(&epoch) {
                    return Err(KeyRefused::NotNeeded { epoch });
                }
                vec![(KeyFor::LaterKey, Inside::Older(epoch))]
            }
            // They belong to a person, a group or the log of the team.
            WrapKind::MemberKey
            | WrapKind::GroupKey
            | WrapKind::Escrow
            | WrapKind::Names
            | WrapKind::Recovery => return Err(KeyRefused::NotNeeded { epoch }),
        };
        for (to, inside) in whose {
            let fits = inside.fits(key, list, signer);
            fits.map_err(|why| Unsound { epoch, why })?;
            rows.push(KeyRow {
                to,
                newest,
                called: Called::Never,
                key: key.clone(),
            });
        }
    }
    if let Some(of) = links.first() {
        // The public key for the link can be worked out only with the newest key. So its id stands here, and not that of the public key.
        let to = list.commitment(newest).map(|key| key.key_id);
        return Err(KeyRefused::NotThere {
            space,
            to: KeyFor::LaterKey,
            place: Inside::Older(*of).place(to.unwrap_or(KeyId::from_bytes([0; KeyId::LEN]))),
        });
    }
    let is_full = u32::try_from(keys.len()).is_ok_and(|came| came >= ENVELOPES_MOST);
    let left = wanted
        .into_iter()
        .find_map(|(place, whose)| Some((place, whose.first()?.0)));
    match left {
        Some((place, to)) if !is_full => Err(KeyRefused::NotThere {
            space,
            to: KeyFor::Somebody(to),
            place,
        }),
        Some(_) | None => Ok(rows),
    }
}

#[cfg(test)]
#[path = "keys_test.rs"]
mod tests;
