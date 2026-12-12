//! The spellings of the primitive types in `api-lang.js` (the API reference in the language of the
//! reader) against the code generators.
//!
//! The table is a hand-kept copy: the generators keep their spellings for the bindings, in the
//! context of an FFI field, an idiomatic wrapper or a list, and most of them need the IR of the
//! API to answer. No generator can write the table. Where a generator has one function that maps a
//! primitive by its name alone (C, Go and Zig), the table must say what it says.

use std::collections::{BTreeMap, BTreeSet};

use crate::codegen::v2::{lang_cpp::primitive_to_c, lang_go::primitive_to_go, lang_zig::c_decls};

const API_LANG_JS: &str = include_str!("../../templates/api-lang.js");

/// The primitives of the table, in the names of Rust.
const NAMES: [&str; 15] = [
    "u8", "u16", "u32", "u64", "usize", "i8", "i16", "i32", "i64", "isize", "f32", "f64", "bool", "c_void", "str",
];

/// `PRIM_MAPS` of the script: the table of each language, from the Rust name to its spelling.
fn tables() -> BTreeMap<String, BTreeMap<String, String>> {
    let start = API_LANG_JS.find("var PRIM_MAPS = {").expect("the table") + "var PRIM_MAPS = {".len();
    let end = start + API_LANG_JS[start..].find("\n  };").expect("the table ends");
    let mut out = BTreeMap::new();
    for line in API_LANG_JS[start..end].lines().filter(|l| l.contains(": {")) {
        let (language, rest) = line.trim().split_once(": {").expect("a language and its table");
        let mut table = BTreeMap::new();
        for entry in rest.trim_end_matches(',').trim_end_matches('}').split("',") {
            let (name, spelling) = entry.trim().split_once(":'").unwrap_or_else(|| panic!("an entry of `{language}`: {entry:?}"));
            table.insert(name.to_string(), spelling.trim_end_matches('\'').to_string());
        }
        out.insert(language.to_string(), table);
    }
    out
}

/// The `prim:` of each language of `LANG_SPECS`.
fn prims_of_specs() -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    for piece in API_LANG_JS.split("prim: '").skip(1) {
        out.insert(piece[..piece.find('\'').unwrap()].to_string());
    }
    out
}

#[test]
fn every_table_has_the_same_fifteen_names_and_every_table_is_used() {
    let tables = tables();
    assert_eq!(tables.len(), 16, "{:?}", tables.keys());
    for (language, table) in &tables {
        let names: Vec<&str> = table.keys().map(String::as_str).collect();
        let mut expected = NAMES.to_vec();
        expected.sort_unstable();
        assert_eq!(names, expected, "the table of {language}");
        assert!(table.values().all(|v| !v.is_empty()), "an empty spelling in {language}");
    }
    // `rust` keeps the name of the page, and every other `prim:` of a language has its table
    let used = prims_of_specs();
    for prim in &used {
        assert!(prim == "rust" || tables.contains_key(prim), "LANG_SPECS names the table `{prim}` and there is none");
    }
    for language in tables.keys() {
        assert!(used.contains(language), "the table of {language} is used by no language");
    }
}

#[test]
fn the_table_of_c_is_what_the_c_generator_writes() {
    let c = &tables()["c"];
    for name in NAMES.iter().filter(|n| **n != "str") {
        assert_eq!(primitive_to_c(name), c[*name], "{name}");
    }
    // C++ spells the same names, in namespace std where C has a header type, and a view of a string
    let cpp = &tables()["cpp"];
    for name in NAMES.iter().filter(|n| **n != "str") {
        let expected = if ["usize", "isize"].contains(name) { format!("std::{}", c[*name]) } else { c[*name].clone() };
        assert_eq!(cpp[*name], expected, "{name}");
    }
}

#[test]
fn the_table_of_go_is_what_the_go_generator_writes() {
    let go = &tables()["go"];
    // `str` has no primitive in the generator, and a `c_void` is only ever a pointer: the page says what the pointer is
    for name in NAMES.iter().filter(|n| !["str", "c_void"].contains(n)) {
        assert_eq!(primitive_to_go(name), Some(go[*name].as_str()), "{name}");
    }
    assert_eq!(go["c_void"], "unsafe.Pointer");
}

#[test]
fn the_table_of_zig_is_what_the_zig_generator_writes() {
    let zig = &tables()["zig"];
    for name in NAMES.iter().filter(|n| **n != "str") {
        assert_eq!(c_decls::primitive(name), Some(zig[*name].as_str()), "{name}");
    }
    assert_eq!(zig["str"], "[]const u8");
}
