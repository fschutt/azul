//! Envelopes that open and give no key.
//!
//! *Example.* A program on Mallory's laptop seals rubbish to Anna as "the key of Sales". The servers see that his laptop
//! has signed the envelope, and they cannot look inside. It lies in the place of the key, so they name nobody who misses
//! one. Anna's device sees what is in it, and only she may say so: the servers take the envelope away and name her, and the
//! next device of "Sales" that is awake seals the key to her again.

use azlin_keys::strong::{Fault, StrongError, WrapFailed, WrapName};
use azlin_seams::{DeviceId, Epoch, KeyId};
use azlin_wire::verbs::{KeyOf, WrapKind};

/// An envelope that is sealed to a key of this person or this device, and that holds no key or another one than the log or
/// the member list names.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Damaged {
    /// Whose key it should have held, and which number.
    pub of: KeyOf,
    pub epoch: Epoch,
    pub kind: WrapKind,
    /// The id of the key to which it is sealed.
    pub recipient: KeyId,
    /// The device that sealed it. The servers have checked its signature, so whoever administers the account can ask its
    /// owner.
    pub by: DeviceId,
}

impl Damaged {
    /// What a failed opening says. `None`: the envelope can be good, for example when a newer program has sealed it. Or it
    /// is sealed to none of the keys in `mine`, and then its receiver has to say it.
    pub(crate) fn of(
        of: KeyOf,
        kind: WrapKind,
        place: (Epoch, KeyId),
        by: DeviceId,
        why: &StrongError,
        mine: &[KeyId],
    ) -> Option<Damaged> {
        let (epoch, recipient) = place;
        match why.fault() {
            Fault::Envelope if mine.contains(&recipient) => Some(Damaged {
                of,
                epoch,
                kind,
                recipient,
                by,
            }),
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
        let place = (failed.name.epoch(), failed.name.to());
        Damaged::of(of, kind, place, failed.made_by, &failed.why, mine)
    }
}
