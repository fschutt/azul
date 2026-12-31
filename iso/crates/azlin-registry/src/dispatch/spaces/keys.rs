//! The wrapped keys that come with a change of a member list.
//!
//! The group keeps every key sealed and can open none. It sees to whom a key is wrapped, for which space and with which number. That is enough
//! to refuse a change that would shut somebody out without a word. Example: a manager makes a new key and forgets Bob. Bob could not read
//! anything new, and nobody would know why. So the change needs a key for everybody who stays, and says for whom one is missing.
//!
//! A guest is the exception ([`super::receivers`]): his wrap may be missing, because whoever makes the key cannot always read the log of his company.
//!
//! [`check`] runs on every server of the group, in the step that takes the change: exactly the needed keys, each to the newest public key of
//! whoever should get it. What the envelopes themselves say is in [`super::sealed`].

use std::collections::{BTreeMap, BTreeSet};

use azlin_seams::{DeviceId, Epoch, KeyId, SpaceId};
use azlin_spaces::{Grantee, SpaceEffects, SpaceState};
use azlin_teamlog::PublicKeys;
use azlin_wire::limits::ENVELOPES_MOST;
use azlin_wire::verbs::{KeyOf, WrapKind, WrapPlace, WrappedKey};

use super::receivers::{Receivers, Sealing};
use super::sealed::{Inside, Unsound};
use crate::damaged::Called;
use crate::space_rows::{KeyFor, KeyRow};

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
    /// His time in the team or in the group is over, or a new public key of his is due. Or he is a guest, and has a newer key than this one.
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
/// A wrap for a guest may be missing: the log of his company is not always there for whoever makes the key. The list of those who miss one names him, and
/// `keys_add` brings it. One that came is for his newest key, like every other one.
///
/// When nobody at all could open the new key, the change is refused ([`KeyRefused::NobodyOpens`]).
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
    receivers: &Receivers<'_>,
) -> Result<Vec<KeyRow>, KeyRefused> {
    let space = list.id();
    let mut wanted: BTreeMap<WrapPlace, Vec<(Grantee, Inside)>> = BTreeMap::new();
    let mut left_out: BTreeMap<KeyId, Grantee> = BTreeMap::new();
    for need in &effects.wraps {
        let inside = Inside::Key(need.epoch);
        match receivers.sealing(&need.to) {
            Sealing::To(id) => {
                let whose = wanted.entry(inside.place(id)).or_default();
                whose.push((need.to, inside));
            }
            Sealing::Due { last } | Sealing::Nobody { last } => {
                left_out.extend(last.map(|old| (old, need.to)));
            }
            // Whoever has a link has the key in the link. Example: a folder has a link that is open to everybody, and Bob is taken out. The new key has to
            // come all the same, or Bob would keep the only one there is.
            Sealing::InTheLink | Sealing::NotHere => {}
        }
    }
    let made_by = list.epoch_record(newest).map(|record| record.seq);
    let is_new = made_by == list.chain_head().map(|head| head.seq);
    if is_new && wanted.is_empty() {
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
                let whose = whose.ok_or_else(|| {
                    let left_out = left_out.get(&key.recipient).copied();
                    match left_out.or_else(|| receivers.had(&key.recipient)) {
                        Some(to) => KeyRefused::NotAnyMore(to),
                        None => KeyRefused::NotNeeded { epoch },
                    }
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
    let left = wanted.into_iter().find_map(|(place, whose)| {
        let has_to_come = whose.into_iter().find(|(to, _)| !may_come_later(to));
        Some((place, has_to_come?.0))
    });
    match left {
        Some((place, to)) if !is_full => Err(KeyRefused::NotThere {
            space,
            to: KeyFor::Somebody(to),
            place,
        }),
        // Only guests should have had one, and the change brings none for them.
        Some(_) | None if is_new && !rows.iter().any(|row| opens(row.to)) => {
            Err(KeyRefused::NobodyOpens { epoch: newest })
        }
        Some(_) | None => Ok(rows),
    }
}

/// Whether the change is taken without a wrap for this one.
const fn may_come_later(to: &Grantee) -> bool {
    match to {
        Grantee::External { .. } => true,
        Grantee::Member(_) | Grantee::Group(_) | Grantee::Capability(_) => false,
    }
}

/// Whether somebody opens the newest key with a wrap for this one.
const fn opens(to: KeyFor) -> bool {
    match to {
        KeyFor::Somebody(_) => true,
        KeyFor::LaterKey => false,
    }
}

#[cfg(test)]
#[path = "keys_test.rs"]
mod tests;
