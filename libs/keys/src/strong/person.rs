//! The key of a person: to whom it is sealed, what a change of it brings along, and what may be
//! deleted afterwards (planning/architecture.md sections 5.5 and 5.6).
//!
//! Every person has one key in an account. The keys of groups and spaces are sealed to it, and it is
//! sealed to each of the person's devices and to each of her ways back. It changes when a device was
//! taken out: whoever has the stolen laptop has the key that lies on it, and whatever is sealed to
//! that key from then on would be his too.
//!
//! *Example.* Anna's laptop is stolen. Her phone takes it out and makes key 2. Key 2 is sealed to the
//! phone, to the paper code and to the contacts, and key 1 is sealed to key 2 ("the link"). The next
//! key of each space is sealed to key 2. The phone needs no code for that, only the public halves of
//! the ways, which stand in the team log.
//!
//! # The three rules
//!
//! 1. **Nobody is left out.** [`make_missing`] works from the person as the log has her *after* the
//!    entry ([`Person`]): all devices that count, all ways of the set that counts and of every set that
//!    waits. [`check_nobody_left_out`] is the same rule for whoever only takes a change, a server for
//!    example, and it needs no secret.
//! 2. **The old wrap goes last.** This module never deletes, and no function gives a list to delete
//!    before the new wraps are stored: [`may_go`] looks at what is stored and at what the log says now. It can
//!    be asked again after every power cut and gives the same answer.
//! 3. **Another key than the one in the log is refused**, whoever hands it out: [`open_with_way`],
//!    [`open_on_device`] and [`open_older`] compare what they opened with the key that the entry names.
//!
//! [`open_with_way`]: super::recovery::open_with_way
//!
//! Caller: ENROLL-WIRE (the first device, a new device, the ways back), KEYS-IN (AzDrive, when a key is
//! due), TEAMLOG-APPLY ([`check_nobody_left_out`], [`may_go`]).

use std::collections::BTreeSet;

use azul_crypto::kem::KemPublic;
use azul_crypto::policy::Policy;

use super::recovery::{named_key, seal_to_way, SetNumber, StandingWays, Way, WaysError};
use super::{open, open_with, wrap, Signer, StrongDirectory, StrongEnvelope, StrongError, StrongKeys, StrongPublic, Target};
use crate::envelope::Ctx;
use crate::ids::{ChainSeq, DeviceId, Epoch, KeyId, MemberId};
use crate::member::{KeyBundle, KeyError};
use crate::seam::Entropy;
use crate::sign::VerifyAt;

/// A key of a person as the team log names it.
///
/// Caller: the glue between the team log and this crate.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PersonKey {
    /// 1 for the key that came with `genesis` or `member_join`, one more for each `member_rekey`.
    pub epoch: Epoch,
    /// The public halves.
    pub keys: StrongPublic,
    /// The place of the entry that names it. The devices that signed its envelopes are looked up there.
    pub since: ChainSeq,
}

/// A device that counts, and the key that things are sealed to for it.
///
/// Caller: the glue between the team log and this crate.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PersonDevice {
    /// The device.
    pub device: DeviceId,
    /// Its public key for sealing.
    pub kem: KemPublic,
}

/// A person as the team log has her after an entry: her newest key, the devices that count, and the
/// ways back. A device that waits for its time is not among the devices: it gets the key when its wait
/// is over.
///
/// Caller: every function of this module.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Person {
    /// Who.
    pub member: MemberId,
    /// The newest key.
    pub key: PersonKey,
    /// The devices that count.
    pub devices: Vec<PersonDevice>,
    /// The ways back: the set that counts and those that wait.
    pub ways: StandingWays,
}

/// The name of a stored envelope that has a key of the person inside.
///
/// Caller: the store of the envelopes (TEAMLOG-APPLY), this module.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum WrapName {
    /// The key with this number, sealed to a device or to a way back.
    Key {
        /// The number of the key inside.
        epoch: Epoch,
        /// The id of the public key that it is sealed to: `recipient` in azlin/1.
        to: KeyId,
    },
    /// The link: the key with this number, sealed to the key after it.
    Older {
        /// The number of the key inside.
        epoch: Epoch,
    },
}

impl WrapName {
    /// The number of the key inside.
    pub fn epoch(&self) -> Epoch {
        match self {
            WrapName::Key { epoch, .. } | WrapName::Older { epoch } => *epoch,
        }
    }
}

/// An envelope with its name.
///
/// Caller: what [`make_missing`] gives, for `TeamChange.keys`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PersonWrap {
    /// Its name.
    pub name: WrapName,
    /// The envelope.
    pub envelope: StrongEnvelope,
}

