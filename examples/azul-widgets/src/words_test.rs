//! The page's words: the two resources say the same messages, every key the page names is one of them, no word of the page
//! is left in English by mistake, and a message is said in the language of the pass.

use std::collections::{BTreeMap, BTreeSet};

use super::*;

/// The sources that name keys of the page's messages.
const SOURCES: [&str; 7] = [
    include_str!("lib.rs"),
    include_str!("display_settings.rs"),
    include_str!("dialogs.rs"),
    include_str!("forms.rs"),
    include_str!("notifications.rs"),
    include_str!("sounds.rs"),
    include_str!("tab_looks.rs"),
];

/// The messages a Fluent resource defines, by id: the line `id = value`, comments and blank lines left out.
fn messages(resource: &str) -> BTreeMap<String, String> {
    resource
        .lines()
        .filter_map(|line| {
            let (id, value) = line.split_once(" = ")?;
            let is_id = !id.is_empty() && id.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-');
            is_id.then(|| (id.to_string(), value.to_string()))
        })
        .collect()
}

/// The keys `source` says: the literal of `say("..")`, `say_with("..", ..)`, `say_texts("..", ..)`, `said_in_callback(info, "..", ..)` and of the
/// engine's own `AzString::tr("..")`, and the lists of `w.strs(&[".."])` and of the `CHOICES` constant.
fn keys_said_by(source: &str) -> BTreeSet<String> {
    let mut keys = BTreeSet::new();
    for call in ["say(\"", "say_with(\"", "say_texts(\"", "said_in_callback(info, \"", "AzString::tr(\""] {
        let mut rest = source;
        while let Some(at) = rest.find(call) {
            rest = &rest[at + call.len()..];
            if let Some(end) = rest.find('"') {
                keys.insert(rest[..end].to_string());
            }
        }
    }
    for list in ["w.strs(&[", "const CHOICES: &[&str] = &["] {
        let mut rest = source;
        while let Some(at) = rest.find(list) {
            rest = &rest[at + list.len()..];
            let end = rest.find(']').unwrap_or(rest.len());
            for part in rest[..end].split(',') {
                let key = part.trim().trim_matches('"');
                if !key.is_empty() {
                    keys.insert(key.to_string());
                }
            }
        }
    }
    keys
}

#[test]
fn english_and_german_say_the_same_messages() {
    let english: BTreeSet<String> = messages(EN).into_keys().collect();
    let german: BTreeSet<String> = messages(DE).into_keys().collect();
    let only_english: Vec<&String> = english.difference(&german).collect();
    let only_german: Vec<&String> = german.difference(&english).collect();
    assert!(only_english.is_empty(), "messages of en.ftl that de.ftl does not say: {only_english:?}");
    assert!(only_german.is_empty(), "messages of de.ftl that en.ftl does not say: {only_german:?}");
    assert!(english.len() > 100, "the page's words are in the resources: {} messages", english.len());
}

#[test]
fn every_key_the_page_says_is_a_message() {
    let english = messages(EN);
    let german = messages(DE);
    let mut said = BTreeSet::new();
    for source in SOURCES {
        said.extend(keys_said_by(source));
    }
    assert!(said.len() > 90, "the sources say their keys through the calls this test knows: {} found", said.len());
    for key in &said {
        assert!(english.contains_key(key), "the page says `{key}`, which en.ftl does not have");
        assert!(german.contains_key(key), "the page says `{key}`, which de.ftl does not have");
    }
}

#[test]
fn every_message_is_a_word_of_the_page() {
    // a key may be named in a `match` (the mode note) and not only in a call: any quoted occurrence counts
    for id in messages(EN).keys() {
        let quoted = format!("\"{id}\"");
        assert!(
            SOURCES.iter().any(|source| source.contains(&quoted)),
            "`{id}` is a message of en.ftl that no word of the page says"
        );
    }
}

#[test]
fn no_german_word_is_left_in_english_by_mistake() {
    // words that are the same in both languages (a name, a loan word, a technical term the German UI keeps)
    let same: BTreeSet<&str> = ["mode-system", "theme-flora", "label-avatar", "section-navigation", "popover-title", "spinner-ring"]
        .into_iter()
        .collect();
    let english = messages(EN);
    let german = messages(DE);
    for (id, words) in &english {
        if id.starts_with("language-") || same.contains(id.as_str()) {
            continue;
        }
        assert_ne!(german.get(id), Some(words), "`{id}` is English in de.ftl: translate it, or name it among the words both languages share");
    }
    for id in &same {
        assert_eq!(german.get(*id), english.get(*id), "`{id}` is said to be the same in both languages");
    }
}

#[test]
fn a_message_is_said_in_the_language_of_the_pass() {
    let english = Words::in_language("en-US");
    let german = Words::in_language("de-DE");
    assert_eq!(english.say("section-inputs"), "Inputs");
    assert_eq!(german.say("section-inputs"), "Eingaben");
    // a regional language is its language
    assert_eq!(Words::in_language("de-AT").say("section-inputs"), "Eingaben");
    // a language the page does not speak says English, the engine's fallback
    assert_eq!(Words::in_language("fr-FR").say("section-inputs"), "Inputs");
    // a word the page does not have says itself
    assert_eq!(german.say("no-such-word"), "no-such-word");
}

