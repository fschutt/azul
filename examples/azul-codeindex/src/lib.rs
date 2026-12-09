//! azul-codeindex: the fast code index inside AzCode.
//!
//! (The facade is documented here when the index lands; this file lists the modules.)

pub mod cache;
pub mod cargo;
pub mod command;
pub mod diag;
pub mod gomod;
pub mod hash;
pub mod index;
pub mod json;
pub mod lex_go;
pub mod lex_rust;
pub mod limits;
pub mod locals;
pub mod model;
pub mod query;
mod facade;
pub(crate) mod qcomplete;
pub(crate) mod qgo;
pub(crate) mod qrust;
pub(crate) mod qsearch;
pub mod scan_go;
pub mod scan_rust;
pub mod strings;
pub mod tok;
pub mod toml;
pub mod walk;

#[cfg(test)]
mod testutil;
