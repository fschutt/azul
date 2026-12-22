use std::collections::BTreeMap;

use super::*;

#[test]
fn both_languages_have_the_same_names_and_places() {
    let [english, german] = LANGUAGES;
    let (english, german): (BTreeMap<_, _>, BTreeMap<_, _>) = (english.all().collect(), german.all().collect());
    assert_eq!(english.keys().collect::<Vec<_>>(), german.keys().collect::<Vec<_>>());
    for (name, text) in &english {
        assert_eq!(text.contains("{ $site }"), german[name].contains("{ $site }"), "{name}");
        assert!(!text.trim().is_empty() && !german[name].trim().is_empty(), "{name}");
    }
    // The formal form: no "du" and none of its forms.
    for (name, text) in &german {
        for word in text.split(|c: char| !c.is_alphabetic()) {
            assert!(!matches!(word.to_lowercase().as_str(), "du" | "dich" | "dir" | "dein" | "deine" | "deinen" | "deinem"), "{name}: {text}");
        }
    }
}

#[test]
fn every_name_that_the_pages_use_is_there() {
    let sources = [include_str!("page.rs"), include_str!("front.rs"), include_str!("mail.rs")].join("\n");
    let names: Vec<&str> = LANGUAGES[0].all().map(|(name, _)| name).collect();
    for call in ["words.get(\"", "words.with(\""] {
        for part in sources.split(call).skip(1) {
            let name = part.split('"').next().unwrap();
            assert!(names.contains(&name), "{name}");
        }
    }
    for name in names {
        assert!(sources.contains(&format!("\"{name}\"")), "{name} is used nowhere");
    }
}

#[test]
fn the_language_is_the_one_that_the_browser_likes_best() {
    for (header, lang) in [("de", "de"), ("de-AT,de;q=0.9,en;q=0.8", "de"), ("en-US,en;q=0.9,de;q=0.8", "en"), ("fr,de;q=0.5", "de"), ("fr", "en"), ("de;q=0,en", "en"), ("de;q=0", "en"), ("", "en"), (";;,,q=", "en")] {
        assert_eq!(Words::of(Some(header)).lang, lang, "{header}");
    }
    assert_eq!(Words::of(None).lang, "en");
}
