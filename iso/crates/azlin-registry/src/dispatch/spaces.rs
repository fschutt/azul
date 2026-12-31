//! The member lists of the spaces, and their keys.
//!
//! A change is one signed entry, the wrapped keys that belong to it, and everything that follows from the entry. All of it counts together, or
//! none of it:
//!
//! ```text
//!  entry ──► is this the next place of the list? ──► the rules (libs/spaces) ──► rows, events ──┐
//!                                                                                               ├──► one list of changes
//!  wrapped keys ──► exactly the ones that the entry needs? ─────────────────────────────────────┘
//! ```
//!
//! Who may sign what is not decided here. The rules are in `libs/spaces`, the same that every device runs, and this file calls them:
//! `verify_entry`, `admit`, `apply`. It puts together what they ask for: the team as it is now, the newest key, and who moved the head of the
//! space.
//!
//! Example: Alice makes the space "photos" and lets Bob in. The first change writes the entry, the row of the space, her own right and the first
//! key, wrapped to her. The second one writes its entry, Bob's right and the same key, wrapped to him. When the answer to the second change gets
//! lost and her laptop sends it again, the group finds the entry in its place and says [`Again::Already`]. Nothing is written twice.
//!
//! | file | what |
//! |---|---|
//! | `take` | how a change is taken, step by step |
//! | `writes` | what follows from it in the rows. Who hears of it follows from the rows ([`from_changes`](crate::events::from_changes)) |
//! | [`waits`] | an order that waited begins to count |
//! | [`refused`] | why a change is not taken |
//! | [`sent`] | an entry of a message in the words of the rules |
//! | [`lists`] | the state of a member list, from its entries or from the memory of this server |
//! | [`account`] | the team, as the rules ask about it |
//! | [`keys`] | the keys that come with a change |
//! | `receivers` | to which public key a key is sealed, for a colleague, a group or a guest |
//! | [`sealed`] | what a sealed key says on its outside, and who signed it |
//! | [`adds`] | keys that come later and without an entry |
//! | `ends` | how far the logs of the space had come when a new key was made |
//! | `guest_places` | how far whoever made a new key had read the logs of the guests' accounts |
//! | [`fetch`] | the keys and the entries of a space that somebody gets when he asks, and the head that the group signs |
//! | [`give`] | every kind of sealed key that somebody can ask for |
//! | [`heads`] | who moved the head of a space, and which key counts for the next move |
//! | `bytes` | the orders and the answers in the log of the group |

pub mod account;
pub mod adds;
mod bytes;
mod ends;
pub mod fetch;
pub mod give;
mod guest_places;
pub mod heads;
pub mod keys;
pub mod lists;
mod receivers;
pub mod refused;
pub mod sealed;
pub mod sent;
mod take;
pub mod waits;
mod writes;

use azlin_regbase::{AccountId, Again, LeaderTime, SpaceId};
use azlin_seams::{ChainSeq, Hash48};
use azlin_spaces::{SpaceEntry, SpaceOpName};
use azlin_wire::verbs::{SpaceChange, SpaceEntry as SentEntry, WrapsAdded};

pub use adds::NewKeys;
pub use lists::{list_now, NoMemory, RecentSpaces, SpaceStates};
pub use refused::{ListSays, Refused};

use self::take::{take, Stop};
use super::{AccountNeeds, Entry, Kind, Order, Reply};
use crate::apply::{Applied, Refusal};
use crate::entries::ENTRY_LENGTH_MOST;
use crate::error::ApplyError;
use crate::store::RegistryRead;

const _: () = assert!(
    <SentEntry as azlin_wire::head::Header>::MOST as usize <= ENTRY_LENGTH_MOST,
    "the longest entry of a message does not fit into a row"
);

/// The messages that bring an entry of a member list. The name says which entry may come with it, because an app can be allowed to send one of them and
/// no other.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Message {
    SpaceCreate,
    SpaceKeyRotate,
    SpaceHistorySet,
    GrantSet,
    GrantRevoke,
    RetentionSet,
    RequestCreate,
    RequestRevoke,
}

impl Message {
    #[must_use]
    pub const fn kind(self) -> Kind {
        match self {
            Message::SpaceCreate => Kind::SpaceCreate,
            Message::SpaceKeyRotate => Kind::SpaceKeyRotate,
            Message::SpaceHistorySet => Kind::SpaceHistorySet,
            Message::GrantSet => Kind::GrantSet,
            Message::GrantRevoke => Kind::GrantRevoke,
            Message::RetentionSet => Kind::RetentionSet,
            Message::RequestCreate => Kind::RequestCreate,
            Message::RequestRevoke => Kind::RequestRevoke,
        }
    }

