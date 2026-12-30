//! The orders of the operator to one server. AzCtl brings them, and no app does.
//!
//! `azlin_orders` writes the order and reads the answer. Here both are bytes. The order proves itself by its signature, so nobody signs in for it.

use azlin_regbase::Exporter;
use azlin_wire::{
    claimed::Claimed,
    ids::DeskSalt,
    limits::NODE_ANSWER_MOST,
    values::{OrderFileLength, OrderLength},
    verbs::{DeskSays, NodeOrder, OrderAsk, OrderDesk},
};
use bytes::Bytes;

use super::{odd, odd_after_a_write};
use crate::{
    client::{unwritable, Client, Unanswered},
    fault::NotDone,
    link::Sending,
    node::NodeId,
    nodes::Whom,
};

impl Client {
    /// Asks a server for the salt of one of its desks. The program of the operator works out the number of the desk from it, which an order has to name.
    ///
    /// A server that somebody took over can say any salt. The number comes from its key in the signed map too, so it is never that of another server.
    ///
    /// # Errors
    ///
    /// The server could not be asked, or it has no such desk.
    pub async fn desk_salt(
        &self,
        server: NodeId,
        desk: OrderDesk,
    ) -> Result<Claimed<DeskSalt>, NotDone> {
        let what = OrderAsk::WhoAreYou;
        let sending = Sending::new(NodeOrder { desk, what }, Bytes::new());
        let sending = sending.ok_or_else(unwritable)?;
        let write = move |_: &Exporter| Ok(sending.clone());
        self.until_stopped(Box::pin(async {
            let answer = self.ask_as_stranger(write, 0, Whom::Only(server)).await;
            let said = answer.map_err(Unanswered::into_not_done)?.said.to_check();
            match said.says {
                DeskSays::Salt => Ok(Claimed::of(said.salt)),
                DeskSays::Answer => Err(odd(())),
            }
        }))
        .await
    }

    /// Brings a server a signed order (`azlin_orders::Sealed`) with its file, and gives back what the desk answered, for `azlin_orders::read_answer`.
    ///
    /// It goes out over a connection of its own that ends with the answer. When the answer gets lost, this says [`NotDone::Unknown`] and does not send
    /// the order again. The operator looks then. Example: the order began to empty a disk, and nobody heard of it. The same order again would be
    /// refused, because its number was used, and one with a new number would begin a second time.
    ///
    /// # Errors
    ///
    /// The server could not be asked, or it did not take the order. What the desk itself says no to is an answer.
    pub async fn node_order(
        &self,
        server: NodeId,
        desk: OrderDesk,
        mut order: Vec<u8>,
        file: &[u8],
    ) -> Result<Vec<u8>, NotDone> {
        let what = OrderAsk::CarryOut {
            order: OrderLength::new(order.len() as u64).ok_or_else(unwritable)?,
            file: OrderFileLength::new(file.len() as u64).ok_or_else(unwritable)?,
        };
        order.extend_from_slice(file);
        let bytes = order.len() as u64 + NODE_ANSWER_MOST;
        let sending = Sending::new(NodeOrder { desk, what }, Bytes::from(order));
        let sending = sending.ok_or_else(unwritable)?;
        let write = move |_: &Exporter| Ok(sending.clone());
        self.until_stopped(Box::pin(async {
            let answer = self.ask_as_stranger(write, bytes, Whom::Only(server)).await;
            let answer = answer.map_err(Unanswered::into_not_done)?;
            match answer.said.to_check().says {
                DeskSays::Answer => Ok(answer.body),
                DeskSays::Salt => Err(odd_after_a_write(())),
            }
        }))
        .await
    }
}
