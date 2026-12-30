//! What every program that an agent may call does the same way.
//!
//! - [`caller`]: who calls, a person or the shell of an agent, and the session the agent runs under (names of variables only).
//! - [`sessions`]: the small files kept for a session, named by a digest, and the hint that is shown once per session.
//! - [`json`]: the form of a JSON text that a person reads.
//! - [`rpc`]: the Model Context Protocol on stdin and stdout, written by hand, with a cap on every size and a count of what the tools cost
//!   a session in every request.
//! - [`skill`]: `<program> skill claude`, the text of the skill that tells an agent how to use the program.
//!
//! A program gives its own names, its tools and its texts; the rules (the markers, the caps, the order of the protocol) are here once.
//! Nothing in this crate reads a file outside the folder a program names, opens a socket or starts a program.

pub mod caller;
pub mod json;
pub mod rpc;
pub mod sessions;
pub mod skill;
pub mod words;

pub use caller::{detect, from_env, Caller};
pub use rpc::{Handler, Reply, Spec, Tool};
pub use sessions::Sessions;
