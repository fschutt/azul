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
//! In a company that keeps a recovery key, the key of a managed person is sealed to that one as well. So the
//! company still opens her files on the day after she has left.
//!
//! # The three rules
//!
//! 1. **Nobody is left out.** [`make_missing`] works from the person as the log has her *after* the
//!    entry ([`Person`]): all devices that count, all ways of the set that counts and of every set that
//!    waits, and the company of a managed person. [`check_nobody_left_out`] is the same rule for whoever only takes a change, a server for
//!    example, and it needs no secret.
//! 2. **The old wrap goes last.** This module never deletes, and no function gives a list to delete
//!    before the new wraps are stored: [`may_go`] looks at what is stored and at what the log says now. It can
//!    be asked again after every power cut and gives the same answer.
//! 3. **Another key than the one in the log is refused**, whoever hands it out: [`open_person_key`] and
//!    [`open_person_keys`] compare what they opened with the key that the entry names.
//!
//! Caller: ENROLL-WIRE (the first device, a new device, the ways back), KEYS-IN (AzDrive, when a key is
//! due), TEAMLOG-APPLY ([`check_nobody_left_out`], [`may_go`]).

use std::collections::BTreeSet;

use azul_crypto::kem::{KemPublic, KemSecret};
use azul_crypto::policy::Policy;

pub use super::ctx::{KeyWrap, WrapName};
pub use super::ring::{Opened, WrapFailed};

use super::recovery::{SetNumber, StandingWays, Way, WaysError};
use super::ring::{open_all, Named};
use super::{unseal, wrap, Ctx, Holds, Signer, StrongEnvelope, StrongError, StrongKeys, StrongPublic, Target};
use crate::ids::{DeviceId, Epoch, KeyId, MemberId};
use crate::member::{KeyBundle, KeyError};
use crate::seam::Entropy;

/// A key of a person as the team log names it.
///
/// Caller: the glue between the team log and this crate.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PersonKey {
    /// 1 for the key that came with `genesis` or `member_join`, one more for each `member_rekey`.
    pub epoch: Epoch,
    /// The public halves.
    pub keys: StrongPublic,
}

impl PersonKey {
    /// What an envelope with this key of `member` says about itself. A server compares it
    /// ([`StrongEnvelope::check`]), and so does whoever opens it.
    ///
    /// Caller: this module, TEAMLOG-APPLY.
    pub fn ctx(&self, member: &MemberId, name: &WrapName) -> Ctx {
        let of = match name {
            WrapName::Key { .. } => Holds::Person(*member),
            WrapName::Older { .. } => Holds::OlderPerson(*member),
        };
        Ctx { of, epoch: self.epoch, key: KeyId::of_kem(&self.keys.kem) }
    }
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

/// A person as the team log has her after an entry: her newest key, and everybody to whom it is sealed. A
/// device that waits for its time is not among the devices: it gets the key when its wait is over.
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
    /// The recovery key of the company (`escrow_set` in the team log). It is there only for a managed person of a
    /// company that has one.
    pub company: Option<KemPublic>,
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
    /// The company of a managed person. Nobody would notice before she has left, and then her files stay closed.
    Company,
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

/// Everybody who has to have the newest key: the devices, then the ways, then the company.
fn receivers(person: &Person) -> impl Iterator<Item = (LeftOut, &KemPublic)> {
    let devices = person.devices.iter().map(|device| (LeftOut::Device(device.device), &device.kem));
    let ways = person.ways.all().map(|(set, way)| (LeftOut::Way { set, way: way.way }, &way.seal));
    let company = person.company.iter().map(|key| (LeftOut::Company, key));
    devices.chain(ways).chain(company)
}

/// Whether every device that counts, every way back and the company of a managed person has the newest key of the
/// person. `stored` is what lies on the server already together with what the change brings.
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
/// * a new key, `member_rekey`: one envelope for each device and each way, one for the company of a managed person,
///   and the link;
/// * a new set of ways, `recovery_set`: the newest key once for each way of the new set;
/// * a new device, `device_add`: one envelope.
///
/// `key` is the newest key, the one that `person.key` names. The change is made whole or not at
/// all: after an error there is no envelope.
///
/// # Errors
///
/// `Key(BundleMismatch)`: `key` or the older key is not the one that the log names.
/// `Key(NotNextEpoch)`: the older key is not from before the newest, or it is the same key again.
/// `BadReceiver`: the key of a device or of a way is no key, and the error has its id.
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
) -> Result<Vec<KeyWrap>, StrongError> {
    let public = StrongKeys::from_bundle(key)?.public()?;
    if public != person.key.keys {
        return Err(StrongError::Key(KeyError::BundleMismatch));
    }
    let epoch = person.key.epoch;
    let mut made = Vec::new();
    let mut have = stored.clone();
    let plaintext = key.to_plaintext();
    for (_, to) in receivers(person) {
        let name = WrapName::Key { epoch, to: KeyId::of_kem(to) };
        if have.insert(name) {
            let ctx = person.key.ctx(&person.member, &name);
            let envelope = wrap(policy, &Target { to, ctx: &ctx }, plaintext.expose(), signer, ent)?;
            made.push(KeyWrap { name, envelope });
        }
    }
    match (older, epoch.prev()) {
        (Older::First, None) | (Older::NotHeld, Some(_)) => {}
        (Older::Held { key: older, named }, Some(_)) if named.epoch < epoch && named.keys != public => {
            if StrongKeys::from_bundle(older)?.public()? != named.keys {
                return Err(StrongError::Key(KeyError::BundleMismatch));
            }
            let name = WrapName::Older { epoch: named.epoch, to: KeyId::of_kem(&public.kem) };
            if have.insert(name) {
                let ctx = named.ctx(&person.member, &name);
                let target = Target { to: &public.kem, ctx: &ctx };
                let envelope = wrap(policy, &target, older.to_plaintext().expose(), signer, ent)?;
                made.push(KeyWrap { name, envelope });
            }
        }
        (Older::First | Older::Held { .. }, Some(_)) | (Older::NotHeld | Older::Held { .. }, None) => {
            return Err(StrongError::Key(KeyError::NotNextEpoch));
        }
    }
    match check_nobody_left_out(person, &have) {
        Ok(()) => Ok(made),
        Err(LeftOut::Way { set, way }) => Err(StrongError::Ways(WaysError::LeftOut { set, way })),
        Err(LeftOut::Device(_) | LeftOut::Company) => Err(StrongError::Key(KeyError::BundleMismatch)),
    }
}

