//! The leader carries on with the accounts that their owners have deleted.
//!
//! Fourteen days after the order an account goes for good. `azlin_registry::erase` says what is left of it, and every step is an entry of its
//! own that takes 500 rows at most. So a drive with a million files goes, and in the meantime others save theirs:
//!
//! ```text
//!  look: Anna's account, Carl's account   ->  one step for Anna, one for Carl
//!  look: Anna's account                   ->  one more for Anna
//!  look: no account                       ->  the clocks are not asked, and no entry is written
//! ```
//!
//! What is due depends on the time. By a clock that is a year ahead the fourteen days of every order would be over, and so would each lock on a
//! file. So before the first step the leader asks the signed time servers and the other voters ([`AsksClocks`]).
//!
//! No server believes the leader that an account goes: each reads the owner's order in the team log itself before the deletion begins.

use std::collections::{BTreeMap, BTreeSet};
use std::future::Future;
use std::sync::Arc;

use azlin_erasure::{propose, Went};
use azlin_regbase::{AccountId, LeaderTime};
use azlin_registry::apply::Refusal;
use azlin_registry::dispatch::{Answer, Command};
use azlin_registry::erase::{due, Due, EraseRefused, EraseReply};
use azlin_registry::store::PageLimit;
use azlin_timeguard::{MassKind, MassPermit, SteadyTime};

use super::issue::Leads;
use crate::s3d::{Node, NodeError};

/// The most steps in one look. These are 32,000 rows, and a look comes once a minute.
const STEPS_MOST: usize = 64;

/// The answer to "may many things be deleted now, because time went by?".
#[derive(Debug)]
pub enum Permit {
    /// The clocks fit the signed time. It is good for some minutes.
    Given(Arc<MassPermit>),
    /// The time is not certain, and then the status of this server says why and since when. Or another server leads now.
    Waits,
}

/// Asks what time it is before many things are deleted.
pub trait AsksClocks: Sync {
    /// `up_to` is the latest date by which something is deleted.
    fn permit(&self, kind: MassKind, up_to: LeaderTime) -> impl Future<Output = Permit> + Send;

    /// The clock by which a permit ends.
    fn steady(&self) -> SteadyTime;
}

impl AsksClocks for Node {
    async fn permit(&self, kind: MassKind, up_to: LeaderTime) -> Permit {
        match self.raft.permit(kind, up_to).await {
            Ok(permit) => Permit::Given(permit),
            Err(why) => {
                log::debug!(target: "azlin::registry", "the deletion of accounts waits: {why}");
                Permit::Waits
            }
        }
    }

    fn steady(&self) -> SteadyTime {
        self.raft.time().steady()
    }
}

/// Does the steps that are due, and gives one line for each account that does not go on.
pub async fn go_on(leader: &impl Leads, clocks: &impl AsksClocks) -> Vec<String> {
    let mut faults = Vec::new();
    let mut permit = None;
    // No more steps for these in this look.
    let mut rest = BTreeSet::new();
    let mut refused = BTreeMap::new();
    let mut left = STEPS_MOST;
    while left > 0 {
        let now = match leader.now() {
            Ok(now) => now,
            // The next look tries again, and by then another server may lead.
            Err(why) => {
                log::warn!(target: "azlin::registry", "the deletion of accounts waits: {why}");
                return faults;
            }
        };
        let found = leader
            .look_with(move |view, checks| due(&view, checks.teams, now, PageLimit::MAX))
            .await;
        let found = match found {
            Ok(found) => found,
            Err(why) => {
                faults.push(format!("which accounts have to go was not read: {why}"));
                return faults;
            }
        };
        for account in found.damaged {
            if rest.insert(account) {
                faults.push(stays(&account, "its team log is damaged"));
            }
        }
        let steps = found.steps.into_iter();
        let steps = steps.filter(|step| !rest.contains(&whose(step)));
        let steps: Vec<Due> = steps.take(left).collect();
        if steps.is_empty() {
            return faults;
        }
        let good = match &permit {
            Some(good) => Arc::clone(good),
            None => match clocks.permit(MassKind::AccountErase, now).await {
                Permit::Given(new) => {
                    permit = Some(Arc::clone(&new));
                    new
                }
                Permit::Waits => return faults,
            },
        };
        for step in steps {
            left -= 1;
            let account = whose(&step);
            let order = match propose(step.ask(), &good, clocks.steady()) {
                Ok(proposal) => Command::Erase(proposal.command()),
                // The next look asks the clocks again.
                Err(why) => {
                    log::info!(target: "azlin::registry", "the deletion of accounts goes on in a minute: {why}");
                    return faults;
                }
            };
            match leader.log(&order).await {
                Ok(Answer::Erase(EraseReply::Begun | EraseReply::Went(Went::More))) => {}
                Ok(Answer::Erase(EraseReply::Went(
                    Went::Waits { .. } | Went::Banned | Went::Gone | Went::NotUnderWay,
                ))) => {
                    rest.insert(account);
                }
                // Example: Anna has stopped the deletion just now. Then the next question does not name her account any more.
                // When it does, and the group says no again, something is wrong.
                Ok(Answer::Erase(EraseReply::Refused(why))) => {
                    let before: Option<EraseRefused> = refused.insert(account, why);
                    if before.is_some() {
                        rest.insert(account);
                        faults.push(stays(&account, why.reason()));
                    }
                }
                // Two rows contradict each other. The others go on.
                Ok(other) => {
                    rest.insert(account);
                    faults.push(stays(&account, &format!("{other:?}")));
                }
                // Another server leads now, or most of them are away. That holds for the other accounts too.
                Err(why @ (NodeError::Unavailable(_) | NodeError::MaybeApplied(_))) => {
                    log::warn!(target: "azlin::registry", "a step of a deletion was not logged: {why}");
                    return faults;
                }
                // Example: a row of this account is damaged, so no server can apply the step, and it is not logged.
                Err(why) => {
                    rest.insert(account);
                    faults.push(stays(&account, &why.to_string()));
                }
            }
        }
    }
    faults
}

const fn whose(step: &Due) -> AccountId {
    match step {
        Due::Begin(order) => order.account(),
        Due::GoOn(erasing) => erasing.account,
    }
}

fn stays(account: &AccountId, why: &str) -> String {
    format!("{account:?} was deleted by its owner, and its data stays: {why}")
}

#[cfg(test)]
#[path = "deletions_test.rs"]
mod tests;