/// The key before the newest one, for whoever makes the envelopes.
///
/// Caller: [`make_missing`].
#[derive(Clone, Copy, Debug)]
pub enum Older<'a> {
    /// There is none: this is the first key.
    First,
    /// This device has it.
    Held {
        /// The key.
        key: &'a KeyBundle,
        /// What the log names for it.
        named: &'a PersonKey,
    },
    /// This device never had it. *Example:* a second owner let Anna's new laptop in, and her old one is
    /// gone. Then there is no link, and the envelopes of the older key stay where they are, because a way
    /// back still opens them.
    NotHeld,
}

/// Somebody who does not have the newest key of the person and has to get it.
///
/// Caller: [`check_nobody_left_out`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LeftOut {
    /// This device.
    Device(DeviceId),
    /// This way back.
    Way {
        /// The set.
        set: SetNumber,
        /// The way in it.
        way: Way,
    },
}

/// Which stored envelopes may be deleted now.
///
/// Caller: [`may_go`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MayGo {
    /// These, in any order. The list may be empty.
    These(Vec<WrapName>),
    /// None yet: somebody does not have the newest key.
    NotYet(LeftOut),
}

/// Everybody who has to have the newest key: the devices, then the ways.
fn receivers(person: &Person) -> impl Iterator<Item = (LeftOut, &KemPublic)> {
    let devices = person.devices.iter().map(|device| (LeftOut::Device(device.device), &device.kem));
    let ways = person.ways.all().map(|(set, way)| (LeftOut::Way { set, way: way.way }, &way.seal));
    devices.chain(ways)
}

/// Whether every device that counts and every way back has the newest key of the person. `stored` is
/// what lies on the server already together with what the change brings.
///
/// # Errors
///
/// The first one who is left out.
///
/// Caller: [`make_missing`]; TEAMLOG-APPLY (a `member_rekey` or a `recovery_set` that leaves somebody
/// out is not taken).
pub fn check_nobody_left_out(person: &Person, stored: &BTreeSet<WrapName>) -> Result<(), LeftOut> {
    let epoch = person.key.epoch;
    let mut all = receivers(person);
    match all.find(|(_, to)| !stored.contains(&WrapName::Key { epoch, to: KeyId::of_kem(to) })) {
        Some((who, _)) => Err(who),
        None => Ok(()),
    }
}

/// Makes every envelope that is still missing for the person as the log has her after an entry. It is
/// the one function for all changes:
///
/// * the first key and the first ways (`stored` is empty);
/// * a new key, `member_rekey`: one envelope for each device and each way, and the link;
/// * a new set of ways, `recovery_set`: the newest key once for each way of the new set;
/// * a new device, `device_add`: one envelope.
///
/// `key` is the newest key, the one that `person.key` names. The change is made whole or not at
/// all: after an error there is no envelope.
///
/// # Errors
///
/// `Key(BundleMismatch)`: `key` or the older key is not the one that the log names.
/// `Key(NotNextEpoch)`: the older key is not the one before the newest, or it is the same key again.
/// `Ways(LeftOut)` cannot happen here and is checked all the same.
///
/// Caller: ENROLL-WIRE, KEYS-IN.
pub fn make_missing(
    policy: &Policy,
    person: &Person,
    key: &KeyBundle,
    older: Older<'_>,
    stored: &BTreeSet<WrapName>,
    signer: &Signer<'_>,
    ent: &mut dyn Entropy,
) -> Result<Vec<PersonWrap>, StrongError> {
    let public = StrongKeys::from_bundle(key)?.public()?;
    if public != person.key.keys {
        return Err(StrongError::Key(KeyError::BundleMismatch));
    }
    let epoch = person.key.epoch;
    let mut made = Vec::new();
    let mut have = stored.clone();
    for device in &person.devices {
        let name = WrapName::Key { epoch, to: KeyId::of_kem(&device.kem) };
        if have.insert(name) {
            let ctx = Ctx::member_key(&person.member);
            let envelope = wrap(policy, &Target { to: &device.kem, ctx: &ctx }, key.to_plaintext().expose(), signer, ent)?;
            made.push(PersonWrap { name, envelope });
        }
    }
    for (_, way) in person.ways.all() {
        let name = WrapName::Key { epoch, to: KeyId::of_kem(&way.seal) };
        if have.insert(name) {
            let envelope = seal_to_way(policy, key, &person.member, way, signer, ent)?;
            made.push(PersonWrap { name, envelope });
        }
    }
    match (older, epoch.prev()) {
        (Older::First, None) | (Older::NotHeld, Some(_)) => {}
        (Older::Held { key: older, named }, Some(before)) if named.epoch == before && named.keys != public => {
            if StrongKeys::from_bundle(older)?.public()? != named.keys {
                return Err(StrongError::Key(KeyError::BundleMismatch));
            }
            let name = WrapName::Older { epoch: before };
            if have.insert(name) {
                let ctx = Ctx::older_person(&person.member, before);
                let envelope = wrap(policy, &Target { to: &public.kem, ctx: &ctx }, older.to_plaintext().expose(), signer, ent)?;
                made.push(PersonWrap { name, envelope });
            }
        }
        (Older::First | Older::Held { .. }, Some(_)) | (Older::NotHeld | Older::Held { .. }, None) => {
            return Err(StrongError::Key(KeyError::NotNextEpoch));
        }
    }
    match check_nobody_left_out(person, &have) {
        Ok(()) => Ok(made),
        Err(LeftOut::Way { set, way }) => Err(StrongError::Ways(WaysError::LeftOut { set, way })),
        Err(LeftOut::Device(_)) => Err(StrongError::Key(KeyError::BundleMismatch)),
    }
}