#[test]
fn the_english_words_are_the_words_the_page_had() {
    // the words the scenarios and the pictures name (e2e/*.json look for them in English)
    let english = Words::in_language("en-US");
    for (key, words) in [
        ("page-title", "Azul Widget Showcase"),
        ("toolbar-mode", "Mode"),
        ("toolbar-theme", "Theme"),
        ("section-inputs", "Inputs"),
        ("section-selection", "Selection"),
        ("section-display", "Display"),
        ("section-feedback", "Feedback"),
        ("label-textinput", "TextInput"),
        ("label-slider", "Slider"),
        ("label-checkbox", "CheckBox"),
        ("dialog-delete-title", "Delete \u{201C}report.pdf\u{201D}?"),
        ("dialog-rename-open", "Rename file\u{2026}"),
        ("label-dialog", "Dialog (modal: Escape, a button or \u{00D7} closes it)"),
    ] {
        assert_eq!(english.say(key), words, "{key}");
    }
}

#[test]
fn a_number_is_said_in_the_message() {
    assert_eq!(
        Words::in_language("en-US").say_with("page-subtitle", &[("count", 7)]),
        "Every built-in widget (callbacks fired so far: 7)"
    );
    assert_eq!(
        Words::in_language("de-DE").say_with("page-subtitle", &[("count", 7)]),
        "Jedes eingebaute Widget (bisher ausgel\u{00F6}ste Callbacks: 7)"
    );
}

#[test]
fn the_words_of_a_list_follow_the_language() {
    let said = |locale: &str| -> Vec<String> {
        Words::in_language(locale)
            .strs(&["mode-system", "mode-light", "mode-dark"])
            .iter()
            .map(|word| word.as_str().to_string())
            .collect()
    };
    assert_eq!(said("en-US"), ["System", "Light", "Dark"]);
    assert_eq!(said("de-DE"), ["System", "Hell", "Dunkel"]);
}

/// The variables a message names (`{ $count }`), sorted.
fn variables(words: &str) -> BTreeSet<String> {
    let mut names = BTreeSet::new();
    let mut rest = words;
    while let Some(at) = rest.find("{ $") {
        rest = &rest[at + 3..];
        let end = rest.find(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == '-')).unwrap_or(rest.len());
        names.insert(rest[..end].to_string());
    }
    names
}

#[test]
fn english_and_german_name_the_same_variables() {
    let english = messages(EN);
    let german = messages(DE);
    for (id, words) in &english {
        let translated = german.get(id).unwrap_or_else(|| panic!("`{id}` is not in de.ftl"));
        assert_eq!(variables(words), variables(translated), "`{id}` names other variables in German than in English");
    }
}

#[test]
fn the_state_lines_are_said_with_their_texts() {
    let english = Words::in_language("en-US");
    let german = Words::in_language("de-DE");
    assert_eq!(english.say("dialogs-no-result"), "No dialog result yet.");
    assert_eq!(german.say("dialogs-no-result"), "Noch kein Dialogergebnis.");
    assert_eq!(
        english.say_texts("dialogs-last-reported", &[("status", "Page: Next 2")]),
        "Last reported: Page: Next 2"
    );
    assert_eq!(
        german.say_texts("dialogs-last-reported", &[("status", "Page: Next 2")]),
        "Zuletzt gemeldet: Page: Next 2"
    );
    assert_eq!(
        english.say_texts("forms-submitted-passed", &[("count", "4")]),
        "Submitted 4 value(s); all passed validation."
    );
    let failed = [("count", "4"), ("failed", "2"), ("names", "email, postcode")];
    assert_eq!(
        english.say_texts("forms-submitted-failed", &failed),
        "Submitted 4 value(s); 2 failed validation (email, postcode) and appear marked invalid. Unlike a browser, azul \
         hands values over and lets the app decide."
    );
    let in_german = german.say_texts("forms-submitted-failed", &failed);
    assert!(in_german.contains("(email, postcode)") && in_german.starts_with("4 Wert(e) gesendet"), "{in_german}");
    // the words of the notification section, which the page keeps as a typed state until it says them
    assert_eq!(english.say("notifications-none"), "No notifications sent yet.");
    assert_eq!(
        english.say("notifications-sent"),
        "Notification sent \u{2014} click it, press its button, or dismiss it."
    );
    assert_eq!(english.say("notifications-withdrawn"), "Notification withdrawn.");
    assert_eq!(german.say("notifications-withdrawn"), "Benachrichtigung zur\u{00FC}ckgezogen.");
}

#[test]
fn the_captions_of_the_display_settings_are_the_words_the_scenarios_look_for() {
    // e2e/a11y_display_settings.json names the list's caption; the English words stay what the code had
    let english = Words::in_language("en-US");
    for (key, words) in [
        ("caption-display-reads", "Active system accessibility settings"),
        ("caption-display-text", "System text scaling"),
        ("caption-display-language", "System language"),
        ("display-reads-none", "All settings are at their defaults."),
        ("display-reads-forced-colors", "High contrast theme (forced colors)"),
        ("display-reads-differentiate", "Differentiate without color"),
        ("tab-looks-caption-swipe", "Swipe vertically on the panel to switch tabs"),
        ("sounds-none-yet", "No sound played yet."),
        ("files-none-yet", "(no files dropped yet)"),
    ] {
        assert_eq!(english.say(key), words, "{key}");
    }
}
