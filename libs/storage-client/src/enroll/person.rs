//! A person as the team log has her, in the form in which `azlin_keys` seals her key.

use std::collections::BTreeSet;

use azlin_keys::strong::{
    person::{make_missing, KeyWrap, Older, Person, PersonKey, WrapName},
    recovery::WayPublic,
    KeyBundle, Signer, StrongPublic,
};
use azlin_regbase::{SealPublic, SignerPublic, Way};
use azlin_seams::{Entropy, Epoch, KeyId, MemberId, Stamp};
use azlin_teamlog::{NoPersonKeys, PublicKeys, TeamState, TooLong, WayKeys};
use azlin_wire::{
    values::{Envelope, List, SealedNote, Setting},
    verbs::{KeyOf, TeamChange, TeamEntry, WrapKind, WrappedKey},
};
use azul_crypto::policy::Policy;

use super::{
    entry::{Inside, NoEntry},
    own_keys::NoKeys,
};

/// The keys of an entry, for sealing and checking.
pub(super) fn strong_of(keys: &PublicKeys) -> Result<StrongPublic, NoKeys> {
    Ok(StrongPublic::from_bytes(&keys.columns().to_bytes())?)
}

/// A way back as `recovery_set` names it.
pub(super) fn way_for_log(way: &WayPublic) -> Result<(Way, WayKeys), NoKeys> {
    let suite = way.seal.suite;
    let keys = WayKeys {
        sign: SignerPublic::new(suite, &way.sign.to_bytes())?,
        seal: SealPublic::new(suite, way.seal.bytes.clone())?,
    };
    Ok((way.way, keys))
}

/// The key of this person that counts now.
pub(super) fn key_in(log: &TeamState, member: &MemberId) -> Result<PersonKey, NoEntry> {
    let found = log.member(member).ok_or(NoEntry::NotIn)?;
    let keys = found.keys.as_ref().ok_or(NoEntry::NotIn)?;
    Ok(PersonKey {
        epoch: found.key_epoch,
        keys: strong_of(keys)?,
    })
}

/// The person with her newest key, all her devices that count now, and all her ways back. The server that takes a change
/// asks the same function, so both agree about who has to get the key.
pub(super) fn person_in(log: &TeamState, member: &MemberId, now: Stamp) -> Result<Person, NoEntry> {
    log.person_now(member, now).map_err(|why| match why {
        NoPersonKeys::NotIn => NoEntry::NotIn,
        NoPersonKeys::NoWayBack => NoEntry::NoWayBack,
        NoPersonKeys::Unusable(why) => NoKeys::Strong(why).into(),
    })
}

/// A change of the team log with the key of `person` in the envelopes that go with it. The servers take all of it or
/// none.
pub(super) fn change_of(
    entries: Vec<TeamEntry>,
    envelopes: Vec<KeyWrap>,
    person: &Person,
    note: Setting<SealedNote>,
) -> Result<TeamChange, NoEntry> {
    change_with(entries, all_wrapped(envelopes, person)?, note)
}

/// A change with these entries and these keys beside them.
pub(super) fn change_with(
    entries: Vec<TeamEntry>,
    keys: Vec<WrappedKey>,
    note: Setting<SealedNote>,
) -> Result<TeamChange, NoEntry> {
    Ok(TeamChange {
        entries: List::new(entries).ok_or(TooLong)?,
        keys: List::new(keys).ok_or(TooLong)?,
        note,
    })
}

/// The envelopes as messages carry them.
pub(super) fn all_wrapped(
    envelopes: Vec<KeyWrap>,
    person: &Person,
) -> Result<Vec<WrappedKey>, TooLong> {
    envelopes
        .into_iter()
        .map(|wrap| wrapped(wrap, person).ok_or(TooLong))
        .collect()
}

/// A change with entries and no keys beside them.
pub(super) fn only_entries(entries: Vec<TeamEntry>) -> Result<TeamChange, TooLong> {
    Ok(TeamChange {
        entries: List::new(entries).ok_or(TooLong)?,
        keys: List::new(Vec::new()).ok_or(TooLong)?,
        note: Setting::Unset,
    })
}

/// One envelope as a message carries it.
fn wrapped(wrap: KeyWrap, person: &Person) -> Option<WrappedKey> {
    let (kind, epoch, recipient) = match wrap.name {
        WrapName::Older { epoch, to } => (WrapKind::Older, epoch, to),
        WrapName::Key { epoch, to } => {
            let is_way = person
                .ways
                .all()
                .any(|(_, way)| KeyId::of_kem(&way.seal) == to);
            let is_company = person
                .company
                .as_ref()
                .is_some_and(|company| KeyId::of_kem(company) == to);
            let kind = if is_way {
                WrapKind::Recovery
            } else if is_company {
                WrapKind::Escrow
            } else {
                WrapKind::MemberKey
            };
            (kind, epoch, to)
        }
    };
    Some(WrappedKey {
        kind,
        epoch,
        recipient,
        of: KeyOf::Member {
            member: person.member,
        },
        envelope: Envelope::new(wrap.envelope.to_bytes())?,
    })
}

/// What a device that makes no new key says about the key before: the link to it exists already, or there is none.
pub(super) fn older_of(person: &Person) -> Older<'static> {
    if person.key.epoch == Epoch::FIRST {
        Older::First
    } else {
        Older::NotHeld
    }
}

/// The envelopes of `person` that are not in `stored`, sealed and signed by the device that is inside.
pub(super) fn seal(
    inside: &Inside<'_>,
    stored: &BTreeSet<WrapName>,
    person: &Person,
    key: &KeyBundle,
    older: Older<'_>,
    ent: &mut dyn Entropy,
) -> Result<Vec<KeyWrap>, NoEntry> {
    let policy = Policy::strongest().at(inside.now.as_secs());
    let device = inside.me.id();
    let keys = inside.me.strong()?;
    let signer = Signer {
        device: &device,
        keys: &keys,
    };
    let made = make_missing(&policy, person, key, older, stored, &signer, ent);
    Ok(made.map_err(NoKeys::from)?)
}
