//! Whether a question is asked again, where and when. No socket and no clock here.
//!
//! The class of a status decides, and it belongs to the status and not to the caller
//! (planning/architecture.md 2.5), so every part of every app repeats in the same way:
//!
//! | what happened | what follows |
//! |---|---|
//! | no connection | the next address, of the same node or of another one |
//! | no answer to a write | another node: when it was done, the answer says that it is there already |
//! | no answer to `head_set` | the caller first reads whether it was done, because another device may have gone on since |
//! | no answer to `node_order` | the operator looks at the server: the same order a second time could begin a second time |
//! | no answer to a question that only reads | another node, and nobody says that something may have been done |
//! | `overloaded`, `lagging` | another node, or the leader |
//! | `retry_after`, `not_ready` | the same after the wait that the node names |
//! | `retry_after` because too few nodes are there | another node after the wait: this one may be the one that is cut off |
//! | `retry_after` because one is away and the others are full | the same after the wait: they all say it |
//! | `retry_after` because the node itself has to wait | a write may have been done: as for no answer. A question that only reads goes to another node after the wait |
//! | `map_stale` | the same after the newer map |
//! | `conflict` and every fatal status | the caller hears it at once |
//!
//! One question is asked at most five times in all.

use std::time::Duration;

use azlin_contract::native::{Status, Verb};
use azlin_wire::{
    claimed::Claimed,
    refuse::{Forbidden, Refusal, RetryAfter, WhyForbidden, WhyWait},
    values::Wait,
};
use azul_crypto::Rng;

use crate::{
    fault::{Lost, NoLink, NotDone},
    settings::Limits,
};

/// The first wait; each further one is twice as long, up to [`LONGEST`].
const SHORTEST: Duration = Duration::from_millis(250);
const LONGEST: Duration = Duration::from_secs(8);

/// Which node hears the question next.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum At {
    Same,
    /// The next address, of the same node or of another one.
    NextAddress,
    /// Another node.
    Other,
    /// The one that leads the metadata group.
    Leader,
    /// The same, after the client has fetched the newer map.
    AfterNewMap,
}

/// What follows an attempt that did not bring what was asked for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Next {
    Again {
        at: At,
        wait: Duration,
    },
    /// It may have been done, and a repeat could do it twice: read first.
    Look(Lost),
    Over(NotDone),
}

/// The attempts of one question.
#[derive(Debug)]
pub(crate) struct Attempts {
    most: u32,
    longest: Duration,
    /// How many were made.
    made: u32,
    /// One of them was a write that left this device and got no answer, so it may have been done.
    lost: Option<Lost>,
}

impl Attempts {
    pub(crate) const fn new(limits: &Limits) -> Attempts {
        Attempts {
            most: limits.attempts,
            longest: limits.wait,
            made: 0,
            lost: None,
        }
    }

    /// After an attempt that never left this device.
    pub(crate) fn no_link(&mut self, why: NoLink, rng: &mut dyn Rng) -> Next {
        let (at, asked) = match &why {
            // The node has judged who we are, by the same statuses as for a question.
            NoLink::Refused(refusal) => {
                let refusal = refusal.to_ask_next();
                (place_for(refusal), wait_of(refusal))
            }
            NoLink::TurnedAway(status) => (place_after(*status), None),
            // No other node changes that.
            NoLink::NoCredential | NoLink::NoneKnown => (None, None),
            NoLink::OtherNode
            | NoLink::NoProof(_)
            | NoLink::Silent
            | NoLink::Full
            | NoLink::OtherVersion
            | NoLink::Ended
            | NoLink::Network(_)
            | NoLink::BadAddress => (Some(At::NextAddress), None),
        };
        let why = NotDone::NoNode(why);
        match at {
            Some(at) => self.again(at, asked, why, rng),
            None => self.end(why),
        }
    }

