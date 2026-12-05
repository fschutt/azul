use super::*;
use crate::api::ApiData;

static API_JSON: &str = include_str!("../../../api.json");

fn lines(text: &[&str]) -> Vec<String> {
    text.iter().map(|s| (*s).to_string()).collect()
}

/// `n` words in short sentences.
fn filler(n: usize) -> Vec<String> {
    vec![vec!["word"; n].join(" ")]
}

fn copy() -> AppCopy {
    AppCopy {
        card: lines(&["A card with one sentence."]),
        description: filler(40),
        docs: lines(&["## Getting started", "", "- Start the app."]),
        changelog: vec![ChangelogEntry {
            version: "0.2.0".to_string(),
            date: None,
            notes: lines(&["- The first release."]),
        }],
    }
}

fn manifest() -> Manifest {
    Manifest::embedded()
}

/// Copy for every app of the demo list, so that only the rule under test can fail.
fn everything() -> IndexMap<String, AppCopy> {
    manifest()
        .apps
        .iter()
        .map(|a| (a.package.clone(), copy()))
        .collect()
}

fn problems_of(apps: &IndexMap<String, AppCopy>) -> Vec<String> {
    problems(apps, &manifest(), &SiteMap::embedded())
}

fn the_real_copy() -> IndexMap<String, AppCopy> {
    let api = ApiData::from_str(API_JSON).expect("api.json parses");
    let latest = api.get_latest_version_str().expect("a version").to_string();
    api.get_version(&latest).expect("the version").apps.clone()
}

#[test]
fn the_copy_in_api_json_has_no_problems() {
    let found = problems_of(&the_real_copy());
    assert!(found.is_empty(), "api.json, apps:\n  {}", found.join("\n  "));
}

#[test]
fn an_app_that_is_pending_has_no_copy_yet() {
    let copy = the_real_copy();
    let manifest = manifest();
    for package in PENDING {
        assert!(manifest.app(package).is_some(), "{package} is no app of the demo list");
        assert!(
            !copy.contains_key(*package),
            "{package} has copy: take it off PENDING in doc/src/docgen/app_copy.rs"
        );
    }
}

#[test]
fn every_app_with_copy_is_an_app_of_the_demo_list() {
    for package in the_real_copy().keys() {
        assert!(manifest().app(package).is_some(), "{package}");
    }
}

#[test]
fn the_front_page_apps_have_a_card() {
    let copy = the_real_copy();
    for front in &SiteMap::embedded().front_apps {
        let card = copy.get(&front.package).map(|c| c.card.clone()).unwrap_or_default();
        assert!(!card.is_empty(), "{} has no card", front.package);
    }
}

#[test]
fn a_complete_copy_has_no_problems() {
    assert_eq!(problems_of(&everything()), Vec::<String>::new());
}

#[test]
fn an_app_without_copy_is_reported_unless_it_is_pending() {
    let mut apps = everything();
    apps.shift_remove("AzShells");
    apps.shift_remove("AzWriter");
    let found = problems_with_pending(&apps, &manifest(), &SiteMap::embedded(), &["AzShells"]);
    assert!(found.iter().any(|p| p.starts_with("AzWriter:")), "{found:?}");
    assert!(!found.iter().any(|p| p.starts_with("AzShells:")), "{found:?}");
}

#[test]
fn copy_for_an_app_that_is_not_listed_is_reported() {
    let mut apps = everything();
    apps.insert("AzNothing".to_string(), copy());
    let found = problems_of(&apps);
    assert!(found.iter().any(|p| p.starts_with("AzNothing:")), "{found:?}");
}

#[test]
fn a_front_page_app_needs_a_card() {
    let mut apps = everything();
    apps.get_mut("AzWriter").unwrap().card.clear();
    let found = problems_of(&apps);
    assert!(found.iter().any(|p| p.contains("card has no text")), "{found:?}");
}

