//! AzWorkspace's words in azul's localization: every key its source names is in
//! resources/en.ftl and resources/de.ftl and both parse; the engine gets them with appkit's; a
//! language switch changes a label. No window.

use std::path::Path;

use azul_appkit::l10n_check::check;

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

/// The text of the German section that starts with `heading`: up to the next section or the end.
fn german_section(heading: &str) -> &'static str {
    let start = DE.find(heading).unwrap_or_else(|| panic!("de.ftl has no section {heading:?}"));
    let rest = &DE[start..];
    let end = rest[heading.len()..].find("\n## ").map_or(rest.len(), |at| at + heading.len());
    &rest[..end]
}

/// The words that address a person with "du": whole words, as written. A word that is only a possessive of a
/// third person ("ihre Formeln") is not in the list.
const INFORMAL: [&str; 26] = [
    "du", "Du", "dich", "Dich", "dir", "Dir", "dein", "Dein", "deine", "Deine", "deinen", "Deinen", "deinem", "Deinem",
    "deiner", "Deiner", "deines", "Deines", "euch", "Euch", "euer", "Euer", "eure", "Eure", "euren", "Euren",
];

fn informal_words(text: &str) -> Vec<&str> {
    text.split(|c: char| !c.is_alphanumeric()).filter(|word| INFORMAL.contains(word)).collect()
}

#[test]
fn the_new_german_words_of_mail_sending_the_relay_and_the_reputation_are_without_du() {
    for heading in ["## Mail: Versand, Port 25 und das Ticket", "## Mail: ausgehende E-Mails über ein Relay und der Ruf des Servers"] {
        let section = german_section(heading);
        assert!(informal_words(section).is_empty(), "{heading}: {:?}", informal_words(section));
    }
}

#[test]
fn the_new_german_words_of_get_a_domain_are_without_du() {
    let heading = "## Domain kaufen";
    let section = german_section(heading);
    assert!(informal_words(section).is_empty(), "{heading}: {:?}", informal_words(section));
    assert!(section.contains("azworkspace-buy-confirm-title"), "{heading} is not the section of the buy screens: the check would pass on another text");
}

#[test]
fn the_check_for_the_informal_address_finds_du_and_dein_and_leaves_sie_alone() {
    assert_eq!(informal_words("Prüfe deinen Server. Du siehst Dein Laufwerk."), vec!["deinen", "Du", "Dein"]);
    assert!(informal_words("Prüfen Sie Ihren Server. Ihre Formeln lesen sie.").is_empty());
}

/// The German entry of `key`: the text after the equals sign, with the lines that continue it.
fn german_entry(key: &str) -> String {
    let start = DE.find(&format!("\n{key} = ")).unwrap_or_else(|| panic!("de.ftl has no key {key:?}")) + 1;
    let rest = &DE[start..];
    let end = rest.match_indices('\n').find(|(at, _)| !rest[at + 1..].starts_with(' ')).map_or(rest.len(), |(at, _)| at);
    rest[..end].to_string()
}

#[test]
fn the_german_words_of_the_people_and_runners_screens_are_without_du() {
    // the words of the two screens: no word of the informal address in any one
    let converted = [
        "azworkspace-people-empty",
        "azworkspace-people-none-open",
        "azworkspace-groups-none-yet",
        "azworkspace-groups-none-open",
        "azworkspace-groups-rules-edit-lead",
        "azworkspace-groups-add-already",
        "azworkspace-groups-add-more",
        "azworkspace-groups-pick-person",
        "azworkspace-groups-pick-place",
        "azworkspace-runners-looks-like-value",
        "azworkspace-runners-secret-name-empty",
        "azworkspace-runners-agent-name-empty",
        "azworkspace-runners-agent-unconfirmed",
        "azworkspace-runners-compute-confirm",
        "azworkspace-runners-compute-check-failed",
        "azworkspace-runners-settings-changed",
        "azworkspace-server-role-note-mail",
        "azworkspace-server-role-note-pages",
        "azworkspace-server-role-note-runner",
        "azworkspace-runners-intro",
        "azworkspace-runners-empty",
        "azworkspace-runners-offload",
        "azworkspace-runners-offload-note",
        "azworkspace-secrets-intro",
        "azworkspace-secrets-name-note",
        "azworkspace-agents-intro",
        "azworkspace-agents-waiting",
        "azworkspace-agents-new-note",
        "azworkspace-compute-what-2",
        "azworkspace-compute-what-3",
        "azworkspace-compute-note",
        "azworkspace-compute-empty",
    ];
    for key in converted {
        let entry = german_entry(key);
        assert!(informal_words(&entry).is_empty(), "{key} speaks in the informal address: {entry}");
    }
    // the words of the drive, the publish, the group delete and the guest switch too
    for prefix in ["azworkspace-drive-", "azworkspace-publish-", "azworkspace-groups-delete", "azworkspace-groups-guests", "azworkspace-runners-publish"] {
        let keys: Vec<&str> = DE.lines().filter_map(|line| line.split_once(" = ")).map(|(key, _)| key).filter(|key| key.starts_with(prefix)).collect();
        assert!(!keys.is_empty(), "no key starts with {prefix}: the check would pass on nothing");
        for key in keys {
            let entry = german_entry(key);
            assert!(informal_words(&entry).is_empty(), "{key} speaks in the informal address: {entry}");
        }
    }
}

