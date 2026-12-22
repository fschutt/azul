use super::*;
use crate::l10n::langs::Language;

fn language(code: &str, plural: &[&str]) -> Language {
    Language {
        code: code.to_string(),
        native: code.to_string(),
        dir: "ltr".to_string(),
        status: "draft".to_string(),
        plural: plural.iter().map(|s| s.to_string()).collect(),
    }
}

fn catalog(lang: &str, ftl: &str) -> Catalog {
    let catalog = Catalog::from_sources(
        lang,
        &[
            ("brands".to_string(), "-azul = Azul\n".to_string()),
            ("shell".to_string(), ftl.to_string()),
        ],
    );
    assert!(catalog.problems.is_empty(), "{:?}", catalog.problems);
    catalog
}

const EN: &str = "shell-a = Open the <a n=\"docs\">documentation</a> of { -azul }\n\
                  shell-b = { $n } things on the table\n\
                  shell-c = Download\n\
                  shell-d = A short text\n\
                  shell-e =\n    { $n ->\n        [one] { $n } file\n       *[other] { $n } files\n    }\n";

#[test]
fn a_good_translation_has_no_error() {
    let de = catalog(
        "de",
        "shell-a = Öffnen Sie die <a n=\"docs\">Dokumentation</a> von { -azul }\n\
         shell-b = { $n } Dinge auf dem Tisch\n\
         shell-c = Herunterladen\n\
         shell-e =\n    { $n ->\n        [one] { $n } Datei\n       *[other] { $n } Dateien\n    }\n",
    );
    let parity = compare(&catalog("en", EN), &de, &BTreeSet::new());
    assert!(parity.errors.is_empty(), "{:?}", parity.errors);
    assert_eq!(parity.missing, vec!["shell-d".to_string()]);
    assert!(parity.extra.is_empty());
}

#[test]
fn a_changed_variable_markup_or_name_is_an_error() {
    let bad = catalog(
        "de",
        "shell-a = Öffnen Sie die Dokumentation von Azul\n\
         shell-b = { $count } Dinge auf dem Tisch\n\
         shell-c = Herunterladen\n\
         shell-d = Ein kurzer Text\n\
         shell-e = { $n } Dateien\n",
    );
    let parity = compare(&catalog("en", EN), &bad, &BTreeSet::new());
    let all = parity.errors.join("\n");
    assert!(all.contains("de/shell-a: the markup"), "{all}");
    assert!(all.contains("de/shell-a: the names"), "{all}");
    assert!(all.contains("de/shell-b: the variables"), "{all}");
    assert!(!all.contains("shell-e"), "a plural may be written as a text with the same variable: {all}");
}

#[test]
fn identical_long_and_extra_values_are_listed() {
    let tr = catalog(
        "fr",
        "shell-a = Open the <a n=\"docs\">documentation</a> of { -azul }\n\
         shell-b = { $n } choses sur la table, et encore beaucoup beaucoup beaucoup de choses sur la table\n\
         shell-c = Download\n\
         shell-d = A short text\n\
         shell-x = Autre\n",
    );
    let mut extra_ok = BTreeSet::new();
    extra_ok.insert("shell-y".to_string());
    let parity = compare(&catalog("en", EN), &tr, &extra_ok);
    assert_eq!(parity.identical, vec!["shell-d".to_string()], "one word is a name, not a copy; a name is not a copy: {:?}", parity.identical);
    assert!(parity.warnings.iter().any(|w| w.contains("fr/shell-b")), "{:?}", parity.warnings);
    assert_eq!(parity.extra, vec!["shell-x".to_string()]);
}

#[test]
fn a_plural_must_name_the_categories_of_its_language() {
    let pl = catalog(
        "pl",
        "shell-e =\n    { $n ->\n        [one] { $n } plik\n        [few] { $n } pliki\n       *[other] { $n } plików\n    }\n",
    );
    let problems = plural_problems(&pl, &language("pl", &["one", "few", "many", "other"]));
    assert_eq!(problems.len(), 1, "{problems:?}");
    assert!(problems[0].contains("no `many` variant"), "{problems:?}");
    assert!(plural_problems(&pl, &language("pl", &["one", "few", "other"])).is_empty());
    let odd = catalog("en", "shell-e =\n    { $n ->\n        [some] x\n       *[other] y\n    }\n");
    assert!(plural_problems(&odd, &language("en", &["other"])).iter().any(|p| p.contains("no plural category")));
}

#[test]
fn a_name_in_a_value_is_written_as_a_term() {
    let bad = catalog("en", "shell-a = Download Azul now\nshell-b = Download { -azul } now\nshell-c = Azulejo tiles\n");
    let found = brand_literals(&bad);
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(found[0].contains("shell-a") && found[0].contains("{ -azul }"), "{found:?}");
}

#[test]
fn the_words_of_a_prepared_page_may_be_missing_and_those_of_the_shell_may_not() {
    // the key of a `pages-*` file is the hash of its English
    let files = [("shell", "shell-a = Some text\n"), ("pages-ci", "t-dbf3b8a128 = Cache\n"), ("apppages-drive", "app-drive-s1-title = Some text\n")]
        .map(|(area, text)| (area.to_string(), text.to_string()));
    let english = Catalog::from_sources("en", &files);
    assert!(english.problems.is_empty(), "{:?}", english.problems);
    assert!(is_prepared_key(&english, "t-dbf3b8a128") && is_prepared_key(&english, "app-drive-s1-title"));
    assert!(!is_prepared_key(&english, "shell-a"));
}

#[test]
fn a_language_holds_the_stale_keys_it_has_a_value_for() {
    let stale: BTreeSet<String> = ["shell-c", "shell-d", "shell-zz"].iter().map(|k| k.to_string()).collect();
    let fr = catalog("fr", "shell-c = Telecharger\nshell-b = { $n } choses\n");
    assert_eq!(stale_keys(Some(&stale), &fr), vec!["shell-c".to_string()]);
    assert!(stale_keys(None, &fr).is_empty());
}
