//! Whether objects are safe, and the orders that keep them or erase them.

use azlin_seams::SpaceId;
use azlin_sync_node::{HoldOn, Order, SignedRecord, What};
use azlin_wire::{
    claimed::Claimed,
    head::Header,
    question::Ask,
    values::Told,
    verbs::{
        Healths, HeldThing, HoldSet, LockGet, LockNow, LockSet, ObjectHealth, ObjectVerify,
        ObjectVerifyBody, Ordered, Outcomes,
    },
};
use bytes::Bytes;

use super::{odd, odd_after_a_write, signed, written};
use crate::{
    client::{unwritable, Client, Unanswered},
    fault::NotDone,
    nodes::Whom,
};

/// The order in a record, and how many outcomes its answer has: one for each object, and one for an order that names none, such as a hold
/// on a whole space. `None`: the record is no order, or one that goes by another call.
fn outcomes_of(record: &SignedRecord, may: impl Fn(&Order) -> bool) -> Option<usize> {
    let What::Order(order) = &record.text().what else {
        return None;
    };
    if !may(order) {
        return None;
    }
    Some(match order {
        Order::Delete { names }
        | Order::Back { names }
        | Order::Lock { names, .. }
        | Order::Erase { names }
        | Order::Hold {
            on: HoldOn::Objects { names },
            ..
        } => names.len(),
        Order::Hold {
            on: HoldOn::Space, ..
        }
        | Order::HoldEnd { .. }
        | Order::Stop { .. } => 1,
    })
}

impl Client {
    /// Locks objects so that nobody deletes them, or erases them for good ([`Order::Lock`], [`Order::Erase`]), or takes such an order back while
    /// it waits ([`Order::Stop`]). Says for each object what became of it, in the order of the record.
    ///
    /// Objects that nobody needs any more go with [`Client::delete`]. Then they can be brought back for a while.
    ///
    /// # Errors
    ///
    /// The storage could not be asked, it refused, or the record is another order.
    pub async fn lock(&self, order: &SignedRecord) -> Result<Claimed<Vec<Ordered>>, NotDone> {
        let count = outcomes_of(order, |order| match order {
            Order::Lock { .. } | Order::Erase { .. } | Order::Stop { .. } => true,
            Order::Delete { .. }
            | Order::Back { .. }
            | Order::Hold { .. }
            | Order::HoldEnd { .. } => false,
        });
        let space = order.text().space;
        self.ordered(LockSet { space }, order, count).await
    }

    /// Keeps everything as it is for a court or an authority, ends that ([`Order::Hold`], [`Order::HoldEnd`]), or takes such an order back while
    /// it waits.
    ///
    /// # Errors
    ///
    /// As for [`Client::lock`].
    pub async fn hold(&self, order: &SignedRecord) -> Result<Claimed<Vec<Ordered>>, NotDone> {
        let count = outcomes_of(order, |order| match order {
            Order::Hold { .. } | Order::HoldEnd { .. } | Order::Stop { .. } => true,
            Order::Delete { .. }
            | Order::Back { .. }
            | Order::Lock { .. }
            | Order::Erase { .. } => false,
        });
        let space = order.text().space;
        self.ordered(HoldSet { space }, order, count).await
    }

    async fn ordered<Q>(
        &self,
        ask: Q,
        order: &SignedRecord,
        count: Option<usize>,
    ) -> Result<Claimed<Vec<Ordered>>, NotDone>
    where
        Q: Ask + Clone + Send + Sync + 'static,
        Q::Answer: Send,
    {
        let count = count.ok_or_else(unwritable)?;
        let body = signed(order)?;
        self.until_stopped(Box::pin(async {
            let make = |_| Ok(ask.clone());
            let answer = self.ask(make, body, Outcomes::MOST, Whom::Leader).await;
            let answer = answer.map_err(Unanswered::into_not_done)?;
            let said = Outcomes::decode(&answer.body).map_err(odd_after_a_write)?;
            let outcomes = said.outcomes.into_vec();
            // With another number of them nobody knows which object each one is about.
            if outcomes.len() != count {
                return Err(odd_after_a_write(()));
            }
            Ok(Claimed::of(outcomes))
        }))
        .await
    }

    /// Asks what keeps somebody from deleting, in the whole space or for one object. It is to show: the storage looks again itself before it
    /// deletes.
    ///
    /// # Errors
    ///
    /// The storage could not be asked.
    pub async fn lock_now(
        &self,
        space: SpaceId,
        of: HeldThing,
    ) -> Result<Claimed<Told<LockNow>>, NotDone> {
        self.until_stopped(Box::pin(async {
            let make = |_| {
                Ok(LockGet {
                    space,
                    of: of.clone(),
                })
            };
            let answer = self.ask(make, Bytes::new(), 0, Whom::Anybody).await;
            let said = answer.map_err(Unanswered::into_not_done)?.said;
            Ok(Claimed::of(said.to_check().lock))
        }))
        .await
    }

    /// Asks how safe objects are, in the order of the question. The storage says it about itself, so nothing on this device is deleted
    /// because of it: [`Stored`](crate::Stored) is the proof for that.
    ///
    /// # Errors
    ///
    /// The storage could not be asked.
    pub async fn health(
        &self,
        space: SpaceId,
        of: &ObjectVerifyBody,
    ) -> Result<Claimed<Vec<ObjectHealth>>, NotDone> {
        let body = written(of)?;
        self.until_stopped(Box::pin(async {
            let make = |_| Ok(ObjectVerify { space });
            let answer = self.ask(make, body, Healths::MOST, Whom::Anybody).await;
            let answer = answer.map_err(Unanswered::into_not_done)?;
            let said = Healths::decode(&answer.body).map_err(odd)?;
            let outcomes = said.pairs(of).map_err(odd)?.into_iter();
            Ok(Claimed::of(outcomes.map(|(_, health)| *health).collect()))
        }))
        .await
    }
}
