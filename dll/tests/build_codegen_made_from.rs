//! Tests of `dll/build_codegen.rs`: the build stops when the generated bindings belong to another api.json.
//!
//! Run standalone:
//! `rustc --edition 2021 --test dll/tests/build_codegen_made_from.rs -o /tmp/t && /tmp/t`

use std::path::Path;

include!("../build_codegen.rs");

const THIS: &str = "36b066b4b7840ed93f222df552036658966d0c595a3920e2112d878d2d3a53a2";

/// `inputs.json` as `azul-doc codegen` writes it (doc/src/codegen/v2/inputs.rs).
fn list(digest: &str) -> String {
    format!("{{\n  \"format\": 1,\n  \"command\": \"codegen all\",\n  \"key\": \"{0}\",\n  \"binary\": {{\n    \"name\": \"azul-doc\",\n    \"bytes\": 1,\n    \"sha256_of_parts\": \"{0}\"\n  }},\n  \"inputs\": [\n    {{\n      \"path\": \"api.json\",\n      \"bytes\": 15098599,\n      \"sha256\": \"{digest}\"\n    }}\n  ]\n}}\n", "0".repeat(64))
}

#[test]
fn bindings_of_this_api_json_build() {
    let made = made_from(Ok(list(THIS)), THIS);
    assert_eq!(made, MadeFrom::ThisApi);
    assert_eq!(stops_the_build(&made, Path::new("/c"), None), None);
}

#[test]
fn bindings_of_another_api_json_stop_with_the_command() {
    let made = made_from(Ok(list(&"a".repeat(64))), THIS);
    assert_eq!(made, MadeFrom::AnotherApi);
    let said = stops_the_build(&made, Path::new("/c"), None).unwrap();
    assert!(said.contains("another api.json") && said.ends_with("Run: cargo run --release -p azul-doc codegen all\n"), "{said}");
    let said = stops_the_build(&made, Path::new("/c"), Some("/c")).unwrap();
    assert!(said.ends_with("codegen all --out /c\n"), "{said}");
}

#[test]
fn bindings_that_do_not_say_it_stop_too() {
    let cut = list(THIS).replace(&THIS[10..], "");
    for text in [Err("No such file or directory".to_string()), Ok(String::new()), Ok("{\"inputs\": []}".to_string()), Ok(cut)] {
        let made = made_from(text, THIS);
        assert!(matches!(made, MadeFrom::NotSaid(_)), "{made:?}");
        assert!(stops_the_build(&made, Path::new("/c"), None).is_some());
    }
}

/// build.rs calls the check. The other tests here call `made_from` themselves and would stay green without that call.
#[test]
fn the_build_script_looks_before_it_builds() {
    let script = include_str!("../build.rs");
    assert!(script.contains("include!(\"build_codegen.rs\");") && script.contains("stops_the_build("));
}
