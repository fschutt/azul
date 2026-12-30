//! The keys of the groups in a team: opened, made anew, and given to people who do not have them yet.

use std::collections::{BTreeMap, BTreeSet};

use azlin_groupkeys::{
    default_suite, reconcile, unlock, Inputs, KeyRecord, KeyRing, KeyTree, MemberKey, Shape,
    Stands, TreeError, TreeLimits, Unlocked, Wrap,
};
use azlin_keys::strong::{hierarchy::wrap_group_key, Signer, StrongEnvelope};
use azlin_regbase::SealPublic;
use azlin_seams::{ChainSeq, Entropy, Epoch, GroupId, Hash48, KeyId, MemberId, Stamp};
use azlin_teamlog::{
    entry_hash, Claim, GroupKeyDue, GroupKeyNow, NextGroupKey, Op, SealsTo, TeamState, TooLong,
    MOST_ENTRIES_OF_A_CHANGE,
};
use azlin_wire::{
    limits::ENVELOPES_MOST,
    values::{Envelope, List, Setting},
    verbs::{
        Adding, KeyOf, KeysOf, MissingWrap, NewWraps, TeamChange, TeamEntry, TeamLogAppend, WrapAt,
        WrapKind, WrapPlace, WrappedKey,
    },
};
use azul_crypto::{
    kem::{KemPublic, KemSecret},
    policy::Policy,
};

use super::{lists::TeamJustRead, space::in_parts, Damaged, NoNewKey, Outcome};
use crate::{
    enroll::{NoEntry, NoKeys, NoPersonKey, Order, Signed},
    fault::Lost,
    signed_in::{NotRead, OpensWith, TeamLog},
    Client, NotDone,
};

/// Asks for the keys of the groups that this person is in, and opens them. Afterwards `person` opens the spaces, too, that
/// are shared with one of her groups.
///
/// A key that nobody has sealed to her yet is left out. [`SpaceKeys::newest`](crate::signed_in::SpaceKeys::newest) then says
/// that the key of the space was not given to her.
///
/// # Errors
///
/// The question has no answer.
pub async fn read_groups(
    client: &Client,
    log: &TeamLog,
    person: OpensWith,
    now: Stamp,
) -> Result<OpensWith, NotRead> {
    let team = log.at(now);
    let mut wraps = Vec::new();
    for group in team.effective_groups(&person.member(), now) {
        let keys = client.wrapped_keys(KeysOf::Group { group }, Epoch::FIRST);
        match keys.await {
            Ok(keys) => wraps.extend(keys),
            // The server has a newer log, in which she is out of this group. Her other groups are read all the same.
            Err(NotDone::Refused(_)) => {}
            Err(why) => return Err(why.into()),
        }
    }
    let opened = open_groups(&team, &person.own_secrets(), &wraps, now);
    let Unlocked { ring, failed } = opened.map_err(|why| {
        if let TreeError::Keys(why) = why {
            NotRead::Person(NoPersonKey::NotYours(why))
        } else {
            // More envelopes than any team has.
            NotRead::Asked(NotDone::NoAnswer(Lost::Odd))
        }
    })?;
    let ids = person.own_ids();
    let damaged = failed.iter().filter_map(|failed| {
        let (group, epoch, to) = failed.slot;
        let place = WrapPlace {
            epoch,
            kind: WrapKind::GroupKey,
            recipient: to,
        };
        let of = KeyOf::Group { group };
        Damaged::new(WrapAt { of, place }, failed.made_by, &failed.why, &ids)
    });
    let damaged = damaged.collect();
    Ok(person.with_groups(ring, damaged))
}

/// Opens every key of a group that somebody with the keys `mine` reaches: those of her own groups, and with them those of
/// the groups above.
///
/// Which key is the right one says the log. An envelope with another key inside is no key, and stands in what failed. One
/// that is none is passed over.
pub(super) fn open_groups(
    team: &TeamState,
    mine: &[&KemSecret],
    wraps: &[WrappedKey],
    now: Stamp,
) -> Result<Unlocked, TreeError> {
    let policy = Policy::strongest().at(now.as_secs());
    let mut groups = BTreeSet::new();
    let mut stored = Vec::new();
    for wrap in wraps {
        let (KeyOf::Group { group }, WrapKind::GroupKey) = (wrap.of, wrap.kind) else {
            continue;
        };
        if let Ok(envelope) = StrongEnvelope::from_bytes(&policy, wrap.envelope.as_bytes()) {
            groups.insert(group);
            stored.push(Wrap {
                group,
                epoch: wrap.epoch,
                to: wrap.recipient,
                envelope,
            });
        }
    }
    let named = groups.iter().flat_map(|group| {
        let all = team.group_keys_of(group).iter();
        all.map(move |named| record(group, &named.key))
    });
    let tree = KeyTree::read(named.collect(), stored, &TreeLimits::default())?.tree;
    unlock(&tree, mine, &policy)
}

