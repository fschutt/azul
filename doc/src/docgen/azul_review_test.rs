//! The store of the review tool (`azul-review.js`): the one transaction function that every read
//! and write of its IndexedDB goes through.
//!
//! node loads the file as a module, against a fake database that keeps what a browser keeps
//! (`azul_review_store_harness.js`).

use super::node_harness_test::{js_code, run_harness, template};

const REVIEW_JS: &str = include_str!("../../templates/azul-review.js");

/// The number of checks of the harness.
const CHECKS: usize = 6;

#[test]
fn the_store_is_a_block_that_loads_without_a_page_and_the_tool_comes_after_it() {
    let module = REVIEW_JS.find("module.exports = Db;").expect("the store is exported");
    let store = js_code(&REVIEW_JS[..module]);
    for page in ["document.", "window.", "localStorage", "addEventListener"] {
        assert!(!store.contains(page), "the store uses `{page}` before the export");
    }
    assert!(REVIEW_JS[module..].contains("window.__azulReviewLoaded"), "the tool comes after the export");
    assert_eq!(REVIEW_JS.matches("indexedDB.open(").count(), 1, "one place opens the database");
    assert_eq!(REVIEW_JS.matches("db.transaction(").count(), 1, "one place starts a transaction");
    assert_eq!(REVIEW_JS.matches(".oncomplete").count(), 1);
}

#[test]
fn every_call_of_the_store_works_against_a_database_that_keeps_the_rules_of_a_browser() {
    if let Some(out) = run_harness("azul_review_store_harness.js", &[("AZ_REVIEW_JS", template("azul-review.js"))]) {
        assert_eq!(out, format!("ok {CHECKS}"));
    }
}
