//! Changes of the registry: an [`Order`], and an [`Entry`] that somebody signed.
//!
//! Each package writes its orders in the file of its handlers. The type says under which right an order is given, so an
//! order for managers does not compile in the handler of a message for readers:
//!
//! ```ignore
//! impl Order<may::Manage> for EndLink {
//!     type Done = Ended;
//!     const DOING: &'static str = "ending a link";
//!     fn request(self) -> Result<RaftRequest, Refused> { ... }
//!     fn done(said: RaftResponse) -> Result<Ended, Refused> { ... }
//! }
//!
//! let ended = allowed.order(EndLink { link }).await?;
//! ```
//!
//! It travels with who asked and with the places of the lists in which his right was looked up ([`super::By`]).

use azlin_proto::contract4::native::Verb;
use azlin_proto::raft::{RaftRequest, RaftResponse};
use azlin_registry::dispatch::sync::{SyncCmd, SyncReply};
use azlin_registry::dispatch::{Answer, Command};

use super::{may, About, Allowed, Kind, NotDone};
use crate::s3d::meta::registry::order;
use crate::s3d::native::answer::Refused;
use crate::s3d::native::store::Store;
use crate::s3d::NodeError;

/// A right under which rows can be written without a signature in the body. [`may::Read`] is one of them, because
/// whoever reads in a space may make a link to it. The rights that take a signed entry are not: they have
/// [`Allowed::take`], and nothing beside it.
pub trait Gives: Kind {}

impl Gives for may::Anybody {}
impl Gives for may::Own {}
impl Gives for may::Read {}
impl Gives for may::Change {}
impl Gives for may::Append {}
impl Gives for may::Drop {}
impl Gives for may::Manage {}
impl Gives for may::OwnUpload {}
impl Gives for may::Service {}

/// A right under which an entry is taken that somebody signed. His signature decides, and not who sent it.
pub trait TakesEntries: Kind {}

impl TakesEntries for may::Signed {}
impl TakesEntries for may::Joining {}
impl TakesEntries for may::Recovering {}

/// A change of the registry that somebody with the right `R` may ask for.
pub trait Order<R: Gives>: Send {
    type Done: Send;

    /// For the log of the server: "ending a link".
    const DOING: &'static str;

    /// What the metadata group is asked for.
    ///
    /// # Errors
    /// It cannot be written down.
    fn request(self) -> Result<RaftRequest, Refused>;

    /// What the group said.
    ///
    /// # Errors
    /// It refused, or its answer belongs to another question.
    fn done(said: RaftResponse) -> Result<Self::Done, Refused>;
}

/// An entry of the team log or of the member list of a space, with its signatures.
pub trait Entry: Send {
    type Taken: Send;

    /// For the log of the server: "taking an entry of the team log".
    const DOING: &'static str;

    /// Whether the entry is of the kind that the message says, and about the space in its header. Without this, a
    /// message `grant_revoke` for one space could carry a signed grant for another one, and which of the two counts
    /// would depend on who reads it. The device asks the same function before it signs.
    ///
    /// # Errors
    /// The message and the entry say different things.
    fn is_what_was_asked(&self, verb: Verb, about: &About) -> Result<(), Refused>;

    /// What the metadata group is asked for. It decides by the table of who may sign what, with its own rows, in the
    /// step in which it writes the entry.
    ///
    /// # Errors
    /// It cannot be written down.
    fn request(self) -> Result<RaftRequest, Refused>;

    /// What the group said.
    ///
    /// # Errors
    /// It refused, or its answer belongs to another question.
    fn taken(said: RaftResponse) -> Result<Self::Taken, Refused>;
}

/// The orders about files, logs, locks and holds. Which of them somebody may give with which right says the registry
/// once more, when it applies the order: a lock is not set with the message that adds to a log.
macro_rules! gives_sync_orders {
    ($($right:ident)+) => {
        $(impl Order<may::$right> for SyncCmd {
            type Done = SyncReply;

            const DOING: &'static str = "changing the files or the logs of a space";

            fn request(self) -> Result<RaftRequest, Refused> {
                Ok(order::request(&Command::Sync(self)))
            }

            fn done(said: RaftResponse) -> Result<SyncReply, Refused> {
                match order::answer(said)? {
                    Answer::Sync(SyncReply::No(why)) => Err(why.into()),
                    Answer::Sync(done) => Ok(done),
                    Answer::Stopped(why) => Err(why.into()),
                    other => Err(order::another(&other)),
                }
            }
        })+
    };
}

gives_sync_orders!(Change Append Service);

/// The registry has done an order about files, and its answer belongs to another one. That is a fault of the program.
#[must_use]
pub fn other_reply(said: &SyncReply) -> Refused {
    log::error!(target: "azlin::native", "azlin/1: the registry gave the answer to another order: {said:?}");
    Refused::NotReadable
}

impl<S: Store, R: Kind> Allowed<S, R> {
    /// Asks for a change, and answers in the time that a client waits. A change that takes longer may still be made, and that
    /// is what the client hears then.
    async fn in_time(&self, change: RaftRequest) -> Result<RaftResponse, NotDone> {
        let said = tokio::time::timeout(self.rules().answer, self.propose(change)).await;
        said.unwrap_or_else(|_| {
            let late = "no answer in the time that a client waits".to_string();
            Err(NotDone::Store(NodeError::MaybeApplied(late)))
        })
    }
}

impl<S: Store, R: Gives> Allowed<S, R> {
    /// Gives an order to the metadata group.
    ///
    /// # Errors
    /// The right has ended, the group refused the order, or it cannot take it now.
    pub async fn order<O: Order<R>>(&self, order: O) -> Result<O::Done, Refused> {
        let said = self.in_time(order.request()?).await;
        let done = O::done(said.map_err(|why| why.told(O::DOING))?);
        done.map_err(|why| self.whose.hears(why))
    }
}

impl<S: Store, R: TakesEntries> Allowed<S, R> {
    /// Hands a signed entry to the metadata group. That is the only thing that this right can change.
    ///
    /// # Errors
    /// The entry is not the one that the message says, the group refused it, or it cannot take it now.
    pub async fn take<E: Entry>(&self, entry: E) -> Result<E::Taken, Refused> {
        entry.is_what_was_asked(self.verb, self.about())?;
        let said = self.in_time(entry.request()?).await;
        let taken = E::taken(said.map_err(|why| why.told(E::DOING))?);
        taken.map_err(|why| self.whose.hears(why))
    }
}
