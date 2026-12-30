//! The wrapped keys that come with a change of the team log, and the ones that may go afterwards.
//!
//! The registry cannot open a wrap, so it cannot see whether the right key is in it. What it can see it checks: whose key it is, which
//! number the key has, and for whom it is meant. A wrap is taken when
//!
//! - it belongs to an entry of the same change. Example: Anna lets her new phone in and sends her key, wrapped to the phone;
//! - it is the newest key, or the link from the newest one to the one before;
//! - the one for whom it is meant has a claim to the key now, and `recipient` is his newest key;
//! - what stands on its outside is this key and no other ([`context`]), and the device has sealed it that signed the change.
//!
//! Who has a claim says the library of the log ([`KeysNow`], [`TeamState::person_now`]), the same that the device asks before it wraps. The
//! signatures of the wraps are looked at before the group hears of the change ([`door`](super::door)).
//!
//! A wrap that lies there is never replaced. The ones for a device that is out and for a way back that was replaced go, as soon as everybody
//! else has the next key: which ones those are says `azlin_keys::strong::person::may_go`. The wraps for a device or a way that still stands
//! stay, of every key, and so does each older key that is sealed to a later one.

use std::collections::btree_map::{BTreeMap, Entry};
use std::collections::BTreeSet;

use azlin_keys::strong::person::{check_nobody_left_out, may_go, LeftOut, MayGo, WrapName};
use azlin_keys::{Epoch, KeyId};
use azlin_regbase::{AccountId, DeviceId, LeaderTime, MemberId, SealPublic, UserGroupId};
use azlin_seams::{Hash48, MemberKind};
use azlin_teamlog::{
    note_hash, KeysNow, NewestKey, NoPersonKeys, Op, PublicKeys, SealsTo, TeamState,
};
use azlin_wire::values::{SealedNote, Setting};
use azlin_wire::verbs::{TeamChange, WrapKind, WrapPlace};

use super::outside::context;
use super::rows::{broken, NotTaken, Rows};
use crate::damaged::Called;
use crate::dispatch::spaces::sealed::outside;
use crate::error::StoreError;
use crate::space_rows::Further;
use crate::store::RegistryRead;
use crate::team_rows::{each_team_row, TeamKey, TeamKeyOf, TeamRowKey};

closed_enum! {
    /// Why the wrapped keys of a change are not taken. The change is refused with them.
    KeyRefused, "refusal of a wrapped key", {
        /// It is no key of the team. The key of a space comes with an entry of the space.
        NotOfTheTeam = 1 => "key_not_of_the_team",
        /// No entry of the change says anything about this key.
        NoEntry = 2 => "key_without_an_entry",
        /// It has not the number of the newest key.
        NotNewest = 3 => "key_not_newest",
        /// The key is due, so nobody wraps it any more. Example: somebody was taken out of the group and knows it.
        Due = 4 => "key_due",
        /// It is meant for somebody who has no claim to it, or for an old key of his.
        NoClaim = 5 => "key_for_nobody",
        /// It says something else on its outside than the change does. Example: it says "key 1 of Anna", and it came as key 2.
        SaysAnother = 6 => "key_says_another",
        /// The public keys of the person in the log cannot be used. Example: his paper and his contacts have the same key.
        Unusable = 7 => "keys_of_the_person_unusable",
        /// There is a note for a new device, and no entry has its hash.
        NoteWithoutHash = 8 => "note_without_a_hash",
        /// An entry has the hash of a note, and there is no note.
        HashWithoutNote = 9 => "hash_without_a_note",
        /// The note is not the one whose hash the entry has.
        OtherNote = 10 => "another_note",
    }
}

/// Why the wraps of a change end it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum NotKept {
    Refused(KeyRefused),
    /// Nobody has sealed the key of this member for one who needs it.
    LeftOut {
        member: MemberId,
        place: WrapPlace,
    },
    Failed(NotTaken),
}

impl From<KeyRefused> for NotKept {
    fn from(why: KeyRefused) -> NotKept {
        NotKept::Refused(why)
    }
}

impl From<StoreError> for NotKept {
    fn from(why: StoreError) -> NotKept {
        NotKept::Failed(why.into())
    }
}

/// What the entries of a change are about, as far as keys go.
struct About<'c> {
    ops: &'c [Op],
}

