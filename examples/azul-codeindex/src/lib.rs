//! azul-codeindex: the fast code index inside AzCode.
//!
//! (The facade is documented here when the index lands; this file lists the modules.)

pub mod hash;
pub mod lex_go;
pub mod lex_rust;
pub mod limits;
pub mod model;
pub mod scan_go;
pub mod scan_rust;
pub mod strings;
pub mod tok;
pub mod walk;

#[cfg(test)]
#[path = "lex_rust_test.rs"]
mod lex_rust_tests;

#[cfg(test)]
#[path = "scan_rust_test.rs"]
mod scan_rust_tests;

#[cfg(test)]
#[path = "strings_test.rs"]
mod strings_tests;

#[cfg(test)]
#[path = "scan_rust_real_test.rs"]
mod scan_rust_real_tests;

#[cfg(test)]
#[path = "lex_go_test.rs"]
mod lex_go_tests;

#[cfg(test)]
#[path = "scan_go_test.rs"]
mod scan_go_tests;
