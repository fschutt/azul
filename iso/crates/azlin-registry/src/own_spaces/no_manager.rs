//! The spaces of an account that have no manager, for its owners and administrators.
//!
//! Example: Bob alone manages the folder with the contracts, and he leaves the company on Friday. Alice, an administrator, asks on Thursday as if he
//! were gone already, and finds that folder. So he can share it before he goes. Afterwards nobody of the company could open it.
//!
//! ```text
//!  every space of the account ──► its grants ──► a manager who is there? ── yes ──► it is not in the list
//!                                                                       └─ no ───► is anybody else there who can open it?
//! ```
//!
//! Who is there is decided once for the whole list: the people of the account who are active, and the groups with at least one of them. An app is nobody
//! here, because it cannot take care of a space, and neither can whoever has a link.
//!
//! A guest can open a space and is never the one who takes care of it, also when he has the role of a manager. His own company can let him go at any
//! time, and an administrator may name a manager in a space that only a guest manages (`azlin_spaces::admit`). Whether he is still there is looked up in
//! the team of his company. When that is not known, he counts as gone. Then the list says of a space that nobody can open it, and an administrator looks
//! at it for no reason. The other way round nobody would hurry.

use std::collections::BTreeSet;

use azlin_contract::native::Right;
use azlin_known::Read;
use azlin_regbase::{AccountId, GroupId, LeaderTime, MemberId, MemberKind, SpaceId};
use azlin_spaces::{Grant, Grantee, GuestSays, SpaceRole, SpaceRow, Standing};
use azlin_teamlog::{MemberState, Role, TeamState};
use azlin_wire::verbs::{Others, SpacesRest, UnmanagedSpace};

use super::{first_behind, state_of, PartMost, Step, Walk};
use crate::check::{may, About, Asker, May, Whether};
use crate::dispatch::guests::OtherAccounts;
use crate::dispatch::team_log::{team_now, NoTeam, TeamStates};
use crate::error::StoreError;
use crate::space_rows::{each_space_row, Further, SpaceFact, SpaceRowOf};
use crate::store::RegistryRead;

/// A part of the list, or why he hears none.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WithoutManager {
    /// In the order of the numbers.
    Part {
        spaces: Vec<UnmanagedSpace>,
        rest: SpacesRest,
    },
    /// He is in the account, and neither its owner nor an administrator.
    NoRole,
    /// His credential does not count any more, or it is not the one of a member with a device. It is never [`May::Yes`].
    MayNot(May),
}

/// The spaces behind `after` that have no manager at `now`. Whoever is `without` is counted as if he were gone.
///
/// # Errors
///
/// A row could not be read. That is never "every space has a manager".
pub fn without_manager(
    rows: &dyn RegistryRead,
    teams: &dyn TeamStates,
    asker: &Asker,
    without: Option<MemberId>,
    after: Option<SpaceId>,
    now: LeaderTime,
) -> Result<WithoutManager, StoreError> {
    let walk = Walk::behind(after, PartMost::USUAL);
    part_without(rows, teams, asker, without, walk, now)
}

fn part_without(
    rows: &dyn RegistryRead,
    teams: &dyn TeamStates,
    asker: &Asker,
    without: Option<MemberId>,
    mut walk: Walk,
    now: LeaderTime,
) -> Result<WithoutManager, StoreError> {
    let whether = Whether {
        asker: asker.clone(),
        right: Right::Member,
        about: About::Account,
    };
    let who = match (asker, may(rows, teams, &whether, now)?) {
        (Asker::Known(known), May::Yes(_)) => known.who,
        (Asker::Known(_), may_not) => return Ok(WithoutManager::MayNot(may_not)),
        // the right is for somebody who said who he is
        (Asker::Stranger | Asker::OtherNode, _) => return Ok(WithoutManager::MayNot(May::Smaller)),
    };
    let here = who.account;
    let team = match team_now(rows, teams, &here, now) {
        Ok(team) => team,
        Err(NoTeam::NotBegun) => return Ok(WithoutManager::MayNot(May::Behind)),
        Err(NoTeam::Unreadable(why)) => return Err(why),
    };
    match team.member(&who.member).map(|member| member.role) {
        Some(Role::Owner | Role::Admin) => {}
        Some(Role::GroupAdmin | Role::Helpdesk | Role::Member | Role::Guest) | None => {
            return Ok(WithoutManager::NoRole)
        }
    }

    let there = There::of(
        &team,
        without,
        now,
        OtherAccounts::new(rows, teams, here, now),
    );
    let mut spaces = Vec::new();
    while let Some((space, grants)) = next_with_grants(rows, &here, walk.last.as_ref())? {
        match walk.goes_to(space.space, spaces.len())? {
            Step::Look => {}
            Step::Stop(rest) => return Ok(WithoutManager::Part { spaces, rest }),
        }
        match there.look(&grants)? {
            Found::Manager => {}
            Found::NoManager(others) => spaces.push(UnmanagedSpace {
                space: space.space,
                state: state_of(&space, now),
                others,
            }),
        }
    }
    let rest = SpacesRest::End;
    Ok(WithoutManager::Part { spaces, rest })
}

