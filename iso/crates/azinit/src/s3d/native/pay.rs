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
//! Anybody may bring a paper, also somebody without an account: the signature says who made it, and not the connection. So
//! this server checks it first, with the payments keys that it has read ([`Brought::check`]), and only a good one becomes an
//! order. Somebody who sends a thousand forged papers keeps one server busy with a thousand signatures, and the metadata
//! group hears nothing of it.
//!
//! A good paper that changes nothing becomes no order either ([`Brought::here`]). Anna has her own entitlement, and could
//! bring it a thousand times. This server reads the row of her account and says that the storage has it already.
//!
//! Whether the paper counts is decided when the order applies, on every server of the group and with the keys that the
//! registry has then ([`Entitlements`]). So a key that was revoked a second ago is refused, and no server lets one in by
//! itself.
//!
//! A paper can be an invitation too: it is for whoever shows a secret first, and names no account. The registry writes it
//! down, and the first entry of a new team log brings the secret.
//!
//! Example: Anna had 2 TB and holds 1.5 TB. She goes down to 1 TB. The entitlement for 1 TB comes here, and in the step
//! in which it counts her account takes no more files. She can still read and delete.

use std::sync::Arc;

use azlin_creds::{verify_entitlement, EntitlementClaims, EntitlementFor, SignedEntitlement};
use azlin_known::Read;
use azlin_proto::raft::{RaftRequest, RaftResponse};
use azlin_regbase::{AccountId, AnchorSet, LeaderTime, LogIndex, MetaGroupId, SignedBytes};
use azlin_registry::account::{
    apply_entitlement, apply_invitation, AccountOutcome, AccountRefusal, AccountWrite,
    EntitlementError, EntitlementFacts, EntitlementPut as TakeThis, EntitlementVerifier,
    InvitationOutcome, InvitationPut, PolicyDefaults,
};
use azlin_registry::dispatch::{Answer, Checks, Command};
use azlin_registry::{ApplyCtx, ApplyError, RegistryRead, StoreError, Sure};
use azlin_seams::Hash48;
use azlin_wire::bad::Bad;
use azlin_wire::ids::{EntitlementNumber, PricesNumber};
use azlin_wire::limits::DOCUMENT_MOST;
use azlin_wire::verbs::{
    EntitlementPut, EntitlementPutAnswer, EntitlementTaken, PriceListAnswer, PriceTable, SignUp,
    WhyNever,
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
    /// The body says whom it is for, so this says nothing about it.
    fn about(&self) -> About {
        About::Account
    }
}

/// An entitlement on its way to the registry.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Brought {
    whom: EntitlementFor,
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
    Never(WhyNever),
}

/// Whether a paper needs the metadata group.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Here {
    /// It would change something, and only the group can do that.
    NeedsTheGroup,
    /// It would change nothing. This is what the group would say to it.
    ChangesNothing(Result<Taken, Refused>),
}

/// The body is no entitlement that counts today.
fn no_entitlement() -> Refused {
    let field = "entitlement";
    Refused::Bad(Bad::NotAllowed { field })
}

impl Brought {
    /// # Errors
    /// It is no entitlement.
    fn read(body: Vec<u8>) -> Result<Brought, Refused> {
        let paper = SignedEntitlement::decode(&body).map_err(|_| no_entitlement())?;
        Ok(Brought {
            whom: paper.claims().whom,
            number: EntitlementNumber::new(paper.claims().version).ok_or_else(no_entitlement)?,
            signed: SignedBytes::new(body).map_err(|_| no_entitlement())?,
        })
    }

