//! The facade of the Sync SDK.
//!
//! It is what libazul's storage module is made of: six handles (`SyncClient`, `StorageDrive`,
//! `StorageSpace`, `SyncFolder`, `StorageCancel`, `StorageLog`) and plain data around them, all
//! `repr(C)`. The engine (azul-storage, azcloud-kit) stays Rust behind the handles. This crate
//! converts at the edge: an engine type goes in, a type of `types` comes out.
//!
//! Rules the crate keeps:
//!
//! - Every call blocks and returns a `Result` with one error type, `SyncError`. The error has a
//!   kind a program branches on and a message it shows.
//! - A handle that was not made (`Default`) answers an error. It never crashes.
//! - Every size and count a caller hands in has a cap, checked before any work (`limits`).
//! - No global state. What the host provides (where the state lives, the device name, the
//!   network, a folder that stands in for the service) is one `Seams` value that each client
//!   copies into its spaces and folders.
//!
//! `types` imports nothing from the engine, so it can move into libazul on its own.

extern crate alloc;
#[macro_use]
extern crate azul_css;

mod backend;
pub mod cancel;
pub mod client;
mod convert;
pub mod drive;
pub mod error;
pub mod folder;
mod handle;
pub mod limits;
pub mod seams;
pub mod space;
pub mod types;

pub use cancel::StorageCancel;
pub use client::SyncClient;
pub use drive::StorageDrive;
pub use folder::{EventSink, SyncFolder};
pub use seams::Seams;
pub use space::{StorageLog, StorageSpace};
pub use types::*;

#[cfg(test)]
mod tests;
