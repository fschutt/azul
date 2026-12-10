//! AzChat's words in azul's localization: every key its source (and azlin-chat-core's) names is in resources/en.ftl and
//! resources/de.ftl and both parse; the reasons of a report, which the source names with a number, are there too; the engine gets the
//! words with appkit's; a language switch changes a label. No window.

use std::path::Path;

use azul_appkit::{
    l10n::{set_locale, t},
    l10n_check::{check, ftl_ids},
};

use crate::{
    l10n::{sources, DE, EN},
    ui::REPORT_REASONS,
};

#[test]
fn every_key_of_azchat_source_is_in_english_and_german_and_both_parse() {
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
    let problems: Vec<String> = [manifest.join("src"), manifest.join("../../libs/chat-core/src")]
        .iter()
        .flat_map(|dir| check(dir, &["azchat"], EN, DE))
        .collect();
    assert!(problems.is_empty(), "{problems:#?}");
}

#[test]
fn every_reason_of_a_report_has_its_words_in_both_languages() {
    for source in [EN, DE] {
        let ids = ftl_ids(source).expect("the resource parses");
        for i in 0..REPORT_REASONS {
            assert!(ids.contains(&format!("azchat-reason-{i}")), "azchat-reason-{i}");
        }
    }
}

/// The German words that address the person that are not "du": `Ihr...` (Ihre, Ihnen, ...) and a `Sie` that is not the first word of a
/// sentence (a verb or a conjunction stands before it: "Wenn Sie", "dass Sie"). The "sie" of a third person is written small, or stands
/// first after a full stop, and is let through.
fn formal_address(german: &str) -> Vec<String> {
    const FORMAL: [&str; 7] = ["Ihr", "Ihre", "Ihren", "Ihrem", "Ihrer", "Ihres", "Ihnen"];
    let mut found = Vec::new();
    for line in german.lines() {
        let words: Vec<&str> = line.split_whitespace().collect();
        for (i, word) in words.iter().enumerate() {
            let bare = word.trim_matches(|c: char| !c.is_alphanumeric());
            let first_of_sentence = i == 0 || words[i - 1].ends_with(['.', '!', '?', ':', '=']);
            if FORMAL.contains(&bare) || (bare == "Sie" && !first_of_sentence) {
                found.push(line.trim().to_string());
                break;
            }
        }
    }
    found
}

#[test]
fn the_german_words_say_du_and_never_sie() {
    let found = formal_address(include_str!("../resources/de.ftl"));
    assert!(found.is_empty(), "the owner's rule (2026-12-10): German text speaks to the person with du, dein, dir, dich, euch: {found:#?}");
    // the check itself: a formal sentence is found, a "du" sentence and the "Sie" of a third person after a full stop are not
    assert_eq!(formal_address("a = Wenn Sie wollen, öffnen Sie Ihre Chats.").len(), 1);
    assert_eq!(formal_address("a = Die Person kennst du noch nicht. Sie sieht erst, wenn du annimmst.").len(), 0);
    assert_eq!(formal_address("a = Deine Chats liegen auf deinen Geräten.").len(), 0);
}

#[test]
fn the_engine_gets_azchat_words_and_appkits_in_english_and_german() {
    let sources = sources();
    let tags: Vec<&str> = sources.iter().map(|(tag, _)| tag.as_str()).collect();
    assert_eq!(tags, vec!["en", "de"]);
    for (tag, source) in &sources {
        for key in ["kit-general-language", "azchat-send"] {
            assert!(source.contains(&format!("{key} = ")), "{tag} lacks {key}");
        }
    }
}

#[test]
fn switching_the_language_changes_a_label_of_azchat() {
    let _words = crate::l10n::in_english();
    assert_eq!(t("azchat-send"), "Send");
    let _language = set_locale("de-DE");
    assert_eq!(t("azchat-send"), "Senden");
    let _language = set_locale("en-US");
}
