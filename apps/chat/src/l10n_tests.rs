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

/// The German words that address the person informally: `du`, `dein...`, `dir`, `dich`, `euch`, `euer...`, whole words in any case. Only the
/// text after the `=` of a message is read (a key such as `azchat-set-drive-dir` holds the word `dir`). A line is reported once.
fn informal_address(german: &str) -> Vec<String> {
    const INFORMAL: [&str; 10] = ["du", "dein", "deine", "deinen", "deinem", "deiner", "deines", "dir", "dich", "euch"];
    let mut found = Vec::new();
    for line in german.lines().filter(|l| !l.trim_start().starts_with('#')) {
        let text = line.split_once('=').map_or(line, |(_, text)| text);
        let hit = text.split(|c: char| !c.is_alphanumeric()).any(|word| {
            let lower = word.to_lowercase();
            INFORMAL.contains(&lower.as_str()) || lower.starts_with("euer") || lower.starts_with("eure")
        });
        if hit {
            found.push(line.trim().to_string());
        }
    }
    found
}

#[test]
fn the_german_words_say_sie_and_never_du() {
    let german = include_str!("../resources/de.ftl");
    let found = informal_address(german);
    assert!(found.is_empty(), "the owner's rule (2026-12-10, afternoon): German text speaks to the person with Sie, Ihr, Ihnen: {found:#?}");
    // the file does speak to the person: a formal word stands in it
    assert!(german.contains("Ihre Chats") && german.contains("Öffnen Sie"), "the formal address is in the file");
    // the check itself: an informal sentence is found, a formal one and the "sie" of a third person are not
    assert_eq!(informal_address("a = Öffne deine Chats.").len(), 1);
    assert_eq!(informal_address("a = Wenn du gehst, bleibt Dir nichts.").len(), 1);
    assert_eq!(informal_address("a = Wenn Sie gehen, bleiben Ihre Chats. Sie sieht es nicht.").len(), 0);
    assert_eq!(informal_address("# du dein\na = Ordner des Team-Laufwerks").len(), 0);
    assert_eq!(informal_address("azchat-set-drive-dir = Ordner des Team-Laufwerks").len(), 0, "the key is not read");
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
