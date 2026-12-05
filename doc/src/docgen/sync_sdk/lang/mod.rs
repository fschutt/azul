//! One printer per language. A printer turns a checked [`Case`] into a complete small program.
//!
//! The printers follow the idioms of the generated bindings: how a binding spells a call, how it
//! reports a failed call, how a value is released. The guide pages of the UI Framework describe
//! those idioms for every language, and the printers keep to them.

use super::model::{Api, Case};

pub mod text;

mod managed;
mod native;
mod script;

/// One language of the language bar.
pub struct Lang {
    /// The id of the language picker: `python`, `cpp17`, `node`, ...
    pub id: &'static str,
    /// The extension of the file a reader saves the example as.
    pub ext: &'static str,
    /// Prints a use case.
    pub render: fn(&Api, &Case) -> String,
}

/// Every language the printers know, in the order of the language bar.
pub static LANGS: &[Lang] = &[
    Lang { id: "python", ext: "py", render: script::python },
    Lang { id: "c", ext: "c", render: native::c },
    Lang { id: "cpp03", ext: "cpp", render: native::cpp03 },
    Lang { id: "cpp11", ext: "cpp", render: native::cpp11 },
    Lang { id: "cpp14", ext: "cpp", render: native::cpp14 },
    Lang { id: "cpp17", ext: "cpp", render: native::cpp17 },
    Lang { id: "cpp20", ext: "cpp", render: native::cpp20 },
    Lang { id: "cpp23", ext: "cpp", render: native::cpp23 },
    Lang { id: "rust", ext: "rs", render: native::rust },
    Lang { id: "csharp", ext: "cs", render: managed::csharp },
    Lang { id: "java", ext: "java", render: managed::java },
    Lang { id: "kotlin", ext: "kt", render: managed::kotlin },
    Lang { id: "lua", ext: "lua", render: script::lua },
    Lang { id: "ruby", ext: "rb", render: script::ruby },
    Lang { id: "node", ext: "js", render: script::node },
    Lang { id: "ocaml", ext: "ml", render: native::ocaml },
    Lang { id: "zig", ext: "zig", render: native::zig },
    Lang { id: "go", ext: "go", render: native::go },
    Lang { id: "pascal", ext: "pas", render: native::object_pascal },
    Lang { id: "scala", ext: "scala", render: managed::scala },
    Lang { id: "fortran", ext: "f90", render: native::fortran },
    Lang { id: "haskell", ext: "hs", render: native::haskell },
    Lang { id: "d", ext: "d", render: native::d },
    Lang { id: "crystal", ext: "cr", render: native::crystal },
    Lang { id: "swift", ext: "swift", render: managed::swift },
];

/// The language with this id.
pub fn by_id(id: &str) -> Option<&'static Lang> {
    LANGS.iter().find(|l| l.id == id)
}
