//! What somebody pays for, and what it costs here: `entitlement_put` and `price_list`.
//!
//! ```text
//!  the payments service ── signs ──► entitlement ── anybody ──► entitlement_put ──► the registry
//!                                                                                     │ is it a payments key of the map?
//!                                                                                     │ is it newer than the last one?
//!                                                                                     ▼
//!                                                          the row of the account: seats, bytes, the end of the time
//! ```
//!
//! This server only looks whether the body is an entitlement of an account. Whether it counts is decided when the order
//! applies, on every server of the group and with the keys that the registry has then ([`Entitlements`]). So a key that
//! was revoked a second ago is refused, and no server lets one in by itself.
//!
//! Example: Anna had 2 TB and holds 1.5 TB. She goes down to 1 TB. The entitlement for 1 TB comes here, and in the step
//! in which it counts her account takes no more files. She can still read and delete.

use std::sync::Arc;

use azlin_creds::{verify_entitlement, EntitlementClaims, EntitlementFor, SignedEntitlement};
use azlin_known::Read;
use azlin_proto::raft::{RaftRequest, RaftResponse};
use azlin_regbase::{AccountId, AnchorSet, LeaderTime, SignedBytes};
use azlin_registry::account::{
    AccountOutcome, AccountRefusal, AccountWrite, EntitlementError, EntitlementFacts,
    EntitlementPut as TakeThis, EntitlementVerifier,
};
use azlin_registry::dispatch::{Answer, Command};
use azlin_wire::bad::Bad;
use azlin_wire::ids::{EntitlementNumber, PricesNumber};
use azlin_wire::limits::DOCUMENT_MOST;
use azlin_wire::verbs::{
    EntitlementPut, EntitlementPutAnswer, EntitlementTaken, PriceListAnswer, PriceTable, SignUp,
};
use bytes::Bytes;

use super::allowed::orders::Order;
use super::allowed::{may, About, Allowed, Asked};
use super::answer::Refused;
use super::between::Body;
use super::reply::{whole, Reply};
use super::store::Store;
use crate::s3d::meta::registry::order;

// ---- entitlement_put ----

impl Asked for EntitlementPut {
    /// The body names the account. So this says nothing about it, and the right to bring one is that of the service.
    fn about(&self) -> About {
        About::Account
    }
}

/// An entitlement on its way to the registry. Nobody has checked its signature yet.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Brought {
    account: AccountId,
    number: EntitlementNumber,
    signed: SignedBytes,
}

/// What the registry made of it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Taken {
    Now,
    Already,
    Older { newest: u64 },
    AnotherWithThisNumber,
}

/// The body is no entitlement of an account.
fn no_entitlement() -> Refused {
    let field = "entitlement";
    Refused::Bad(Bad::NotAllowed { field })
}

impl Brought {
    /// # Errors
    /// It is no entitlement, or it is an invitation. That one belongs to whoever shows its secret first, so it comes
    /// with the first entry of a team log, which brings the secret.
    fn read(body: Vec<u8>) -> Result<Brought, Refused> {
        let paper = SignedEntitlement::decode(&body).map_err(|_| no_entitlement())?;
        let EntitlementFor::Account(account) = paper.claims().whom else {
            return Err(no_entitlement());
        };
        Ok(Brought {
            account,
            number: EntitlementNumber::new(paper.claims().version).ok_or_else(no_entitlement)?,
            signed: SignedBytes::new(body).map_err(|_| no_entitlement())?,
        })
    }
}

impl Order<may::Service> for Brought {
    type Done = Taken;

    const DOING: &'static str = "taking an entitlement";

    fn request(self) -> Result<RaftRequest, Refused> {
        Ok(order::request(&Command::Entitlement(TakeThis {
            account: self.account,
            signed: self.signed,
        })))
    }

    fn done(said: RaftResponse) -> Result<Taken, Refused> {
        match order::answer(said)? {
            Answer::Account(outcome) => taken(&outcome),
            other => Err(order::another(&other)),
        }
    }
}

fn taken(outcome: &AccountOutcome) -> Result<Taken, Refused> {
    let why = match outcome {
        AccountOutcome::Done(reply) => {
            return Ok(match reply.write {
                AccountWrite::Created | AccountWrite::Updated => Taken::Now,
                AccountWrite::Unchanged => Taken::Already,
            })
        }
        AccountOutcome::Stale { current } => return Ok(Taken::Older { newest: *current }),
        AccountOutcome::Refused(why) => why,
    };
    Err(match why {
        AccountRefusal::EntitlementConflict => return Ok(Taken::AnotherWithThisNumber),
        AccountRefusal::BadEntitlement => Refused::NotProven,
        AccountRefusal::KeyRevoked => {
            log::error!(target: "azlin::pay", "somebody brought an entitlement that a revoked payments key signed");
            Refused::NotProven
        }
        // a smaller kind too: a business does not become a team by a payment, and its next version would say the same
        AccountRefusal::WrongAccount
        | AccountRefusal::IssuedInTheFuture
        | AccountRefusal::KindGoesDown => no_entitlement(),
        // they are the answers to other orders
        AccountRefusal::BadOperatorRow
        | AccountRefusal::GraceTooLong
        | AccountRefusal::BanInThePast
        | AccountRefusal::NoSuchAccount
        | AccountRefusal::NoSuchKey
        | AccountRefusal::NotDeleting
        | AccountRefusal::NotLocked
        | AccountRefusal::AccountBanned
        | AccountRefusal::InvitationUsed
        | AccountRefusal::InvitationOver => {
            log::error!(target: "azlin::pay", "the registry refused an entitlement with a word that is not for one: {why:?}");
            Refused::NotReadable
        }
    })
}

