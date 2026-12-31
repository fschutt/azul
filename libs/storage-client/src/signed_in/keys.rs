//! The keys of a space, opened on this device.
//!
//! The signed member list says how many keys a space had, and which one has which number: it names the id of each. So
//! an envelope from a server is no matter of trust. The key inside is the right one or it is not.
//!
//! Who sealed it is asked only to name somebody when the key is wrong. Example: Ben's laptop sealed the key of "Plans"
//! to Anna and was taken out a year later. Anna still opens the envelope.

use std::{
    collections::{BTreeMap, BTreeSet},
    fmt,
    iter::successors,
};

use azlin_groupkeys::KeyRing;
use azlin_keys::strong::{
    person::open_person_keys,
    space::{open_space_keys, KeyWrap, NamedSpaceKey, Opened, SpaceKey, WrapName},
    Fault, KeyBundle, KeyError, StrongError, StrongKeys, StrongPublic,
};
use azlin_known::{Read, Why};
use azlin_seams::{DeviceId, Epoch, KeyId, MemberId, SpaceId, Stamp};
use azlin_spaces::{chain_visible_to, Grantee, Source, SpaceState};
use azlin_teamlog::PublicKeys;
use azlin_wire::verbs::{KeyOf, WrappedKey};
use azul_crypto::{kem::KemSecret, policy::Policy};

use crate::{enroll::wraps_of, new_keys::Damaged};

use super::team::TeamLog;

/// The keys of a person with which envelopes of a space are opened, the newest first. An older one is needed as long as
/// nobody has sealed the key of the space to the newer one.
///
/// Whoever is in a space through a group opens it with the key of that group. Example: "Plans" is shared with "Sales",
/// and Ben is in "Sales". The key of "Plans" is sealed to the key of "Sales", and that one is sealed to Ben.
pub struct OpensWith {
    member: MemberId,
    keys: Vec<StrongKeys>,
    groups: KeyRing,
    /// Envelopes for the person with keys of groups.
    damaged: Vec<Damaged>,
}

impl OpensWith {
    /// `keys` are those that [`read_person`](super::read_person) gave. The keys of the groups come in with
    /// [`read_groups`](crate::new_keys::read_groups).
    ///
    /// # Errors
    ///
    /// The seeds make no keys. That does not happen with seeds that were drawn.
    pub fn new<'a>(
        member: MemberId,
        keys: impl IntoIterator<Item = &'a KeyBundle>,
    ) -> Result<OpensWith, StrongError> {
        let keys = keys.into_iter().map(StrongKeys::from_bundle);
        Ok(OpensWith {
            member,
            keys: keys.collect::<Result<_, StrongError>>()?,
            groups: KeyRing::new(),
            damaged: Vec::new(),
        })
    }

    /// The same person with the keys of her groups, and with the envelopes that gave none.
    pub(crate) fn with_groups(self, groups: KeyRing, damaged: Vec<Damaged>) -> OpensWith {
        OpensWith {
            groups,
            damaged,
            ..self
        }
    }

    /// The envelopes with keys of groups that are for this person and give no key. [`keep_groups`] tells the servers.
    ///
    /// [`keep_groups`]: crate::new_keys::keep_groups
    #[must_use]
    pub fn damaged(&self) -> &[Damaged] {
        &self.damaged
    }

    pub(crate) const fn member(&self) -> MemberId {
        self.member
    }

    pub(crate) const fn groups(&self) -> &KeyRing {
        &self.groups
    }

    /// The keys of the person alone.
    pub(crate) fn own_secrets(&self) -> Vec<&KemSecret> {
        self.keys.iter().map(StrongKeys::kem_secret).collect()
    }

    /// The ids of the keys of the person alone.
    pub(crate) fn own_ids(&self) -> Vec<KeyId> {
        ids_of(&self.own_secrets())
    }
}

/// The ids to which something is sealed that these keys open.
fn ids_of(secrets: &[&KemSecret]) -> Vec<KeyId> {
    let public = secrets.iter().filter_map(|secret| secret.public().ok());
    public.map(|public| KeyId::of_kem(&public)).collect()
}

impl fmt::Debug for OpensWith {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "OpensWith({}, {} keys, {} of groups, ***)",
            self.member,
            self.keys.len(),
            self.groups.len()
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
    damaged: Vec<Damaged>,
    /// The links that came: the number of an older key, and the id of the later one that opens it.
    links: BTreeSet<WrapName>,
    /// The older keys that are here although their links are rubbish.
    unlinked: BTreeSet<Epoch>,
}

impl SpaceKeys {
    /// Opens what `space_key_get` gave for `KeysOf::Space`. An envelope that does not open is passed over: it is for
    /// somebody else, or somebody has damaged it, and then the key is missing.
    ///
    /// # Errors
    ///
    /// The person has a key that is none. That does not happen with keys that the log names.
    pub fn open(
        list: &SpaceState,
        person: &OpensWith,
        wraps: &[WrappedKey],
        now: Stamp,
    ) -> Result<SpaceKeys, StrongError> {
        let space = list.id();
        let newest = list.key_epoch();
        let policy = Policy::strongest().at(now.as_secs());
        let numbers = successors(Some(Epoch::FIRST), |epoch| epoch.next());
        let named = numbers
            .take_while(|epoch| newest.is_some_and(|newest| *epoch <= newest))
            .filter_map(|epoch| {
                let id = list.commitment(epoch)?.key_id;
                Some(NamedSpaceKey { space, epoch, id })
            });
        let named: Vec<NamedSpaceKey> = named.collect();
        let of = KeyOf::Space { space };
        let stored = wraps_of(&policy, wraps, &of);
        let mut mine = person.own_secrets();
        mine.extend(person.groups.secrets());
        let opened = open_space_keys(&policy, &named, &stored, &mine)?;
        // Whose device it was that sealed another key, when nobody has sealed the right one.
        let wrong = opened.failed.iter().filter(|failed| {
            failed.why == StrongError::Key(KeyError::BundleMismatch)
                && !opened.keys.contains_key(&failed.name.epoch())
        });
        let wrong = wrong.map(|failed| (failed.name.epoch(), failed.made_by));
        let ids = person.own_ids();
        let damaged = opened.failed.iter();
        let damaged = damaged.filter_map(|failed| Damaged::of_failed(of, failed, &ids));
        Ok(SpaceKeys {
            space,
            newest,
            first: first_for(list, &person.member),
            wrong: wrong.collect(),
            damaged: damaged.collect(),
            unlinked: unlinked(&stored, &opened),
            links: links_of(&stored).collect(),
            opened: opened.keys,
        })
    }

