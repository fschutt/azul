//! The door of a storage node for the protocol of its own, `azlin/1` (`libs/contract/src/native.rs`).
//!
//! ```text
//!  a device ── QUIC ── door.rs ── between.rs ── verbs.rs ── the store of the node
//!                         └──────  between.rs ── keys.rs ─── the keys of the node
//! ```
//!
//! - [`door`] reads what comes from outside. It has a socket, limits, and nothing else.
//! - [`verbs`] knows who may do what, and no socket.
//! - [`keys`] makes the proof of which node this is.
//! - [`between`] has the types in which they talk, so that each can be a program of its own.
//! - [`settings`] is what the door is started with.

pub mod between;
pub mod door;
pub mod keys;
pub mod settings;
pub mod verbs;

#[cfg(test)]
#[path = "gate_test.rs"]
mod gate_tests;
#[cfg(test)]
#[path = "client_test.rs"]
pub(crate) mod test_client;
