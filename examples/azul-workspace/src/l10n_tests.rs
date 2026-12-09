//! AzWorkspace's words in azul's localization: every key its source names is in
//! resources/en.ftl and resources/de.ftl and both parse; the engine gets them with appkit's; a
//! language switch changes a label. No window.

use std::path::Path;

use azul_appkit::{
    l10n::{set_locale, t, t_args, Arg},
    l10n_check::check,
};

use crate::l10n::{sources, DE, EN};

#[test]
fn every_key_of_azworkspace_source_is_in_english_and_german_and_both_parse() {
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
    let problems = check(&manifest.join("src"), &["azworkspace"], EN, DE);
    assert!(problems.is_empty(), "{problems:#?}");
}

#[test]
fn the_engine_gets_azworkspace_words_and_appkits_in_english_and_german() {
    let sources = sources();
    let tags: Vec<&str> = sources.iter().map(|(tag, _)| tag.as_str()).collect();
    assert_eq!(tags, vec!["en", "de"]);
    for (tag, source) in &sources {
        for key in ["kit-update-banner", "azworkspace-check"] {
            assert!(source.contains(&format!("{key} = ")), "{tag} lacks {key}");
        }
    }
}

#[test]
fn switching_the_language_changes_a_label_of_azworkspace() {
    let _words = crate::l10n::in_english();
    assert_eq!(t("azworkspace-check"), "Check for updates");
    assert_eq!(
        t_args("azworkspace-update-all", &[("count", Arg::from(3_usize))]),
        "Update all (3)"
    );
    let _language = set_locale("de-DE");
    assert_eq!(t("azworkspace-check"), "Nach Updates suchen");
    assert_eq!(
        t_args("azworkspace-update-all", &[("count", Arg::from(0_usize))]),
        "Alle aktualisieren"
    );
    let _language = set_locale("en-US");
}

/// The text of the German section that starts with `heading`: up to the next section or the end.
fn german_section(heading: &str) -> &'static str {
    let start = DE.find(heading).unwrap_or_else(|| panic!("de.ftl has no section {heading:?}"));
    let rest = &DE[start..];
    let end = rest[heading.len()..].find("\n## ").map_or(rest.len(), |at| at + heading.len());
    &rest[..end]
}

/// The words that address a person with "Sie".
fn formal_words(text: &str) -> Vec<&str> {
    let formal = ["Sie", "Ihr", "Ihre", "Ihren", "Ihrem", "Ihrer", "Ihres", "Ihnen"];
    text.split(|c: char| !c.is_alphabetic()).filter(|word| formal.contains(word)).collect()
}

#[test]
fn the_new_german_words_of_mail_sending_the_relay_and_the_reputation_speak_to_you_as_du() {
    for heading in ["## Mail: Versand, Port 25 und das Ticket", "## Mail: ausgehende E-Mails über ein Relay und der Ruf des Servers"] {
        let section = german_section(heading);
        assert!(formal_words(section).is_empty(), "{heading}: {:?}", formal_words(section));
        assert!(section.contains("deine") || section.contains("Deine") || section.contains("dein "), "{heading} has no word in the du form: the check would pass on nothing");
    }
}

#[test]
fn the_check_for_the_formal_address_finds_sie_and_ihr_and_leaves_du_alone() {
    assert_eq!(formal_words("Prüfen Sie Ihren Server. Dein Server."), vec!["Sie", "Ihren"]);
    assert!(formal_words("Prüfe deinen Server und sieh nach.").is_empty());
}
