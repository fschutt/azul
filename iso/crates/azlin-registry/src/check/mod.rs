//! May this caller do this, now (planning/architecture.md sections 2.4 and 5.11; build unit S9g).
//!
//! The node asks this before it reads the body of a question, and the leader asks it again in the
//! step in which a change is applied. Example: Anna takes Bob out of a space, and in the same
//! second Bob's program overwrites a file there. The server that Bob talks to looked up his right a
//! moment earlier. The leader looks again and refuses the write.
//!
//! | file | what |
//! |---|---|
//! | [`may`] | the one place that says whether somebody may do something |
//! | [`asked`] | the question and its answers, and their bytes in the log |
//! | [`key`] | whether the group uses the key that signed a credential |
//! | [`access`], [`takes`] | what an account lets its people do: unpaid, banned, closed |
//! | [`rows`] | reading a row that decides about a right; [`NoRow`] is a refusal and never "yes" |

pub mod account;
pub mod asked;
pub mod key;
pub mod rights;
pub mod rows;

pub use account::{access, takes, AccountSays};
pub use asked::{About, Asker, Known, May, Part, Places, Reach, Whether, Who, Yes};
pub use key::{identity_keys_now, SignedWith};
pub use rights::may;
pub use rights::shares::{link_of, link_ref};
pub use rows::{NoRow, Which};

// the tests of an order that asks for a right use the teams of these
#[cfg(test)]
pub(crate) mod tests;