pub(super) async fn entitlement_put<S: Store>(
    allowed: Allowed<S, may::Service>,
    _ask: EntitlementPut,
    body: &mut impl Body,
) -> Result<Reply<S>, Refused> {
    let brought = Brought::read(whole(body, u64::from(DOCUMENT_MOST)).await?)?;
    let number = brought.number;
    let outcome = match allowed.order(brought).await? {
        Taken::Now => EntitlementTaken::Now { number },
        Taken::Already => EntitlementTaken::Already,
        Taken::Older { newest } => EntitlementTaken::Older {
            // the registry keeps no entitlement with the number 0
            newest: EntitlementNumber::new(newest).ok_or(Refused::NotReadable)?,
        },
        Taken::AnotherWithThisNumber => EntitlementTaken::AnotherWithThisNumber,
    };
    Reply::header(EntitlementPutAnswer { outcome })
}

/// Checks an entitlement when its order applies: with the payments keys that the registry has, and at the time of the
/// entry. Every server of the group comes to the same answer.
pub struct Entitlements;

impl EntitlementVerifier for Entitlements {
    fn verify(
        &self,
        signed: &SignedBytes,
        account: &AccountId,
        anchors: &AnchorSet,
        now: LeaderTime,
    ) -> Result<EntitlementFacts, EntitlementError> {
        let paper = SignedEntitlement::decode(signed.as_bytes())
            .map_err(|_| EntitlementError::Malformed)?;
        // an invitation is for the first who shows its secret, so it is for no account here
        let verified = verify_entitlement(&paper, anchors, now)
            .and_then(|genuine| genuine.for_account(*account))
            .map_err(why_not)?;
        let EntitlementClaims {
            whom: _,
            kind,
            seats,
            quota,
            retention,
            features,
            period_until,
            state,
            regions_allowed,
            issued_at,
            version,
        } = verified.claims().clone();
        // the first one of an account has the number 1, and 0 is what stands in a row that never had one
        if version == 0 {
            return Err(EntitlementError::Malformed);
        }
        Ok(EntitlementFacts {
            kind,
            seats,
            quota,
            retention,
            features,
            period_until,
            state,
            regions_allowed,
            issued_at,
            version,
        })
    }
}

fn why_not(why: azlin_creds::EntitlementError) -> EntitlementError {
    use azlin_creds::EntitlementError as Why;
    match why {
        Why::UnknownKey => EntitlementError::UnknownKey,
        Why::KeyWindow => EntitlementError::KeyWindow,
        Why::NotYetIssued => EntitlementError::NotYetIssued,
        Why::Revoked => EntitlementError::KeyRevoked,
        Why::Malformed => EntitlementError::Malformed,
        Why::ForSomebodyElse => EntitlementError::ForSomebodyElse,
        Why::Over => EntitlementError::Over,
        // the last two are said to whoever signs, never to whoever checks
        Why::BadSignature | Why::Sign(_) | Why::SignerFault => EntitlementError::BadSignature,
    }
}

// ---- price_list ----

/// What this server knows of the prices.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Prices {
    /// How somebody gets an account here.
    pub sign_up: SignUp,
    pub list: Listed,
}

/// The list of the prices.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Listed {
    /// The operator has signed none. That is not "it costs nothing".
    NotSigned,
    /// The bytes of an `azlin_cluster_map::prices::SignedPrices`, and the number of the list that is sold by now.
    Signed { number: PricesNumber, bytes: Bytes },
}

/// Says what an account costs here. The one who asks checks the signature, so this hands the bytes on as they are.
///
/// # Errors
/// This server has not read the prices. It never says "there are none" for that.
pub(super) fn price_list<S: Store>(prices: Read<Arc<Prices>>) -> Result<Reply<S>, Refused> {
    let prices = match prices {
        Read::Known(prices) => prices,
        Read::NotThere | Read::NotKnown(_) => return Err(Refused::NotReadable),
    };
    let sign_up = prices.sign_up;
    match &prices.list {
        Listed::NotSigned => Reply::header(PriceListAnswer {
            sign_up,
            list: PriceTable::None,
        }),
        Listed::Signed { number, bytes } => {
            let list = PriceTable::Signed { number: *number };
            Reply::bytes(PriceListAnswer { sign_up, list }, bytes.clone())
        }
    }
}

#[cfg(test)]
#[path = "pay_test.rs"]
mod tests;
