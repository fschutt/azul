//! Why a question was not done, and the one place where that becomes a status of the protocol.
//!
//! Each verb ends in its answer or in a [`Refused`]. `match` has no `_` here, so a new reason does not
//! compile before somebody said what a client hears. What failed inside the node goes to its log and never
//! to the client: he hears whether it is worth to ask again.

use azlin_content::pack::NotSealed as WhyNot;
use azlin_regbase::ClientVersion;
use azlin_wire::bad::Bad;
use azlin_wire::ids::{MapEpoch, ObjectVersion};
use azlin_wire::refuse::{
    BadRequest, ClientTooOld, Conflict, Forbidden, Lagging, Leader, Lost, MapStale, Missing,
    NotFound, NotReady, NotSealed, Overloaded, QuotaExceeded, QuotaLine, Refusal, RetryAfter,
    Revoked, UnsupportedVerb, WhatRevoked, WhyBad, WhyForbidden, WhyWait,
};
use azlin_wire::values::{Amount, List, Wait};
use azlin_wire::verbs::HeadNow;
use bytes::Bytes;

use super::between::{Broke, Gone};
use crate::s3d::NodeError;

/// A moment: the group chooses a leader, or a file system is slow.
const MOMENT: Wait = millis(1_000);
/// Something is broken, and somebody or something has to repair it first.
const WHILE: Wait = millis(10_000);
/// The longest wait that a node may ask for.
const LONGEST: Wait = millis(Wait::MOST);

const fn millis(number: u64) -> Wait {
    match Wait::new(number) {
        Some(wait) => wait,
        None => panic!("a wait outside of its limits"),
    }
}

/// Why a question was not done.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refused {
    /// Nobody is there to hear it.
    Left,
    /// This connection has shown no credential.
    Stranger,
    /// The credential, or the proof that it is his, does not hold.
    NotProven,
    /// The credential held once, and its time is over.
    Expired,
    /// The registry gives him no new credential. The bytes are the answer that says why.
    NoCredential(Bytes),
    /// A second `hello` on this connection, for somebody else.
    SecondCaller,
    /// The credential does not reach this space, or it may read there and not write.
    OutOfScope,
    /// He had a right there, and it ended.
    Ended,
    /// This server has not read yet what the caller has: somebody let him in a second ago, for example.
    Behind {
        leader: Leader,
    },
    /// The paid period of the account is over: it is read, and its owner deletes.
    Unpaid,
    /// The account takes no writes for another reason.
    ReadOnly,
    /// The account is closed or locked: nothing of it is given out.
    Shut,
    Missing(Missing),
    /// The node could not read what it needs to know. Whether the object is there is not known.
    NotReadable,
    /// Not now, and soon perhaps. After a write it may still have happened: the answer of the metadata group
    /// got lost, for example.
    NotNow,
    /// Too few servers of a group are there, or none leads it, and nothing of the question was done. One example:
    /// a pack comes while so many servers are away that only 3 of its 6 pieces find a disk. Another: a head is read
    /// while the server that holds the missing pieces starts again.
    ///
    /// It speaks of this question only. When the one before it got no answer, that one may still have been done.
    TooFew,
    /// This account asks more of the node than its share.
    TooFast {
        seconds: u64,
    },
    /// This device has as many uploads open as it may.
    TooManyUploads,
    /// This node takes no more now, or is about to stop. Another one can.
    Busy,
    /// The client chose this node by an older map than the one the node has.
    OldMap {
        newest: MapEpoch,
    },
    /// The cluster has no map yet.
    NoMap,
    NotSealed(WhyNot),
    Bad(Bad),
    /// The body is not the one whose hash is in the header.
    OtherHash,
    /// Another head is there than the expected one. `value` is that head, nothing for `Never`.
    OtherHead {
        now: HeadNow,
        value: Bytes,
    },
    /// Another version is there than the condition says.
    OtherVersion {
        now: ObjectVersion,
    },
    /// The condition names a version, and there is no such object.
    NothingToReplace,
    Full {
        used: u64,
        limit: u64,
    },
    /// The verb is in the protocol, and this node does not have it yet.
    NotBuilt,
    TooOld {
        smallest: ClientVersion,
    },
}

/// What a client hears of a [`Refused`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Told {
    Nothing,
    /// The refusal, and the body behind it. The head that is there has one, and the answer about a credential.
    Refusal(Refusal, Bytes),
}

