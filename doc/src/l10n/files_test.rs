//! The files of `doc/l10n/` of the checkout hold together: they parse, and each language holds against English.

use std::path::Path;

use super::{
    catalog::Catalog,
    langs::{self, Languages},
    report,
};

fn dir() -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("l10n")
}

#[test]
fn the_files_of_every_language_parse_and_hold_against_english() {
    let languages = Languages::parse(&std::fs::read_to_string(dir().join("languages.toml")).unwrap()).unwrap();
    let english = Catalog::load_dir("en", &dir().join("en")).unwrap();
    assert!(english.problems.is_empty(), "{:?}", english.problems);
    assert!(report::brand_literals(&english).is_empty(), "{:?}", report::brand_literals(&english));
    let en = languages.get("en").unwrap();
    assert!(report::plural_problems(&english, en).is_empty());
    let mut problems = Vec::new();
    for language in languages.translated() {
        let folder = dir().join(&language.code);
        if !folder.is_dir() {
            assert_ne!(language.status, "released", "{} is released and has no folder", language.code);
            continue;
        }
        let catalog = Catalog::load_dir(&language.code, &folder).unwrap();
        problems.extend(catalog.problems.clone());
        problems.extend(report::brand_literals(&catalog));
        problems.extend(report::plural_problems(&catalog, language));
        let parity = report::compare(&english, &catalog, &std::collections::BTreeSet::new());
        problems.extend(parity.errors);
        if language.status == "released" {
            // the texts of the prepared pages may lack: the page shows English there
            let missing = parity.missing.iter().filter(|k| !report::is_prepared_key(&english, k));
            problems.extend(missing.map(|k| format!("{}/{k}: missing in a released language", language.code)));
        }
    }
    assert!(problems.is_empty(), "{}", problems.join("\n"));
}

#[test]
fn the_compiled_in_english_is_every_file_of_the_folder() {
    let mut on_disk: Vec<String> = std::fs::read_dir(dir().join("en"))
        .unwrap()
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e == "ftl"))
        .filter_map(|p| p.file_stem().map(|s| s.to_string_lossy().into_owned()))
        .collect();
    on_disk.sort();
    let mut compiled: Vec<String> = super::catalog::EN_FILES.iter().map(|(a, _)| a.to_string()).collect();
    compiled.sort();
    assert_eq!(compiled, on_disk, "every .ftl file of doc/l10n/en/ is compiled in: build.rs writes the list EN_FILES");
}

#[test]
fn the_offered_pages_and_the_released_languages_agree() {
    let languages = Languages::parse(&langs::languages_text()).unwrap();
    let offered = langs::parse_offered(&langs::offered_text()).unwrap();
    if languages.released().is_empty() {
        assert!(offered.is_empty(), "pages are offered and no language is released");
    }
}