/// A key as the log names it, in the form in which `azlin_groupkeys` has it.
fn record(group: &GroupId, key: &NextGroupKey) -> KeyRecord {
    KeyRecord {
        group: *group,
        epoch: key.epoch,
        public: KemPublic {
            suite: key.public.suite(),
            bytes: key.public.keys().to_vec(),
        },
    }
}

/// The next keys of some groups, ready to be sent. They count together or not at all.
///
/// *How it is used.*
///
/// 1. Send [`NextGroupKeys::change`] with [`NextGroupKeys::ask`], through [`Client::add_to_team`].
/// 2. Send [`NextGroupKeys::later`] with [`Client::add_keys`].
/// 3. Read the team log again and ask [`NextGroupKeys::outcome`]. A lost answer needs nothing more. When more than four
///    groups were due, the others are the next ones now.
///
/// This device does not keep the new keys. Whoever is in a group opens its key out of an envelope, the person who made it
/// too. An administrator who is not in the group has no key of it afterwards.
#[derive(Debug)]
pub struct NextGroupKeys {
    keys: Vec<(GroupId, Epoch)>,
    change: TeamChange,
    later: Vec<NewWraps>,
    /// The place of the first entry.
    at: ChainSeq,
    /// The hash of the last entry.
    last: Hash48,
}

impl NextGroupKeys {
    /// Makes the next keys of `groups` and seals each to everybody who is in its group. `groups` are those of
    /// [`TeamJustRead::next_groups`]. Or it is one that an administrator has chosen, for example because he thinks that
    /// somebody has copied its key.
    ///
    /// The key of a group is sealed to the groups in it as well, so the deepest one is made first. Example: "Berlin" lies in
    /// "Sales", and both need a new key. The new key of "Sales" is sealed to the new one of "Berlin".
    ///
    /// # Errors
    ///
    /// See [`NoNewKey`]. Then nothing may be sent.
    pub fn make(
        lists: &TeamJustRead<'_>,
        groups: &[GroupId],
        ent: &mut dyn Entropy,
    ) -> Result<NextGroupKeys, NoNewKey> {
        let at = lists.team.tip().next_seq().ok_or(NoNewKey::Full)?;
        let made = NewKeys::draw(lists, groups, MOST_ENTRIES_OF_A_CHANGE, ent)?;
        made.signed_behind(lists, at, Vec::new(), ent)
    }

    /// Orders about the groups, and in the same change the keys that a group needs because of them. The servers take both
    /// together or neither. When no group needs a key because of these orders, the change has the orders alone.
    ///
    /// *Example.* Carol makes the group "Berlin" and puts Bob into it. With the entry that lets him in goes the first key
    /// of "Berlin", sealed to him. So the group can be given a folder a second later.
    ///
    /// A change has room for four entries. A group whose key does not fit in gets it afterwards
    /// ([`TeamJustRead::next_groups`]), and so does one that needs a key for other reasons only.
    ///
    /// # Errors
    ///
    /// The rules of the log do not take one of the orders, or see [`NoNewKey`]. Then nothing may be sent.
    pub(crate) fn behind(
        lists: &TeamJustRead<'_>,
        orders: Vec<impl Into<Order>>,
        ent: &mut dyn Entropy,
    ) -> Result<NextGroupKeys, NoNewKey> {
        let at = lists.team.tip().next_seq().ok_or(NoNewKey::Full)?;
        let Signed { entries, after } = lists.signs(orders, ent)?;
        let after = TeamJustRead {
            team: after,
            me: lists.me,
            known: lists.known,
            now: lists.now,
        };
        let before = lists.groups_for_me(usize::MAX)?;
        let mut due = after.groups_for_me(usize::MAX)?;
        // With a reason more than before the orders are one of the reasons.
        due.retain(|due| !before.contains(due));
        let room = MOST_ENTRIES_OF_A_CHANGE.saturating_sub(entries.len());
        let groups: Vec<GroupId> = due.iter().take(room).map(|due| due.group).collect();
        let made = if groups.is_empty() {
            NewKeys::none()
        } else {
            NewKeys::draw(&after, &groups, room, ent)?
        };
        made.signed_behind(&after, at, entries, ent)
    }

