//! One printer per language. A printer turns a checked [`Case`] into a complete small program.
//!
//! The printers follow the idioms of the generated bindings: how a binding spells a call, how it
//! reports a failed call, how a value is released. The guide pages of the UI Framework describe
//! those idioms for every language, and the printers keep to them.

use super::model::{Api, Arg, Case, Recv, Stmt};
use std::collections::BTreeSet;

pub mod text;

mod managed;
mod native;
mod script;

/// The library every example imports: the Sync SDK as a library of its own (`api.json#subsets.sync`),
/// not the UI toolkit `azul`. The subset tool writes `azlin_sync.h`, `azlin_sync.rs` and the Python
/// module `azlin_sync`. A language whose binding of the subset is not generated yet takes the same
/// stem in its own spelling: `AzlinSync`, `azlin_sync17.hpp`, `com.azlin.sync`.
pub const LIBRARY: &str = "azlin_sync";

/// The same name for the languages that write a type or a namespace in Pascal case.
pub const LIBRARY_PASCAL: &str = "AzlinSync";

/// The library name with a capital first letter: the module name in OCaml, `Azlin_sync`.
pub fn capitalise(name: &str) -> String {
    let mut chars = name.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

/// The classes whose functions the steps call by the name of the class (`SyncClient.connect`), in
/// alphabetical order.
pub fn static_classes(steps: &[Stmt]) -> Vec<String> {
    let mut found = BTreeSet::new();
    collect(steps, &mut found, &mut BTreeSet::new());
    found.into_iter().collect()
}

/// The enums the steps pass a value of (`SyncMode.TwoWay`), in alphabetical order.
pub fn enum_types(steps: &[Stmt]) -> Vec<String> {
    let mut found = BTreeSet::new();
    collect(steps, &mut BTreeSet::new(), &mut found);
    found.into_iter().collect()
}

/// Every name a language that imports by name has to import: the classes and the enums.
pub fn used_names(steps: &[Stmt]) -> Vec<String> {
    let mut classes = BTreeSet::new();
    let mut enums = BTreeSet::new();
    collect(steps, &mut classes, &mut enums);
    classes.extend(enums);
    classes.into_iter().collect()
}

fn collect(steps: &[Stmt], classes: &mut BTreeSet<String>, enums: &mut BTreeSet<String>) {
    for s in steps {
        let call = match s {
            Stmt::Let { call, .. } | Stmt::Do { call } => Some(call),
            Stmt::Each { body, .. } => {
                collect(body, classes, enums);
                None
            }
            Stmt::Say { .. } => None,
        };
        if let Some(call) = call {
            if let Recv::Static(t) = &call.recv {
                classes.insert(t.clone());
            }
            for a in &call.args {
                if let Arg::Enum { ty, .. } = a {
                    enums.insert(ty.clone());
                }
            }
        }
    }
}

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
