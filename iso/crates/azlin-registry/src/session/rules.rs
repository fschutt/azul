//! By which rules somebody gets a credential: the strictest ones of his account and of every group in which he is
//! now, also through a group above.
//!
//! Example: only the group "finance" has to sign in at the company. Bob of finance gets no credential without that,
//! and Carl beside him does.
//!
//! | the rule | what the strictest one is | whom it does not hold back |
//! |---|---|---|
//! | how long a credential lives | the shortest time | |
//! | the sign-in at the company | the youngest one that is asked for | an owner |
//! | the oldest program that still works | the newest version | an owner |
//!
//! An owner gets in without the last two. When the sign-in of the company is down, or when somebody asked for a
//! program that does not exist, an owner has to be able to change the rule.
//!
//! The first two are asked at each use of a credential too. Somebody can come under a stricter rule in the middle of
//! the day, without a change of any rule: Carl is put into finance at noon.

use azlin_keys::Span;
use azlin_policy::Policy;
use azlin_regbase::{AccountRole, ClientVersion, LeaderTime, MemberId};
use azlin_teamlog::TeamState;

use crate::dispatch::team_log::{member_policy, policy_of, NoTeam, TeamStates};
use crate::error::StoreError;
use crate::policy::of_team::min_client;
use crate::rows::AccountRow;
use crate::store::RegistryRead;

use super::expiry::credential_ttl;
use super::refusal::RefreshRefusal;
use super::subject::SsoFacts;

/// The rules that a refresh asks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Rules {
    lives: Span,
    company: Company,
    min_client: Option<ClientVersion>,
}

/// Whether somebody has to sign in at his company before he gets a credential.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Company {
    NotAsked,
    /// The sign-in is not older than this. `None`: it may be as old as it is.
    SignsIn {
        max_age: Option<Span>,
    },
}

/// What a credential says about the day on which it was given out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Given {
    /// When it was given out.
    pub(crate) since: LeaderTime,
    /// When its person had signed in at his company. `None`: nobody asked for that, or he is an owner.
    pub(crate) signed_in: Option<LeaderTime>,
}

/// Whether a credential goes on by the rules that hold for its person now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum GoesOn {
    Yes,
    /// These rules would not have given it to him, or not for so long. His device asks for a new one, and hears what is
    /// missing.
    No,
}

impl Company {
    fn of(required: bool, max_age: Option<Span>) -> Company {
        if required {
            Company::SignsIn { max_age }
        } else {
            Company::NotAsked
        }
    }

    fn and(self, other: Company) -> Company {
        match (self, other) {
            (Company::NotAsked, one) | (one, Company::NotAsked) => one,
            (Company::SignsIn { max_age: one }, Company::SignsIn { max_age: other }) => {
                Company::SignsIn {
                    max_age: match (one, other) {
                        (Some(one), Some(other)) => Some(one.min(other)),
                        (age, None) | (None, age) => age,
                    },
                }
            }
        }
    }
}

impl From<&AccountRow> for Rules {
    /// The rules of the account alone, as its row has them.
    fn from(account: &AccountRow) -> Rules {
        let core = &account.policy.core;
        Rules {
            lives: core.credential_ttl,
            company: Company::of(core.sso_required, core.sso_max_age),
            min_client: account.min_client,
        }
    }
}

impl From<&Policy> for Rules {
    fn from(policy: &Policy) -> Rules {
        Rules {
            lives: policy.credential_ttl,
            company: Company::of(policy.sso_required, policy.sso_max_age),
            min_client: min_client(policy),
        }
    }
}

impl Rules {
    /// The rules for this person. The row of the account has a copy of its rules, and only the team log says in which
    /// groups he is. An account whose log has no entry has no groups.
    ///
    /// # Errors
    ///
    /// The store did not answer, or the log cannot be read. Nobody gets a credential by the looser rules then.
    pub(crate) fn of_person(
        view: &impl RegistryRead,
        teams: &dyn TeamStates,
        account: &AccountRow,
        member: &MemberId,
        now: LeaderTime,
    ) -> Result<Rules, StoreError> {
        let of_account = Rules::from(account);
        match member_policy(view, teams, &account.account, member, now) {
            Ok(policy) => Ok(of_account.and(Rules::from(&policy))),
            Err(NoTeam::NotBegun) => Ok(of_account),
            Err(NoTeam::Unreadable(why)) => Err(why),
        }
    }