    /// After an attempt that left and got no answer.
    pub(crate) fn no_answer(&mut self, verb: Verb, lost: Lost, rng: &mut dyn Rng) -> Next {
        if verb.only_reads() {
            return self.again(At::Other, None, NotDone::NoAnswer(lost), rng);
        }
        // Also after a look has shown that it was not done yet: it may still be on its way.
        self.lost = Some(lost);
        if is_looked_for(verb) {
            self.made += 1;
            return Next::Look(lost);
        }
        self.again(At::Other, None, NotDone::Unknown(lost), rng)
    }

    /// After an answer to a write that says something else than what was asked. Nobody believes it, so
    /// it is like no answer: the caller reads whether it was done.
    pub(crate) fn odd(&mut self) -> Lost {
        self.made += 1;
        self.lost = Some(Lost::Odd);
        Lost::Odd
    }

    /// The same was sent before these attempts, and may have been done.
    pub(crate) fn sent_before(&mut self) {
        self.lost = self.lost.or(Some(Lost::Earlier));
    }

    /// The attempt that may have been done, when there was one.
    pub(crate) const fn lost(&self) -> Option<Lost> {
        self.lost
    }

    /// After a look has shown that a write that got no answer was not done, at least not yet. The
    /// attempt itself was counted before.
    pub(crate) fn not_there(&mut self, lost: Lost, rng: &mut dyn Rng) -> Next {
        if self.made >= self.most {
            return Next::Over(NotDone::Unknown(lost));
        }
        Next::Again {
            at: At::Leader,
            wait: self.pause(rng),
        }
    }

    /// After an answer that is a refusal.
    pub(crate) fn refused(
        &mut self,
        verb: Verb,
        refusal: Claimed<Refusal>,
        rng: &mut dyn Rng,
    ) -> Next {
        let why = refusal.to_ask_next();
        let is_the_node = |wait: &RetryAfter| wait.why == WhyWait::Node;
        let node_waits = matches!(why, Refusal::RetryAfter(wait) if is_the_node(wait));
        if node_waits && !verb.only_reads() {
            self.lost = Some(Lost::NotSaid);
            if is_looked_for(verb) {
                self.made += 1;
                return Next::Look(Lost::NotSaid);
            }
        }
        if let Refusal::Forbidden(Forbidden {
            why: WhyForbidden::Ended { .. },
        }) = why
        {
            return self.end(NotDone::NoRightAnyMore);
        }
        let at = if node_waits && verb.only_reads() {
            // This node cannot read its table, for example, and the others can.
            Some(At::Other)
        } else {
            place_for(why)
        };
        let asked = wait_of(why);
        // A server that names a time has not refused it for good, whether this client waits for that time or not.
        let is_for_later = at.is_some() || asked.is_some();
        let after = asked.unwrap_or(SHORTEST);
        let end = match is_for_later {
            true => NotDone::Later {
                why: refusal,
                after,
            },
            false => NotDone::Refused(refusal),
        };
        match at {
            Some(at) => self.again(at, asked, end, rng),
            None => self.end(end),
        }
    }

    fn end(&mut self, why: NotDone) -> Next {
        self.made += 1;
        Next::Over(self.over(why))
    }

    fn again(&mut self, at: At, asked: Option<Duration>, end: NotDone, rng: &mut dyn Rng) -> Next {
        self.made += 1;
        let asked = asked.unwrap_or(Duration::ZERO);
        // A wait that is longer than the caller wants to stand still is his to plan.
        if self.made >= self.most || asked > self.longest {
            return Next::Over(self.over(end));
        }
        Next::Again {
            at,
            wait: asked.max(self.pause(rng)),
        }
    }