impl About<'_> {
    /// Somebody new, a new device, a new key, new ways back, or that the admins may open his files from now on.
    fn person(&self, id: &MemberId) -> bool {
        self.ops.iter().any(|op| match op {
            Op::Genesis { owner, .. } => owner == id,
            Op::MemberJoin { member, .. }
            | Op::MemberRekey { member, .. }
            | Op::DeviceAdd { member, .. }
            | Op::RecoverySet { member, .. }
            | Op::MemberManaged { member, .. } => member == id,
            _ => false,
        })
    }

    /// A new key for a group, or somebody who comes into it. A group that moves gets the key of the one above it.
    fn group(&self, id: &UserGroupId) -> bool {
        self.ops.iter().any(|op| match op {
            Op::GroupRekey { group, .. }
            | Op::GroupMember {
                group,
                present: true,
                ..
            } => group == id,
            Op::GroupMove { new_parent, .. } => new_parent == id,
            _ => false,
        })
    }

    /// Whoever opens the account with this change.
    fn first_owner(&self) -> Option<MemberId> {
        self.ops.iter().find_map(|op| match op {
            Op::Genesis { owner, .. } => Some(*owner),
            _ => None,
        })
    }

    fn new_key_of_person(&self, id: &MemberId) -> bool {
        let new = |op: &Op| matches!(op, Op::MemberRekey { member, .. } if member == id);
        self.ops.iter().any(new)
    }

    /// Whose newest key, or whose ways back, are new. All of his devices and ways need a wrap.
    fn has_to_be_complete(&self) -> BTreeSet<MemberId> {
        let mut all = BTreeSet::new();
        for op in self.ops {
            match op {
                Op::Genesis { owner, .. } => all.insert(*owner),
                Op::MemberJoin { member, .. }
                | Op::MemberRekey { member, .. }
                | Op::RecoverySet { member, .. } => all.insert(*member),
                _ => continue,
            };
        }
        all
    }
}

pub(super) fn id_of(keys: &PublicKeys) -> KeyId {
    KeyId::of_sealing(keys.columns().suite(), keys.columns().kem_pub())
}

pub(super) fn id_of_group_key(key: &SealPublic) -> KeyId {
    KeyId::of_sealing(key.suite(), key.keys())
}

/// The state after the change, with the answers that more than one wrap needs.
struct Claims<'s> {
    state: &'s TeamState,
    now: LeaderTime,
    keys: KeysNow<'s>,
    /// For each group that came up: the newest keys of all who get its key.
    groups: BTreeMap<UserGroupId, BTreeMap<KeyId, SealsTo>>,
}

