use super::{anchor, check, load, path, Group};
use crate::{
    api::ApiData,
    docgen::widgets::{catalog, def},
};

fn group(title: &str, widgets: &[&str]) -> Group {
    Group {
        title: title.to_string(),
        widgets: widgets.iter().map(|w| (*w).to_string()).collect(),
    }
}

fn classes(names: &[&str]) -> Vec<String> {
    names.iter().map(|w| (*w).to_string()).collect()
}

#[test]
fn a_title_becomes_an_anchor() {
    assert_eq!(anchor("Basic controls"), "g-basic-controls");
    assert_eq!(anchor("Lists and tables"), "g-lists-and-tables");
    assert_eq!(anchor("Wiring up"), "g-wiring-up");
}

#[test]
fn a_widget_in_no_group_or_two_groups_fails() {
    let all = classes(&["Button", "Card"]);
    assert!(check(&[group("A", &["Button", "Card"])], &all).is_ok());
    let missing = check(&[group("A", &["Button"])], &all).expect_err("Card is in no group");
    assert!(missing.contains("Card is in no group"));
    let twice = check(
        &[group("A", &["Button", "Card"]), group("B", &["Card"])],
        &all,
    )
    .expect_err("Card is in two groups");
    assert!(twice.contains("Card is in several groups"));
    let unknown =
        check(&[group("A", &["Button", "Card", "Nope"])], &all).expect_err("Nope is no widget");
    assert!(unknown.contains("`Nope`"));
}

#[test]
fn every_widget_of_api_json_is_in_exactly_one_group() {
    let path_of_api = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("api.json");
    let api = ApiData::from_str(&std::fs::read_to_string(path_of_api).expect("api.json"))
        .expect("parses");
    let version = api
        .get_version(api.get_latest_version_str().expect("a version"))
        .expect("version");
    let defs = def::load_defs(&def::defs_dir()).unwrap_or_else(|e| panic!("{e}"));
    let catalog = catalog::build(version, &defs).unwrap_or_else(|e| panic!("{e}"));
    let names: Vec<String> = catalog.widgets.iter().map(|w| w.class.clone()).collect();
    let groups = load(&path()).unwrap_or_else(|e| panic!("{e}"));
    check(&groups, &names).unwrap_or_else(|e| panic!("{e}"));
}