    /// Whether a payments key in `anchors` has signed it, for today. The group checks it again.
    ///
    /// # Errors
    /// None has, or it is no entitlement yet.
    fn check(&self, anchors: &AnchorSet, now: LeaderTime) -> Result<(), Refused> {
        let verdict = match &self.whom {
            EntitlementFor::Account(account) => {
                Entitlements.verify(&self.signed, account, anchors, now)
            }
            EntitlementFor::FirstWhoShows(hash) => {
                Entitlements.invitation(&self.signed, hash, anchors, now)
            }
        };
        match verdict {
            // An invitation is over: the paper is good, and its answer is a word of its own.
            Ok(_) | Err(EntitlementError::Over) => Ok(()),
            Err(
                EntitlementError::BadSignature
                | EntitlementError::UnknownKey
                | EntitlementError::KeyWindow
                | EntitlementError::KeyRevoked,
            ) => Err(Refused::NotProven),
            Err(
                EntitlementError::Malformed
                | EntitlementError::NotYetIssued
                | EntitlementError::ForSomebodyElse,
            ) => Err(no_entitlement()),
        }
    }

    /// Whether the group has to hear of it. The registry's own code answers, with the rows of this server, and what it
    /// would write is thrown away.
    ///
    /// The rows can be some entries behind the group. An account only ever gets a higher number and a larger kind, so
    /// what changes nothing here changes nothing there. *Example:* this server has number 3 and the group has number 5.
    /// To a paper with number 2 both say that it is older.
    /// Only after a theft of the payments key can the number fall. A server that has not read of it yet says for some
    /// seconds that the account has the number of the thief.
    ///
    /// # Errors
    /// The rows cannot be read now.
    fn here(
        &self,
        rows: &dyn RegistryRead,
        papers: &dyn EntitlementVerifier,
        policies: &dyn PolicyDefaults,
        now: LeaderTime,
    ) -> Result<Here, StoreError> {
        // They stand only in what would be written. A payment begins no wait and ends none.
        let ctx = ApplyCtx::new(MetaGroupId::FIRST, LogIndex::new(0), now, Sure::NotAgreed);
        let signed = self.signed.clone();
        let failed = |why| match why {
            ApplyError::Store(why) => why,
            ApplyError::Invariant(_) => StoreError::Corrupt("the row of an account"),
        };
        let (changes, said) = match self.whom {
            EntitlementFor::Account(account) => {
                let order = TakeThis { account, signed };
                let done = apply_entitlement(&rows, papers, policies, &ctx, &order);
                let done = done.map_err(failed)?;
                (done.changes, taken(&done.reply))
            }
            EntitlementFor::FirstWhoShows(secret_hash) => {
                let order = InvitationPut {
                    secret_hash,
                    signed,
                };
                let done = apply_invitation(&rows, papers, &ctx, &order).map_err(failed)?;
                (done.changes, written_down(done.reply))
            }
        };
        Ok(if changes.is_empty() {
            Here::ChangesNothing(said)
        } else {
            Here::NeedsTheGroup
        })
    }
}

impl Order<may::Service> for Brought {
    type Done = Taken;

    const DOING: &'static str = "taking an entitlement";

    fn request(self) -> Result<RaftRequest, Refused> {
        let Brought { whom, signed, .. } = self;
        Ok(order::request(&match whom {
            EntitlementFor::Account(account) => Command::Entitlement(TakeThis { account, signed }),
            EntitlementFor::FirstWhoShows(secret_hash) => Command::Invitation(InvitationPut {
                secret_hash,
                signed,
            }),
        }))
    }

    fn done(said: RaftResponse) -> Result<Taken, Refused> {
        match order::answer(said)? {
            Answer::Account(outcome) => taken(&outcome),
            Answer::Invitation(outcome) => written_down(outcome),
            other => Err(order::another(&other)),
        }
    }
}

fn taken(outcome: &AccountOutcome) -> Result<Taken, Refused> {
    match outcome {
        AccountOutcome::Done(reply) => Ok(match reply.write {
            AccountWrite::Created | AccountWrite::Updated => Taken::Now,
            AccountWrite::Unchanged => Taken::Already,
        }),
        AccountOutcome::Stale { current } => Ok(Taken::Older { newest: *current }),
        AccountOutcome::Refused(why) => refused(*why),
    }
}

