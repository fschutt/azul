use super::*;

#[test]
fn every_entry_is_a_ui_file_with_json_text() {
    for (name, text) in files() {
        assert!(name.starts_with("ui/") && name.ends_with(".json"), "{name}");
        assert!(serde_json::from_str::<serde_json::Value>(text).is_ok(), "{name} is not JSON");
    }
}

#[test]
fn the_names_are_unique() {
    let mut seen = std::collections::BTreeSet::new();
    for (name, _) in files() {
        assert!(seen.insert(*name), "{name} is listed twice");
    }
}
