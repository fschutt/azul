//! Making a space: its first entry, and its first key, sealed to the person who makes it.

use std::collections::BTreeSet;

use azlin_keys::strong::{
    space::{
        first_space_key, make_missing, NamedSpaceKey, OlderKey, SpaceKey, SpaceNow, StillToCome,
    },
    KeyError, Signer, StrongError, StrongKeys,
};
use azlin_regbase::Place;
use azlin_seams::{ChainSeq, Entropy, EntropyError, Hash48, MemberId, SpaceId, Stamp};
use azlin_spaces::{write_entry, EntryText, HistoryMode, SpaceKind, SpaceOp, SPACE_CHAIN_DOMAIN};
use azlin_wire::{
    values::{Envelope, List, Setting, Signatures, SpaceEntryBytes},
    verbs::{KeyOf, SpaceChange, SpaceCreate, SpaceEntry, WrapKind, WrappedKey},
};
use azul_crypto::policy::Policy;

use crate::enroll::{NoKeys, OwnDevice};

use super::{keys::strong_of, team::TeamLog};

/// Why there is no new space.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum NoSpace {
    /// This device is not in the team, or its hold is not over.
    #[error("this device is not in the account")]
    NotIn,
    #[error(transparent)]
    Keys(#[from] NoKeys),
    /// The entry or the envelope is longer than a message may be.
    #[error("the entry for the new space is too long")]
    TooLong,
}

impl From<KeyError> for NoSpace {
    fn from(why: KeyError) -> NoSpace {
        NoSpace::Keys(why.into())
    }
}

impl From<StrongError> for NoSpace {
    fn from(why: StrongError) -> NoSpace {
        NoSpace::Keys(why.into())
    }
}

impl From<EntropyError> for NoSpace {
    fn from(why: EntropyError) -> NoSpace {
        NoSpace::Keys(why.into())
    }
}

/// A space that nobody has yet, or of which this device does not know whether the servers have it.
///
/// The program keeps the number of the space before it sends anything. When no answer comes, it reads the member list of
/// that number: the space is there, or this is sent once more.
#[derive(Debug)]
pub struct NewSpace {
    space: SpaceId,
    change: SpaceChange,
}

impl NewSpace {
    /// Draws the space `space` with its first key. Its first manager is the person of this device, and everybody who is
    /// let in later can read what is older.
    ///
    /// # Errors
    ///
    /// See [`NoSpace`].
    pub fn make(
        space: SpaceId,
        kind: SpaceKind,
        team: &TeamLog,
        me: &OwnDevice,
        now: Stamp,
        ent: &mut dyn Entropy,
    ) -> Result<NewSpace, NoSpace> {
        let log = team.at(now);
        let read = team.place().ok_or(NoSpace::NotIn)?;
        let device = log
            .device(&me.id())
            .filter(|device| device.state.is_active_at(now))
            .ok_or(NoSpace::NotIn)?;
        let person = log.member(&device.member).ok_or(NoSpace::NotIn)?;
        let to = person.keys.as_ref().ok_or(NoSpace::NotIn)?;
        let to = strong_of(to)?.kem;

        let key = first_space_key(&space, ent)?;
        let policy = Policy::strongest().at(now.as_secs());
        let mine: StrongKeys = me.strong()?;
        let signer = Signer {
            device: &me.id(),
            keys: &mine,
        };
        let first = SpaceNow {
            newest: NamedSpaceKey::of(&key),
            receivers: vec![to],
            still_to_come: StillToCome::Nobody,
        };
        let stored = BTreeSet::new();
        let made = make_missing(
            &policy,
            &first,
            &key,
            OlderKey::First,
            &stored,
            &signer,
            ent,
        )?;
        let wrapped = made.into_iter().map(|wrap| {
            Some(WrappedKey {
                kind: WrapKind::SpaceKey,
                epoch: wrap.name.epoch(),
                recipient: wrap.to,
                of: KeyOf::Space { space },
                envelope: Envelope::new(wrap.envelope.to_bytes())?,
            })
        });
        let wrapped = wrapped.collect::<Option<Vec<_>>>().and_then(List::new);
        let entry = first_entry(space, kind, person.id, &key, me, read, ent)?;
        Ok(NewSpace {
            space,
            change: SpaceChange {
                entry,
                keys: wrapped.ok_or(NoSpace::TooLong)?,
                ends: Setting::Unset,
                guests: Setting::Unset,
            },
        })
    }

    #[must_use]
    pub const fn space(&self) -> SpaceId {
        self.space
    }

    /// The question that goes with [`NewSpace::change`].
    #[must_use]
    pub const fn ask(&self) -> SpaceCreate {
        SpaceCreate { space: self.space }
    }

    #[must_use]
    pub const fn change(&self) -> &SpaceChange {
        &self.change
    }
}

fn first_entry(
    space: SpaceId,
    kind: SpaceKind,
    first_manager: MemberId,
    key: &SpaceKey,
    me: &OwnDevice,
    read: Place,
    ent: &mut dyn Entropy,
) -> Result<SpaceEntry, NoSpace> {
    let text = EntryText {
        space,
        seq: ChainSeq::MIN,
        prev: Hash48::ZERO,
        epoch: read.restores,
        signer: me.id(),
        team: read,
        op: SpaceOp::Create {
            kind,
            history: HistoryMode::Full,
            first_manager,
            key_id: key.key_id(),
        },
    };
    let written = write_entry(&text).map_err(|_| NoSpace::TooLong)?;
    let signatures = me
        .signing_key()?
        .sign(&SPACE_CHAIN_DOMAIN, &written, ent)
        .map_err(NoKeys::from)?;
    let bytes = text.preimage().map_err(|_| NoSpace::TooLong)?;
    Ok(SpaceEntry {
        entry: SpaceEntryBytes::new(bytes).ok_or(NoSpace::TooLong)?,
        signatures: Signatures::new(signatures.as_bytes().to_vec()).ok_or(NoSpace::TooLong)?,
        cosigners: List::new(Vec::new()).ok_or(NoSpace::TooLong)?,
        passkeys: List::new(Vec::new()).ok_or(NoSpace::TooLong)?,
    })
}
