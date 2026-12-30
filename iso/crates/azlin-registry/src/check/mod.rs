//! May this caller do this, now (planning/architecture.md sections 2.4 and 5.11; build unit S9g).
//!
//! The node asks this before it reads the body of a question, and the leader asks it again in the
//! step in which a change is applied. Example: Anna takes Bob out of a space, and in the same
//! second Bob's program overwrites a file there. The server that Bob talks to looked up his right a
//! moment earlier. The leader looks again and refuses the write.
//!
//! | file | what |
//! |---|---|
//! | [`rows`] | reading a row that decides about a right; [`NoRow`] is a refusal and never "yes" |

pub mod rows;

pub use rows::{NoRow, Which};

#[cfg(test)]
mod tests;
