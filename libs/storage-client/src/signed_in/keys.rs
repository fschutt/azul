//! The keys of a space, opened on this device.
//!
//! The signed member list says how many keys a space had, and which one has which number: it names the id of each. So
//! an envelope from a server is no matter of trust. The key inside is the right one or it is not.
//!
//! Who sealed it is asked only to name somebody when the key is wrong. Example: Ben's laptop sealed the key of "Plans"
//! to Anna and was taken out a year later. Anna still opens the envelope.

use std::{collections::BTreeMap, fmt};

use azlin_keys::{
    member::KeyBundle,
    space::SpaceKey,
    strong::{
        chain_open_link, hierarchy::open_space_key, person::open_older, StrongDirectory,
        StrongEnvelope, StrongError, StrongKeys, StrongPublic,
    },
    DirectoryError, VerifyAt,
};
use azlin_known::{Read, Why};
use azlin_seams::{DeviceId, Epoch, KeyId, MemberId, SpaceId, Stamp};
use azlin_spaces::{chain_visible_to, Grantee, Source, SpaceState};
use azlin_teamlog::{PublicKeys, TeamState};
use azlin_wire::verbs::{KeyOf, WrapKind, WrappedKey};
use azul_crypto::{policy::Policy, sig::VerifyKeys};

use super::team::TeamLog;

/// The keys of a person with which envelopes of a space are opened, the newest first. An older one is needed as long as
/// nobody has sealed the key of the space to the newer one.
pub struct OpensWith {
    member: MemberId,
    keys: Vec<(KeyId, StrongKeys)>,
}

impl OpensWith {
    /// `keys` are those that [`read_person`](super::read_person) gave.
    ///
    /// # Errors
    ///
    /// The seeds make no keys. That does not happen with seeds that were drawn.
    pub fn new<'a>(
        member: MemberId,
        keys: impl IntoIterator<Item = &'a KeyBundle>,
    ) -> Result<OpensWith, StrongError> {
        let keys = keys.into_iter().map(|bundle| {
            let keys = StrongKeys::from_bundle(bundle)?;
            Ok((KeyId::of_kem(&keys.public()?.kem), keys))
        });
        Ok(OpensWith {
            member,
            keys: keys.collect::<Result<_, StrongError>>()?,
        })
    }

    fn find(&self, recipient: &KeyId) -> Option<&StrongKeys> {
        let mut keys = self.keys.iter();
        keys.find(|(id, _)| id == recipient).map(|(_, keys)| keys)
    }
}

impl fmt::Debug for OpensWith {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "OpensWith({}, {} keys, ***)",
            self.member,
            self.keys.len()
        )
    }
}

/// Why this device does not have a key of a space.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum NoSpaceKey {
    /// The member list names no key: the space is not made yet, or the list was not read.
    #[error("the member list of this space names no key")]
    NoneNamed,
    /// The list names the key, and no envelope for this person came with it. Another device of somebody in the space
    /// makes one when it is opened, or a server keeps it back.
    #[error("nobody has given this device key {epoch} of the space yet; another person of the space has to open the app once")]
    NotGiven { epoch: Epoch },
    /// Another key was inside than the one that the list names. The device that sealed it is known, because it signed.
    #[error("the device {by} has given another key {epoch} than the one of the space")]
    WrongInside { epoch: Epoch, by: DeviceId },
}

/// The keys of one space that this device has.
pub struct SpaceKeys {
    space: SpaceId,
    /// The newest key that the list names.
    newest: Option<Epoch>,
    /// The numbers that the list names for this person. The others were before his time.
    first: Option<Epoch>,
    opened: BTreeMap<Epoch, SpaceKey>,
    wrong: BTreeMap<Epoch, DeviceId>,
}

impl SpaceKeys {
    /// Opens what `space_key_get` gave for `KeysOf::Space`. An envelope that does not open is passed over: it is for a
    /// group, or somebody has damaged it, and then the key is missing.
    #[must_use]
    pub fn open(
        list: &SpaceState,
        team: &TeamState,
        person: &OpensWith,
        wraps: &[WrappedKey],
        now: Stamp,
    ) -> SpaceKeys {
        let space = list.id();
        let policy = Policy::strongest().at(now.as_secs());
        let signers = Known { team };
        let mut keys = SpaceKeys {
            space,
            newest: list.key_epoch(),
            first: first_for(list, &person.member),
            opened: BTreeMap::new(),
            wrong: BTreeMap::new(),
        };
        let of_the_space = wraps
            .iter()
            .filter(|wrap| wrap.of == KeyOf::Space { space });
        let mut links = BTreeMap::new();
        for wrap in of_the_space {
            let Ok(envelope) = StrongEnvelope::from_bytes(&policy, wrap.envelope.as_bytes()) else {
                continue;
            };
            match wrap.kind {
                WrapKind::Older => {
                    links.insert(wrap.epoch, envelope);
                }
                WrapKind::SpaceKey => {
                    let Some(mine) = person.find(&wrap.recipient) else {
                        continue;
                    };
                    let opened = open_space_key(
                        &policy,
                        &envelope,
                        &space,
                        wrap.epoch,
                        mine.kem_secret(),
                        &signers,
                        VerifyAt::Now,
                    );
                    if let Ok(key) = opened {
                        keys.keep(list, key, *envelope.signer());
                    }
                }
                WrapKind::MemberKey
                | WrapKind::GroupKey
                | WrapKind::Escrow
                | WrapKind::Names
                | WrapKind::Recovery
                | WrapKind::RequestAddress => {}
            }
        }
        // Each key opens the envelope of the one before it.
        for (epoch, link) in links.iter().rev() {
            if keys.opened.contains_key(epoch) {
                continue;
            }
            let newer = epoch.next().and_then(|newer| keys.opened.get(&newer));
            let older = newer.map(|newer| {
                chain_open_link(&policy, newer, link, &space, &signers, VerifyAt::Now)
            });
            if let Some(Ok(key)) = older {
                keys.keep(list, key, *link.signer());
            }
        }
        keys
    }