/// Which stored envelopes may be deleted, now that the entry counts and its envelopes are stored.
/// `person` is the person as the log has her at this moment, never as she will be.
///
/// Until everybody has the newest key, the answer is [`MayGo::NotYet`]. Then these go: the envelopes for a
/// device that was taken out and for a way of a set that was replaced, with the newest key, and with every
/// older one that the links reach from the newest.
///
/// These stay:
///
/// * the links;
/// * an older key for a device or a way that still stands. *Reason:* a thief with Anna's phone can bring a new
///   key, seal rubbish to her paper and make a link that opens nothing. With the envelopes from before, the
///   paper and the laptop still open everything that Anna had until then;
/// * a key with a higher number than the log has. Its entry may be on its way.
///
/// Caller: TEAMLOG-APPLY (after the entry was written), and again at any later time.
pub fn may_go(person: &Person, stored: &BTreeSet<WrapName>) -> MayGo {
    if let Err(who) = check_nobody_left_out(person, stored) {
        return MayGo::NotYet(who);
    }
    let newest = person.key.epoch;
    let stand: BTreeSet<KeyId> = receivers(person).map(|(_, to)| KeyId::of_kem(to)).collect();
    let linked: BTreeSet<Epoch> = stored
        .iter()
        .filter_map(|name| match name {
            WrapName::Older { epoch, .. } => Some(*epoch),
            WrapName::Key { .. } => None,
        })
        .collect();
    // The oldest key that the newest one opens through the links.
    let mut reached = newest;
    while let Some(before) = reached.prev().filter(|before| linked.contains(before)) {
        reached = before;
    }
    let goes = |name: &WrapName| match name {
        WrapName::Older { .. } => false,
        WrapName::Key { epoch, to } => (reached..=newest).contains(epoch) && !stand.contains(to),
    };
    MayGo::These(stored.iter().copied().filter(goes).collect())
}

/// A key of a person, and whose it is.
struct OfPerson<'a> {
    member: &'a MemberId,
    named: &'a PersonKey,
}

impl Named for OfPerson<'_> {
    type Key = KeyBundle;

    fn epoch(&self) -> Epoch {
        self.named.epoch
    }

    fn open(&self, policy: &Policy, wrap: &KeyWrap, me: &KemSecret) -> Result<KeyBundle, StrongError> {
        let plaintext = unseal(policy, &wrap.envelope, &self.named.ctx(self.member, &wrap.name), me)?;
        let bundle = KeyBundle::from_plaintext(&plaintext).map_err(StrongError::Key)?;
        if StrongKeys::from_bundle(&bundle)?.public()? == self.named.keys {
            Ok(bundle)
        } else {
            Err(StrongError::Key(KeyError::BundleMismatch))
        }
    }

    fn opens_links(key: &KeyBundle) -> Result<KemSecret, StrongError> {
        Ok(StrongKeys::from_bundle(key)?.kem)
    }
}

/// Opens one key of the person with the secret `me`: that of a device, of a way back
/// ([`WayKeys::seal_secret`](super::recovery::WayKeys::seal_secret)), or of a later key.
///
/// The signature is not asked. The log names the right key, so it is right whoever has sealed it: the laptop
/// that has burned since, or a phone that came long after the key was made.
///
/// # Errors
///
/// `CtxMismatch`: it says that it holds another key. `Crypto`: `me` does not open it, or a byte was changed.
/// `Key(BundleMismatch)`: another key is inside than the one in the log. The envelope says which device sealed it.
///
/// Caller: ENROLL-WIRE (a new device, the ways back), KEYS-IN (after a `member_rekey` of another device).
pub fn open_person_key(policy: &Policy, wrap: &KeyWrap, member: &MemberId, named: &PersonKey, me: &KemSecret) -> Result<KeyBundle, StrongError> {
    OfPerson { member, named }.open(policy, wrap, me)
}

/// Opens every key of the person that the secrets in `mine` reach: the newest one, and through the links the
/// older ones, to which something old may still be sealed. `named` is what the log says about each key.
///
/// # Errors
///
/// `Crypto`: one of `mine` is no key. An envelope that does not open is no error: it stands in
/// [`Opened::failed`].
///
/// Caller: whoever is signed in.
pub fn open_person_keys(
    policy: &Policy,
    member: &MemberId,
    named: &[PersonKey],
    stored: &[KeyWrap],
    mine: &[&KemSecret],
) -> Result<Opened<KeyBundle>, StrongError> {
    let named: Vec<OfPerson<'_>> = named.iter().map(|named| OfPerson { member, named }).collect();
    open_all(policy, &named, stored, mine)
}
