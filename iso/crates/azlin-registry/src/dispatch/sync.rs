//! Files, logs, locks and holds: the orders about what lies in a space.
//!
//! The bytes of the files lie on the disks, and the registry never reads them. It knows what may be done with them, and it writes who did it:
//!
//! ```text
//!  "delete these packs", signed by Anna's laptop
//!     is it the same record as one that stands there?  -> the answer of the first time
//!     does she still have the right, and is it her signature?
//!     for each pack: a hold? a lock? does somebody still need it?
//!     -> hide the packs, and write the record beside it: one step, both or neither
//! ```
//!
//! A deleted pack is hidden and not gone. It comes back with `object_restore` until its time is over, and with it the state of the files that
//! needed it: the older heads stay just as long. So whoever deleted everything on Friday has it again on Monday.
//!
//! | file | what |
//! |---|---|
//! | `step` | the rows that one order sees and changes |
//! | `heads` | a new head: what it needs, what it frees |
//! | [`objects`] | deleting and bringing back, and what still needs an object |
//! | `orders` | the signed orders: which may be taken from whom, locks, holds, erasing, stopping |
//! | [`records`] | the logs: the place of a record, the pack that takes its place |
//! | [`shares`] | what one person may use of the room in the logs, and how fast he may write heads |
//! | `author` | who wrote a record, and what he may do in the space now |
//! | [`restore`] | the operator sets the files of a space back, in steps |
//! | [`due`] | what is due because time went by |
//! | [`read`] | what the messages that only read say |
//! | [`refused`] | why an order is not done |
//! | `bytes` | the orders and the answers in the log of the group |

mod author;
mod bytes;
pub mod due;
pub(crate) mod heads;
pub mod objects;
mod orders;
pub mod read;
pub mod records;
pub mod refused;
pub mod restore;
pub mod shares;
pub(crate) mod step;

#[cfg(test)]
#[path = "sync/bed_test.rs"]
mod bed;

use azlin_regbase::{AccountId, Again, DeviceId, LeaderTime, MemberId, RecordPlace, SpaceId};
use azlin_seams::RestoreEpoch;
use azlin_wire::verbs as wire;

pub use due::{sweep_sync, SyncSwept};
pub use records::PackRead;
pub use refused::NoSync;

use self::author::{Lists, Writers};
use self::restore::Went;
use self::step::{Step, Stop};
use super::{AccountNeeds, Entry, Kind, Order, Reply};
use crate::apply::{Applied, Refusal};
use crate::error::ApplyError;
use crate::store::RegistryRead;
use crate::sync_rows::HeadPlace;

/// The orders.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SyncCmd {
    /// `head_set`.
    HeadSet(HeadSet),
    /// `log_append`.
    LogAppend(LogAppend),
    /// `object_delete`, `object_restore`, `lock_set`, `hold_set`: a signed record of the log of orders.
    Order(GivenOrder),
    /// `restore_as_of`.
    RestoreAsOf(RestoreAsOf),
    /// From the leader, after a restore of the whole storage.
    FilesBack(FilesAreBack),
}

/// A new state of the files of a space.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HeadSet {
    /// The account that has the space.
    pub account: AccountId,
    pub by: HeadBy,
    pub ask: wire::HeadSet,
    pub new: wire::NewHead,
}

/// The device whose credential came with a head. What stands in the entry itself is sealed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HeadBy {
    /// Its own account. For a guest it is another one than that of the space.
    pub account: AccountId,
    pub member: MemberId,
    pub device: DeviceId,
}

/// A record for a log with a name.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LogAppend {
    /// The account that has the space.
    pub account: AccountId,
    pub ask: wire::LogAppend,
    pub record: wire::Record,
    /// For the word that a pack has the records now: what the server found in the pack. The group cannot read it.
    pub pack: Option<PackRead>,
}

/// A signed record for the log of orders.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GivenOrder {
    /// The account that has the space.
    pub account: AccountId,
    pub space: SpaceId,
    pub way: OrderWay,
    pub record: wire::Record,
}

/// The message with which an order came. Each takes only its own orders: a program that may delete must not send the end of a hold with the
/// same message.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OrderWay {
    /// `object_delete`.
    Delete,
    /// `object_restore`.
    Back,
    /// `lock_set`: a lock, erasing, stopping.
    Lock,
    /// `hold_set`: a hold, its end, stopping.
    Hold,
}

