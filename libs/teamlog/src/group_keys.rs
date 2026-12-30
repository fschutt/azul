//! The keys of the groups: which one a group has, which one it had at an earlier place, and when it needs a
//! new one (planning/architecture.md section 5.6 "Key rotation" and section 5.9).
//!
//! The key of a space is sealed to the key of a group, and the key of the group to each of its people. So
//! whoever leaves "sales" goes on opening what is sealed to its key, until "sales" has another one.
//!
//! *Example.* Bob is in "sales, Berlin", which lies in "sales". Carol takes him out. From that entry on the
//! keys of both groups are due, and nobody seals anything to them any more. Carol's device makes the new
//! ones, the deepest group first, and names them with two entries `group_rekey`.
//!
//! **Only the log says that a key is due.** A server can delete the envelope with Bob's name on it. The entry
//! that took him out stays, because everything after it hangs on it.
//!
//! **What an entry has seen.** An entry `group_rekey` stands behind everything that its signer had read, so
//! whoever lost something before it is not among the people who got the new key. Only an end day comes without
//! an entry. There the time decides at which the key was made ([`NamedGroupKey::made`]).

use std::collections::{BTreeMap, BTreeSet};

use azlin_seams::{ChainSeq, DeviceId, Epoch, GroupId, MemberId, Stamp};

use crate::ops::NextGroupKey;
use crate::past::{LostBy, NotReadSoFar, Then};
use crate::state::TeamState;

/// A key of a group as the log names it.
///
/// Implements planning/architecture.md section 5.6 (key rotation).
///
/// Caller: `GroupKeyNow::Good`, `TeamState::group_key_at`; the check of an envelope that names a key of a
/// group (KEYS-IN, SPACES-APPLY).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NamedGroupKey {
    /// The key and its number.
    pub key: NextGroupKey,
    /// The place of the entry `group_rekey` that names it.
    pub at: ChainSeq,
    /// The leader's stamp of that entry.
    pub stamp: Stamp,
    /// When the key was made: the time that the signer gave, or the leader's stamp when that is earlier.
    ///
    /// *Example.* Bob's last day ends at midnight. Carol's phone makes a key at 23:50, seals it to Bob too, and
    /// has no network. It sends the entry at 00:10. By the stamp Bob would have been out already, and nobody
    /// would see that he has the key.
    pub made: Stamp,
}

/// All keys that the groups ever had, oldest first. It belongs to the past of the log (`past.rs`) and is no
/// part of the state hash.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct GroupKeys(BTreeMap<GroupId, Vec<NamedGroupKey>>);

impl GroupKeys {
    /// Notes a new key. `said` is the time that the signer gave.
    ///
    /// Caller: `Past::note`.
    pub(crate) fn note(
        &mut self,
        at: ChainSeq,
        stamp: Stamp,
        said: Stamp,
        group: GroupId,
        key: &NextGroupKey,
    ) {
        self.0.entry(group).or_default().push(NamedGroupKey {
            key: key.clone(),
            at,
            stamp,
            made: said.min(stamp),
        });
    }

    fn of(&self, group: &GroupId) -> &[NamedGroupKey] {
        self.0.get(group).map_or(&[], Vec::as_slice)
    }
}

/// How the key of a group stands.
///
/// Implements planning/architecture.md section 5.6 ("When a new key is due").
///
/// Caller: `TeamState::group_keys_now`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GroupKeyNow<'a> {
    /// Everybody who can have it is in the group. Only to such a key something new is sealed.
    Good(&'a NamedGroupKey),
    /// The group needs another key, for these reasons, the first one first. There is at least one.
    Due(Vec<GroupKeyReason>),
    /// Nobody is in the group, so nobody would open what is sealed to it. As soon as somebody comes in, the
    /// answer is one of the other two.
    NobodyIn,
}

/// Why a group needs a key.
///
/// Implements planning/architecture.md section 5.6.
///
/// Caller: `GroupKeyNow::Due`; the window that says why there is a new key.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum GroupKeyReason {
    /// It never had one.
    NoKeyYet,
    /// Somebody who was in the group is out: he left it, he left the account, or his day has come. It counts
    /// also when he is in again, because in between he was not.
    Member {
        /// The first second at which he was out.
        since: Stamp,
        /// Who.
        member: MemberId,
    },
    /// A device of somebody in the group was taken out. Whoever has it can have the key.
    Device {
        /// The leader's stamp of that entry.
        since: Stamp,
        /// Whose device it was.
        member: MemberId,
        /// The device.
        device: DeviceId,
    },
    /// Somebody in the group has other ways back in now. Whoever has the old paper may have his key.
    Ways {
        /// From when on the new ways counted.
        since: Stamp,
        /// Whose ways.
        member: MemberId,
    },
}

