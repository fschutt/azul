use super::*;
use crate::l10n::langs::Language;

fn german() -> Language {
    Language {
        code: "de".to_string(),
        native: "Deutsch".to_string(),
        dir: "ltr".to_string(),
        status: "released".to_string(),
        plural: vec!["one".to_string(), "other".to_string()],
    }
}

#[test]
fn a_dictionary_has_its_header_and_the_messages_of_one_area() {
    let catalog = Catalog::from_sources(
        "de",
        &[
            ("brands".to_string(), "-azul = Azul\n".to_string()),
            (
                "shell".to_string(),
                "shell-skip = Zum Hauptinhalt springen\nshell-count = { $n } Sachen\nshell-credit = <a n=\"amdg\">A.M.D.G.</a> - { -azul }\n".to_string(),
            ),
            ("front".to_string(), "front-title = Titel\n".to_string()),
        ],
    );
    assert!(catalog.problems.is_empty(), "{:?}", catalog.problems);
    let text = dictionary(&catalog, &german(), "shell");
    let value: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(
        value,
        json!({
            "_": {"lang": "de", "dir": "ltr"},
            "shell-count": [{"v": "n"}, " Sachen"],
            "shell-credit": [{"e": "a", "n": "amdg", "c": ["A.M.D.G."]}, " - Azul"],
            "shell-skip": "Zum Hauptinhalt springen"
        })
    );
    assert!(!text.contains("front-title"));
    assert_eq!(areas(&catalog), vec!["front".to_string(), "shell".to_string()]);
    assert!(gzip_len(&text) > 0);
}

#[test]
fn the_fixture_that_the_script_also_reads_is_what_the_build_writes() {
    let cases: Vec<Value> = serde_json::from_str(include_str!("../../l10n/tests/cases.json")).unwrap();
    assert!(cases.len() >= 8);
    for case in cases {
        let name = case["name"].as_str().unwrap();
        let ftl = format!("{}", case["ftl"].as_str().unwrap());
        let catalog = Catalog::from_sources(
            "en",
            &[
                ("brands".to_string(), "-azul = Azul\n".to_string()),
                ("a".to_string(), ftl.replacen("a =", "case-a =", 1)),
            ],
        );
        assert!(catalog.problems.is_empty(), "{name}: {:?}", catalog.problems);
        let message = catalog.message("case-a").unwrap();
        assert_eq!(parts_json(&message.parts), case["json"], "{name}");
        // the English the build writes agrees with the English the script builds, where English is the language of the case
        if case["lang"] == "en" {
            let vars: Vec<(String, String)> = case["vars"]
                .as_object()
                .unwrap()
                .iter()
                .map(|(k, v)| (k.clone(), v.as_str().unwrap().to_string()))
                .collect();
            let anchors: Vec<(String, String)> = case
                .get("anchors")
                .and_then(Value::as_object)
                .map(|m| m.iter().map(|(k, v)| (k.clone(), v.as_str().unwrap().to_string())).collect())
                .unwrap_or_default();
            let mut out = String::new();
            crate::l10n::resolve::render(&message.parts, &vars, &anchors, crate::l10n::resolve::Ctx::Text, &mut out).unwrap();
            assert_eq!(out, case["text"].as_str().unwrap(), "{name}");
        }
    }
}
