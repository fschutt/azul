//! azlin-codeindex: the code index inside AzCode. Std only. It reads Rust and Go source with an
//! error-tolerant token scanner (half-typed code keeps working), keeps the items of every file in
//! a persistent index, and answers name-based queries: no type inference, no process spawned.
//!
//! # The facade
//!
//! ```text
//! use azul_codeindex::index::{Index, Options};
//!
//! // Warm start loads the cache and scans only the files that changed.
//! let opts = Options { cache_dir: data_folder, ..Options::default() };
//! let mut ix = Index::open(&roots, &opts, &|progress| { /* phase, done, total */ });
//!
//! ix.update_file(path, Some(buffer_text)); // an unsaved buffer (kept in memory, not persisted)
//! ix.update_file(path, None);              // read the file from disk again; gone = removed
//! ix.save();                               // write the caches now
//!
//! // Positions: `line` 0-based, `col` a byte offset in the line. `text` is the buffer.
//! ix.goto_definition(path, line, col, text) -> Vec<Location>;
//! ix.hover(path, line, col, text)           -> Option<Hover>;       // signature and doc
//! ix.usages(path, line, col, text, limit)   -> Vec<Location>;       // by token, files that see it and may hold the name
//! ix.complete(path, line, col, text, limit) -> Vec<Completion>;
//! ix.outline(path) / ix.outline_text(path, text) -> Vec<OutlineItem>;
//! ix.symbols(query, limit)                  -> Vec<Symbol>;         // all roots, fuzzy
//! ix.project_of(path)                       -> Option<ProjectInfo>; // Rust or Go, folder, name
//! ix.test_at(path, line, text)              -> Option<TestTarget>;  // the test that holds the line
//! ix.stats() / ix.notes()                   // numbers and what a limit cut, as data
//! ```
//!
//! Queries take `&self`; `Index` is `Send + Sync`. A query scans the text it is given again when the
//! index does not hold exactly that text, so answers fit the buffer. A `Location` has `exact`: true
//! when scope and imports led to it, false when only the name did.
//!
//! The diagnostics side is pure: `command::command_for(kind, project, scope)` gives a program,
//! its arguments and the `diag::Format` of its output; AzCode spawns it and feeds each line to
//! `diag::LineParser::push_line`, which returns `Event`s (`Text`, `Diagnostic`, `Done`).
//!
//! # Limits
//!
//! Every input kind is capped (see `limits`): file size, line length, nesting depth, items and
//! tokens per file, files per root, results per query. A cap that cuts something leaves a `Note`
//! (data, not words); nothing panics on input. The index owns no global state.
//!
//! # Modules
//!
//! `walk` lists files, `lex_rust`/`lex_go` and `scan_rust`/`scan_go` read them, `bloom` keeps the identifiers of a
//! file for `usages`, `cache` is the file format, `index` ties them together, `cargo` and `gomod` read the manifests and build the
//! module trees and packages, `locals` finds the names a function binds, `query` holds the result
//! types, `project` the test and project lookups, `json` and `toml` are the small readers.

pub mod bloom;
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
pub mod project;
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
