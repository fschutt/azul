//! The on-device AI layer of the Azlin apps, without azul types.
//!
//! * [`catalog`]: which models exist, pinned to a commit, with sizes and a SHA-384 pin per file.
//! * [`digest`]: the one place that names a hash algorithm (a number from the registry of the crypto audit).
//! * [`store`]: where the files are, the download (only on the user's request), the check, the delete.
//! * [`fetch`]: how bytes arrive (a seam; the `http` feature has the real transport).
//! * [`limits`]: what is capped, and the note that says so.
//!
//! The crate holds no global state: a [`store::ModelStore`] is a folder.
//! It speaks no words: what it says to a person is a key (`key()`), the app puts the words in English and German.

pub mod catalog;
pub mod digest;
pub mod fetch;
pub mod limits;
pub mod store;

#[cfg(test)]
#[path = "testdir.rs"]
mod testdir;
