//! What the operator of the servers orders: `node_order`.
//!
//! ```text
//!  AzCtl ── "who are you" ──► the salt of the desk
//!  AzCtl ── the order, then its file ──► is it signed by a map key? ──► the desk ──► the answer, also "no" and why
//!                                              │ no
//!                                              └──► refused, and the file was never read
//! ```
//!
//! Anybody can bring an order, because it proves itself. So this server reads the order first, at most 64 KiB, and looks at the signature before
//! anything else happens. *Example:* a stranger says that 3 MiB follow behind an order that he made up. He hears "no" after some KiB, and the rest was
//! not read.
//!
//! An order comes through in every state of the server: while it drains, and while it has not heard from the control database for a day. Those are the
//! moments in which the operator needs it.
//!
//! What the storage is told is carried out here ([`store_desk`]). What the machine is told goes on to init as it came ([`machine_desk`]).

mod later;
mod machine_desk;
mod pieces;
mod store_desk;

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use azlin_known::Read;
use azlin_orders::server::Moment;
use azlin_orders::{answer_line, Ended, Sealed, Unsure};
use azlin_proto::placement::sign::MapTrust;
use azlin_wire::bad::Bad;
use azlin_wire::ids::DeskSalt;
use azlin_wire::verbs::{DeskSays, NodeOrder, NodeOrderAnswer, OrderAsk, OrderDesk};
use bytes::Bytes;

use self::machine_desk::MachineDesk;
use self::store_desk::{OfNode, StoreDesk};
use super::answer::Refused;
use super::between::Body;
use super::reply::{Reply, PIECE};
use super::store::Store;
use crate::contract::orders::desk::NoDesk;
use crate::contract::orders::{passed_on, signers, NoSigners};
use crate::s3d::Node;

/// The folder of the desk of the storage, in the state home of the server. It has numbers that go up and a salt. A server whose state moved to another
/// disk draws a new salt there, and the orders from before mean nothing to it.
const FOLDER: &str = "operator-orders";

/// How long an order may take until its answer is given.
///
/// The door ends a connection after half a minute when nobody has shown a credential on it, and the operator has none. The desk of the storage answers
/// after [`GOES_ON_AFTER`]. What takes longer than this has lost its answer, and he hears that its end is not known.
const ANSWERS_WITHIN: Duration = Duration::from_secs(24);

/// After this time an order goes on without its answer ([`later`]).
const GOES_ON_AFTER: Duration = Duration::from_secs(5);

/// The two desks of this server.
pub struct Desks {
    store: StoreDesk,
    machine: MachineDesk,
}

impl Desks {
    /// The desks of `node`. That of the machine is there when init has made its folder.
    #[must_use]
    pub fn of(node: &Arc<Node>) -> Desks {
        Desks {
            store: StoreDesk::new(
                node.home.dir().join(FOLDER),
                *node.net.me().id(),
                Arc::new(OfNode(Arc::clone(node))),
                GOES_ON_AFTER,
            ),
            machine: MachineDesk::in_folder(Path::new(passed_on::FOLDER)),
        }
    }

    async fn salt(&self, desk: OrderDesk) -> Result<DeskSalt, Refused> {
        match desk {
            OrderDesk::Store => self.store.salt().await,
            OrderDesk::Machine => self.machine.salt(),
        }
    }
}

impl From<NoDesk> for Refused {
    fn from(why: NoDesk) -> Refused {
        log::error!(target: "azlin::operator", "this server takes no orders of the operator: {why}");
        Refused::NotReadable
    }
}

/// What an order needs to know about the moment in which it comes.
pub(super) struct Asks {
    /// The map keys that this server believes.
    pub trust: MapTrust,
    /// Unix seconds.
    pub now: i64,
    /// When the connection began over which the order comes. A yes to a new firewall counts only over one that began after the change.
    pub began: Read<Moment>,
}

/// An order that a map key of this cluster has signed. Whether it is for this server and new, its desk finds out.
struct Signed(Vec<u8>);

fn no_order() -> Refused {
    let field = "order";
    Refused::Bad(Bad::NotAllowed { field })
}

impl Signed {
    /// Reads `length` bytes and looks whose they are.
    ///
    /// # Errors
    /// They are no order, or no key signed them that counts now.
    async fn read(body: &mut impl Body, length: u64, asks: &Asks) -> Result<Signed, Refused> {
        let length = usize::try_from(length).map_err(|_| no_order())?;
        let mut bytes = Vec::with_capacity(length);
        while bytes.len() < length {
            let left = length.saturating_sub(bytes.len()).min(PIECE);
            let piece = body.next(left).await?.ok_or_else(no_order)?;
            bytes.extend_from_slice(&piece);
        }
        let mut rest = bytes.as_slice();
        let sealed = Sealed::read(&mut rest).map_err(|_| no_order())?;
        if !rest.is_empty() {
            // nobody signed what stands behind the signature
            return Err(no_order());
        }
        let keys = signers(&asks.trust, asks.now).map_err(|why| match why {
            NoSigners::NoMap => Refused::NoMap,
            NoSigners::List(_) => {
                log::error!(target: "azlin::operator", "no order can be taken: {why}");
                Refused::NotReadable
            }
        })?;
        sealed.check_with(&keys).map_err(|_| Refused::NotProven)?;
        Ok(Signed(bytes))
    }
}

/// An order of the operator, or the question for the salt that he needs for one. `None`: this server has no desks.
///
/// It takes no [`super::allowed::Allowed`], because it asks nothing of the registry and has a right of its own. So it also works on a server that
/// is about to stop: without that, nobody could take the word back.
///
/// # Errors
/// Nobody signed it whose word counts here. What the desk itself says "no" to is an answer.
pub(super) async fn node_order<S: Store>(
    desks: Option<&Desks>,
    asks: Asks,
    ask: NodeOrder,
    body: &mut impl Body,
) -> Result<Reply<S>, Refused> {
    let desks = desks.ok_or(Refused::NotBuilt)?;
    let (answer, line) = desks.answer(asks, ask, body).await?;
    match line {
        None => Reply::header(answer),
        Some(line) => Reply::bytes(answer, line),
    }
}

/// An answer that this program gives in the place of the desk.
fn own_line(ended: &Ended<(), ()>) -> Result<String, Refused> {
    answer_line(ended).ok_or(Refused::NotReadable)
}

impl Desks {
    async fn answer(
        &self,
        asks: Asks,
        ask: NodeOrder,
        body: &mut impl Body,
    ) -> Result<(NodeOrderAnswer, Option<Bytes>), Refused> {
        let salt = self.salt(ask.desk).await?;
        let (order, file) = match ask.what {
            OrderAsk::WhoAreYou => {
                let says = DeskSays::Salt;
                return Ok((NodeOrderAnswer { salt, says }, None));
            }
            OrderAsk::CarryOut { order, file } => (order.get(), file.get()),
        };
        let order = Signed::read(body, order, &asks).await?;
        let line = async {
            match ask.desk {
                OrderDesk::Store => self.store.order(order, asks, body, file).await,
                // no order to the machine has a file
                OrderDesk::Machine if file > 0 => Err(no_order()),
                OrderDesk::Machine => self.machine.order(order, asks).await,
            }
        };
        let line = match tokio::time::timeout(ANSWERS_WITHIN, line).await {
            Ok(line) => line?,
            Err(_) => own_line(&Ended::NotKnown(Unsure::NoAnswer))?,
        };
        let says = DeskSays::Answer;
        Ok((NodeOrderAnswer { salt, says }, Some(Bytes::from(line))))
    }
}

#[cfg(test)]
#[path = "operator_test.rs"]
mod tests;
