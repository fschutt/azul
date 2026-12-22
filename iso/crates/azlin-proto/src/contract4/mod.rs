//! Contract 4 in iso (planning/architecture.md 2.5, 4.1, 4.2 and 5.12; build unit S5, "Contract 4 first").
//!
//! The tables live in azul's `azlin-contract` (re-exported here): [`native`] (the verbs with their numbers,
//! the status codes with their classes, the limits, the frame layouts), [`dbtokens`] (the eight databases
//! and who holds which token), [`links`] (the link options and their strengths) and [`signed`] (the domain
//! strings). What belongs to iso is here:
//!
//! - [`limits`]: the limits typed with [`crate::units`], and the status a request over one is answered with;
//! - [`native_doc`]: `iso/docs/NATIVE-PROTOCOL.md`, generated from the tables;
//! - the doc-table tests (`tests/`): they parse the plan's tables in `planning/tables.md` and its sentences in
//!   `planning/architecture.md`, and fail when a row or a sentence and a constant differ (`AZ_PLAN` names a copy
//!   of tables.md with a row edited, `AZ_PLAN_TEXT` a copy of architecture.md: the hand mutants).
//!
//! The CBOR codec is `azlin-cbor`'s (azul); the types of the content and key formats are `azlin-content`'s
//! and `azlin-keys`' (azul); the registry, sync and team families are their units' crates. This module adds
//! none of them.

pub use azlin_contract::{dbtokens, links, native, signed};

pub mod limits;
pub mod native_doc;

#[cfg(test)]
#[path = "tests/dbtokens_tests.rs"]
mod dbtokens_tests;
#[cfg(test)]
#[path = "tests/harness.rs"]
pub(crate) mod harness;
#[cfg(test)]
#[path = "tests/links_tests.rs"]
mod links_tests;
#[cfg(test)]
#[path = "tests/protocol_tests.rs"]
mod protocol_tests;
