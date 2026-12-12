//! azlin-erp-sync: the change log of AzERP, plain Rust, tested without a window.
//!
//! Each device keeps its own database. Every committed transaction is written as one change file of
//! row images into the synced folder, and every device replays the files of the others (design
//! section 7.3). This crate holds:
//!
//! - [`hlc`]: the hybrid logical clock and its text;
//! - [`change_file`]: the change file, in the envelope of the scenes (kind `azerp-changes`);
//! - [`folder`]: the folder the log needs ([`ChangeFolder`]), the keys of the files, and a folder in
//!   memory for tests;
//! - [`log`]: [`publish`], [`replay`] and the state of a device;
//! - [`migrate`]: the move of the old ERP's asset files into the database;
//! - [`limits`] and [`error`].
//!
//! Lane L0 wrote the formats and the signatures. A function that lane L4 fills returns a `NotBuilt`
//! error until then, and its doc comment says which lane (`lane L4`).
//!
//! Who edits what (design section 14.7): lane L4 owns every file of this crate. It does not edit
//! `db.rs` of `azlin-erp-core`; `Touched` and the row images come from there. A signature the design
//! names does not change on a lane's own say: `api_pin_test.rs` fails when it does.

#![forbid(unsafe_code)]
#![cfg_attr(
    not(test),
    deny(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::unreachable,
        clippy::todo,
        clippy::unimplemented
    )
)]

pub mod change_file;
pub mod error;
pub mod folder;
pub mod hlc;
pub mod limits;
pub mod log;
pub mod migrate;

pub use change_file::{ChangeFile, ChangeScene, Op, RowChange, RowScene};
pub use error::SyncError;
pub use folder::{change_key, changes_prefix, parse_change_key, ChangeFolder, MemFolder};
pub use hlc::Hlc;
pub use log::{publish, replay, ReplayReport, SyncState};
pub use migrate::{migrate_assets, MigrateError, MigrationReport};

#[cfg(test)]
mod api_pin_test;