fn written_down(outcome: InvitationOutcome) -> Result<Taken, Refused> {
    match outcome {
        InvitationOutcome::Open => Ok(Taken::Now),
        InvitationOutcome::Already => Ok(Taken::Already),
        InvitationOutcome::Refused(why) => refused(why),
    }
}

/// What a refusal of the registry says to the one who brought the paper.
fn refused(why: AccountRefusal) -> Result<Taken, Refused> {
    Err(match why {
        // an invitation is one of a kind, so another one with the same secret is a second one with the same number
        AccountRefusal::EntitlementConflict | AccountRefusal::InvitationUsed => {
            return Ok(Taken::AnotherWithThisNumber)
        }
        AccountRefusal::BadEntitlement => Refused::NotProven,
        AccountRefusal::KeyRevoked => {
            log::error!(target: "azlin::pay", "somebody brought an entitlement that a revoked payments key signed");
            Refused::NotProven
        }
        // These stay as they are however often the paper comes, so whoever brings it hears that it is no use.
        AccountRefusal::Erased => return Ok(Taken::Never(WhyNever::Erased)),
        AccountRefusal::KindGoesDown => return Ok(Taken::Never(WhyNever::SmallerKind)),
        AccountRefusal::InvitationOver => return Ok(Taken::Never(WhyNever::Over)),
        AccountRefusal::WrongAccount | AccountRefusal::IssuedInTheFuture => no_entitlement(),
        // they are the answers to other orders
        AccountRefusal::BadOperatorRow
        | AccountRefusal::GraceTooLong
        | AccountRefusal::BanInThePast
        | AccountRefusal::NoSuchAccount
        | AccountRefusal::NoSuchKey
        | AccountRefusal::NotDeleting
        | AccountRefusal::NotErased
        | AccountRefusal::NoSuchLink
        | AccountRefusal::StillPaid
        | AccountRefusal::AccountBanned => {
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
    let anchors = allowed
        .look(|rows: &dyn RegistryRead| rows.anchors())
        .await?;
    let now = allowed.free().now();
    // This comes first: a forged paper never makes the server hold its rows for as long as a signature takes.
    brought.check(&anchors, now)?;
    let paper = brought.clone();
    let here = allowed.look_with(move |rows: &dyn RegistryRead, checks: &Checks<'_>| {
        paper.here(rows, checks.entitlement, checks.defaults, now)
    });
    let taken = match here.await? {
        Here::ChangesNothing(said) => said?,
        Here::NeedsTheGroup => allowed.order(brought).await?,
    };
    let outcome = match taken {
        Taken::Now => EntitlementTaken::Now { number },
        Taken::Already => EntitlementTaken::Already,
        Taken::Older { newest } => EntitlementTaken::Older {
            // the registry keeps no entitlement with the number 0
            newest: EntitlementNumber::new(newest).ok_or(Refused::NotReadable)?,
        },
        Taken::AnotherWithThisNumber => EntitlementTaken::AnotherWithThisNumber,
        Taken::Never(why) => EntitlementTaken::Never { why },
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
        facts_of(verified.claims().clone())
    }

    fn invitation(
        &self,
        signed: &SignedBytes,
        secret_hash: &Hash48,
        anchors: &AnchorSet,
        now: LeaderTime,
    ) -> Result<EntitlementFacts, EntitlementError> {
        let paper = SignedEntitlement::decode(signed.as_bytes())
            .map_err(|_| EntitlementError::Malformed)?;
        let genuine = verify_entitlement(&paper, anchors, now).map_err(why_not)?;
        // The registry has the hash of the secret and not the secret. Whoever brings the secret has it compared before.
        let waits = genuine.waits().ok_or(EntitlementError::ForSomebodyElse)?;
        if waits.secret_hash != *secret_hash {
            return Err(EntitlementError::ForSomebodyElse);
        }
        if waits.over_from.start() <= now {
            return Err(EntitlementError::Over);
        }
        facts_of(paper.claims().clone())
    }
}

/// What a paper with a good signature gives.
fn facts_of(claims: EntitlementClaims) -> Result<EntitlementFacts, EntitlementError> {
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
    } = claims;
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
