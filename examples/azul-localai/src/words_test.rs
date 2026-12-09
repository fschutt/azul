use crate::{sorter::Why, words::keys};

/// The two files of the apps, read where they live in the repository.
static EN: &str = include_str!("../../azul-appkit/resources/en.ftl");
static DE: &str = include_str!("../../azul-appkit/resources/de.ftl");

/// The sources that name keys.
static SOURCES: [(&str, &str); 11] = [
    ("ask.rs", include_str!("ask.rs")),
    ("catalog.rs", include_str!("catalog.rs")),
    ("digest.rs", include_str!("digest.rs")),
    ("kev.rs", include_str!("kev.rs")),
    ("limits.rs", include_str!("limits.rs")),
    ("page.rs", include_str!("page.rs")),
    ("sorter.rs", include_str!("sorter.rs")),
    ("store.rs", include_str!("store.rs")),
    ("summary.rs", include_str!("summary.rs")),
    ("fetch.rs", include_str!("fetch.rs")),
    ("words.rs", include_str!("words.rs")),
];

/// The ids of the messages of a Fluent file that start with `ai-`.
fn ai_ids(file: &str) -> Vec<String> {
    let mut ids: Vec<String> = file
        .lines()
        .filter(|l| l.starts_with("ai-"))
        .filter_map(|l| l.split_once('=').map(|(id, _)| id.trim().to_string()))
        .collect();
    ids.sort();
    ids
}

/// The `"ai-..."` literals of a source file, without the tests.
fn literals(source: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = source;
    while let Some(at) = rest.find("\"ai-") {
        let tail = &rest[at + 1..];
        let end = tail.find('"').unwrap_or(tail.len());
        let key = &tail[..end];
        if key.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-') {
            out.push(key.to_string());
        }
        rest = &tail[end..];
    }
    out
}

#[test]
fn both_languages_have_every_key_the_crate_speaks() {
    let en = ai_ids(EN);
    let de = ai_ids(DE);
    for key in keys() {
        assert!(en.iter().any(|id| id == key), "en.ftl has no {key}");
        assert!(de.iter().any(|id| id == key), "de.ftl has no {key}");
    }
}

#[test]
fn the_two_files_have_the_same_ai_messages_and_no_extra_one() {
    let en = ai_ids(EN);
    assert_eq!(en, ai_ids(DE));
    let all = keys();
    for id in &en {
        assert!(all.iter().any(|k| k == id), "{id} is in the files but no key of the crate");
    }
}

#[test]
fn no_key_is_listed_twice() {
    let mut all = keys();
    all.sort_unstable();
    let before = all.len();
    all.dedup();
    assert_eq!(before, all.len());
}

#[test]
fn every_key_a_source_names_is_in_the_list() {
    let all = keys();
    for (file, source) in SOURCES {
        // The tests of a module live in their own file, so the whole source is code.
        for key in literals(source) {
            assert!(all.iter().any(|k| *k == key), "{file} names {key}, which is not in words::keys()");
        }
    }
}

#[test]
fn a_sentence_with_arguments_names_them_in_both_languages() {
    let line = |file: &'static str, id: &str| file.lines().find(|l| l.starts_with(&format!("{id} "))).unwrap_or("").to_string();
    let reasons = [
        (Why::ListHeader("List-Unsubscribe"), "ai-why-list-header"),
        (Why::SubjectWord("invoice".into()), "ai-why-subject-word"),
        (Why::BodyWord("rechnung".into()), "ai-why-body-word"),
        (Why::Model { p: 0.724, needed: 0.5 }, "ai-why-model"),
    ];
    for (why, id) in reasons {
        assert_eq!(why.key(), id);
        let args = why.args();
        assert!(!args.is_empty());
        for (name, _) in args {
            for file in [EN, DE] {
                let l = line(file, id);
                assert!(l.contains(&format!("${name} ")), "{id} has no ${name}: {l}");
            }
        }
    }
    for why in [Why::CalendarPart, Why::NoCue, Why::Automated, Why::NoModel] {
        assert!(why.args().is_empty());
    }
}

#[test]
fn a_model_reason_gives_whole_percents() {
    let args = Why::Model { p: 0.724, needed: 0.5 }.args();
    assert_eq!(args, vec![("p", "72".to_string()), ("needed", "50".to_string())]);
    let high = Why::Model { p: 1.7, needed: -0.2 }.args();
    assert_eq!(high, vec![("p", "100".to_string()), ("needed", "0".to_string())]);
}