impl GivenOrder {
    /// Whether the record is an order, for the space of the message, and of the kind that this message carries. A server asks this before it asks the
    /// group, and a device before it signs. Who signed it and what he may do is decided by the group.
    ///
    /// # Errors
    ///
    /// It is another record.
    pub fn is_what_was_asked(&self) -> Result<(), NoSync> {
        orders::opened(self).map(drop)
    }
}

/// The files of a space are to be again what they were, or a known restore brings one more signature.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RestoreAsOf {
    /// The account that has the space.
    pub account: AccountId,
    pub ask: wire::RestoreAsOf,
    /// The signed record. Every server of the group checks its signatures itself, with the keys of the map in its own registry
    /// ([`restore::MapKeys`]).
    pub record: wire::SignedRestore,
}

/// The word of the leader that no file of a space is on its way any more. It wrote them back out of the copy.
///
/// Until this word, a server that misses an object of the space says "the storage is coming back" and never "it is not there"
/// ([`crate::restore::coming`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FilesAreBack {
    /// The account that has the space.
    pub account: AccountId,
    pub space: SpaceId,
    /// The restore that brought them.
    pub restore: RestoreEpoch,
}

/// The answers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SyncReply {
    Head(HeadDone),
    Appended(Appended),
    Ordered(OrderDone),
    Restored(wire::RestoreAsOfAnswer),
    /// A restore is not at its end: the space has more objects than one order looks at. The server sends the same order again. Until the last one the old
    /// state counts.
    GoesOn,
    /// To [`SyncCmd::FilesBack`].
    FilesBack,
    /// The order was not done, and nothing was changed.
    No(NoSync),
}

/// The head that stands now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HeadDone {
    /// [`Again::Already`]: the same head stood there before.
    pub again: Again,
    pub at: HeadPlace,
}

/// The place of a record.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Appended {
    /// [`Again::Already`]: the same record stood there before.
    pub again: Again,
    pub place: RecordPlace,
    pub time: LeaderTime,
}

/// What an order did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OrderDone {
    /// [`Again::Already`]: the log of orders has this record already.
    pub again: Again,
    pub says: OrderSays,
}

/// One outcome for each name of the order, in its order. Each is the body of the answer to its message.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OrderSays {
    Deleted(wire::Deletions),
    Returned(wire::Returns),
    Ordered(wire::Outcomes),
}

impl SyncCmd {
    fn space(&self) -> SpaceId {
        match self {
            SyncCmd::HeadSet(set) => set.ask.space,
            SyncCmd::LogAppend(append) => append.ask.space,
            SyncCmd::Order(order) => order.space,
            SyncCmd::RestoreAsOf(restore) => restore.ask.space,
            SyncCmd::FilesBack(said) => said.space,
        }
    }

    fn take<V: RegistryRead>(
        &self,
        step: &mut Step<'_, V>,
        writers: &dyn Writers,
    ) -> Result<SyncReply, Stop> {
        match self {
            SyncCmd::HeadSet(set) => heads::set(step, writers, set).map(SyncReply::Head),
            SyncCmd::LogAppend(append) => {
                records::append(step, writers, append).map(SyncReply::Appended)
            }
            SyncCmd::Order(order) => orders::take(step, writers, order).map(SyncReply::Ordered),
            SyncCmd::RestoreAsOf(restore) => Ok(match restore::set_back(step, restore)? {
                Went::Done(outcome) => SyncReply::Restored(wire::RestoreAsOfAnswer { outcome }),
                Went::GoesOn => SyncReply::GoesOn,
            }),
            SyncCmd::FilesBack(said) => {
                restore::files_are_back(step, said).map(|()| SyncReply::FilesBack)
            }
        }
    }
}

impl Order for SyncCmd {
    type Reply = SyncReply;

