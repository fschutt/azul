//! `azlin-groupkeys`: the key tree of nested groups.
//!
//! A group has one key at a time, and the keys are numbered. A key is a key pair of `azlin-crypto` (a KEM key under a
//! numbered suite, the strongest by default). The secret half is sealed ("wrapped") to the direct
//! members of the group and to the keys of its child groups:
//!
//! ```text
//! Everyone ---- wrap ----> Engineering's key ---- wrap ----> Docs team's key ---- wrap ----> Anna
//!   (key)                      (key)                             (key)                    (member key)
//! ```
//!
//! Membership goes up the tree. Anna is a member of the Docs team. She opens the Docs key with
//! her member key, the Engineering key with the Docs key, and the Everyone key with that. A new
//! member costs one wrap, not one per group above. A member of Engineering cannot open the Docs
//! key: the wraps only go up.
//!
//! **Who leaves loses the next key.** *Example.* Dora leaves the Docs team. From that entry of the team log on
//! the keys of Docs, of Engineering and of Everyone are due, because she could open all three. An
//! administrator's device makes the new ones, the deepest first, and names their public halves in the log. The
//! keys of the groups beside and below stay as they are.
//!
//! The parts:
//!
//! * [`Shape`] is who is in which group and which group is in which. The caller builds it from the team log.
//! * [`KeyTree`] has the keys that the log names and the wraps that the server has. [`KeyRing`] has the
//!   secrets that one person has opened with [`unlock`].
//! * [`reconcile`] makes the keys and the wraps that are missing. It makes everything or changes nothing, and
//!   it takes the random source as a parameter.
//! * [`may_go`] says which wraps are of no use any more, after the new ones are stored.
//!
//! **The log has the last word, never the server.** It says who is in a group, which key a group has, and
//! that a key is due. A server that hides a wrap makes a key missing. It cannot give a group a key of its own,
//! make an older key the newest one, or hide that somebody left.
//!
//! All sealing goes through `azlin-crypto`, so the suite is in the head of each wrap, and a stronger suite is
//! simply the next key. The crate reads no file, no clock and no network. Every input has a cap
//! ([`TreeLimits`]).
//!
//! The ring after [`reconcile`] has the new keys of all groups that it made one for, also of groups that the
//! person is not in. Drop it when the call is done and open a new one from the stored wraps.

#![forbid(unsafe_code)]
#![cfg_attr(
    not(test),
    deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)
)]

pub mod error;
pub mod limits;
pub mod reconcile;
pub mod retire;
pub mod shape;
pub mod tree;
pub mod wrap;

#[cfg(test)]
mod testkit;

pub use error::TreeError;
pub use limits::{TreeLimits, MAX_DEPTH};
pub use reconcile::{
    default_suite, reconcile, Inputs, MemberKey, Part, Pending, PendingWhy, Receiver, Report,
    Stands,
};
pub use retire::{may_go, InUse};
pub use shape::Shape;
pub use tree::{
    unlock, Failed, KeyRecord, KeyRing, KeyTree, ReadTree, Refused, Unlocked, WhyRefused,
};
pub use wrap::{open_wrap, Slot, Wrap};