#[test]
fn the_german_entry_of_a_key_is_the_line_and_the_lines_that_continue_it() {
    let entry = german_entry("azworkspace-people-empty");
    assert!(entry.starts_with("azworkspace-people-empty = Noch niemand."), "{entry}");
    assert!(!entry.contains('\n'), "{entry}");
    // an entry of several lines ends where the next key starts
    let multi = german_entry("azworkspace-groups-value-devices");
    assert!(multi.contains("[one] Ein Gerät") && !multi.contains("azworkspace-groups-value-hours"), "{multi}");
}

#[test]
fn the_german_words_of_the_stores_and_the_kept_secrets_are_without_du() {
    for heading in [
        "## Geheimnis-Ablagen und gespeicherte Geheimnisse (secret_stores.rs, secrets_flow.rs)",
        "## Der Reiter Ablagen: Seite, Blätter und Meldungen (ws_secrets.rs, ws_secrets_ui.rs, ws_secret_sheets.rs)",
    ] {
        let section = german_section(heading);
        assert!(informal_words(section).is_empty(), "{heading}: {:?}", informal_words(section));
        assert!(section.contains("azworkspace-store-") || section.contains("azworkspace-kept-"), "{heading} is not a section of the stores: the check would pass on another text");
    }
}

/// The English entry of `key`, the line only.
fn english_entry(key: &str) -> &'static str {
    let start = EN.find(&format!("\n{key} = ")).unwrap_or_else(|| panic!("en.ftl has no key {key:?}")) + 1;
    let rest = &EN[start..];
    rest.lines().next().unwrap_or_default()
}

#[test]
fn the_words_for_a_missing_or_refused_keyring_name_macos_windows_and_linux_in_both_languages() {
    for key in ["azworkspace-store-err-no-keyring", "azworkspace-store-err-keyring-denied", "azworkspace-store-err-missing-key"] {
        let german = german_entry(key);
        for entry in [english_entry(key), german.as_str()] {
            for system in ["macOS", "Windows", "Linux"] {
                assert!(entry.contains(system), "{key} does not name {system}: {entry}");
            }
        }
    }
}

#[test]
fn the_german_words_of_the_login_are_without_du() {
    let heading = "## Anmeldung";
    let section = german_section(heading);
    assert!(informal_words(section).is_empty(), "{heading}: {:?}", informal_words(section));
    assert!(section.contains("azworkspace-login-create"), "{heading} is not the section of the login: the check would pass on another text");
}

#[test]
fn every_family_of_platforms_has_its_own_place_of_the_key_in_english_and_german() {
    use crate::ws_login::{where_words, KeyPlace};
    let line = |ftl: &str, key: &str| -> String {
        ftl.lines().find_map(|l| l.strip_prefix(key).and_then(|r| r.strip_prefix(" = "))).unwrap_or_else(|| panic!("{key} is missing")).to_string()
    };
    for ftl in [EN, DE] {
        let said: Vec<String> =
            [KeyPlace::Keychain, KeyPlace::Keyring, KeyPlace::Keystore, KeyPlace::Passkey].iter().map(|p| line(ftl, where_words(*p))).collect();
        for (i, words) in said.iter().enumerate() {
            assert!(said.iter().skip(i + 1).all(|other| other != words), "two places say the same: {words}");
        }
    }
    assert!(line(EN, where_words(KeyPlace::Keychain)).contains("Mac"));
    assert!(line(EN, where_words(KeyPlace::Keystore)).contains("phone"));
    assert!(!line(EN, where_words(KeyPlace::Keyring)).contains("keychain"), "Linux and Windows have no keychain");
}