    fn kind(&self) -> Kind {
        match self {
            SyncCmd::HeadSet(_) => Kind::HeadSet,
            // Whoever may comment through a link writes a message. The word that old ones are in a pack comes from somebody who may write files.
            SyncCmd::LogAppend(append) => match append.ask.kind {
                wire::LogEntryKind::Message => Kind::LogAppend,
                wire::LogEntryKind::TidyUp => Kind::LogTidy,
            },
            SyncCmd::Order(order) => match order.way {
                OrderWay::Delete => Kind::ObjectDelete,
                OrderWay::Back => Kind::ObjectRestore,
                OrderWay::Lock => Kind::LockSet,
                OrderWay::Hold => Kind::HoldSet,
            },
            SyncCmd::RestoreAsOf(_) => Kind::RestoreAsOf,
            SyncCmd::FilesBack(_) => Kind::FilesBack,
        }
    }

    fn account(&self) -> AccountId {
        match self {
            SyncCmd::HeadSet(set) => set.account,
            SyncCmd::LogAppend(append) => append.account,
            SyncCmd::Order(order) => order.account,
            SyncCmd::RestoreAsOf(restore) => restore.account,
            SyncCmd::FilesBack(said) => said.account,
        }
    }

    /// Whoever has not paid can still read, delete and bring back. A lock and a hold are for his protection, so they do not wait either.
    ///
    /// Example: Emil deletes a film from his encrypted drive, because he has not paid and wants to make room. His laptop writes an entry without
    /// the film, sets the head to it, and then orders to delete the pack. A message in a conversation makes no room, so it waits until he has paid.
    fn needs(&self) -> AccountNeeds {
        match self {
            SyncCmd::HeadSet(_) => AccountNeeds::Commits,
            SyncCmd::LogAppend(append) => match append.ask.kind {
                wire::LogEntryKind::Message => AccountNeeds::Writes,
                // It puts records that are there already into one pack.
                wire::LogEntryKind::TidyUp => AccountNeeds::Commits,
            },
            SyncCmd::Order(order) => match order.way {
                OrderWay::Delete => AccountNeeds::Deletes,
                OrderWay::Back | OrderWay::Lock | OrderWay::Hold => AccountNeeds::Open,
            },
            SyncCmd::RestoreAsOf(_) => AccountNeeds::Open,
            // It says something about the servers and asks nothing of the account. A closed account can be opened again, and nobody would say it
            // a second time then.
            SyncCmd::FilesBack(_) => AccountNeeds::LooksItself,
        }
    }

    fn apply(
        &self,
        view: &impl RegistryRead,
        entry: &Entry<'_>,
    ) -> Result<Applied<SyncReply>, ApplyError> {
        let lists = Lists::new(view, entry);
        self.apply_with(view, entry, &lists)
    }
}

impl SyncCmd {
    /// The same with another answer to the question who wrote a record.
    fn apply_with(
        &self,
        view: &impl RegistryRead,
        entry: &Entry<'_>,
        writers: &dyn Writers,
    ) -> Result<Applied<SyncReply>, ApplyError> {
        let done =
            Step::begin(view, &entry.ctx, self.account(), self.space()).and_then(|mut step| {
                let reply = self.take(&mut step, writers);
                step.unless_on_its_way(reply).map(|reply| (step, reply))
            });
        match done {
            Ok((step, reply)) => Ok(step.end(reply)?),
            Err(Stop::No(why)) => Ok(Applied::nothing(SyncReply::No(*why))),
            Err(Stop::Failed(why)) => Err(why),
        }
    }
}

impl Reply for SyncReply {
    fn refusal(&self) -> Option<&dyn Refusal> {
        match self {
            SyncReply::No(why) => Some(why),
            SyncReply::Head(_)
            | SyncReply::Appended(_)
            | SyncReply::Ordered(_)
            | SyncReply::Restored(_)
            | SyncReply::GoesOn
            | SyncReply::FilesBack => None,
        }
    }
}

#[cfg(test)]
#[path = "sync/coming_test.rs"]
mod coming_test;
#[cfg(test)]
#[path = "sync/history_test.rs"]
mod history_test;
#[cfg(test)]
#[path = "sync/orders_test.rs"]
mod orders_test;
#[cfg(test)]
#[path = "sync/records_test.rs"]
mod records_test;
#[cfg(test)]
#[path = "sync/rights_test.rs"]
mod rights_test;
#[cfg(test)]
#[path = "sync/shares_test.rs"]
mod shares_test;
