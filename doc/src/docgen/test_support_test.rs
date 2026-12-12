use super::*;

#[test]
fn the_manifest_folder_is_the_crate_of_the_docs_tool_and_api_json_is_one_level_up() {
    assert!(manifest_dir().join("Cargo.toml").is_file());
    assert!(manifest_dir().join("..").join("api.json").is_file());
}

#[test]
fn the_catalog_is_the_catalog_of_the_latest_version_of_api_json() {
    let api = api();
    let from_api = load(&api);
    let again = catalog();
    assert!(!from_api.widgets.is_empty());
    assert_eq!(from_api.widgets.len(), again.widgets.len());
}

#[test]
fn a_big_stack_returns_what_the_closure_returns() {
    assert_eq!(on_a_big_stack(|| 6 * 7), 42);
}

#[test]
fn a_language_prints_dom_and_names_its_highlighter_after_its_id() {
    let l = lang("rust", "Rust", false);
    assert_eq!((l.id.as_str(), l.name.as_str(), l.highlight.as_str()), ("rust", "Rust", "rust"));
    assert!(l.dom && !l.format && l.note.is_empty());
    assert!(lang("xml", "XML", true).format);
}