    #[must_use]
    pub const fn space(&self) -> SpaceId {
        self.space
    }

    /// The envelopes that are for this person and give no key of the space. [`keep_space`] tells the servers.
    ///
    /// [`keep_space`]: crate::new_keys::keep_space
    #[must_use]
    pub fn damaged(&self) -> &[Damaged] {
        &self.damaged
    }

    /// The older keys that this device has and that nobody else gets through a link.
    /// [`JustRead::older_keys_again`](crate::new_keys::JustRead::older_keys_again) seals them again.
    pub(crate) fn unlinked(&self) -> impl Iterator<Item = &SpaceKey> {
        let epochs = self.unlinked.iter();
        epochs.filter_map(|epoch| self.opened.get(epoch))
    }

    /// The links that the servers have, good and bad ones.
    pub(crate) const fn links(&self) -> &BTreeSet<WrapName> {
        &self.links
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

fn links_of(stored: &[KeyWrap]) -> impl Iterator<Item = WrapName> + '_ {
    stored.iter().filter_map(|wrap| match wrap.name {
        WrapName::Older { .. } => Some(wrap.name),
        WrapName::Key { .. } => None,
    })
}

/// The older keys that were opened, although every link that came for them is rubbish. A link that this device could not try,
/// because it does not have the later key, may be good.
fn unlinked(stored: &[KeyWrap], opened: &Opened<SpaceKey>) -> BTreeSet<Epoch> {
    let failed = opened.failed.iter();
    let rubbish = failed.filter(|failed| failed.why.fault() == Fault::Envelope);
    let rubbish: BTreeSet<WrapName> = rubbish.map(|failed| failed.name).collect();
    let (bad, good): (Vec<WrapName>, Vec<WrapName>) =
        links_of(stored).partition(|link| rubbish.contains(link));
    let good: BTreeSet<Epoch> = good.iter().map(WrapName::epoch).collect();
    let bad = bad.iter().map(WrapName::epoch);
    bad.filter(|epoch| opened.keys.contains_key(epoch) && !good.contains(epoch))
        .collect()
}

/// The oldest key that this person gets by a grant of his own. `None`: he is in the space through a group, and what is
/// missing counts as on its way.
fn first_for(list: &SpaceState, member: &MemberId) -> Option<Epoch> {
    let of_him = list.grants().find(|grant| match grant.grantee {
        // The second one is a guest from another account.
        Grantee::Member(of)
        | Grantee::External {
            account: _,
            member: of,
        } => of == *member,
        Grantee::Group(_) | Grantee::Capability(_) => false,
    });
    match of_him?.source {
        Source::Chain(since) => chain_visible_to(list, since).first(),
        Source::Share(_) => None,
    }
}

/// The keys of a person or of a device as the log has them, for sealing and checking.
pub(super) fn strong_of(keys: &PublicKeys) -> Result<StrongPublic, StrongError> {
    StrongPublic::from_bytes(&keys.columns().to_bytes())
}

/// What a device opened of the keys of its person.
pub(crate) struct PersonKeys {
    /// The newest first.
    pub(crate) keys: Vec<KeyBundle>,
    /// The envelopes for this device or this person that give no key.
    pub(super) damaged: Vec<Damaged>,
}

/// Every key of a person that `mine` opens, the newest first. `mine` is the secret of a device of hers or of a way back. Each key
/// opens the one before it, so whoever opens the newest has all of them. One that did not come, or that is not the one of the log, is left out. What is sealed to it stays closed until
/// somebody of the space seals it to the newest.
///
/// Example: Anna's phone was stolen, and she has new keys since. The key of the space "Plans" is still sealed to her
/// first one.
pub(crate) fn keys_of_person(
    log: &TeamLog,
    member: &MemberId,
    mine: &KemSecret,
    wraps: &[WrappedKey],
    now: Stamp,
) -> Result<PersonKeys, StrongError> {
    let policy = Policy::strongest().at(now.as_secs());
    let named = log.keys_of(member);
    let of = KeyOf::Member { member: *member };
    let stored = wraps_of(&policy, wraps, &of);
    let mine = [mine];
    let opened = open_person_keys(&policy, member, &named, &stored, &mine)?;
    let mut ids = ids_of(&mine);
    ids.extend(named.iter().map(|named| KeyId::of_kem(&named.keys.kem)));
    let damaged = opened.failed.iter();
    let damaged = damaged.filter_map(|failed| Damaged::of_failed(of, failed, &ids));
    Ok(PersonKeys {
        damaged: damaged.collect(),
        keys: opened.keys.into_values().rev().collect(),
    })
}