#[test]
fn the_rules_for_lines_catch_what_the_wording_guide_forbids() {
    let cases: &[(&str, &str)] = &[
        ("A caf\u{e9} line.", "ASCII"),
        ("- trailing blank ", "trailing"),
        ("| a | b |", "no tables"),
        ("# A title", "own title"),
        ("<b>bold</b> text", "no HTML"),
        ("Pick a colour.", "British"),
        ("See https://example.org for it.", "public page"),
        ("Status: soon", "only status"),
        ("It costs a lot, see the pricing.", "public page"),
    ];
    for (line, expected) in cases {
        let mut apps = everything();
        apps.get_mut("AzWriter").unwrap().docs = lines(&[line]);
        let found = problems_of(&apps);
        assert!(
            found.iter().any(|p| p.contains(expected)),
            "{line:?} should be reported as `{expected}`: {found:?}"
        );
    }
}

#[test]
fn code_spans_may_hold_angle_brackets_and_the_status_line_may_say_planned() {
    let mut apps = everything();
    apps.get_mut("AzWriter").unwrap().docs =
        lines(&["- Each document is `<id>.md`.", "- Status: planned. Save as Word."]);
    assert_eq!(problems_of(&apps), Vec::<String>::new());
}

#[test]
fn a_run_on_sentence_is_reported() {
    let mut apps = everything();
    apps.get_mut("AzWriter").unwrap().docs = filler(60);
    let found = problems_of(&apps);
    assert!(found.iter().any(|p| p.contains("split it")), "{found:?}");
}

#[test]
fn the_length_of_a_card_and_a_description_is_held() {
    let mut apps = everything();
    apps.get_mut("AzWriter").unwrap().card = filler(60);
    apps.get_mut("AzSheets").unwrap().description = filler(10);
    let found = problems_of(&apps);
    assert!(found.iter().any(|p| p.starts_with("AzWriter card: more than")), "{found:?}");
    assert!(found.iter().any(|p| p.starts_with("AzSheets description: 10 words")), "{found:?}");
}

#[test]
fn a_changelog_needs_an_entry_and_a_date_is_a_day() {
    let mut apps = everything();
    apps.get_mut("AzWriter").unwrap().changelog.clear();
    apps.get_mut("AzSheets").unwrap().changelog[0].date = Some("5 December".to_string());
    let found = problems_of(&apps);
    assert!(found.iter().any(|p| p.starts_with("AzWriter changelog: needs an entry")), "{found:?}");
    assert!(found.iter().any(|p| p.contains("YYYY-MM-DD")), "{found:?}");
}

#[test]
fn a_description_is_markdown_with_a_list() {
    let mut c = copy();
    c.description = lines(&["An intro.", "", "- one", "- two"]);
    let html = description_html(Some(&c));
    assert!(html.starts_with("<div class=\"app-copy app-description\">"), "{html}");
    assert!(html.contains("<p>An intro.</p>"), "{html}");
    assert_eq!(html.matches("<li>").count(), 2, "{html}");
}

#[test]
fn the_card_and_the_docs_have_their_own_classes() {
    let c = copy();
    assert!(card_html(Some(&c)).contains("app-card-text"));
    assert!(docs_html(Some(&c)).contains("app-docs"));
    assert!(docs_html(Some(&c)).contains("<h2>Getting started</h2>"));
}

#[test]
fn an_app_without_copy_renders_nothing() {
    assert_eq!(card_html(None), "");
    assert_eq!(description_html(None), "");
    assert_eq!(docs_html(None), "");
    assert_eq!(changelog_html(None, "0.2.0", "2026-12-05"), "");
    let mut empty = copy();
    empty.card.clear();
    assert_eq!(card_html(Some(&empty)), "");
}

#[test]
fn raw_html_in_the_lines_does_not_reach_the_page() {
    let mut c = copy();
    c.description = lines(&["<script>alert(1)</script>"]);
    assert!(!description_html(Some(&c)).contains("<script>"));
}

