//! Who hears that a sealed key has come, and who hears that somebody waits for one.
//!
//! | what became of a sealed key | who hears it |
//! |---|---|
//! | it is the first one in its place, or a good one after one that does not open | whoever opens it: [`EventKind::KeyArrived`] |
//! | its reader says that it does not open | whoever may bring another one: [`EventKind::KeyAwaited`] |
//!
//! Example: Anna's laptop is stolen. "Sales" gets a new key, and nobody can seal it to Anna, because her own key is due. An hour later her phone has made
//! her next one, and Bob's laptop seals the key of "Sales" to it. No log gets an entry for that, so Anna's devices hear of it here.
//!
//! The device is told where to look, and neither which key it is nor for whom. Both are hints. A device that hears none of them asks for its keys from
//! time to time, so an event that is not made costs a wait and no key.
//!
//! What follows for the keys of a space is in [`from_changes`](super::from_changes), because its rows name the reader. A row with the key of a group or of
//! the names has only the id of the public key to which it is sealed, so the team log is asked whose it is.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use azlin_keys::KeyId;
use azlin_regbase::{AccountId, LeaderTime, LogIndex, MemberId, SpaceId, UserGroupId};
use azlin_teamlog::{KeysNow, MemberKind, NewestKey, Role, SealsTo, TeamState};
use azlin_wire::verbs::{KeysAt, WrapKind};

use super::{Audience, DerivedEvent, EventKind, EventSubject};
use crate::damaged::Called;
use crate::dispatch::team_log::{team_now, NoTeam, TeamStates};
use crate::entries::LogOf;
use crate::error::StoreError;
use crate::store::{Change, RegistryRead};
use crate::team_rows::{TeamFact, TeamKey, TeamKeyOf};

/// People who open a sealed key, or who may bring one. Who belongs to them is looked up when they are told: whoever was taken out of "Sales" a minute ago
/// hears of its keys no more.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum KeyPeople {
    /// One person, with all devices.
    Person(MemberId),
    /// Some people of the team.
    Circle(Circle),
    /// Whoever may read in this space.
    Readers(SpaceId),
    /// Whoever manages this space. Only they replace a key that a whole group opens ([`crate::damaged`]).
    Managers(SpaceId),
}

/// People of a team who have one key together.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Circle {
    /// Everybody in this group, or in a group below it. They have its key.
    Group(UserGroupId),
    /// The owners and administrators of the account among them. Only they replace a key that a whole group opens.
    AdminsInGroup(UserGroupId),
    /// Everybody who works here, and so has the key of the names: no guest and no app.
    Staff,
}

/// Whether somebody belongs to a circle.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Belongs {
    Yes,
    No,
}

impl From<bool> for Belongs {
    fn from(yes: bool) -> Belongs {
        if yes {
            Belongs::Yes
        } else {
            Belongs::No
        }
    }
}

impl KeyPeople {
    /// The devices among which these people are.
    #[must_use]
    pub const fn audience(self) -> Audience {
        match self {
            KeyPeople::Person(member) => Audience::MemberDevices(member),
            KeyPeople::Circle(_) | KeyPeople::Readers(_) | KeyPeople::Managers(_) => {
                Audience::AllDevicesOfAccount
            }
        }
    }
}

impl Circle {
    /// Whether somebody belongs to it now. A big company asks this once for each device that listens, so it looks at this one person only and not at the
    /// keys of all groups.
    ///
    /// It says the same as the rules by which such a key is taken ([`KeysNow::claim_to_group`], [`KeysNow::claim_to_names`]).
    ///
    /// # Errors
    /// The team log cannot be read. That is no "he does not".
    ///
    /// Caller: the node, before it tells a device of a key.
    pub fn has(
        self,
        view: &(impl RegistryRead + ?Sized),
        teams: &dyn TeamStates,
        account: &AccountId,
        member: &MemberId,
        now: LeaderTime,
    ) -> Result<Belongs, StoreError> {
        let Some(team) = team(view, teams, account, now)? else {
            return Ok(Belongs::No);
        };
        let Some(head) = team.head() else {
            return Ok(Belongs::No);
        };
        let newest = team.at_place(head.seq).map_err(|_| NOT_READ_SO_FAR)?;
        let Some(who) = team.member(member) else {
            return Ok(Belongs::No);
        };
        let is_in = |group: &UserGroupId| newest.groups_of(member, now).contains(group);
        let belongs = match self {
            Circle::Group(group) => is_in(&group),
            Circle::AdminsInGroup(group) => match who.role {
                Role::Owner | Role::Admin => is_in(&group),
                Role::GroupAdmin | Role::Helpdesk | Role::Member | Role::Guest => false,
            },
            Circle::Staff => who.kind == MemberKind::Person && who.role != Role::Guest,
        };
        Ok(Belongs::from(belongs && newest.is_active(member, now)))
    }
}

