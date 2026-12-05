//! The widgets page of the UI framework: one card per widget of api.json.
//!
//! A card shows the widget drawn by the CPU renderer in each look (Flora or flat, light or
//! dark), the code to copy in every language, the XML definition with every customization,
//! and a link to the API entry.
//!
//! One definition file per widget (`doc/widgets/<name>.xml`, see [`def`]) is the only input
//! next to api.json. Its XML instance is parsed by the parser of the framework and lowered by
//! `azul_core::codegen` to the codegen IR. The printers of `azul_css::codegen` turn the IR
//! into the code of each language; [`eval`] turns the same IR into a `Dom` with the real
//! widget constructors, and the CPU renderer draws that `Dom`.

pub mod catalog;
pub mod def;
pub mod eval;
pub mod snippets;

#[cfg(test)]
#[path = "catalog_test.rs"]
mod catalog_test;
