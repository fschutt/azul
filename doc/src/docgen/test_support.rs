//! What the tests of several modules share: the paths of the checkout, `api.json`, the catalog of
//! the widgets, a deep stack and a language of the tab bar.
use std::path::PathBuf;

use crate::{
    api::ApiData,
    docgen::widgets::{
        catalog::{self, Catalog},
        def,
        snippets::Language,
    },
};

/// The folder of the crate `azul-doc`.
pub(super) fn manifest_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

/// The file `api.json` of the checkout, parsed.
pub(super) fn api() -> ApiData {
    let path = manifest_dir().join("..").join("api.json");
    let text = std::fs::read_to_string(&path).expect("api.json");
    ApiData::from_str(&text).expect("api.json parses")
}

/// The catalog of the widgets of the latest version in `api`, with the definitions of the checkout.
pub(super) fn load(api: &ApiData) -> Catalog {
    let version = api
        .get_version(api.get_latest_version_str().expect("a version"))
        .expect("the latest version");
    let defs = def::load_defs(&def::defs_dir()).unwrap_or_else(|e| panic!("{e}"));
    catalog::build(version, &defs).unwrap_or_else(|e| panic!("{e}"))
}

/// The catalog of the widgets of the latest `api.json`.
pub(super) fn catalog() -> Catalog {
    load(&api())
}

/// Runs `f` on a thread with a deep stack: the catalog build nests deeply in a debug build.
pub(super) fn on_a_big_stack<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> T {
    std::thread::Builder::new()
        .stack_size(512 << 20)
        .spawn(f)
        .expect("spawns")
        .join()
        .expect("the thread finishes")
}

/// A language of the tab bar that prints DOM construction and has no note.
pub(super) fn lang(id: &str, name: &str, format: bool) -> Language {
    Language {
        id: id.to_string(),
        name: name.to_string(),
        highlight: id.to_string(),
        dom: true,
        format,
        note: String::new(),
    }
}

#[cfg(test)]
#[path = "test_support_test.rs"]
mod test_support_test;