    /// The question that goes with [`NextGroupKeys::change`].
    #[must_use]
    pub const fn ask(&self) -> TeamLogAppend {
        TeamLogAppend {
            adding: Adding::Member,
        }
    }

    #[must_use]
    pub const fn change(&self) -> &TeamChange {
        &self.change
    }

    /// The envelopes for which the change has no room, as for [`NextSpaceKey::later`](super::NextSpaceKey::later).
    #[must_use]
    pub fn later(&self) -> &[NewWraps] {
        &self.later
    }

    /// Which groups get a key, and its number.
    #[must_use]
    pub fn keys(&self) -> &[(GroupId, Epoch)] {
        &self.keys
    }

    /// Whether these keys count, by a log that was read after they were sent. [`Outcome::AnotherOne`]: another entry stands
    /// at their place. A group that still needs a key is one of [`TeamJustRead::next_groups`] again.
    #[must_use]
    pub fn outcome(&self, log: &TeamLog) -> Outcome {
        if log.has(&self.last) {
            Outcome::Counts
        } else if log.next().is_none_or(|next| next > self.at) {
            Outcome::AnotherOne
        } else {
            Outcome::NotThere
        }
    }
}

/// New keys of some groups, sealed to whoever is in them, and not named by the log yet.
struct NewKeys {
    /// The orders that name them, the deepest group first.
    orders: Vec<Op>,
    keys: Vec<(GroupId, Epoch)>,
    /// The envelopes that go along with the orders.
    along: Vec<WrappedKey>,
    /// Those for which that message has no room.
    later: Vec<WrappedKey>,
}

impl NewKeys {
    const fn none() -> NewKeys {
        NewKeys {
            orders: Vec::new(),
            keys: Vec::new(),
            along: Vec::new(),
            later: Vec::new(),
        }
    }

    /// Draws a key for each of `groups`, as the team stands in `lists`, and seals it. There are orders for the first `most`
    /// of them. A key whose order does not go along now is made again, and its envelopes with it.
    fn draw(
        lists: &TeamJustRead<'_>,
        groups: &[GroupId],
        most: usize,
        ent: &mut dyn Entropy,
    ) -> Result<NewKeys, NoNewKey> {
        let plan = Plan::of(lists, groups)?;
        let policy = Policy::strongest().at(lists.now.as_secs());
        let limits = TreeLimits::default();
        let mut tree = KeyTree::read(plan.named, Vec::new(), &limits)?.tree;
        // The new keys are gone with this ring.
        let mut ring = KeyRing::new();
        let device = lists.me.id();
        let keys = lists.me.strong()?;
        let inputs = Inputs {
            shape: &plan.shape,
            members: &plan.members,
            groups: &plan.stands,
            policy: &policy,
            limits: &limits,
            suite: default_suite()?,
            signer: Signer {
                device: &device,
                keys: &keys,
            },
        };
        let report = reconcile(&mut tree, &mut ring, &inputs, ent)?;
        let parts = report.parts(most, ENVELOPES_MOST as usize);
        let (first, rest) = parts.split_first().ok_or(NoNewKey::NobodyOpens)?;
        let made: Vec<(GroupId, Epoch)> = first
            .keys
            .iter()
            .map(|key| (key.group, key.epoch))
            .collect();

        let mut orders = Vec::with_capacity(made.len());
        for key in &first.keys {
            let public = SealPublic::new(key.public.suite, key.public.bytes.clone());
            orders.push(Op::GroupRekey {
                group: key.group,
                keys: NextGroupKey {
                    epoch: key.epoch,
                    public: public.map_err(NoKeys::from)?,
                },
            });
        }
        let rest = rest.iter().flat_map(|part| part.wraps.iter().copied());
        let rest = rest.filter(|wrap| made.contains(&(wrap.group, wrap.epoch)));
        let later: Option<Vec<WrappedKey>> = rest.map(wrapped).collect();
        let along: Option<Vec<WrappedKey>> = first.wraps.iter().copied().map(wrapped).collect();
        Ok(NewKeys {
            orders,
            keys: made,
            along: along.ok_or(NoNewKey::TooLong)?,
            later: later.ok_or(NoNewKey::TooLong)?,
        })
    }

