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

use azlin_keys::Span;
use azlin_policy::Policy;
use azlin_regbase::{AccountRole, ClientVersion, LeaderTime, MemberId};

use crate::dispatch::team_log::{member_policy, NoTeam, TeamStates};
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
        match fresh(max_age, now, offered) {
            Ok(facts) => Ok(Some(facts.clone())),
            Err(refusal) if holds_back(role) => Err(refusal),
            Err(_) => Ok(None),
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

/// The sign-in, when it is young enough. One from the future is not.
fn fresh(
    max_age: Option<Span>,
    now: LeaderTime,
    offered: Option<&SsoFacts>,
) -> Result<&SsoFacts, RefreshRefusal> {
    let facts = offered.ok_or(RefreshRefusal::SsoRequired)?;
    let Some(max_age) = max_age else {
        return Ok(facts);
    };
    match now.elapsed_since(facts.auth_time) {
        Some(age) if age <= max_age => Ok(facts),
        Some(_) | None => Err(RefreshRefusal::SsoStale),
    }
}
