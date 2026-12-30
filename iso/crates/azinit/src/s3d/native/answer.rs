//! Why a question was not done, and the one place where that becomes a status of the protocol.
//!
//! Each verb ends in its answer or in a [`Refused`]. `match` has no `_` here, so a new reason does not
//! compile before somebody said what a client hears. What failed inside the node goes to its log and never
//! to the client: he hears whether it is worth to ask again.

use azlin_content::pack::NotSealed as WhyNot;
use azlin_content::PackName;
use azlin_known::Read;
use azlin_proto::control::ReadOnlyWhy;
use azlin_regbase::ClientVersion;
use azlin_registry::check::AccountSays;
use azlin_registry::dispatch::sync::NoSync;
use azlin_registry::dispatch::Stopped;
use azlin_seams::Epoch;
use azlin_wire::bad::Bad;
use azlin_wire::body::Body as _;
use azlin_wire::ids::{MapMark, ObjectName};
use azlin_wire::limits::NEEDS_MOST;
use azlin_wire::refuse::{
    BadRequest, ClientTooOld, Conflict, Forbidden, HowEnded, Lagging, Leader, Lost, MapStale,
    Missing, NotFound, NotReady, NotSealed, ObjectNames, Overloaded, ProofSent, QuotaExceeded,
    QuotaLine, Refusal, RetryAfter, Revoked, UnsupportedVerb, WhatRevoked, WhyBad, WhyForbidden,
    WhyWait,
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
/// The operator has been told, and no order that waits is in a hurry.
const UNTIL_SOMEBODY_LOOKS: Wait = millis(300_000);
/// The longest wait that a node may ask for.
const LONGEST: Wait = millis(Wait::MOST);

const fn millis(number: u64) -> Wait {
    match Wait::new(number) {
        Some(wait) => wait,
        None => panic!("a wait outside of its limits"),
    }
}

/// How a right ended, with the signed entries that prove it (`azlin_wire::verbs::RightProof`, as it is written).
///
/// A device that hears "you are out" closes. What it does with its files says the proof: without one a server that
/// somebody took over could empty the computers of a whole company.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ended {
    pub how: HowEnded,
    pub proof: Bytes,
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
    /// He had a right there, and it ended. `NotKnown`: this server cannot show the entry that ended it now. `NotThere`: no server can.
    Ended(Read<Ended>),
    /// He, his device or his credential was taken out of the account.
    Revoked(WhatRevoked, Read<Ended>),
    /// The order needs somebody at the keyboard: the signature of a passkey.
    NoPerson,
    /// This server cannot check this kind of question yet, so it does not do it.
    NotYet,
    /// Another reason of the protocol why he may not. Those with a body have a case of their own here.
    Forbidden(WhyForbidden),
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
    /// There is none. For objects there is [`Refused::NoObjects`], which names them.
    Missing(Missing),
    /// These objects are not there: the one that he wants to read, or some that a new head needs.
    NoObjects(Vec<ObjectName>),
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
    /// The order would wait, and the servers cannot agree how late it is. Nothing was done.
    TimeNotKnown,
    /// This account asks more of the node than its share.
    TooFast {
        seconds: u64,
    },
    /// This device has as many uploads open as it may.
    TooManyUploads,
    /// This node takes no more now, or is about to stop. Another one can.
    Busy,
    /// A server is away, and the others have no room for the pieces that would keep new data safe without it.
    NoRoomWhileAway,
    /// The client chose this node by another map than the one the node has.
    OldMap {
        newest: MapMark,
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
    /// The name has other bytes already, and an object never changes.
    OtherBytes {
        hash: PackName,
    },
    /// The space has another key by now.
    OtherKey {
        epoch: Epoch,
    },
    /// Somebody else was faster, in one of the ways that have no body.
    Lost(Lost),
    /// The registry did not do an order, and it says why in the words of the protocol. The bytes are the body behind it.
    ByTheRegistry(Refusal, Bytes),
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
    /// The refusal, and the body behind it.
    Refusal(Refusal, Bytes),
}

/// The body of `not_found` for objects.
fn names(objects: Vec<ObjectName>) -> Result<Bytes, Refused> {
    let mut objects = objects;
    objects.sort();
    objects.dedup();
    objects.truncate(usize::try_from(NEEDS_MOST).unwrap_or(usize::MAX));
    let names = List::new(objects).ok_or(Refused::NotReadable)?;
    let written = ObjectNames { names }.write();
    written.map(Bytes::from).map_err(|why| {
        log::error!(target: "azlin::native", "azlin/1: the names of objects that are missing cannot be written: {why}");
        Refused::NotReadable
    })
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
            Refused::Ended(Read::Known(Ended { how, proof })) => {
                return Told::Refusal(forbidden(WhyForbidden::Ended { how }), proof);
            }
            // That the right ended is not said without the entry that ended it. When there is none, for example because Bob left the
            // group that has the space, he hears that he may not, and his device keeps what it has. It would ask for ever otherwise.
            Refused::Ended(Read::NotThere) => forbidden(WhyForbidden::Role),
            Refused::Ended(Read::NotKnown(_)) => again(WHILE, WhyWait::Node),
            Refused::Revoked(what, Read::Known(Ended { how: _, proof })) if !proof.is_empty() => {
                let revoked = Revoked {
                    what,
                    proof: ProofSent::Follows,
                };
                return Told::Refusal(revoked.into(), proof);
            }
            // the device stops here and keeps what it has, until it hears the reason from another server
            Refused::Revoked(what, _) => Revoked {
                what,
                proof: ProofSent::NotHere,
            }
            .into(),
            Refused::NoPerson => forbidden(WhyForbidden::NoPerson),
            Refused::NotYet => forbidden(WhyForbidden::NotYet),
            Refused::Forbidden(why) => forbidden(why),
            Refused::Behind { leader } => Lagging { leader }.into(),
            Refused::Unpaid => forbidden(WhyForbidden::Unpaid),
            Refused::ReadOnly => forbidden(WhyForbidden::ReadOnly),
            Refused::Shut => Revoked {
                what: WhatRevoked::Account,
                proof: ProofSent::NotHere,
            }
            .into(),
            Refused::Missing(what) => NotFound { what }.into(),
            Refused::NoObjects(objects) => {
                return match names(objects) {
                    Ok(names) => {
                        let what = Missing::Object;
                        Told::Refusal(NotFound { what }.into(), names)
                    }
                    Err(why) => why.told(),
                };
            }
            Refused::NotReadable => again(WHILE, WhyWait::Node),
            Refused::NotNow => again(MOMENT, WhyWait::Node),
            Refused::TooFew => again(MOMENT, WhyWait::TooFew),
            Refused::TimeNotKnown => again(UNTIL_SOMEBODY_LOOKS, WhyWait::Time),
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
            Refused::NoRoomWhileAway => again(WHILE, WhyWait::NoRoomWhileAway),
            Refused::OldMap { newest } => MapStale { map: newest }.into(),
            Refused::NoMap => NotReady { wait: WHILE }.into(),
            Refused::NotSealed(why) => NotSealed { why: why.into() }.into(),
            Refused::Bad(bad) => bad.into(),
            Refused::OtherHash => BadRequest { why: WhyBad::Body }.into(),
            Refused::SecondCaller => BadRequest { why: WhyBad::Order }.into(),
            Refused::OtherBytes { hash } => {
                let with = Lost::OtherBytes { hash };
                Conflict { with }.into()
            }
            Refused::OtherKey { epoch } => {
                let with = Lost::KeyEpoch { epoch };
                Conflict { with }.into()
            }
            Refused::Lost(with) => Conflict { with }.into(),
            Refused::ByTheRegistry(refusal, body) => return Told::Refusal(refusal, body),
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

/// The registry did not come to the order itself: the state of the account forbids it, for example.
impl From<Stopped> for Refused {
    fn from(why: Stopped) -> Refused {
        match why {
            Stopped::NoSuchAccount => Refused::Missing(Missing::Person),
            Stopped::Account(says) => match says {
                AccountSays::ReadOnly(ReadOnlyWhy::Unpaid) => Refused::Unpaid,
                AccountSays::ReadOnly(
                    ReadOnlyWhy::LockdownPending
                    | ReadOnlyWhy::Operator
                    | ReadOnlyWhy::Archived
                    | ReadOnlyWhy::Moving
                    | ReadOnlyWhy::Closing
                    | ReadOnlyWhy::Unknown,
                )
                | AccountSays::Banned => Refused::ReadOnly,
                AccountSays::Closed => Refused::Shut,
            },
            // the leader opens the new key meanwhile, or the servers ask for the time
            Stopped::AnotherKeyIsActive | Stopped::TimeNotAgreed => Refused::NotNow,
            Stopped::Contradiction(rule) => {
                log::error!(target: "azlin::native", "azlin/1: an order would have broken a rule of the registry: {}", rule.name());
                Refused::Bad(Bad::NotAllowed { field: "order" })
            }
        }
    }
}

/// The registry did not do an order about files, logs, locks or holds.
impl From<NoSync> for Refused {
    fn from(why: NoSync) -> Refused {
        let (refusal, body) = why.told();
        Refused::ByTheRegistry(refusal, Bytes::from(body))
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
