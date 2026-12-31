//! The door of a storage node for the protocol of its own, `azlin/1` (`libs/contract/src/native.rs`).
//!
//! ```text
//!  a device ── QUIC ── door.rs ── between.rs ── verbs.rs ── the store of the node
//!                         └──────  between.rs ── keys.rs ─── the keys of the node
//! ```
//!
//! - [`door`] reads what comes from outside. It has a socket, limits, and nothing else.
//! - [`verbs`] knows who may do what, and no socket. Its questions are answered in [`session`] (who is there),
//!   [`packs`], [`objects`] and [`heads`].
//! - [`allowed`] is the way from a question to the store: whoever has the right gets a value, and the store hangs on it.
//! - [`keys`] makes the proof of which node this is.
//! - [`between`] has the types in which they talk, so that each can be a program of its own. On a server the door is one: `door/far.rs`
//!   passes the questions on, and `served.rs` takes them.
//! - [`settings`] is what the door is started with.
//!
//! What the verbs share: [`credential`] checks who somebody is, [`account`] what his account may do, and [`room`]
//! how much it may hold.
//! [`listed`] reads which objects there are.
//! [`names`] and [`mark`] say how an object is called in the store, [`uploads`] and [`commit`] bring one there.
//! [`limit`] is how long a client waits, and what it hears then.
//! [`limits`] shares the node out among its customers.
//! [`answer`] and [`reply`] are the way back to the client, and [`store`] is all that they know of the node.

pub mod account;
pub mod allowed;
pub mod answer;
pub mod between;
pub mod commit;
pub mod counts;
pub mod credential;
pub mod door;
pub mod given_up;
pub mod guests;
pub mod heads;
pub mod keys;
mod limit;
pub mod limits;
pub mod links;
pub mod listed;
pub mod log;
pub mod mark;
pub mod names;
pub mod object_restore;
pub mod objects;
pub mod on_disks;
pub mod operator;
pub mod packs;
pub mod pay;
pub mod proofs;
pub mod refresh;
pub mod reply;
pub mod requests;
mod restores;
pub mod retention;
pub mod room;
#[cfg(target_os = "linux")]
pub mod served;
pub mod session;
pub mod settings;
pub mod space_list;
pub mod spaces;
pub mod store;
pub mod team_log;
mod told;
pub mod uploads;
pub mod verbs;
pub mod watch;

#[cfg(test)]
#[path = "gate_test.rs"]
mod gate_tests;
#[cfg(test)]
#[path = "late_test.rs"]
mod late_tests;
#[cfg(test)]
#[path = "bed_test.rs"]
pub(crate) mod test_bed;
#[cfg(test)]
#[path = "client_test.rs"]
pub(crate) mod test_client;