const NOT_READ_SO_FAR: StoreError = StoreError::Corrupt("the state of a team without its past");

/// `None`: nobody has opened the account yet.
fn team(
    view: &(impl RegistryRead + ?Sized),
    teams: &dyn TeamStates,
    account: &AccountId,
    now: LeaderTime,
) -> Result<Option<Arc<TeamState>>, StoreError> {
    match team_now(view, teams, account, now) {
        Ok(team) => Ok(Some(team)),
        Err(NoTeam::NotBegun) => Ok(None),
        Err(NoTeam::Unreadable(why)) => Err(why),
    }
}

/// What a row with a sealed key says that is new.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Became {
    /// Its reader has a key that he did not have.
    Good,
    /// Its reader says that it does not open.
    Damaged,
    /// The same as before, for its reader.
    AsBefore,
}

/// `before` is what stood beside the key that lay in this place. `None`: there was none.
///
/// Example: Mallory's laptop has sealed rubbish to Anna, and her phone calls it damaged. Then Bob's laptop leaves a good one in the same place. Were only
/// the first row in a place told, Anna would hear of the good one only when she asks again.
pub(super) fn became(before: Option<Called>, now: Called) -> Became {
    let had_a_good_one = before.is_some_and(|before| !before.is_missing());
    match (had_a_good_one, now.is_missing()) {
        (false, false) => Became::Good,
        (true, true) => Became::Damaged,
        (true, false) | (false, true) => Became::AsBefore,
    }
}

/// Who opens a key, as far as its row says it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum OpenedBy {
    Person(MemberId),
    /// Whoever has the public key with this id.
    Has(KeyId),
    /// It is for the paper of somebody who has lost all devices, or for the company. No device waits for it.
    NoDevice,
}

fn opened_by(key: &TeamKey) -> OpenedBy {
    match key.of {
        TeamKeyOf::Member(member) => match key.place.kind {
            // the key of the person for one of the devices, or an older key of the person for the newest one
            WrapKind::MemberKey | WrapKind::Older => OpenedBy::Person(member),
            WrapKind::Recovery
            | WrapKind::Escrow
            | WrapKind::GroupKey
            | WrapKind::SpaceKey
            | WrapKind::Names => OpenedBy::NoDevice,
        },
        TeamKeyOf::Group(_) | TeamKeyOf::Names => OpenedBy::Has(key.place.recipient),
    }
}

/// Who may bring another one for `reader`. The rule is the one by which it is taken (`dispatch/team_log/later.rs`).
const fn may_bring(of: TeamKeyOf, reader: SealsTo) -> KeyPeople {
    match (of, reader) {
        (TeamKeyOf::Member(member), _) => KeyPeople::Person(member),
        (TeamKeyOf::Group(group), SealsTo::Member(_)) => KeyPeople::Circle(Circle::Group(group)),
        (TeamKeyOf::Group(group), SealsTo::Group(_)) => {
            KeyPeople::Circle(Circle::AdminsInGroup(group))
        }
        (TeamKeyOf::Names, _) => KeyPeople::Circle(Circle::Staff),
    }
}

/// Whose the public keys are to which the keys of the groups and of the names are sealed. The people of a group are read once for an order, and not again
/// for each of its 1,000 keys.
struct Readers<'a> {
    keys: KeysNow<'a>,
    of: BTreeMap<TeamKeyOf, BTreeMap<KeyId, SealsTo>>,
}

impl Readers<'_> {
    /// `None`: nobody has it now. The key was taken in this state of the team, so that does not happen.
    fn one(&mut self, of: TeamKeyOf, id: KeyId) -> Option<SealsTo> {
        let keys = &self.keys;
        let all = self.of.entry(of).or_insert_with(|| {
            let readers = match of {
                TeamKeyOf::Group(group) => keys.receivers_of_group(&group),
                TeamKeyOf::Names => keys.receivers_of_names().map(SealsTo::Member).collect(),
                TeamKeyOf::Member(_) => Vec::new(),
            };
            let readers = readers.into_iter();
            let with_a_key = readers.filter_map(|reader| match keys.of(reader) {
                NewestKey::Good { id } => Some((id, reader)),
                NewestKey::Due | NewestKey::NoneYet | NewestKey::Nobody => None,
            });
            with_a_key.collect()
        });
        all.get(&id).copied()
    }
}