/// What the grants of one space say.
enum Found {
    Manager,
    NoManager(Others),
}

/// Who can take care of a space or open it.
struct There<'a> {
    /// The active people of the account.
    people: BTreeSet<MemberId>,
    /// The groups with at least one of them, also those above: whoever is in "sales" has the rights of "europe".
    groups: BTreeSet<GroupId>,
    guests: OtherAccounts<'a, dyn RegistryRead + 'a>,
}

impl<'a> There<'a> {
    fn of(
        team: &TeamState,
        without: Option<MemberId>,
        now: LeaderTime,
        guests: OtherAccounts<'a, dyn RegistryRead + 'a>,
    ) -> There<'a> {
        let mut people = BTreeSet::new();
        let mut groups = BTreeSet::new();
        for member in team.members() {
            let is_active = match member.state {
                MemberState::Active => true,
                MemberState::Invited
                | MemberState::Pending
                | MemberState::Suspended
                | MemberState::Removed => false,
            };
            let is_there = match member.kind {
                MemberKind::Person => is_active && Some(member.id) != without,
                MemberKind::App => false,
            };
            if is_there {
                people.insert(member.id);
                groups.extend(team.effective_groups(&member.id, now));
            }
        }
        There {
            people,
            groups,
            guests,
        }
    }

    fn look(&self, grants: &[Grant]) -> Result<Found, StoreError> {
        let (managers, others): (Vec<&Grant>, Vec<&Grant>) = grants
            .iter()
            .filter(|grant| grant.is_active())
            .partition(|grant| takes_care(grant));
        if self.has_one_of(&managers)? {
            return Ok(Found::Manager);
        }
        Ok(Found::NoManager(if self.has_one_of(&others)? {
            Others::SomebodyIsIn
        } else {
            Others::Nobody
        }))
    }

    fn has_one_of(&self, grants: &[&Grant]) -> Result<bool, StoreError> {
        for grant in grants {
            if self.has(&grant.grantee)? {
                return Ok(true);
            }
        }
        Ok(false)
    }

    fn has(&self, grantee: &Grantee) -> Result<bool, StoreError> {
        match grantee {
            Grantee::Member(member) => Ok(self.people.contains(member)),
            Grantee::Group(group) => Ok(self.groups.contains(group)),
            Grantee::External { account, member } => {
                let says = self.guests.guest(*account, *member);
                if let Some(why) = self.guests.failure() {
                    return Err(why);
                }
                Ok(match says {
                    Read::Known(GuestSays { standing, .. }) => match standing {
                        Standing::Active => true,
                        Standing::NotActive => false,
                    },
                    Read::NotThere | Read::NotKnown(_) => false,
                })
            }
            Grantee::Capability(_) => Ok(false),
        }
    }
}

/// Whether somebody of the own account manages the space with this grant.
fn takes_care(grant: &Grant) -> bool {
    match grant.grantee {
        Grantee::Member(_) | Grantee::Group(_) => grant.role.word() == SpaceRole::Manager,
        Grantee::External { .. } | Grantee::Capability(_) => false,
    }
}

/// The first space of the account behind this one, with the grants that lie directly behind its row, the ended ones too.
fn next_with_grants(
    rows: &dyn RegistryRead,
    account: &AccountId,
    after: Option<&SpaceId>,
) -> Result<Option<(SpaceRow, Vec<Grant>)>, StoreError> {
    let Some(from) = first_behind(after) else {
        return Ok(None);
    };
    let mut found: Option<(SpaceRow, Vec<Grant>)> = None;
    let look = |row: SpaceRowOf| {
        let Some((space, grants)) = &mut found else {
            return match row.fact {
                SpaceFact::Now(space) => {
                    found = Some((space, Vec::new()));
                    Ok(Further::Yes)
                }
                SpaceFact::Root(_)
                | SpaceFact::Grant(..)
                | SpaceFact::Key(..)
                | SpaceFact::Took(..)
                | SpaceFact::Moved(..) => Err(StoreError::Corrupt("a space without its row")),
            };
        };
        match row.fact {
            SpaceFact::Grant(of, grant) if of == space.space => {
                grants.push(grant);
                Ok(Further::Yes)
            }
            // the keys of the space, or the next one
            SpaceFact::Grant(..)
            | SpaceFact::Root(_)
            | SpaceFact::Now(_)
            | SpaceFact::Key(..)
            | SpaceFact::Took(..)
            | SpaceFact::Moved(..) => Ok(Further::Enough),
        }
    };
    each_space_row(rows, account, from, look)?;
    Ok(found)
}

#[cfg(test)]
#[path = "no_manager_test.rs"]
mod tests;