    /// These rules, and the ones of the groups in which this person is now. For whoever has the team at hand.
    pub(crate) fn with_team(self, team: &TeamState, member: &MemberId, now: LeaderTime) -> Rules {
        self.and(Rules::from(&policy_of(team, member, now)))
    }

    /// The strictest rules of both.
    fn and(self, other: Rules) -> Rules {
        Rules {
            lives: self.lives.min(other.lives),
            company: self.company.and(other.company),
            min_client: self.min_client.max(other.min_client),
        }
    }

    /// How long the credential lives.
    pub(crate) fn lives(&self) -> Span {
        credential_ttl(self.lives)
    }

    /// Whether this program is new enough.
    pub(crate) fn takes(
        &self,
        client: ClientVersion,
        role: AccountRole,
    ) -> Result<(), RefreshRefusal> {
        match self.min_client {
            Some(min) if client < min && holds_back(role) => {
                Err(RefreshRefusal::ClientTooOld { min })
            }
            Some(_) | None => Ok(()),
        }
    }

    /// The sign-in at the company, for the credential. Nothing is in it when nobody asks for one, or when an owner has
    /// none that counts.
    pub(crate) fn company(
        &self,
        role: AccountRole,
        now: LeaderTime,
        offered: Option<&SsoFacts>,
    ) -> Result<Option<SsoFacts>, RefreshRefusal> {
        let max_age = match self.company {
            Company::NotAsked => return Ok(None),
            Company::SignsIn { max_age } => max_age,
        };
        match fresh(max_age, now, offered.map(|facts| facts.auth_time)) {
            Ok(()) => Ok(offered.cloned()),
            Err(refusal) if holds_back(role) => Err(refusal),
            Err(_) => Ok(None),
        }
    }

    /// Whether a credential of somebody with this role still counts at `now`.
    ///
    /// Example: Carl got one in the morning and was put into finance at noon. Finance has to sign in at the company, and
    /// his credential does not say that he did. An owner who is an ordinary member since noon is asked the same.
    ///
    /// The sign-in has to have been young enough when the credential was given out, as [`Rules::company`] has asked. So
    /// a credential that these same rules have given goes on until its end.
    pub(crate) fn go_on(&self, role: AccountRole, given: Given, now: LeaderTime) -> GoesOn {
        // no such time in the calendar: it lies after every end
        let end = given.since.checked_add(self.lives());
        if end.is_some_and(|end| now >= end) {
            return GoesOn::No;
        }
        let max_age = match self.company {
            Company::NotAsked => return GoesOn::Yes,
            Company::SignsIn { max_age } => max_age,
        };
        match fresh(max_age, given.since, given.signed_in) {
            Err(_) if holds_back(role) => GoesOn::No,
            Ok(()) | Err(_) => GoesOn::Yes,
        }
    }
}

/// Whether such a rule holds this role back.
fn holds_back(role: AccountRole) -> bool {
    match role {
        AccountRole::Owner => false,
        AccountRole::Admin
        | AccountRole::GroupAdmin
        | AccountRole::Helpdesk
        | AccountRole::Member
        | AccountRole::Guest => true,
    }
}

/// Whether there is a sign-in, and whether it was young enough at `then`. One from the future is not.
fn fresh(
    max_age: Option<Span>,
    then: LeaderTime,
    signed_in: Option<LeaderTime>,
) -> Result<(), RefreshRefusal> {
    let signed_in = signed_in.ok_or(RefreshRefusal::SsoRequired)?;
    let Some(max_age) = max_age else {
        return Ok(());
    };
    match then.elapsed_since(signed_in) {
        Some(age) if age <= max_age => Ok(()),
        Some(_) | None => Err(RefreshRefusal::SsoStale),
    }
}
