//! The C symbols the generated `php_api.rs` calls are symbols the API exports.

use super::*;

fn php_api() -> &'static str {
    static OUT: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    OUT.get_or_init(|| generate(super::super::bug_classes::ir()).expect("php ext codegen"))
}

#[test]
fn the_window_options_start_from_the_default_constructor_the_api_exports() {
    let ir = super::super::bug_classes::ir();
    let default_ctor = ir
        .functions
        .iter()
        .find(|f| f.class_name == "WindowCreateOptions" && f.kind == FunctionKind::Default)
        .expect("a default constructor of WindowCreateOptions");
    let call = format!("crate::dll::{}()", default_ctor.c_name);
    assert!(php_api().contains(&call), "no `{call}` in php_api.rs");
    assert!(!php_api().contains("AzWindowCreateOptions_default()"));
}

#[test]
fn every_dll_function_the_extension_calls_is_a_function_of_the_ir() {
    let ir = super::super::bug_classes::ir();
    let known: std::collections::BTreeSet<&str> =
        ir.functions.iter().map(|f| f.c_name.as_str()).collect();
    let mut unknown = std::collections::BTreeSet::new();
    for (i, _) in php_api().match_indices("crate::dll::Az") {
        let name: String = php_api()[i + "crate::dll::".len()..]
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
            .collect();
        let is_call = php_api()[i + "crate::dll::".len() + name.len()..].starts_with('(');
        if is_call && !known.contains(name.as_str()) {
            unknown.insert(name);
        }
    }
    assert!(unknown.is_empty(), "calls of functions the API does not export: {unknown:?}");
}