    /// What the caller hears for `end`, whatever has failed: a connection, or a newer map that was
    /// needed for the next attempt.
    ///
    /// "Nothing was done" is not true when an earlier attempt got lost. A refusal of the question
    /// itself stays: the caller can do something with it, and what he does next finds out the rest. It
    /// says that this attempt has done nothing, and leaves open what the lost one did.
    pub(crate) fn over(&self, end: NotDone) -> NotDone {
        match (self.lost, end) {
            (
                Some(lost),
                NotDone::NoNode(_)
                | NotDone::Later { .. }
                | NotDone::NoAnswer(_)
                | NotDone::NoMapYet
                | NotDone::Map(_),
            ) => NotDone::Unknown(lost),
            (_, end) => end,
        }
    }

    /// Half of the time is fixed and half is by chance, so that many devices that lost the same node
    /// do not come back in the same moment.
    fn pause(&self, rng: &mut dyn Rng) -> Duration {
        let doubled = SHORTEST.saturating_mul(1u32 << self.made.saturating_sub(1).min(8));
        let whole = doubled.min(LONGEST).min(self.longest);
        let mut byte = [u8::MAX];
        // drop: without randomness the wait is the whole one
        let _ = rng.fill(&mut byte);
        whole / 2 + (whole / 2).mul_f64(f64::from(byte[0]) / 255.0)
    }
}

/// Whether the caller looks what became of a write of this kind before he sends it again.
///
/// Every write may be sent twice: the second time the answer says that it is there already. For a head
/// that is not enough. Example: this device sets head 7, the answer gets lost, and another device sets
/// head 8 on top of it. The repeat would hear that head 8 stands there, and nothing about its own.
///
/// An order to a server is no write that is there or not. Example: it empties a disk, and nobody heard
/// of it. The operator looks how the disk is before he gives another order.
const fn is_looked_for(verb: Verb) -> bool {
    matches!(verb, Verb::HeadSet | Verb::NodeOrder)
}

/// Where the question goes after this refusal, of the question itself or of the `hello` before it.
/// None: it is not repeated.
const fn place_for(why: &Refusal) -> Option<At> {
    match why {
        Refusal::RetryAfter(wait) => match wait.why {
            // This node may be the one that is cut off, and the others are still enough.
            WhyWait::TooFew => Some(At::Other),
            // Each of them says the same, it can take hours, and a person stands before the order.
            WhyWait::Time => None,
            WhyWait::Uploads
            | WhyWait::Questions
            | WhyWait::Node
            | WhyWait::NoRoomWhileAway
            | WhyWait::SetBack => place_after(why.status()),
        },
        why => place_after(why.status()),
    }
}

/// Where the question goes after a refusal with this status. None: it is not repeated.
const fn place_after(status: Status) -> Option<At> {
    match status {
        Status::MapStale => Some(At::AfterNewMap),
        Status::Overloaded => Some(At::Other),
        Status::Lagging => Some(At::Leader),
        Status::RetryAfter | Status::NotReady => Some(At::Same),
        Status::Ok
        | Status::Conflict
        | Status::NotFound
        | Status::Forbidden
        | Status::UnsupportedVerb
        | Status::BadRequest
        | Status::NotSealed
        | Status::Revoked
        | Status::QuotaExceeded
        | Status::Locked
        | Status::ClientTooOld => None,
    }
}

/// The wait that a node asks for.
fn wait_of(why: &Refusal) -> Option<Duration> {
    let of = |wait: Wait| Some(Duration::from_millis(wait.get()));
    match why {
        Refusal::RetryAfter(why) => of(why.wait),
        Refusal::NotReady(why) => of(why.wait),
        Refusal::Conflict(_)
        | Refusal::MapStale(_)
        | Refusal::Overloaded(_)
        | Refusal::Lagging(_)
        | Refusal::NotFound(_)
        | Refusal::Forbidden(_)
        | Refusal::UnsupportedVerb(_)
        | Refusal::BadRequest(_)
        | Refusal::NotSealed(_)
        | Refusal::Revoked(_)
        | Refusal::QuotaExceeded(_)
        | Refusal::Locked(_)
        | Refusal::ClientTooOld(_) => None,
    }
}

#[cfg(test)]
#[path = "repeat_test.rs"]
mod tests;