/// Which stored envelopes may be deleted, now that the entry counts and its envelopes are stored.
/// `person` is the person as the log has her at this moment, never as she will be.
///
/// Until everybody has the newest key, the answer is [`MayGo::NotYet`]. Then these go:
///
/// * the newest key for a device that was taken out, or for a way of a set that was replaced;
/// * an older key for a device, if the links from it to the newest key are all there;
/// * any key for a way of a set that was replaced, under the same condition.
///
/// These stay:
///
/// * the links;
/// * an older key for a way that still stands. *Reason:* a thief with Anna's phone can bring a new key
///   and seal rubbish to her paper. With the envelope from before, the paper still opens everything that
///   Anna had until then;
/// * a key with a higher number than the log has. Its entry may be on its way.
///
/// Caller: TEAMLOG-APPLY (after the entry was written), and again at any later time.
pub fn may_go(person: &Person, stored: &BTreeSet<WrapName>) -> MayGo {
    if let Err(who) = check_nobody_left_out(person, stored) {
        return MayGo::NotYet(who);
    }
    let newest = person.key.epoch;
    let devices: BTreeSet<KeyId> = person.devices.iter().map(|device| KeyId::of_kem(&device.kem)).collect();
    let ways: BTreeSet<KeyId> = person.ways.all().map(|(_, way)| KeyId::of_kem(&way.seal)).collect();
    // The oldest key that the newest one opens through the links.
    let mut reached = newest;
    while let Some(before) = reached.prev() {
        if !stored.contains(&WrapName::Older { epoch: before }) {
            break;
        }
        reached = before;
    }
    let goes = |name: &WrapName| match name {
        WrapName::Older { .. } => false,
        WrapName::Key { epoch, to } => {
            let still_wanted = ways.contains(to) || (*epoch == newest && devices.contains(to));
            *epoch <= newest && *epoch >= reached && !still_wanted
        }
    };
    MayGo::These(stored.iter().copied().filter(goes).collect())
}

/// Opens the newest key of the person on one of her devices.
///
/// # Errors
///
/// As [`open`](super::open), and `Key(BundleMismatch)` for another key than the one in the log.
///
/// Caller: ENROLL-WIRE (a new device), KEYS-IN (after a `member_rekey` of another device).
pub fn open_on_device(
    policy: &Policy,
    envelope: &StrongEnvelope,
    device: &StrongKeys,
    member: &MemberId,
    named: &PersonKey,
    dir: &dyn StrongDirectory,
    at: VerifyAt,
) -> Result<KeyBundle, StrongError> {
    let plaintext = open(policy, envelope, device, &Ctx::member_key(member), dir, at)?;
    named_key(&plaintext, &named.keys)
}

/// Opens a link: the key before `newer`. `named` is what the log says about that key, `at` the place of
/// the entry that brought `newer`.
///
/// # Errors
///
/// As [`open_on_device`].
///
/// Caller: ENROLL-WIRE and KEYS-IN: whoever has the newest key walks down, one link after the other, to
/// the key that something old is sealed to.
pub fn open_older(
    policy: &Policy,
    link: &StrongEnvelope,
    newer: &KeyBundle,
    member: &MemberId,
    named: &PersonKey,
    dir: &dyn StrongDirectory,
    at: VerifyAt,
) -> Result<KeyBundle, StrongError> {
    let newer = StrongKeys::from_bundle(newer)?;
    let ctx = Ctx::older_person(member, named.epoch);
    let plaintext = open_with(policy, link, newer.kem_secret(), &ctx, dir, at)?;
    named_key(&plaintext, &named.keys)
}
