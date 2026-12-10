//! `azlin-groupkeys`: the key tree of nested groups.
//!
//! A group has one key per epoch. The key is a key pair of `azlin-crypto` (a KEM key under a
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
//! A removal ends access. [`reconcile`] gives the group a new epoch and every group above it,
//! because the person who left could open the groups above through the old key. The groups
//! beside and below are not touched. A path is at most 17 groups deep ([`MAX_DEPTH`]).
//!
//! The crate has three parts.
//!
//! * [`Shape`] is what the groups should be, built by the caller from the team log.
//! * [`KeyTree`] is the public state: the current key of each group and the wraps. It is what the
//!   registry stores. [`KeyRing`] is the secrets one member has opened with [`unlock`].
//! * [`reconcile`] compares shape and tree, makes the keys and wraps that are missing and
//!   retires what ended. It is all or nothing and takes the random source as a parameter.
//!
//! Everything cryptographic goes through `azlin-crypto`: key pairs by `kem_keygen`, wraps by
//! `seal_to` and `open`. The wraps are the crate's `AZX` envelopes, so the suite is in the header
//! and a stronger suite is a new epoch. No primitive crate is named here. No I/O, no clock, no
//! global state. Every input is capped ([`TreeLimits`]).
//!
//! The secrets of the groups never leave a [`KeyRing`]. A ring made by [`reconcile`] holds the
//! new keys of the groups it rekeyed, including those above the group the caller can reach. Drop
//! the ring when the call is done and open a new one with [`unlock`] from the stored wraps.

#![forbid(unsafe_code)]
#![cfg_attr(
    not(test),
    deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)
)]

pub mod error;
pub mod ids;
pub mod limits;
pub mod reconcile;
pub mod shape;
pub mod tree;
pub mod wrap;

#[cfg(test)]
mod testkit;

pub use error::TreeError;
pub use ids::{Epoch, GroupId, MemberId};
pub use limits::{TreeLimits, MAX_DEPTH};
pub use reconcile::{default_suite, reconcile, Inputs, Pending, PendingWhy, Rekeyed, Report};
pub use shape::Shape;
pub use tree::{unlock, Failed, KeyRecord, KeyRing, KeyTree, Unlocked};
pub use wrap::{open_wrap, Slot, Wrap, WrapTo};