#[test]
fn a_release_without_a_date_shows_the_date_of_its_version() {
    let mut c = copy();
    c.changelog.push(ChangelogEntry {
        version: "0.1.0".to_string(),
        date: None,
        notes: lines(&["- Older."]),
    });
    c.changelog.push(ChangelogEntry {
        version: "0.0.9".to_string(),
        date: Some("2026-01-02".to_string()),
        notes: lines(&["- Oldest."]),
    });
    let html = changelog_html(Some(&c), "0.2.0", "2026-12-05");
    assert!(html.contains("<h2>0.2.0</h2>\n<p class=\"app-release-date\"><time datetime=\"2026-12-05\">"), "{html}");
    assert!(!html.contains("<h2>0.1.0</h2>\n<p class=\"app-release-date\">"), "{html}");
    assert!(html.contains("<time datetime=\"2026-01-02\">2026-01-02</time>"), "{html}");
    let order: Vec<usize> = ["<h2>0.2.0</h2>", "<h2>0.1.0</h2>", "<h2>0.0.9</h2>"]
        .iter()
        .map(|h| html.find(h).unwrap())
        .collect();
    assert!(order.windows(2).all(|w| w[0] < w[1]), "the data's order is kept");
}

#[test]
fn a_misspelled_key_is_refused() {
    let json = r#"{"description": [], "docs": [], "changelog": [], "titel": "x"}"#;
    assert!(serde_json::from_str::<AppCopy>(json).is_err());
    let json = r#"{"version": "0.2.0", "notes": [], "dat": "x"}"#;
    assert!(serde_json::from_str::<ChangelogEntry>(json).is_err());
}

#[test]
fn the_copy_keeps_its_place_between_notes_and_api_when_the_file_is_written_again() {
    let json = r#"{
        "0.2.0": {
            "apiversion": 1, "git": "abc", "date": "2026-12-05",
            "notes": ["n"],
            "apps": {"AzWriter": {"card": ["c"], "description": ["d"], "docs": ["x"],
                     "changelog": [{"version": "0.2.0", "notes": ["a"]}]}},
            "api": {}
        }
    }"#;
    let api = ApiData::from_str(json).unwrap();
    let value = serde_json::to_value(&api).unwrap();
    let keys: Vec<&String> = value["0.2.0"].as_object().unwrap().keys().collect();
    let at = |name: &str| keys.iter().position(|k| k.as_str() == name).unwrap();
    assert_eq!(at("apps"), at("notes") + 1, "{keys:?}");
    assert_eq!(at("api"), at("apps") + 1, "{keys:?}");
    let again = ApiData::from_str(&serde_json::to_string(&api).unwrap()).unwrap();
    assert_eq!(again.0["0.2.0"].apps, api.0["0.2.0"].apps);
}

#[test]
fn a_version_without_copy_writes_no_apps_key() {
    let json = r#"{"1.0.0": {"apiversion": 1, "git": "abc", "date": "2026-12-05", "api": {}}}"#;
    let api = ApiData::from_str(json).unwrap();
    let value = serde_json::to_value(&api).unwrap();
    assert!(value["1.0.0"].get("apps").is_none());
}

/// The part of the file between `"apps"` and `"api"`.
fn apps_section(text: &str) -> &str {
    let from = text.find("\n        \"apps\": {").expect("an apps key");
    let to = from + text[from..].find("\n        \"api\": {").expect("the api key");
    &text[from..to]
}

#[test]
fn azul_doc_normalize_writes_the_copy_back_as_it_is() {
    let api = ApiData::from_str(API_JSON).unwrap();
    let written = crate::to_json_pretty_4space(&api).unwrap();
    assert!(
        apps_section(&written) == apps_section(API_JSON),
        "`azul-doc normalize` would change the `apps` of api.json"
    );
}