/// A group that needs a key.
///
/// Implements planning/architecture.md section 5.6.
///
/// Caller: `TeamState::group_keys_due`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GroupKeyDue {
    /// The group.
    pub group: GroupId,
    /// The number that the new key gets; `None` when the largest number is used up.
    pub next: Option<Epoch>,
    /// Why, the first reason first. There is at least one.
    pub reasons: Vec<GroupKeyReason>,
}

/// Why a key cannot be the next one of a group.
///
/// Caller: `TeamState::check_next_group_key`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum NotTheNextKey {
    /// Its number is not one more than the number of the newest key (or not 1, when there is none).
    Number,
    /// It is the key that the group has.
    SameKey,
}

impl NotTheNextKey {
    pub(crate) const fn words(self) -> &'static str {
        match self {
            NotTheNextKey::Number => "the number of a group's key is one more than the one before",
            NotTheNextKey::SameKey => "the group has this key already",
        }
    }
}

/// How somebody got out of a group.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum When {
    /// With the entry at this place.
    Entry(ChainSeq),
    /// On a day that an earlier entry had named.
    Day,
}

/// Somebody who could have the key of a group and is out.
struct Out {
    group: GroupId,
    when: When,
    since: Stamp,
    reason: GroupKeyReason,
}

impl Out {
    /// Whether whoever made this key could not know it. A day in the same second as the key counts as
    /// unknown: one key more does no harm.
    fn is_after(&self, key: &NamedGroupKey) -> bool {
        match self.when {
            When::Entry(place) => place > key.at,
            When::Day => self.since >= key.made,
        }
    }
}

fn place_before(place: ChainSeq) -> Option<ChainSeq> {
    place.get().checked_sub(1).map(ChainSeq::new)
}

fn a_second_before(time: Stamp) -> Stamp {
    Stamp::from_secs(time.as_secs().saturating_sub(1))
}

/// The groups that a member was in, above and below, if he could act at all. An app is in no group any more
/// after its last day.
fn groups_of(then: &Then<'_>, member: &MemberId, at: Stamp) -> BTreeSet<GroupId> {
    if then.is_active(member, at) {
        then.groups_of(member, at).into_iter().collect()
    } else {
        BTreeSet::new()
    }
}

/// How a key stands when these people are out.
fn stands_with<'a>(key: &'a NamedGroupKey, group: &GroupId, out: &[Out]) -> GroupKeyNow<'a> {
    let of_it = out
        .iter()
        .filter(|out| out.group == *group && out.is_after(key));
    let mut later: Vec<(Stamp, GroupKeyReason)> =
        of_it.map(|out| (out.since, out.reason)).collect();
    later.sort();
    later.dedup();
    if later.is_empty() {
        GroupKeyNow::Good(key)
    } else {
        GroupKeyNow::Due(later.into_iter().map(|(_, reason)| reason).collect())
    }
}

