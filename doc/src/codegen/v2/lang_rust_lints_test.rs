//! The lints the generated Rust API says it may break, and where.
//!
//! `into_result` of a generated `Result` enum hands its error back by value, and the error is an FFI enum
//! as large as its largest variant. clippy's `result_large_err` reports every such method. The generator cannot
//! box the error (the layout is the C ABI's and the type is what callers match on), so each `into_result` carries
//! the allow itself and nothing wider does.

use crate::api::ApiData;
use crate::codegen::v2::generate_dll_dynamic;

fn external() -> String {
    let api = ApiData::from_str(include_str!("../../../../api.json")).expect("api.json parses");
    generate_dll_dynamic(&api).expect("the external API generates")
}

#[test]
fn every_into_result_allows_a_large_error_on_its_own_line() {
    let out = external();
    let lines: Vec<&str> = out.lines().collect();
    let mut sites = 0;
    for (at, line) in lines.iter().enumerate() {
        if line.trim_start().starts_with("pub fn into_result(self)") {
            sites += 1;
            assert!(
                at > 0 && lines[at - 1].trim() == "#[allow(clippy::result_large_err)]",
                "line {}: `{}` has no `#[allow(clippy::result_large_err)]` above it",
                at + 1,
                line.trim()
            );
        }
    }
    assert!(sites > 20, "only {sites} `into_result` methods found: the scan does not read the generated file");
}

#[test]
fn the_allow_is_not_wider_than_into_result() {
    let out = external();
    let header = out.lines().take_while(|line| !line.contains("pub mod dll {")).collect::<Vec<_>>().join("\n");
    assert!(
        !header.contains("result_large_err"),
        "the module header allows `result_large_err` for every generated function"
    );
    let allowed = out.matches("#[allow(clippy::result_large_err)]").count();
    let sites = out.matches("pub fn into_result(self)").count();
    assert_eq!(allowed, sites, "the allow stands on {allowed} lines, `into_result` on {sites}");
}
