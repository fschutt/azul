//! What a client can make this server say about its own store, as often as it asks.
//!
//! Example: a program asks for the head of a space again and again, each time with the word that it has seen a newer one. That can be true once, and
//! then the operator has to hear of it. A line for each question would push the events out of the log that nobody else tells him.

use super::door::words::Seldom;

/// Each of them is said once a minute.
#[derive(Debug, Default)]
pub(super) struct Told {
    /// A client says that it has seen a newer head than the leader of the metadata group has.
    pub(super) newer_head: Seldom,
    /// Nobody leads the group now, so this server gives heads that may be old.
    pub(super) old_heads: Seldom,
    /// An object lies among those of this door, and its mark is none that this door writes.
    pub(super) not_ours: Seldom,
}
