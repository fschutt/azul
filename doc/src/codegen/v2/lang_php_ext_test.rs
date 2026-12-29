//! The C symbols the generated `php_api.rs` calls are symbols the API exports.

use super::*;

fn php_api() -> String {
    generate(super::super::bug_classes::ir()).expect("php ext codegen")
}

#[test]
fn the_window_options_start_from_the_default_constructor_the_api_exports() {
    let ir = super::super::bug_classes::ir();
    let default_ctor = ir
        .functions
        .iter()
        .find(|f| f.class_name == "WindowCreateOptions" && f.kind == FunctionKind::Default)
        .expect("a default constructor of WindowCreateOptions");
    let api = php_api();
    let call = format!("crate::dll::{}()", default_ctor.c_name);
    assert!(api.contains(&call), "no `{call}` in php_api.rs");
    assert!(!api.contains("AzWindowCreateOptions_default()"));
}

#[test]
fn every_dll_function_the_extension_calls_is_a_function_of_the_ir() {
    let ir = super::super::bug_classes::ir();
    let known: std::collections::BTreeSet<&str> =
        ir.functions.iter().map(|f| f.c_name.as_str()).collect();
    let api = php_api();
    let mut unknown = std::collections::BTreeSet::new();
    for (i, _) in api.match_indices("crate::dll::Az") {
        let name: String = api[i + "crate::dll::".len()..]
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
            .collect();
        let is_call = api[i + "crate::dll::".len() + name.len()..].starts_with('(');
        if is_call && !known.contains(name.as_str()) {
            unknown.insert(name);
        }
    }
    assert!(unknown.is_empty(), "calls of functions the API does not export: {unknown:?}");
}

/// The build script of ext-php-rs downloads the PHP development pack on Windows and compares no checksum. So nothing of ours asks for that
/// crate on Windows, and the page of the installation tells nobody to build it there.
#[test]
fn windows_is_not_asked_to_build_the_php_extension() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).parent().expect("the folder of the repository");
    let read = |file: &str| std::fs::read_to_string(root.join(file)).expect(file);
    let manifest: toml::Value = toml::from_str(&read("dll/Cargo.toml")).expect("dll/Cargo.toml");
    let names_it = |dependencies: Option<&toml::Value>| dependencies.is_some_and(|all| all.get("ext-php-rs").is_some());
    assert!(!names_it(manifest.get("dependencies")));
    let targets = manifest.get("target").and_then(toml::Value::as_table).expect("the targets");
    let on: Vec<&String> = targets.iter().filter(|(_, target)| names_it(target.get("dependencies"))).map(|(name, _)| name).collect();
    assert_eq!(on, ["cfg(not(windows))"]);

    let api: serde_json::Value = serde_json::from_str(&read("api.json")).expect("api.json");
    let versions = api.as_object().expect("the versions");
    let installs = versions.values().filter_map(|version| version.pointer("/installation/languages/php/install")?.as_array()).flatten();
    let systems: Vec<&serde_json::Value> = installs.filter_map(|install| install.get("os")?.as_array()).flatten().collect();
    assert_eq!(systems, ["linux", "macos"]);
}