    /// Keeps the key when it is the one that the list names.
    fn keep(&mut self, list: &SpaceState, key: SpaceKey, by: DeviceId) {
        let epoch = key.epoch;
        match list.commitment(epoch) {
            Some(named) if named.key_id == key.key_id() => {
                self.wrong.remove(&epoch);
                self.opened.insert(epoch, key);
            }
            Some(_) if !self.opened.contains_key(&epoch) => {
                self.wrong.insert(epoch, by);
            }
            // The right one is here already, or no entry names this number.
            Some(_) | None => {}
        }
    }

    #[must_use]
    pub const fn space(&self) -> SpaceId {
        self.space
    }

    /// The newest key that the list names. Whatever is new is sealed with it, and with no other: somebody who was taken
    /// out still has the one before it.
    ///
    /// # Errors
    ///
    /// See [`NoSpaceKey`]. Then nothing is written into the space.
    pub fn newest(&self) -> Result<&SpaceKey, NoSpaceKey> {
        let epoch = self.newest.ok_or(NoSpaceKey::NoneNamed)?;
        self.opened
            .get(&epoch)
            .ok_or_else(|| match self.wrong.get(&epoch) {
                Some(by) => NoSpaceKey::WrongInside { epoch, by: *by },
                None => NoSpaceKey::NotGiven { epoch },
            })
    }

    /// The key with this number. [`Read::NotThere`]: the list names none, or it is from before the time of this person
    /// and the space does not show him that. [`Read::NotKnown`]: he gets it, and it is not here yet.
    #[must_use]
    pub fn numbered(&self, epoch: Epoch) -> Read<&SpaceKey> {
        if let Some(key) = self.opened.get(&epoch) {
            return Read::Known(key);
        }
        let is_named = self.newest.is_some_and(|newest| epoch <= newest);
        let was_before = self.first.is_some_and(|first| epoch < first);
        if is_named && !was_before {
            Read::NotKnown(Why::NoAnswer)
        } else {
            Read::NotThere
        }
    }

    /// The oldest key that this device still needs, for the next question. `None`: it has every one.
    #[must_use]
    pub fn missing_from(&self) -> Option<Epoch> {
        let newest = self.newest?;
        let mut epoch = self.first.unwrap_or(Epoch::FIRST);
        while epoch <= newest {
            if !self.opened.contains_key(&epoch) {
                return Some(epoch);
            }
            epoch = epoch.next()?;
        }
        None
    }
}

impl fmt::Debug for SpaceKeys {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "SpaceKeys({}, {} keys, ***)",
            self.space,
            self.opened.len()
        )
    }
}

/// The oldest key that this person gets by a grant of his own. `None`: he is in the space through a group, and what is
/// missing counts as on its way.
fn first_for(list: &SpaceState, member: &MemberId) -> Option<Epoch> {
    let grant = list.grant(&Grantee::Member(*member))?;
    match grant.source {
        Source::Chain(since) => chain_visible_to(list, since).first(),
        Source::Share(_) => None,
    }
}

/// The keys of a person or of a device as the log has them, for sealing and checking.
pub(super) fn strong_of(keys: &PublicKeys) -> Result<StrongPublic, StrongError> {
    StrongPublic::from_bytes(&keys.columns().to_bytes())
}

/// The earlier keys of a person, the newest of them first, opened one after the other: each lies in an envelope for the
/// one after it. It ends at the first that did not come or is not the one of the log. What is sealed to a key before
/// that one stays closed until somebody of the space seals it to the newest.
///
/// Example: Anna's phone was stolen, and she has new keys since. The key of the space "Plans" is still sealed to her
/// first one.
pub(super) fn older_keys(
    log: &TeamLog,
    member: &MemberId,
    newest: &KeyBundle,
    wraps: &[WrappedKey],
    now: Stamp,
) -> Vec<KeyBundle> {
    let policy = Policy::strongest().at(now.as_secs());
    let team = log.at(now);
    let signers = Known { team: &team };
    let mut keys: Vec<KeyBundle> = Vec::new();
    // The first in this list is the newest, which is open already.
    for named in log.keys_of(member).into_iter().rev().skip(1) {
        let link = wraps.iter().find(|wrap| {
            wrap.kind == WrapKind::Older
                && wrap.epoch == named.epoch
                && wrap.of == KeyOf::Member { member: *member }
        });
        let link = link.map(|wrap| StrongEnvelope::from_bytes(&policy, wrap.envelope.as_bytes()));
        let Some(Ok(link)) = link else {
            break;
        };
        let newer = keys.last().unwrap_or(newest);
        match open_older(
            &policy,
            &link,
            newer,
            member,
            &named,
            &signers,
            VerifyAt::Now,
        ) {
            Ok(key) => keys.push(key),
            Err(_not_the_one_of_the_log) => break,
        }
    }
    keys
}

/// The keys of all devices that the team ever had. The question is only who sealed something, never whether it counts:
/// that is decided by the id of the key.
struct Known<'a> {
    team: &'a TeamState,
}

impl StrongDirectory for Known<'_> {
    fn verify_keys(&self, device: &DeviceId, _at: VerifyAt) -> Result<VerifyKeys, DirectoryError> {
        let device = self.team.device(device).ok_or(DirectoryError::Unknown)?;
        let keys = strong_of(&device.keys).map_err(|_| DirectoryError::Unavailable)?;
        Ok(keys.verify)
    }
}