    /// Signs the orders that name the keys. `entries` go before them in the same change, the first one at the place `at`, and
    /// `lists` has the team as it stands after them.
    fn signed_behind(
        self,
        lists: &TeamJustRead<'_>,
        at: ChainSeq,
        mut entries: Vec<TeamEntry>,
        ent: &mut dyn Entropy,
    ) -> Result<NextGroupKeys, NoNewKey> {
        if !self.orders.is_empty() {
            entries.extend(lists.signs(self.orders, ent)?.entries);
        }
        let last = entries.last().ok_or(NoEntry::Empty)?;
        let last = entry_hash(last.entry.as_bytes());
        Ok(NextGroupKeys {
            keys: self.keys,
            change: TeamChange {
                entries: List::new(entries).ok_or(TooLong).map_err(NoEntry::from)?,
                keys: List::new(self.along).ok_or(NoNewKey::TooLong)?,
                note: Setting::Unset,
            },
            later: in_parts(self.later)?,
            at,
            last,
        })
    }
}

/// The part of the team that matters for some new keys: the groups that get one, and whoever is directly in them.
struct Plan {
    shape: Shape,
    members: BTreeMap<MemberId, MemberKey>,
    stands: BTreeMap<GroupId, Stands>,
    named: Vec<KeyRecord>,
}

impl Plan {
    fn of(lists: &TeamJustRead<'_>, next: &[GroupId]) -> Result<Plan, NoNewKey> {
        let keys = lists.keys()?;
        let make = next.iter().map(|group| (*group, Stands::MakeNext));
        let mut stands: BTreeMap<GroupId, Stands> = make.collect();
        let mut members = BTreeMap::new();
        let mut is_in = Vec::new();
        for group in next.iter().collect::<BTreeSet<_>>() {
            for whom in keys.receivers_of_group(group) {
                let key = keys.public_key(whom);
                match whom {
                    SealsTo::Member(member) => {
                        is_in.push((*group, member));
                        members.insert(member, key.map_or(MemberKey::Due, MemberKey::Good));
                    }
                    SealsTo::Group(below) => {
                        let stand = match key {
                            Some(_) => Stands::Good,
                            None => Stands::DueElsewhere,
                        };
                        stands.entry(below).or_insert(stand);
                    }
                }
            }
        }
        let groups = lists.team.groups();
        let above = |group: &GroupId| {
            let parent = groups.get(group)?.parent?;
            stands.contains_key(&parent).then_some(parent)
        };
        let rows: Vec<_> = stands.keys().map(|group| (*group, above(group))).collect();
        let shape = Shape::from_rows(&rows, &is_in, TreeLimits::default())?;
        let named = stands.keys().filter_map(|group| {
            let key = lists.team.group_key(group)?;
            Some(record(group, key))
        });
        let named = named.collect();
        Ok(Plan {
            shape,
            members,
            stands,
            named,
        })
    }
}

