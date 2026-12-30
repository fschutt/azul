//! What keeps files from being deleted: `lock_set`, `lock_get` and `hold_set`.
//!
//! ```text
//!  a manager ── "nobody deletes these before 2030", signed ──► lock_set ──► the log of orders, and the locks of the files
//!  an admin  ── "keep everything, there is a lawsuit"      ──► hold_set ──► the log of orders, and the hold
//!  everybody who reads there                               ──► lock_get ──► until when, and whether a hold lies there
//! ```
//!
//! The signature in the record decides, and not who sent it. The registry looks at it when it applies the order
//! ([`azlin_registry::dispatch::sync`]). For how long a space keeps its history is an entry of its member list, so `retention_set` goes the way of
//! all of these entries.

use azlin_known::Read;
use azlin_proto::contract4::native::Verb;
use azlin_proto::raft::{RaftRequest, RaftResponse};
use azlin_registry::dispatch::sync::read;
use azlin_registry::dispatch::sync::{
    GivenOrder, NoSync, OrderDone, OrderSays, OrderWay, SyncCmd, SyncReply,
};
use azlin_wire::bad::Bad;
use azlin_wire::head::Header;
use azlin_wire::verbs::{
    HoldSet, HoldSetAnswer, LockGet, LockGetAnswer, LockSet, LockSetAnswer, Outcomes, Record,
};

use super::allowed::orders::{other_reply, Entry, Order};
use super::allowed::{may, About, Allowed, Asked};
use super::answer::Refused;
use super::between::Body;
use super::reply::{self, Reply};
use super::store::Store;

impl Asked for LockSet {
    fn about(&self) -> About {
        About::Space(self.space)
    }
}

impl Asked for LockGet {
    fn about(&self) -> About {
        About::Space(self.space)
    }
}

impl Asked for HoldSet {
    fn about(&self) -> About {
        About::Space(self.space)
    }
}

/// A signed order on its way to the group.
struct Signed(GivenOrder);

impl Signed {
    /// The message with which such an order comes.
    const fn verb(&self) -> Verb {
        match self.0.way {
            OrderWay::Delete => Verb::ObjectDelete,
            OrderWay::Back => Verb::ObjectRestore,
            OrderWay::Lock => Verb::LockSet,
            OrderWay::Hold => Verb::HoldSet,
        }
    }
}

impl Entry for Signed {
    type Taken = SyncReply;

    const DOING: &'static str = "taking an order about locks and holds";

    fn is_what_was_asked(&self, verb: Verb, about: &About) -> Result<(), Refused> {
        if verb != self.verb() || *about != About::Space(self.0.space) {
            return Err(Refused::Bad(Bad::NotAllowed { field: "record" }));
        }
        self.0.is_what_was_asked().map_err(Refused::from)
    }

    fn request(self) -> Result<RaftRequest, Refused> {
        <SyncCmd as Order<may::Change>>::request(SyncCmd::Order(self.0))
    }

    fn taken(said: RaftResponse) -> Result<SyncReply, Refused> {
        <SyncCmd as Order<may::Change>>::done(said)
    }
}

/// Hands the record in the body to the group, and says what became of each object.
async fn take<S: Store>(
    allowed: &Allowed<S, may::Signed>,
    way: OrderWay,
    body: &mut impl Body,
) -> Result<(OrderDone, Outcomes), Refused> {
    let About::Space(space) = *allowed.about() else {
        return Err(Refused::Bad(Bad::NotAllowed { field: "space" }));
    };
    let account = allowed.owner().ok_or(Refused::from(NoSync::NoSpace))?;
    let record: Record = reply::read(body, Record::MOST).await?;
    let order = Signed(GivenOrder {
        account,
        space,
        way,
        record,
    });
    let done = match allowed.take(order).await? {
        SyncReply::Ordered(done) => done,
        other => return Err(other_reply(&other)),
    };
    match &done.says {
        OrderSays::Ordered(outcomes) => {
            let outcomes = outcomes.clone();
            Ok((done, outcomes))
        }
        OrderSays::Deleted(_) | OrderSays::Returned(_) => {
            Err(other_reply(&SyncReply::Ordered(done)))
        }
    }
}

/// Locks objects, erases them for good, or stops one of these while it waits.
pub(super) async fn lock_set<S: Store>(
    allowed: Allowed<S, may::Signed>,
    body: &mut impl Body,
) -> Result<Reply<S>, Refused> {
    let (done, outcomes) = take(&allowed, OrderWay::Lock, body).await?;
    let answer = LockSetAnswer { again: done.again };
    Reply::document(answer, "what a lock did", &outcomes)
}

/// Keeps everything as it is until somebody ends that.
pub(super) async fn hold_set<S: Store>(
    allowed: Allowed<S, may::Signed>,
    body: &mut impl Body,
) -> Result<Reply<S>, Refused> {
    let (done, outcomes) = take(&allowed, OrderWay::Hold, body).await?;
    let answer = HoldSetAnswer { again: done.again };
    Reply::document(answer, "what a hold did", &outcomes)
}

/// Says until when an object cannot be deleted, and whether a hold lies on it. Not why, and not who wanted it: a guest asks this too.
pub(super) async fn lock_get<S: Store>(
    allowed: Allowed<S, may::Read>,
    ask: LockGet,
) -> Result<Reply<S>, Refused> {
    allowed.lets_read()?;
    let (account, space) = (allowed.account(), allowed.space());
    let now = allowed.free().now();
    let found = allowed.look(move |rows| read::lock_now(rows, &account, &space, &ask.of, now));
    let lock = found.await?.map_or(Read::NotThere, Read::Known);
    Reply::header(LockGetAnswer { lock: lock.into() })
}

#[cfg(test)]
#[path = "retention_test.rs"]
mod tests;