    /// What a new entry needs of the account. Whatever takes a right away works also when nobody has paid, and so does the new key that has to
    /// follow it.
    const fn needs_when_new(self) -> AccountNeeds {
        match self {
            Message::GrantRevoke | Message::SpaceKeyRotate | Message::RequestRevoke => {
                AccountNeeds::Open
            }
            Message::SpaceCreate
            | Message::SpaceHistorySet
            | Message::GrantSet
            | Message::RetentionSet
            | Message::RequestCreate => AccountNeeds::Writes,
        }
    }
}

/// A change of the member list of a space, as it came in the message.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Sent {
    pub message: Message,
    /// The account that has the space.
    pub account: AccountId,
    /// The space that the header of the message names.
    pub space: SpaceId,
    pub change: SpaceChange,
}

impl Sent {
    /// The entry in the message, when it is about the space in the header and of the kind that the name of the message says.
    ///
    /// The server that somebody sends it to asks this before it looks at a signature, and the step that takes the change asks it once more.
    ///
    /// # Errors
    ///
    /// The bytes are no entry, or the message and the entry say different things.
    pub fn entry(&self) -> Result<SpaceEntry, Refused> {
        take::read(self)
    }
}

/// The orders.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SpacesCmd {
    /// One signed entry with everything that belongs to it.
    Change(Sent),
    /// Sealed keys for people who should have them already ([`adds`]).
    KeysAdd(NewKeys),
}

/// The answers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SpacesReply {
    /// The entry stands in the list.
    Added(Added),
    /// What became of each key, in the order of the message.
    Keys(WrapsAdded),
    Refused(Refused),
}

/// Where the entry stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Added {
    pub seq: ChainSeq,
    pub hash: Hash48,
    pub time: LeaderTime,
    /// [`Again::Already`]: the same entry stood there before.
    pub again: Again,
}

/// The one message with which an entry of this kind comes.
///
/// An app may be allowed to give a space a new key and nothing else. That is asked by the name of the message, so an entry that lets somebody in
/// must not travel under the name of a new key.
///
/// Two kinds have no message of their own. `stop` ends an order that still waits, and comes with `grant_revoke`: both take something away. Example: a
/// program on Anna's computer has made Mallory a manager, and that counts tomorrow. Anna stops it today, also when nobody has paid for the account.
/// `log_end_add` says how far the files of somebody who is gone count, and comes with `space_key_rotate`: a new key says the same.
#[must_use]
pub const fn message_of(op: SpaceOpName) -> Message {
    match op {
        SpaceOpName::Create => Message::SpaceCreate,
        SpaceOpName::Grant => Message::GrantSet,
        SpaceOpName::Revoke | SpaceOpName::Stop => Message::GrantRevoke,
        SpaceOpName::Rekey | SpaceOpName::LogEndAdd => Message::SpaceKeyRotate,
        SpaceOpName::History => Message::SpaceHistorySet,
        SpaceOpName::Keep => Message::RetentionSet,
        SpaceOpName::RequestSet => Message::RequestCreate,
        SpaceOpName::RequestEnd => Message::RequestRevoke,
    }
}

impl Order for SpacesCmd {
    type Reply = SpacesReply;

    fn kind(&self) -> Kind {
        match self {
            SpacesCmd::Change(sent) => sent.message.kind(),
            SpacesCmd::KeysAdd(_) => Kind::KeysAdd,
        }
    }

    fn account(&self) -> AccountId {
        match self {
            SpacesCmd::Change(sent) => sent.account,
            SpacesCmd::KeysAdd(new) => new.account,
        }
    }

    fn needs(&self) -> AccountNeeds {
        match self {
            // An entry that stands there already needs nothing of the account, so the account is asked behind that question
            // ([`Message::needs_when_new`]).
            SpacesCmd::Change(_) => AccountNeeds::LooksItself,
            // Somebody who gets his key late has a right to it. That nobody has paid is no reason to keep it from him.
            SpacesCmd::KeysAdd(_) => AccountNeeds::Open,
        }
    }

    fn apply(
        &self,
        view: &impl RegistryRead,
        entry: &Entry<'_>,
    ) -> Result<Applied<SpacesReply>, ApplyError> {
        let done = match self {
            SpacesCmd::Change(sent) => take(view, entry, sent),
            SpacesCmd::KeysAdd(new) => adds::add(view, entry, new),
        };
        match done {
            Ok(applied) => Ok(applied),
            Err(Stop::Refused(why)) => Ok(Applied::nothing(SpacesReply::Refused(why))),
            Err(Stop::Failed(why)) => Err(why),
        }
    }
}

impl Reply for SpacesReply {
    fn refusal(&self) -> Option<&dyn Refusal> {
        match self {
            SpacesReply::Added(_) | SpacesReply::Keys(_) => None,
            SpacesReply::Refused(why) => Some(why),
        }
    }
}

#[cfg(test)]
#[path = "spaces/bed_test.rs"]
pub(crate) mod bed;
#[cfg(test)]
#[path = "spaces_test.rs"]
mod tests;