impl TeamJustRead<'_> {
    /// Signs orders behind everything that was read, and asks the rules of the log.
    ///
    /// The time in the entries is the one by which the receivers of a key are chosen. Who is out a second later is out of a key
    /// that was made before, and then the group needs another one.
    fn signs(
        &self,
        orders: Vec<impl Into<Order>>,
        ent: &mut dyn Entropy,
    ) -> Result<Signed, NoNewKey> {
        let key = self.me.signing_key()?;
        let by = (azlin_teamlog::Signer::Device(self.me.id()), &key);
        Ok(Signed::behind(&self.team, by, self.known, orders, ent)?)
    }

    /// The groups that need a new key and for which this device can make one now, with the reasons. At most four, because a
    /// change has room for so many. The deepest one comes first. Empty: no group waits for this device.
    ///
    /// Example: Bob was in "Berlin", which lies in "Sales". Carol administers "Berlin" and takes him out. Her laptop makes
    /// the new key of "Berlin", and the one of "Sales" waits for somebody who administers "Sales".
    ///
    /// # Errors
    ///
    /// [`NoNewKey::ListsShort`]: the log does not say. That is no "no".
    pub fn next_groups(&self) -> Result<Vec<GroupKeyDue>, NoNewKey> {
        self.groups_for_me(MOST_ENTRIES_OF_A_CHANGE)
    }

    /// The same, and at most `most` of them.
    fn groups_for_me(&self, most: usize) -> Result<Vec<GroupKeyDue>, NoNewKey> {
        let keys = self.keys()?;
        let due = self.team.group_keys_due(self.known);
        let mut next: Vec<GroupKeyDue> = Vec::new();
        for due in due.map_err(|_| NoNewKey::ListsShort)? {
            if next.len() == most {
                break;
            }
            let is_mine = match self.team.may_rekey(&self.me.id(), &due.group, self.known) {
                Claim::Yes => true,
                Claim::No => false,
            };
            // Somebody has to be able to open it. A group below that gets its key in the same change is enough.
            let opens = |whom: &SealsTo| match whom {
                SealsTo::Group(below) if next.iter().any(|next| next.group == *below) => true,
                SealsTo::Member(_) | SealsTo::Group(_) => keys.public_key(*whom).is_some(),
            };
            if is_mine && keys.receivers_of_group(&due.group).iter().any(opens) {
                next.push(due);
            }
        }
        Ok(next)
    }

    /// The groups whose newest key this person has, with its number. For each of them the servers are asked who misses the
    /// key ([`Client::missing_keys`]).
    ///
    /// # Errors
    ///
    /// Like [`TeamJustRead::next_groups`].
    pub fn groups_with_a_key(&self, person: &OpensWith) -> Result<Vec<(GroupId, Epoch)>, NoNewKey> {
        let keys = self.keys()?;
        let held = keys.groups().iter().filter_map(|(group, key)| match key {
            GroupKeyNow::Good(named) => {
                let epoch = named.key.epoch;
                person.groups().has(group, epoch).then_some((*group, epoch))
            }
            GroupKeyNow::Due(_) | GroupKeyNow::NobodyIn => None,
        });
        Ok(held.collect())
    }

    /// Seals the newest key of a group to people in it who do not have it. `missing` is what
    /// [`Client::missing_keys`] gave, and that is the word of a server: the key goes only to somebody who is in the group by
    /// the log. The answer is empty when that is nobody.
    ///
    /// # Errors
    ///
    /// See [`NoNewKey`].
    pub fn group_keys_for_others(
        &self,
        person: &OpensWith,
        group: &GroupId,
        missing: &[MissingWrap],
        ent: &mut dyn Entropy,
    ) -> Result<Vec<NewWraps>, NoNewKey> {
        let none = NoNewKey::NoGroupKey { group: *group };
        let keys = self.keys()?;
        let named = match keys.groups().get(group) {
            Some(GroupKeyNow::Good(named)) => record(group, &named.key),
            Some(GroupKeyNow::Due(_) | GroupKeyNow::NobodyIn) | None => return Err(none),
        };
        let Some(secret) = person.groups().get(group, named.epoch) else {
            return Err(none);
        };
        // The ring was opened by a log that was read earlier.
        if secret.public().map_err(TreeError::from)? != named.public {
            return Err(none);
        }
        let policy = Policy::strongest().at(self.now.as_secs());
        let device = self.me.id();
        let own = self.me.strong()?;
        let signer = Signer {
            device: &device,
            keys: &own,
        };
        let mut wraps = Vec::new();
        for whom in keys.receivers_of_group(group) {
            let Some(key) = keys.public_key(whom) else {
                continue;
            };
            let to = KeyId::of_kem(&key);
            let misses = MissingWrap {
                kind: WrapKind::GroupKey,
                recipient: to,
            };
            if !missing.contains(&misses) {
                continue;
            }
            let epoch = named.epoch;
            let sealed = wrap_group_key(&policy, secret, group, epoch, &key, &signer, &mut *ent)?;
            let wrap = Wrap {
                group: *group,
                epoch,
                to,
                envelope: sealed,
            };
            wraps.push(wrapped(&wrap).ok_or(NoNewKey::TooLong)?);
        }
        in_parts(wraps)
    }
}

/// An envelope as messages carry it.
fn wrapped(wrap: &Wrap) -> Option<WrappedKey> {
    Some(WrappedKey {
        kind: WrapKind::GroupKey,
        epoch: wrap.epoch,
        recipient: wrap.to,
        of: KeyOf::Group { group: wrap.group },
        envelope: Envelope::new(wrap.envelope.to_bytes())?,
    })
}
