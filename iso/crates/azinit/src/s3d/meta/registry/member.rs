//! `member_assert`: a signed paper that says who somebody is in his account.
//!
//! A meeting or the service that sends mail does not read the storage, and has to know all the same whether Anna is an
//! owner and in which groups she is. Her laptop asks for this paper and shows it there. It is good for ten minutes and
//! only together with a signature of the laptop's key, so whoever copies it has nothing (`azlin_creds::assertion`).
//!
//! The leader of the metadata group makes it, from its rows as they are now. So whoever was taken out gets none, also with
//! a credential that has hours left, and also when the server that he asks has not heard of it yet. What he has in his
//! hand counts for ten minutes more, and no service has to ask the storage about him.
//!
//! Nothing is written into the log: the paper changes nothing.

use azlin_creds::{AssertionClaims, VerifyRules};
use azlin_proto::contract4::native::Right;
use azlin_regbase::LeaderTime;
use azlin_registry::canon::{from_slice, to_vec};
use azlin_registry::check::{may, About, Asker, Known, May, Whether};
use azlin_registry::dispatch::team_log::{team_now, NoTeam};
use azlin_registry::dispatch::Checks;
use azlin_registry::entries::team_place;
use azlin_registry::restore::newest_of_storage;
use azlin_registry::{RegistryRead, StoreError};
use azlin_wire::refuse::WhatRevoked;
use serde::{Deserialize, Serialize};

use super::issue::Leads;
use crate::s3d::NodeError;

/// The question for a paper, on its way from the server that somebody talks to, to the leader.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AskedPaper {
    /// Who asks: what the credential says that he showed on his connection.
    known: Vec<u8>,
}

impl AskedPaper {
    #[must_use]
    pub fn of(known: &Known) -> AskedPaper {
        AskedPaper {
            known: to_vec(known),
        }
    }
}

/// Who asks is nobody's business in a log.
impl std::fmt::Debug for AskedPaper {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "AskedPaper({} bytes)", self.known.len())
    }
}

/// What came of it.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Paper {
    /// An `azlin_creds::Assertion`.
    Signed {
        paper: Vec<u8>,
        /// The first second in which it no longer counts, since 1970.
        until: u64,
    },
    /// By the leader's rows he gets none. The server that was asked reads as far as the leader has, and then finds out why.
    MayNot,
    /// Nothing was signed now. Asking again soon helps.
    NotNow,
}

/// A paper that somebody can show does not belong into a log.
impl std::fmt::Debug for Paper {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Paper::Signed { until, .. } => write!(f, "Signed(.., until {until})"),
            Paper::MayNot => f.write_str("MayNot"),
            Paper::NotNow => f.write_str("NotNow"),
        }
    }
}

/// What the rows say about whoever asks.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Facts {
    Member(Box<AssertionClaims>),
    /// Never [`May::Yes`].
    MayNot(May),
}

/// Signs a paper for whoever asks, or says that he gets none.
///
/// Only the leader of the metadata group calls it.
///
/// # Errors
/// The rows were not read, or this server does not know what time it is. That is neither a yes nor a no, and the question can be asked again.
pub async fn assert_member(leader: &impl Leads, asked: &AskedPaper) -> Result<Paper, NodeError> {
    let known: Known = from_slice(&asked.known).map_err(|why| {
        // the server in between has written it, so this is a fault of that server
        NodeError::Internal(format!("who asks for a paper does not read: {why}"))
    })?;
    let key = match leader.signs().open().await {
        Ok(key) => key,
        Err(why) => return Ok(not_now("no credential key", &why)),
    };
    let now = leader.now()?;
    let found = leader.look_with(move |view, checks| facts(view, checks, &known, now));
    let facts = match found.await? {
        Facts::Member(facts) => *facts,
        Facts::MayNot(why) => {
            log::info!(target: "azlin::registry", "somebody gets no paper about himself: {why}");
            return Ok(Paper::MayNot);
        }
    };
    let until = facts.expires.as_secs();
    match leader.signs().assertion(key, facts).await {
        Ok(paper) => Ok(Paper::Signed { paper, until }),
        Err(why) => Ok(not_now("it was not signed", &why)),
    }
}

fn not_now(what: &'static str, why: &dyn std::fmt::Debug) -> Paper {
    log::warn!(target: "azlin::registry", "no paper about a member is given out now, {what}: {why:?}");
    Paper::NotNow
}

/// The facts for the paper, all from one state of the rows: whether he may ask at all, who he is, and in which groups.
///
/// More than 128 groups are cut down to the nearest ones ([`azlin_teamlog::ASSERTION_GROUPS_MAX`]). A service that gets
/// that many asks for a group that is not among them.
fn facts(
    view: &dyn RegistryRead,
    checks: &Checks<'_>,
    known: &Known,
    now: LeaderTime,
) -> Result<Facts, StoreError> {
    let who = known.who;
    // An app has no device, and neither has a link. The paper names one, and so nobody can use the paper of an app.
    let Some(device) = who.device else {
        return Ok(Facts::MayNot(May::Smaller));
    };
    let whether = Whether {
        asker: Asker::Known(Box::new(known.clone())),
        right: Right::Own,
        about: About::Account,
    };
    match may(view, checks.teams, &whether, now)? {
        May::Yes(_) => {}
        no @ (May::Never
        | May::Smaller
        | May::Ended
        | May::Behind
        | May::Expired
        | May::Revoked(_)) => return Ok(Facts::MayNot(no)),
    }
    let team = match team_now(view, checks.teams, &who.account, now) {
        Ok(team) => team,
        Err(NoTeam::NotBegun) => return Ok(Facts::MayNot(May::Behind)),
        Err(NoTeam::Unreadable(why)) => return Err(why),
    };
    // `may` has just read these three, in this very state
    let gone = StoreError::Corrupt("a member who may ask and is not there");
    let member = team.member(&who.member).ok_or(gone)?;
    let place = team_place(view, &who.account, newest_of_storage(view)?)?.ok_or(gone)?;
    let row = view.device(&device)?.ok_or(gone)?;
    // a key of a kind that is no longer in use signs nothing, so the paper would be good for nobody
    let Ok(signer) = row.keys.signer() else {
        return Ok(Facts::MayNot(May::Revoked(WhatRevoked::Device)));
    };
    let good_for = VerifyRules::DEFAULT.max_assertion_lifetime;
    let Some(expires) = now.checked_add(good_for) else {
        return Err(StoreError::Corrupt("the time of the group"));
    };
    Ok(Facts::Member(Box::new(AssertionClaims {
        account: who.account,
        member: who.member,
        device,
        role: member.role,
        groups: team.assertion_groups(&who.member, now).ids,
        issued: now,
        expires,
        holder: signer.id(),
        place,
    })))
}

#[cfg(test)]
#[path = "../registry_member_test.rs"]
mod tests;