impl Refused {
    /// The status of the protocol, made here and nowhere else.
    #[must_use]
    pub fn told(self) -> Told {
        let refusal: Refusal = match self {
            Refused::Left => return Told::Nothing,
            Refused::OtherHead { now, value } => {
                let with = Lost::Head { head: now };
                return Told::Refusal(Conflict { with }.into(), value);
            }
            Refused::NoCredential(answer) => {
                return Told::Refusal(forbidden(WhyForbidden::Refresh), answer);
            }
            Refused::Stranger => forbidden(WhyForbidden::Stranger),
            Refused::NotProven => forbidden(WhyForbidden::NotProven),
            Refused::Expired => forbidden(WhyForbidden::Expired),
            Refused::OutOfScope => forbidden(WhyForbidden::Role),
            Refused::Ended => forbidden(WhyForbidden::Ended),
            Refused::Behind { leader } => Lagging { leader }.into(),
            Refused::Unpaid => forbidden(WhyForbidden::Unpaid),
            Refused::ReadOnly => forbidden(WhyForbidden::ReadOnly),
            Refused::Shut => Revoked {
                what: WhatRevoked::Account,
            }
            .into(),
            Refused::Missing(what) => NotFound { what }.into(),
            Refused::NotReadable => again(WHILE, WhyWait::Node),
            Refused::NotNow => again(MOMENT, WhyWait::Node),
            Refused::TooFew => again(MOMENT, WhyWait::TooFew),
            Refused::TooFast { seconds } => {
                let wait = Wait::new(seconds.saturating_mul(1_000).max(Wait::LEAST));
                again(wait.unwrap_or(LONGEST), WhyWait::Questions)
            }
            Refused::TooManyUploads => again(WHILE, WhyWait::Uploads),
            Refused::Busy => match List::new(Vec::new()) {
                Some(others) => Overloaded { others }.into(),
                // an empty list of the others is allowed, so this is never reached
                None => again(MOMENT, WhyWait::Node),
            },
            Refused::OldMap { newest } => MapStale { epoch: newest }.into(),
            Refused::NoMap => NotReady { wait: WHILE }.into(),
            Refused::NotSealed(why) => NotSealed { why: why.into() }.into(),
            Refused::Bad(bad) => bad.into(),
            Refused::OtherHash => BadRequest { why: WhyBad::Body }.into(),
            Refused::SecondCaller => BadRequest { why: WhyBad::Order }.into(),
            Refused::OtherVersion { now } => {
                let with = Lost::Version { version: now };
                Conflict { with }.into()
            }
            Refused::NothingToReplace => {
                let with = Lost::NoObject;
                Conflict { with }.into()
            }
            Refused::Full { used, limit } => QuotaExceeded {
                line: QuotaLine::Storage,
                used: Amount::of(used),
                limit: Amount::of(limit),
            }
            .into(),
            Refused::NotBuilt => UnsupportedVerb {}.into(),
            Refused::TooOld { smallest } => ClientTooOld { smallest }.into(),
        };
        Told::Refusal(refusal, Bytes::new())
    }

    /// What a failure of the store means for the one who asked. `doing` says for the log what the node did:
    /// "reading a head".
    ///
    /// A failure is never "it is not there": whoever hears that deletes his own copy, or writes the object a
    /// second time.
    #[must_use]
    pub fn by_store(error: &NodeError, doing: &'static str) -> Refused {
        let refused = match error {
            // no leader, or too few servers: nothing was logged
            NodeError::Unavailable(_) => Refused::TooFew,
            // it was logged, and the answer did not come
            NodeError::MaybeApplied(_) => Refused::NotNow,
            NodeError::Integrity
            | NodeError::Store(_)
            | NodeError::Internal(_)
            | NodeError::PieceMissing
            | NodeError::PieceCorrupt
            // the body and the quota are judged before they reach the store, so these say that the store
            // and this door do not agree
            | NodeError::TooLarge
            | NodeError::Body(_)
            | NodeError::BodyTimeout
            | NodeError::BodyTooSlow
            | NodeError::QuotaExceeded => Refused::NotReadable,
        };
        match refused {
            Refused::NotNow | Refused::TooFew => {
                log::info!(target: "azlin::native", "azlin/1: {doing}: {error}");
            }
            _ => log::warn!(target: "azlin::native", "azlin/1: {doing}: {error}"),
        }
        refused
    }

    /// The same refusal for a question of which a part may be done already. What fails now did nothing, but the
    /// step before it may have: so the client hears that he has to look.
    #[must_use]
    pub fn after_a_step(self) -> Refused {
        if self == Refused::TooFew {
            Refused::NotNow
        } else {
            self
        }
    }
}

fn forbidden(why: WhyForbidden) -> Refusal {
    Forbidden { why }.into()
}

fn again(wait: Wait, why: WhyWait) -> Refusal {
    RetryAfter { wait, why }.into()
}

impl From<Gone> for Refused {
    fn from(gone: Gone) -> Refused {
        match gone {
            Gone::Left | Gone::TooSlow => Refused::Left,
        }
    }
}

impl From<Broke> for Refused {
    fn from(broke: Broke) -> Refused {
        match broke {
            Broke::Gone(gone) => gone.into(),
            Broke::Wrong(bad) => Refused::Bad(bad),
        }
    }
}

impl From<Bad> for Refused {
    fn from(bad: Bad) -> Refused {
        Refused::Bad(bad)
    }
}

#[cfg(test)]
#[path = "answer_test.rs"]
mod tests;