impl<'s> Claims<'s> {
    fn new(state: &'s TeamState, now: LeaderTime) -> Result<Claims<'s>, NotTaken> {
        let keys = state
            .keys_now(now)
            .map_err(|_| broken("team_log_state_without_its_past"))?;
        Ok(Claims {
            state,
            now,
            keys,
            groups: BTreeMap::new(),
        })
    }

    /// Whether the wrap may lie there.
    fn check(
        &mut self,
        about: &About<'_>,
        of: TeamKeyOf,
        place: &WrapPlace,
    ) -> Result<(), KeyRefused> {
        match (of, place.kind) {
            (TeamKeyOf::Member(member), kind) => self.of_person(about, &member, kind, place),
            (TeamKeyOf::Group(group), WrapKind::GroupKey) => self.of_group(about, group, place),
            (TeamKeyOf::Names, WrapKind::Names) => {
                if place.epoch != Epoch::FIRST {
                    return Err(KeyRefused::NotNewest);
                }
                let mut persons = self.keys.receivers_of_names().filter(|id| about.person(id));
                let is_his = |member: MemberId| {
                    self.newest(SealsTo::Member(member)) == Some(place.recipient)
                };
                if persons.any(is_his) {
                    Ok(())
                } else {
                    Err(KeyRefused::NoClaim)
                }
            }
            (
                TeamKeyOf::Group(_),
                WrapKind::MemberKey
                | WrapKind::SpaceKey
                | WrapKind::Escrow
                | WrapKind::Older
                | WrapKind::Names
                | WrapKind::Recovery
                | WrapKind::RequestAddress,
            )
            | (
                TeamKeyOf::Names,
                WrapKind::MemberKey
                | WrapKind::GroupKey
                | WrapKind::SpaceKey
                | WrapKind::Escrow
                | WrapKind::Older
                | WrapKind::Recovery
                | WrapKind::RequestAddress,
            ) => Err(KeyRefused::NotOfTheTeam),
        }
    }

    fn newest(&self, whom: SealsTo) -> Option<KeyId> {
        match self.keys.of(whom) {
            NewestKey::Good { id } => Some(id),
            NewestKey::Due | NewestKey::NoneYet | NewestKey::Nobody => None,
        }
    }

    fn of_person(
        &self,
        about: &About<'_>,
        id: &MemberId,
        kind: WrapKind,
        place: &WrapPlace,
    ) -> Result<(), KeyRefused> {
        if !about.person(id) {
            return Err(KeyRefused::NoEntry);
        }
        let member = self.state.member(id).ok_or(KeyRefused::NoEntry)?;
        let keys = member.keys.as_ref().ok_or(KeyRefused::NotNewest)?;
        let newest = place.epoch == member.key_epoch;
        let claim = match kind {
            // A device that waits is none of her devices yet. On the day on which it counts another one wraps the key to it, with
            // `keys_add`.
            WrapKind::MemberKey if newest => self
                .state
                .devices_of(id)
                .filter(|device| device.state.is_active_at(self.now))
                .any(|device| id_of(&device.keys) == place.recipient),
            WrapKind::Recovery if newest => self
                .state
                .ways_of(id)
                .iter()
                .flat_map(|set| set.ways.values())
                .any(|way| id_of_group_key(&way.seal) == place.recipient),
            WrapKind::Escrow if newest => {
                let escrow = self.state.escrow_pub().map(id_of_group_key);
                member.managed && escrow == Some(place.recipient)
            }
            WrapKind::MemberKey | WrapKind::Recovery | WrapKind::Escrow => {
                return Err(KeyRefused::NotNewest);
            }
            WrapKind::Older => {
                if !about.new_key_of_person(id) {
                    return Err(KeyRefused::NoEntry);
                }
                return link(place, member.key_epoch, id_of(keys));
            }
            WrapKind::GroupKey
            | WrapKind::SpaceKey
            | WrapKind::Names
            | WrapKind::RequestAddress => return Err(KeyRefused::NotOfTheTeam),
        };
        if claim {
            Ok(())
        } else {
            Err(KeyRefused::NoClaim)
        }
    }

    fn of_group(
        &mut self,
        about: &About<'_>,
        group: UserGroupId,
        place: &WrapPlace,
    ) -> Result<(), KeyRefused> {
        match self.keys.of(SealsTo::Group(group)) {
            NewestKey::Good { .. } => {}
            NewestKey::Due => return Err(KeyRefused::Due),
            NewestKey::NoneYet | NewestKey::Nobody => return Err(KeyRefused::NotNewest),
        }
        let newest = self.state.group_key(&group).map(|key| key.epoch);
        if newest != Some(place.epoch) {
            return Err(KeyRefused::NotNewest);
        }
        let receivers = match self.groups.entry(group) {
            Entry::Occupied(there) => there.into_mut(),
            Entry::Vacant(free) => {
                let all = self.keys.receivers_of_group(&group).into_iter();
                let with_key = all.filter_map(|whom| match self.keys.of(whom) {
                    NewestKey::Good { id } => Some((id, whom)),
                    NewestKey::Due | NewestKey::NoneYet | NewestKey::Nobody => None,
                });
                free.insert(with_key.collect())
            }
        };
        let whom = receivers.get(&place.recipient).ok_or(KeyRefused::NoClaim)?;
        // The device that makes a new key for its person wraps the keys of her groups to it in the same change.
        let in_the_change = match whom {
            SealsTo::Member(member) => about.group(&group) || about.person(member),
            SealsTo::Group(_) => about.group(&group),
        };
        if in_the_change {
            Ok(())
        } else {
            Err(KeyRefused::NoEntry)
        }
    }

    /// Where the wrap would lie that is not there. `None`: the log has no key for the one who is left out.
    fn missing(&self, id: &MemberId, epoch: Epoch, who: &LeftOut) -> Option<WrapPlace> {
        let (kind, recipient) = match who {
            LeftOut::Device(device) => {
                let row = self.state.device(device)?;
                (WrapKind::MemberKey, id_of(&row.keys))
            }
            LeftOut::Way { set, way } => {
                let sets = self.state.ways_of(id);
                let set = sets.iter().find(|there| there.number.get() == set.0)?;
                (
                    WrapKind::Recovery,
                    id_of_group_key(&set.ways.get(way)?.seal),
                )
            }
            LeftOut::Company => (WrapKind::Escrow, id_of_group_key(self.state.escrow_pub()?)),
        };
        Some(WrapPlace {
            epoch,
            kind,
            recipient,
        })
    }

    /// Whether the key of the names comes with the account. The account has one for life, and at this time only the first device has it. When
    /// it keeps the key for itself and is stolen, nobody ever sees a name in this account.
    fn check_names(
        &self,
        seen: &impl RegistryRead,
        account: &AccountId,
        owner: &MemberId,
    ) -> Result<(), NotKept> {
        let recipient = self.newest(SealsTo::Member(*owner));
        let place = WrapPlace {
            epoch: Epoch::FIRST,
            kind: WrapKind::Names,
            recipient: recipient.ok_or(KeyRefused::Unusable)?,
        };
        let of = TeamKeyOf::Names;
        match seen.team_row(account, &TeamRowKey::Key { of, place })? {
            Some(_) => Ok(()),
            None => Err(NotKept::LeftOut {
                member: *owner,
                place,
            }),
        }
    }

    /// Whether everybody who opens this person's newest key has a wrap of it. When the company may open his files on the day on which he
    /// leaves, that is the company as well: an app that forgets its wrap would leave it with nothing, and nobody would hear of it before.
    fn check_complete(&self, id: &MemberId, stored: &Stored) -> Result<(), NotKept> {
        let member = self.state.member(id).ok_or(KeyRefused::Unusable)?;
        let names: BTreeSet<WrapName> = stored.keys().copied().collect();
        let epoch = member.key_epoch;
        let left_out = match member.kind {
            MemberKind::Person => {
                let person = self.state.person_now(id, self.now);
                let person = person.map_err(|_| KeyRefused::Unusable)?;
                match check_nobody_left_out(&person, &names) {
                    Ok(()) => return Ok(()),
                    Err(who) => self.missing(id, epoch, &who),
                }
            }
            // An app has no paper and no friends. Its devices need the key all the same.
            MemberKind::App => {
                let devices = self.state.devices_of(id);
                let active = devices.filter(|device| device.state.is_active_at(self.now));
                let mut places = active.map(|device| WrapPlace {
                    epoch,
                    kind: WrapKind::MemberKey,
                    recipient: id_of(&device.keys),
                });
                let none_there = |place: &WrapPlace| {
                    let to = place.recipient;
                    !names.contains(&WrapName::Key { epoch, to })
                };
                match places.find(none_there) {
                    None => return Ok(()),
                    there => there,
                }
            }
        };
        Err(match left_out {
            Some(place) => NotKept::LeftOut { member: *id, place },
            None => KeyRefused::Unusable.into(),
        })
    }
}

/// The key before the newest one, wrapped to the newest one.
fn link(place: &WrapPlace, newest: Epoch, key: KeyId) -> Result<(), KeyRefused> {
    if newest.prev() != Some(place.epoch) {
        Err(KeyRefused::NotNewest)
    } else if place.recipient != key {
        Err(KeyRefused::NoClaim)
    } else {
        Ok(())
    }
}

/// The wraps of a person's key, by the names that `azlin_keys` has for them.
type Stored = BTreeMap<WrapName, Vec<TeamRowKey>>;

fn stored_of(
    seen: &impl RegistryRead,
    account: &AccountId,
    member: &MemberId,
) -> Result<Stored, StoreError> {
    let of = TeamKeyOf::Member(*member);
    let mut stored = Stored::new();
    let first = TeamRowKey::first_wrap(of, Epoch::FIRST);
    each_team_row(seen, account, first, |row| {
        let key = row.key();
        let TeamRowKey::Key { of: whose, place } = key else {
            return Ok::<Further, StoreError>(Further::Enough);
        };
        if whose != of {
            return Ok(Further::Enough);
        }
        let name = match place.kind {
            WrapKind::MemberKey | WrapKind::Recovery | WrapKind::Escrow => WrapName::Key {
                epoch: place.epoch,
                to: place.recipient,
            },
            WrapKind::Older => WrapName::Older {
                epoch: place.epoch,
                to: place.recipient,
            },
            WrapKind::GroupKey
            | WrapKind::SpaceKey
            | WrapKind::Names
            | WrapKind::RequestAddress => return Ok(Further::Yes),
        };
        stored.entry(name).or_default().push(key);
        Ok(Further::Yes)
    })?;
    Ok(stored)
}

/// Checks the wraps of a change and writes them. `ops` are the orders of its entries, `sealer` is the device that has sealed the wraps, and
/// `state` is the state after all entries.
pub(super) fn take<V: RegistryRead>(
    rows: &mut Rows<'_, V>,
    change: &TeamChange,
    ops: &[Op],
    sealer: Option<DeviceId>,
    state: &TeamState,
    now: LeaderTime,
) -> Result<(), NotKept> {
    let about = About { ops };
    let complete = about.has_to_be_complete();
    let wraps = change.keys.as_slice();
    if wraps.is_empty() && complete.is_empty() {
        return Ok(());
    }
    let mut claims = Claims::new(state, now).map_err(NotKept::Failed)?;
    for wrap in wraps {
        let of = TeamKeyOf::try_from(wrap.of).map_err(|_| KeyRefused::NotOfTheTeam)?;
        let place = wrap.place();
        claims.check(&about, of, &place)?;
        let says_it = context(state, wrap)
            .zip(sealer)
            .is_some_and(|(context, sealer)| outside(&sealer, wrap, &context).is_ok());
        if !says_it {
            return Err(KeyRefused::SaysAnother.into());
        }
        let there = rows
            .seen()
            .team_row(&rows.account(), &TeamRowKey::Key { of, place })?;
        if there.is_none() {
            rows.key(TeamKey {
                of,
                place,
                envelope: wrap.envelope.clone(),
                called: Called::Never,
            });
        }
    }
    for member in &complete {
        let stored = stored_of(rows.seen(), &rows.account(), member)?;
        claims.check_complete(member, &stored)?;
    }
    if let Some(owner) = about.first_owner() {
        claims.check_names(rows.seen(), &rows.account(), &owner)?;
    }
    Ok(())
}

/// The note for a new device. Anybody can seal something to a public key, so the entry that lets the device in has the hash of it.
pub(super) fn note(
    change: &TeamChange,
    ops: &[Op],
) -> Result<Option<(DeviceId, SealedNote)>, KeyRefused> {
    let hashes = ops.iter().filter_map(|op| match op {
        Op::DeviceAdd {
            device,
            note: Some(hash),
            ..
        } => Some((*device, *hash)),
        _ => None,
    });
    let hashes: Vec<(DeviceId, Hash48)> = hashes.collect();
    match (hashes.as_slice(), &change.note) {
        ([], Setting::Unset) => Ok(None),
        ([], Setting::Is(_)) => Err(KeyRefused::NoteWithoutHash),
        ([_, ..], Setting::Unset) => Err(KeyRefused::HashWithoutNote),
        ([(device, hash)], Setting::Is(note)) if note_hash(note.as_bytes()) == *hash => {
            Ok(Some((*device, note.clone())))
        }
        // One change has one note, so a second device with a hash would wait for a note that nobody sends.
        ([_, ..], Setting::Is(_)) => Err(KeyRefused::OtherNote),
    }
}

/// Whether a wrap is the one for the recovery key of the company, also for a key that the company has replaced since.
fn is_for_the_company(key: &TeamRowKey) -> bool {
    matches!(key, TeamRowKey::Key { place, .. } if place.kind == WrapKind::Escrow)
}

/// Takes the wraps away that nobody needs any more, for everybody whose keys, devices or ways back have changed.
///
/// Example: Anna's stolen laptop is out, and her phone has made a new key. As soon as the phone and her paper have the new one, the wraps
/// for the laptop go, and with them what it could still open. Those for the phone and the paper stay, the ones of the old key too: when the
/// new link to it opens nothing, they are the only way to her old files. When a wrap of the new key is missing, everything stays.
pub(super) fn tidy<V: RegistryRead>(
    rows: &mut Rows<'_, V>,
    state: &TeamState,
    now: LeaderTime,
) -> Result<(), StoreError> {
    for member in rows.people() {
        let person = match state.person_now(&member, now) {
            Ok(person) => person,
            // Somebody who was taken out has no ways back any more, and his wraps stay: the admins can still need them for the files
            // that he has left.
            Err(NoPersonKeys::NotIn | NoPersonKeys::NoWayBack | NoPersonKeys::Unusable(_)) => {
                continue
            }
        };
        let stored = stored_of(rows.seen(), &rows.account(), &member)?;
        let names: BTreeSet<WrapName> = stored.keys().copied().collect();
        let old = match may_go(&person, &names) {
            MayGo::These(old) => old,
            MayGo::NotYet(_) => continue,
        };
        for name in old {
            for key in stored.get(&name).into_iter().flatten() {
                // The admins need the one for the company for his files from every time.
                if !is_for_the_company(key) {
                    rows.drop(*key)?;
                }
            }
        }
    }
    Ok(())
}
