//! A person as the team log has her, in the form in which `azlin_keys` seals her key.

use azlin_keys::{
    member::KeyBundle,
    strong::{
        person::{make_missing, Older, Person, PersonDevice, PersonKey, PersonWrap, WrapName},
        recovery::{SetNumber, StandingWays, Way, WayPublic, WaySet},
        Signer, StrongPublic,
    },
};
use azlin_regbase::{SealPublic, SignerPublic, Way as WayInLog};
use azlin_seams::{Entropy, Epoch, KeyId, MemberId, Stamp};
use azlin_teamlog::{PublicKeys, TeamState, TooLong, WayKeys, WaysStand};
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
pub(super) fn way_for_log(way: &WayPublic) -> Result<(WayInLog, WayKeys), NoKeys> {
    let name = match way.way {
        Way::Code => WayInLog::Code,
        Way::Contacts => WayInLog::Contacts,
    };
    let suite = way.seal.suite;
    let keys = WayKeys {
        sign: SignerPublic::new(suite, &way.sign.to_bytes())?,
        seal: SealPublic::new(suite, way.seal.bytes.clone())?,
    };
    Ok((name, keys))
}

fn way_from_log(name: WayInLog, keys: &WayKeys) -> Result<WayPublic, NoKeys> {
    let suite = keys.seal.suite().0.to_be_bytes();
    let bytes = [suite.as_slice(), keys.seal.keys(), keys.sign.keys()].concat();
    let public = StrongPublic::from_bytes(&bytes)?;
    Ok(WayPublic {
        way: match name {
            WayInLog::Code => Way::Code,
            WayInLog::Contacts => Way::Contacts,
        },
        sign: public.verify,
        seal: public.kem,
    })
}

fn set_from_log<'a>(
    number: Epoch,
    ways: impl IntoIterator<Item = (&'a WayInLog, &'a WayKeys)>,
) -> Result<WaySet, NoKeys> {
    let ways = ways
        .into_iter()
        .map(|(name, keys)| way_from_log(*name, keys))
        .collect::<Result<Vec<WayPublic>, NoKeys>>()?;
    Ok(WaySet::new(SetNumber(number.get()), ways)?)
}

/// The sets of ways back: the one that counts, and those that wait. A key of the person is sealed to all of them. If
/// the waiting ones were left out, the new paper would open nothing on the day on which it begins to count.
fn ways_in(log: &TeamState, member: &MemberId) -> Result<StandingWays, NoEntry> {
    let mut counts = None;
    let mut waiting = Vec::new();
    for set in log.ways_of(member) {
        let ways = set_from_log(set.number, set.ways)?;
        match set.stands {
            WaysStand::Counts => counts = Some(ways),
            WaysStand::Waits(_) => waiting.push(ways),
        }
    }
    let counts = counts.ok_or(NoEntry::NoWayBack)?;
    Ok(StandingWays::new(counts, waiting).map_err(NoKeys::from)?)
}

/// The key of this person that counts now.
pub(super) fn key_in(log: &TeamState, member: &MemberId) -> Result<PersonKey, NoEntry> {
    let found = log.member(member).ok_or(NoEntry::NotIn)?;
    let keys = found.keys.as_ref().ok_or(NoEntry::NotIn)?;
    Ok(PersonKey {
        epoch: found.key_epoch,
        keys: strong_of(keys)?,
        since: found.key_seq,
    })
}

/// The person with her newest key, all her devices that count now, and all her ways back.
pub(super) fn person_in(log: &TeamState, member: &MemberId, now: Stamp) -> Result<Person, NoEntry> {
    let devices = log
        .devices_of(member)
        .filter(|device| device.state.is_active_at(now))
        .map(|device| {
            Ok(PersonDevice {
                device: device.id,
                kem: strong_of(&device.keys)?.kem,
            })
        })
        .collect::<Result<Vec<PersonDevice>, NoKeys>>()?;
    Ok(Person {
        member: *member,
        key: key_in(log, member)?,
        devices,
        ways: ways_in(log, member)?,
    })
}

/// A change of the team log with the key of `person` in the envelopes that go with it. The servers take all of it or
/// none.
pub(super) fn change_of(
    entries: Vec<TeamEntry>,
    envelopes: Vec<PersonWrap>,
    person: &Person,
    note: Setting<SealedNote>,
) -> Result<TeamChange, NoEntry> {
    let keys = envelopes
        .into_iter()
        .map(|wrap| wrapped(wrap, person))
        .collect::<Option<Vec<WrappedKey>>>();
    Ok(TeamChange {
        entries: List::new(entries).ok_or(TooLong)?,
        keys: keys.and_then(List::new).ok_or(TooLong)?,
        note,
    })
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
fn wrapped(wrap: PersonWrap, person: &Person) -> Option<WrappedKey> {
    let (kind, epoch, recipient) = match wrap.name {
        WrapName::Older { epoch } => (WrapKind::Older, epoch, KeyId::of_kem(&person.key.keys.kem)),
        WrapName::Key { epoch, to } => {
            let is_way = person
                .ways
                .all()
                .any(|(_, way)| KeyId::of_kem(&way.seal) == to);
            let kind = if is_way {
                WrapKind::Recovery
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

/// The envelopes that are missing for `person`, sealed and signed by the device that is inside.
pub(super) fn seal(
    inside: &Inside<'_>,
    person: &Person,
    key: &KeyBundle,
    older: Older<'_>,
    ent: &mut dyn Entropy,
) -> Result<Vec<PersonWrap>, NoEntry> {
    let policy = Policy::strongest().at(inside.now.as_secs());
    let device = inside.me.id();
    let keys = inside.me.strong()?;
    let signer = Signer {
        device: &device,
        keys: &keys,
    };
    let made = make_missing(&policy, person, key, older, inside.stored, &signer, ent);
    Ok(made.map_err(NoKeys::from)?)
}
