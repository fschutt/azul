//! azul-codeindex: the fast code index inside AzCode.
//!
//! (The facade is documented here when the index lands; this file lists the modules.)

pub mod cache;
pub mod cargo;
pub mod diag;
pub mod hash;
pub mod index;
pub mod json;
pub mod lex_go;
pub mod lex_rust;
pub mod limits;
pub mod model;
pub mod scan_go;
pub mod scan_rust;
pub mod strings;
pub mod tok;
pub mod toml;
pub mod walk;

#[cfg(test)]
mod testutil;