impl TeamState {
    /// How the key of every group stands at `now`. A time before the newest entry counts as the time of that
    /// entry, so a device whose clock is slow does not miss an end day that the log is already past.
    ///
    /// An archived group is no exception: it still opens its spaces.
    ///
    /// # Errors
    ///
    /// [`NotReadSoFar`]: this state does not have the places back to the oldest key, for example because it
    /// began at a checkpoint. That is no answer about the keys, and whoever asks must not take it for "all are
    /// good" or for "there is none yet".
    ///
    /// Implements planning/architecture.md section 5.6 ("When a new key is due").
    ///
    /// Caller: SPACES-APPLY (a new key of a space is refused while the key of a group with a grant there is
    /// due), KEYS-IN and the key agent (to whom something may be sealed).
    pub fn group_keys_now(
        &self,
        now: Stamp,
    ) -> Result<BTreeMap<GroupId, GroupKeyNow<'_>>, NotReadSoFar> {
        let Some(head) = self.head() else {
            return Ok(BTreeMap::new());
        };
        let newest = self.at_place(head.seq)?;
        let now = now.max(newest.stamp());
        let inhabited: BTreeSet<GroupId> = self
            .members()
            .flat_map(|member| groups_of(&newest, &member.id, now))
            .collect();
        let mut keys: BTreeMap<GroupId, &NamedGroupKey> = BTreeMap::new();
        for group in &inhabited {
            if let Some(key) = self.newest_named(group)? {
                keys.insert(*group, key);
            }
        }
        let out = self.out_since(&keys, &newest, now)?;
        let mut all = BTreeMap::new();
        for group in self.groups().iter() {
            let stands = if inhabited.contains(&group.id) {
                match keys.get(&group.id) {
                    None => GroupKeyNow::Due(vec![GroupKeyReason::NoKeyYet]),
                    Some(key) => stands_with(key, &group.id, &out),
                }
            } else {
                GroupKeyNow::NobodyIn
            };
            all.insert(group.id, stands);
        }
        Ok(all)
    }

    /// The groups that need a key at `now`, the deepest first. In this order they are made and named, because
    /// the key of a group is sealed to the keys of the groups in it.
    ///
    /// # Errors
    ///
    /// As [`TeamState::group_keys_now`].
    ///
    /// Implements planning/architecture.md section 5.6.
    ///
    /// Caller: the device of an administrator after it took somebody out, KEYS-IN, the key agent.
    pub fn group_keys_due(&self, now: Stamp) -> Result<Vec<GroupKeyDue>, NotReadSoFar> {
        let mut due = Vec::new();
        for (group, stands) in self.group_keys_now(now)? {
            match stands {
                GroupKeyNow::Due(reasons) => due.push(GroupKeyDue {
                    group,
                    next: self.next_group_key_number(&group),
                    reasons,
                }),
                GroupKeyNow::Good(_) | GroupKeyNow::NobodyIn => {}
            }
        }
        due.sort_by_key(|due| {
            (
                std::cmp::Reverse(self.groups().depth_of(&due.group)),
                due.group,
            )
        });
        Ok(due)
    }

    /// The key that a group had after the entry at `place`; `None` when it had none yet. So a device reads an
    /// envelope of last year and compares its key with the one that the log named then.
    ///
    /// # Errors
    ///
    /// [`NotReadSoFar`]: this state has not come to that place.
    ///
    /// Implements planning/architecture.md section 5.9.
    ///
    /// Caller: KEYS-IN, SPACES-APPLY.
    pub fn group_key_at(
        &self,
        group: &GroupId,
        place: ChainSeq,
    ) -> Result<Option<&NamedGroupKey>, NotReadSoFar> {
        let then = self.at_place(place)?.place();
        let all = self.past.group_keys.of(group);
        let held = all.iter().take_while(|key| key.at <= then).last();
        let first = all.first().map(|key| key.key.epoch);
        match (held, first, self.group_key(group)) {
            (Some(held), _, _) => Ok(Some(held)),
            // The first one came later, or there has not been one.
            (None, Some(Epoch::FIRST), _) | (None, None, None) => Ok(None),
            (None, Some(_), _) | (None, None, Some(_)) => Err(NotReadSoFar {
                asked: ChainSeq::MIN,
            }),
        }
    }

    /// Every key of a group that this state has read, the oldest first. A device opens a wrap only when it holds
    /// one of these.
    ///
    /// A state that began at a checkpoint does not have the oldest ones. What was sealed with such a key stays
    /// closed on that device.
    ///
    /// Implements planning/architecture.md section 5.6.
    ///
    /// Caller: the device that opens the keys of its groups (KEYS-IN).
    pub fn group_keys_of(&self, group: &GroupId) -> &[NamedGroupKey] {
        self.past.group_keys.of(group)
    }

    /// The newest key of a group with its place; `None` when there is none yet.
    fn newest_named(&self, group: &GroupId) -> Result<Option<&NamedGroupKey>, NotReadSoFar> {
        let last = self.past.group_keys.of(group).last();
        match (self.group_key(group), last) {
            (None, _) => Ok(None),
            (Some(newest), Some(named)) if named.key == *newest => Ok(Some(named)),
            // The group has a key, and the entry that named it was not read here.
            (Some(_), _) => Err(NotReadSoFar {
                asked: ChainSeq::MIN,
            }),
        }
    }

    /// The number of the next key of a group; `None` when the largest one is used up.
    fn next_group_key_number(&self, group: &GroupId) -> Option<Epoch> {
        match self.group_key(group) {
            Some(newest) => newest.epoch.next(),
            None => Some(Epoch::FIRST),
        }
    }

    /// Whether this key can be the next one of the group. It reads only what the state hash covers: a
    /// reader who began at a checkpoint and one who read the whole log give the same answer to every entry.
    ///
    /// So a key that the group had long ago is not found here. The device that makes a key draws it fresh, and
    /// an administrator who wanted to hand the old one out could do so without this entry.
    ///
    /// Caller: `admit::group_rekey`, `TeamState::set_group_key`.
    pub(crate) fn check_next_group_key(
        &self,
        group: &GroupId,
        key: &NextGroupKey,
    ) -> Result<(), NotTheNextKey> {
        if self.next_group_key_number(group) != Some(key.epoch) {
            return Err(NotTheNextKey::Number);
        }
        match self.group_key(group) {
            Some(held) if held.public == key.public => Err(NotTheNextKey::SameKey),
            Some(_) | None => Ok(()),
        }
    }

    /// Gives a group its next key; `None`, and the state as it was, when the key does not fit.
    ///
    /// Caller: `apply` (`group_rekey`).
    pub(crate) fn set_group_key(&mut self, group: &GroupId, key: &NextGroupKey) -> Option<()> {
        if !self.groups().contains(group) || self.check_next_group_key(group, key).is_err() {
            return None;
        }
        self.group_keys.insert(*group, key.clone());
        Some(())
    }

    /// Everybody who got out of one of these groups since it has its key: with an entry after it, or on a day
    /// up to `now`.
    fn out_since(
        &self,
        keys: &BTreeMap<GroupId, &NamedGroupKey>,
        newest: &Then<'_>,
        now: Stamp,
    ) -> Result<Vec<Out>, NotReadSoFar> {
        let mut all = Vec::new();
        let Some(oldest) = keys.values().map(|key| key.at).min() else {
            return Ok(all);
        };
        for loss in newest.taken_out_after(oldest) {
            // A loss that touches only groups with a newer key says no more than is known. In a big company
            // that is nearly every one: one old project without a new key does not make each of them count.
            let has_older_key =
                |group: &GroupId| keys.get(group).is_some_and(|key| key.at < loss.at);
            if !loss.groups.iter().any(has_older_key) {
                continue;
            }
            // Before the first entry there was no team.
            let Some(earlier) = place_before(loss.at) else {
                continue;
            };
            let (before, after) = (self.at_place(earlier)?, self.at_place(loss.at)?);
            let since = after.stamp();
            let when = When::Entry(loss.at);
            let mut left = |member: MemberId| {
                let still = groups_of(&after, &member, since);
                let had = groups_of(&before, &member, since).into_iter();
                all.extend(had.filter(|group| !still.contains(group)).map(|group| Out {
                    group,
                    when,
                    since,
                    reason: GroupKeyReason::Member { since, member },
                }));
            };
            match loss.by {
                LostBy::Member(member) | LostBy::InGroups(member) => left(member),
                LostBy::Below(_) => self.members().for_each(|member| left(member.id)),
                // The member goes on with another device and is in the same groups as before.
                LostBy::Device { member, device } => {
                    let had = groups_of(&before, &member, since).into_iter();
                    all.extend(had.map(|group| Out {
                        group,
                        when,
                        since,
                        reason: GroupKeyReason::Device {
                            since,
                            member,
                            device,
                        },
                    }));
                }
                LostBy::Ways(member) => {
                    let had = groups_of(&before, &member, since).into_iter();
                    all.extend(had.map(|group| Out {
                        group,
                        when,
                        since,
                        reason: GroupKeyReason::Ways { since, member },
                    }));
                }
            }
        }
        let Some(first_made) = keys.values().map(|key| key.made).min() else {
            return Ok(all);
        };
        for member in self.members().map(|member| member.id) {
            let days = self.ends_of(&member).into_iter();
            for since in days.filter(|day| *day >= first_made && *day <= now) {
                // The team as it stood when the day came. What an entry of that second changed is a loss
                // with an entry.
                let Some(place) = self.last_place_before(since) else {
                    continue;
                };
                let then = self.at_place(place)?;
                let still = groups_of(&then, &member, since);
                let had = groups_of(&then, &member, a_second_before(since)).into_iter();
                all.extend(had.filter(|group| !still.contains(group)).map(|group| Out {
                    group,
                    when: When::Day,
                    since,
                    reason: GroupKeyReason::Member { since, member },
                }));
            }
        }
        Ok(all)
    }
}
