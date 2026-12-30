//! Envelopes that open and give no key.
//!
//! *Example.* A program on Mallory's laptop seals rubbish to Anna as "the key of Sales". The servers see that his laptop
//! has signed the envelope, and they cannot look inside. It lies in the place of the key, so they name nobody who misses
//! one. Anna's device sees what is in it, and only she may say so. From then on the servers name her as somebody who misses the
//! key, and the next device of "Sales" that is awake seals it to her again. Until that new envelope is there, the servers go on
//! giving out the old one: they believe Anna that it is of no use to her, and they do not delete it on her word.

use azlin_keys::strong::{space::WrapFailed, Fault, StrongError, WrapName};
use azlin_seams::{DeviceId, KeyId};
use azlin_wire::{
    limits::DAMAGED_MOST,
    values::List,
    verbs::{KeyOf, NewWraps, WrapAt, WrapKind, WrapPlace},
};

use super::servers::Servers;
use crate::NotDone;

/// An envelope that is sealed to a key of this person or this device, and that holds no key or another one than the log or
/// the member list names.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Damaged {
    /// Where it lies: whose key it should have held, which number, and to whom it is sealed.
    pub at: WrapAt,
    /// The device that sealed it. The servers have checked its signature, so whoever administers the account can ask its
    /// owner.
    pub by: DeviceId,
}

impl Damaged {
    /// What a failed opening says. `None`: the envelope can be good, for example when a newer program has sealed it. Or it
    /// is sealed to none of the keys in `mine`, and then its receiver has to say it.
    pub(crate) fn new(
        at: WrapAt,
        by: DeviceId,
        why: &StrongError,
        mine: &[KeyId],
    ) -> Option<Damaged> {
        match why.fault() {
            Fault::Envelope if mine.contains(&at.place.recipient) => Some(Damaged { at, by }),
            Fault::Envelope | Fault::Elsewhere => None,
        }
    }

    /// The same for the keys of a person or of a space, which have links between them.
    pub(crate) fn of_failed(of: KeyOf, failed: &WrapFailed, mine: &[KeyId]) -> Option<Damaged> {
        let kind = match (failed.name, of) {
            (WrapName::Older { .. }, _) => WrapKind::Older,
            (WrapName::Key { .. }, KeyOf::Member { .. }) => WrapKind::MemberKey,
            (WrapName::Key { .. }, KeyOf::Space { .. }) => WrapKind::SpaceKey,
            (WrapName::Key { .. }, KeyOf::Group { .. }) => WrapKind::GroupKey,
            (WrapName::Key { .. }, KeyOf::Names) => WrapKind::Names,
        };
        let place = WrapPlace {
            epoch: failed.name.epoch(),
            kind,
            recipient: failed.name.to(),
        };
        Damaged::new(WrapAt { of, place }, failed.made_by, &failed.why, mine)
    }
}

/// Tells the servers which envelopes give no key. They name this person as one who misses the key from then on, and a new
/// envelope takes the place of the old one. The rounds ([`keep_groups`](super::keep_groups) and the others) do it, and so does
/// [`read_person`](crate::signed_in::read_person).
///
/// # Errors
///
/// The question has no answer. When the servers do not take the word of this device, for example because it has said the
/// same three times today, that is no error: the next day it says it again.
pub(crate) async fn tell_damaged(
    servers: &impl Servers,
    damaged: &[Damaged],
) -> Result<(), NotDone> {
    for part in damaged.chunks(DAMAGED_MOST as usize) {
        let places = part.iter().map(|damaged| damaged.at).collect();
        let (Some(keys), Some(damaged)) = (List::new(Vec::new()), List::new(places)) else {
            // No part is longer than the list.
            continue;
        };
        match servers.add(&NewWraps { keys, damaged }).await {
            Ok(()) | Err(NotDone::Refused(_)) => {}
            Err(why) => return Err(why),
        }
    }
    Ok(())
}
