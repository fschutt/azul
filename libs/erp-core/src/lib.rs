//! azlin-erp-core: AzERP's data layer, plain Rust, tested without a window.
//!
//! - [`registry`]: the tables, the columns and the named statements (design section 14.2);
//! - [`db`]: the values, the errors and the traits [`db::ErpDb`] and [`db::Tx`] every screen and
//!   every tool calls; registered statements only;
//! - [`local_db`]: the database in a file of this device, on turso;
//! - [`mem_db`]: the database in memory, for tests and for `from_scene`;
//! - [`limits`]: the most of everything;
//! - [`scene`]: the whole ERP state as one versioned JSON text (design section 14.5);
//! - [`scene_tables`]: the tables of a scene, loaded into a database and dumped out of one;
//! - [`view_model`]: what a list screen asks of the database and what it gets back;
//! - [`error`]: the error of a function that is not built yet;
//! - [`fixtures`]: the fixture of the fake company, packed into the binary.
//!
//! Lane L0 wrote the skeleton and the signatures. A function that a later lane fills returns
//! [`error::ErpError::NotBuilt`] until then, and its doc comment says which lane (`lane L1`).
//!
//! Who edits what (design section 14.7):
//!
//! | Files | Lane |
//! |---|---|
//! | `registry.rs`, `db.rs`, `local_db.rs`, `mem_db.rs`, `limits.rs`, `scene_tables.rs`, `data/**`, `tests/registry_*.rs`, `tests/perms.rs` | L1 |
//! | `scene.rs`, `view_model.rs` (the app side is `azul-erp`) | L2, through main |
//! | `fixtures/**`, `tests/rules_*.rs` | L5 |
//! | `Cargo.toml`, `lib.rs`, `error.rs`, `api_pin_test.rs` | L0, then main |
//!
//! A signature the design names does not change on a lane's own say: `api_pin_test.rs` fails when
//! it does.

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

pub mod data_ui;
pub mod db;
pub mod error;
pub mod fixtures;
pub mod limits;
pub mod local_db;
pub mod mem_db;
pub mod registry;
pub mod scene;
pub mod scene_tables;
pub mod view_model;

pub use db::{device_state_dir, DbError, ErpDb, Limits, Rows, Touched, Tx, Val};
pub use error::ErpError;
pub use local_db::LocalDb;
pub use mem_db::MemDb;
pub use registry::{
    ColType, ColumnDef, DataSet, Filter, FilterOp, ParamDef, Registry, RegistryError, Statement, StmtKind, SyncClass,
    TableDef, WriteTarget,
};
pub use scene::{CompanyScene, ErpScene, SessionScene, TableMap, UiScene, SCENE_KIND, SCENE_VERSION};
pub use scene_tables::{dump_tables, load_tables, SceneError};
pub use view_model::{GenericRecord, ListQuery};

#[cfg(test)]
mod api_pin_test;