/// The events about the keys of persons, of groups and of the names that come without an entry of the team log.
///
/// An order that writes such an entry makes none: every device of the account hears of the entry, and looks at its keys then.
///
/// `changes` are not in `view` yet. Every server of the group makes the same events of the same entry.
///
/// # Errors
/// The rows from before cannot be read. The caller gives up the whole entry, as for its own rows.
///
/// Caller: every order, behind [`from_changes`](super::from_changes::from_changes).
pub fn of_the_team(
    view: &impl RegistryRead,
    teams: &dyn TeamStates,
    changes: &[Change],
    now: LeaderTime,
    index: LogIndex,
) -> Result<Vec<DerivedEvent>, StoreError> {
    let is_in_the_log = |account: &AccountId| {
        changes.iter().any(|change| {
            matches!(change, Change::AddEntry(row) if row.account == *account && row.key.log == LogOf::Team)
        })
    };
    let mut of_accounts: BTreeMap<AccountId, Vec<(Became, &TeamKey)>> = BTreeMap::new();
    for change in changes {
        let Change::PutTeamRow(row) = change else {
            continue;
        };
        let TeamFact::Key(key) = &row.fact else {
            continue;
        };
        let before = match view.team_row(&row.account, &row.key())?.map(|row| row.fact) {
            Some(TeamFact::Key(before)) => Some(before.called),
            Some(
                TeamFact::Note(..) | TeamFact::Way(_) | TeamFact::Newest(_) | TeamFact::Gone(_),
            )
            | None => None,
        };
        let became = became(before, key.called);
        if became != Became::AsBefore {
            of_accounts
                .entry(row.account)
                .or_default()
                .push((became, key));
        }
    }
    of_accounts.retain(|account, _| !is_in_the_log(account));
    let mut events = Vec::new();
    for (account, rows) in of_accounts {
        let Some(team) = team(view, teams, &account, now)? else {
            continue;
        };
        let mut readers = Readers {
            keys: team.keys_now(now).map_err(|_| NOT_READ_SO_FAR)?,
            of: BTreeMap::new(),
        };
        let mut came = BTreeSet::new();
        let mut waits = BTreeSet::new();
        for (became, key) in rows {
            let reader = match opened_by(key) {
                OpenedBy::Person(member) => Some(SealsTo::Member(member)),
                OpenedBy::Has(id) => readers.one(key.of, id),
                OpenedBy::NoDevice => None,
            };
            let Some(reader) = reader else {
                continue;
            };
            match became {
                Became::Good => {
                    came.insert(match reader {
                        SealsTo::Member(member) => KeyPeople::Person(member),
                        SealsTo::Group(group) => KeyPeople::Circle(Circle::Group(group)),
                    });
                }
                Became::Damaged => {
                    waits.insert(may_bring(key.of, reader));
                }
                Became::AsBefore => {}
            }
        }
        let at = KeysAt::Account { account };
        let came = came.into_iter().map(|to| arrived(account, at, to, index));
        events.extend(came);
        let waits = waits.into_iter();
        events.extend(waits.map(|from| awaited(account, at, from, index)));
    }
    Ok(events)
}

pub(super) const fn arrived(
    account: AccountId,
    at: KeysAt,
    to: KeyPeople,
    index: LogIndex,
) -> DerivedEvent {
    DerivedEvent {
        kind: EventKind::KeyArrived,
        account,
        subject: EventSubject::KeyArrived { at, to },
        audience: to.audience(),
        index,
    }
}

pub(super) const fn awaited(
    account: AccountId,
    at: KeysAt,
    from: KeyPeople,
    index: LogIndex,
) -> DerivedEvent {
    DerivedEvent {
        kind: EventKind::KeyAwaited,
        account,
        subject: EventSubject::KeyAwaited { at, from },
        audience: from.audience(),
        index,
    }
}

#[cfg(test)]
#[path = "keys_test.rs"]
mod tests;
