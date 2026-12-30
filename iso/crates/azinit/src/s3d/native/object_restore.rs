//! Files that come back, and whether files are whole: `object_restore`, `restore_as_of` and `object_verify`.
//!
//! ```text
//!  Bob deletes a pack on Friday          it is hidden, and nobody can read it
//!  Anna's laptop needs it on Monday      object_restore: it is there again, and the log of orders says who brought it back
//!
//!  a virus changed every file, and nobody has a device any more
//!    the operator signs "the files of Thursday", with the key that signs the map     restore_as_of
//! ```
//!
//! A deleted file stays for at least 14 days, or for as long as the space keeps its history. After that it is gone, here and in every copy that
//! this server can reach.

use std::future::Future;

use azlin_registry::dispatch::sync::restore::MapKeys;
use azlin_registry::dispatch::sync::{
    GivenOrder, NoSync, OrderDone, OrderSays, OrderWay, RestoreAsOf as SetBack, SyncCmd, SyncReply,
};
use azlin_seams::Span;
use azlin_wire::bad::Bad;
use azlin_wire::head::Header;
use azlin_wire::ids::ObjectName;
use azlin_wire::values::{List, WhyNotKnown};
use azlin_wire::verbs::{
    Healths, ObjectHealth, ObjectRestore, ObjectRestoreAnswer, ObjectVerify, ObjectVerifyAnswer,
    ObjectVerifyBody, Record, RestoreAsOf, RestoreAsOfAnswer, SignedRestore,
};
use futures::stream::{self, StreamExt};
use tokio::time::Instant;

use super::allowed::orders::other_reply;
use super::allowed::{may, About, Allowed, Asked};
use super::answer::Refused;
use super::between::Body;
use super::limit::End;
use super::reply::{self, Reply};
use super::store::Store;

impl Asked for ObjectRestore {
    fn about(&self) -> About {
        About::Space(self.space)
    }
}

impl Asked for ObjectVerify {
    fn about(&self) -> About {
        About::Space(self.space)
    }
}

impl Asked for RestoreAsOf {
    fn about(&self) -> About {
        About::Space(self.space)
    }
}

// ---- object_restore ----

/// Brings hidden objects back. The registry knows who may do it, and which of them are gone for good.
pub(super) async fn object_restore<S: Store>(
    allowed: Allowed<S, may::Change>,
    body: &mut impl Body,
) -> Result<Reply<S>, Refused> {
    let record: Record = reply::read(body, Record::MOST).await?;
    let order = SyncCmd::Order(GivenOrder {
        account: allowed.account(),
        space: allowed.space(),
        way: OrderWay::Back,
        record,
    });
    match allowed.order(order).await? {
        SyncReply::Ordered(OrderDone {
            again,
            says: OrderSays::Returned(returns),
        }) => Reply::document(ObjectRestoreAnswer { again }, "what came back", &returns),
        other => Err(other_reply(&other)),
    }
}

// ---- restore_as_of ----

/// Sets the files of a space back to those of a former head, by the word of the operator. Or it takes one more signature for a restore that is known.
///
/// The signatures are looked at here first, so a forged paper costs the group no order. Then every server of the group looks at them again.
///
/// One order looks at 500 objects of the space, so a large space needs many. This sends them one after the other, and half of the time that the client
/// waits is for them. Is the restore not at its end by then, the client hears "ask again in a second", and with the same record it goes on where it was.
pub(super) async fn restore_as_of<S: Store>(
    allowed: Allowed<S, may::Service>,
    ask: RestoreAsOf,
    body: &mut impl Body,
) -> Result<Reply<S>, Refused> {
    let record: SignedRestore = reply::read(body, SignedRestore::MOST).await?;
    let keys = MapKeys::new(allowed.free().map_keys(), allowed.free().now());
    if let Err(why) = keys.check(&record) {
        log::warn!(target: "azlin::native", "azlin/1: the record of a restore is not taken: {why}");
        return Err(Refused::Bad(Bad::NotAllowed { field: "signed" }));
    }
    let space = ask.space;
    let account = allowed.look(move |rows| rows.space_owner(&space)).await?;
    // One of an erased account is no space any more.
    let account = account
        .and_then(azlin_registry::erase_rows::Owner::account)
        .ok_or(Refused::from(NoSync::NoSpace))?;
    let order = SyncCmd::RestoreAsOf(SetBack {
        account,
        ask,
        record,
    });
    let end = Instant::now() + allowed.rules().answer / 2;
    let answer = to_its_end(end, || allowed.order(order.clone())).await?;
    Reply::header(answer)
}

/// Asks the group again until it says what came of the restore, and no longer than to `end`.
async fn to_its_end<Said>(
    end: Instant,
    mut ask: impl FnMut() -> Said,
) -> Result<RestoreAsOfAnswer, Refused>
where
    Said: Future<Output = Result<SyncReply, Refused>>,
{
    loop {
        match ask().await? {
            SyncReply::Restored(answer) => return Ok(answer),
            SyncReply::GoesOn if Instant::now() < end => {}
            SyncReply::GoesOn => {
                let wait = Span::secs(1);
                return Err(NoSync::BeingSetBack { wait }.into());
            }
            other => return Err(other_reply(&other)),
        }
    }
}

// ---- object_verify ----

/// How many objects are looked at in the same moment. For each of them every server that has a piece is asked.
const AT_A_TIME: usize = 16;

/// Says for each object whether all of its pieces are there. What cannot be found out in the time that a client waits is "not known", and the client
/// asks for these again. A server that does not answer makes no object a lost one.
pub(super) async fn object_verify<S: Store>(
    allowed: Allowed<S, may::Read>,
    body: &mut impl Body,
) -> Result<Reply<S>, Refused> {
    allowed.lets_read()?;
    let ObjectVerifyBody { names } = reply::read(body, ObjectVerifyBody::MOST).await?;
    // half of the time: the whole answer has to be out before the client gives up
    let end = End::after(allowed.rules().answer / 2);
    // None of these begins before the stream asks for it. They stand in a list because the compiler cannot see that a stream with a closure over
    // borrowed names may move to another thread.
    let looks = names.as_slice().iter();
    let looks = looks.map(|name| end.or(NO_ANSWER, health(&allowed, name)));
    let looks: Vec<_> = looks.collect();
    let healths = stream::iter(looks)
        .buffered(AT_A_TIME)
        .collect::<Vec<ObjectHealth>>()
        .await;
    let outcomes = List::new(healths).ok_or(Refused::NotReadable)?;
    let healths = Healths { outcomes };
    Reply::document(ObjectVerifyAnswer {}, "how objects are", &healths)
}

const NO_ANSWER: ObjectHealth = ObjectHealth::NotKnown {
    why: WhyNotKnown::NoAnswer,
};

async fn health<S: Store>(allowed: &Allowed<S, may::Read>, name: &ObjectName) -> ObjectHealth {
    match allowed
        .row(name, "looking whether an object is whole")
        .await
    {
        Ok(Some(found)) => allowed.health(&found).await,
        Ok(None) => ObjectHealth::NotThere,
        Err(why) => {
            log::info!(target: "azlin::native", "azlin/1: nobody can say now how an object is: {why:?}");
            NO_ANSWER
        }
    }
}

#[cfg(test)]
#[path = "object_restore_test.rs"]
mod tests;
