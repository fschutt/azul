//! An order of the operator to one server: `node_order`.
//!
//! The order itself and its answer are written by `azlin_orders`: typed, signed, for one desk of one server, and carried out at most once. This crate
//! carries both as bytes and says how long they may be.

use azlin_contract::native::{Right, Verb};

use crate::{
    bad::Bad,
    body::BodyLength,
    ids::DeskSalt,
    limits::NODE_ANSWER_MOST,
    question::{Answer, Ask},
    values::{OrderFileLength, OrderLength},
};

words! {
    /// Who on the server takes the order. Each desk has its own numbers for its orders.
    OrderDesk {
        /// The storage: its state, the disks, taking a server out.
        1 Store,
        /// A small program of the system, for the firewall and the network. It checks the signature itself. The storage only passes the bytes on, so a
        /// storage that somebody took over opens no port.
        2 Machine,
    }
}

choice! {
    /// What the operator wants from the desk.
    #[derive(Copy)]
    OrderAsk {
        /// Only the `salt` of the desk, out of which his program works out the number of the desk that an order has to name.
        1 WhoAreYou,
        /// The body is the signed order (`azlin_orders::Sealed`), so many bytes, and right behind it the file of the order, so many bytes. An order
        /// without a file says 0, and one for [`OrderDesk::Machine`] never has one.
        2 CarryOut { order: OrderLength, file: OrderFileLength },
    }
}

header! {
    /// Brings a server an order of its operator.
    ///
    /// Anybody can ask this, because the order proves itself. So the server reads the order first, at most 64 KiB, and looks at the signature, the desk and
    /// the number. Only when all three are right it reads the file, whose hash and length stand in the order. Example: a stranger says that 3 MiB follow
    /// behind an order that he made up. The server has read a few KiB when it says no, and never holds the rest.
    ///
    /// The storage cannot look at an order for the machine, it only passes it on. So no file may follow there: the storage would have to hold it for
    /// every stranger.
    NodeOrder {
        1 must desk: OrderDesk,
        2 must what: OrderAsk,
    }
}

words! {
    /// What follows behind the answer.
    DeskSays {
        /// Nothing: the question was [`OrderAsk::WhoAreYou`].
        1 Salt,
        /// The body is the answer of the desk as `azlin_orders` writes it. It says what became of the order, also when it was not carried out.
        2 Answer,
    }
}

header! {
    /// The operator's program works out the number of the desk from three things: the key of this server as the signed map has it, the word of the desk
    /// and `salt`. The server never says the number itself. Example: a server that somebody took over wants an order for another server to look like one
    /// for itself. Whatever it says here, a number comes out that no other server has.
    NodeOrderAnswer {
        /// The desk drew it when it was set up. A server whose disk was replaced does not know any more which orders it had. It draws another one, and the
        /// orders from before mean nothing to it.
        1 must salt: DeskSalt,
        2 must says: DeskSays,
    }
}

impl Ask for NodeOrder {
    const VERB: Verb = Verb::NodeOrder;
    type Answer = NodeOrderAnswer;

    fn right(&self) -> Right {
        Right::Service
    }

    fn body(&self) -> BodyLength {
        match self.what {
            OrderAsk::WhoAreYou => BodyLength::None,
            OrderAsk::CarryOut { order, file } => BodyLength::Exactly(order.get() + file.get()),
        }
    }

    fn check(&self) -> Result<(), Bad> {
        match (self.desk, self.what) {
            (OrderDesk::Machine, OrderAsk::CarryOut { file, .. }) if file.get() > 0 => {
                Err(Bad::NotAllowed { field: "file" })
            }
            (
                OrderDesk::Store | OrderDesk::Machine,
                OrderAsk::WhoAreYou | OrderAsk::CarryOut { .. },
            ) => Ok(()),
        }
    }
}

impl Answer for NodeOrderAnswer {
    fn body(&self) -> BodyLength {
        match self.says {
            DeskSays::Salt => BodyLength::None,
            DeskSays::Answer => BodyLength::UpTo(NODE_ANSWER_MOST),
        }
    }
}
