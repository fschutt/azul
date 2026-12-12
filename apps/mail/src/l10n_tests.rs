//! AzMail's words in azul's localization: every key its source names is in resources/en.ftl
//! and resources/de.ftl and both parse; the engine gets them with appkit's and azlin-cloud-kit's error table; a
//! language switch changes a label. No window.

use std::path::Path;

use azul_appkit::{
    l10n::{set_locale, t},
    l10n_check::check,
};

use crate::l10n::{sources, DE, EN};

/// Strings that look like keys and are no words: the windows' ids (`azmail-main`: the debug
/// server and the scripts address the windows by them) and the test SMTP sink's name.
const NOT_KEYS: [&str; 3] = [
    crate::MAIN_WINDOW_ID,
    crate::ui_options::OPTIONS_WINDOW_ID,
    "azmail-test-sink",
];

#[test]
fn every_key_of_azmails_source_is_in_english_and_german_and_both_parse() {
    // AzMail's source, and azlin-mail-core's (its shortcut table names AzMail's keys).
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
    let problems: Vec<String> = [manifest.join("src"), manifest.join("../../libs/mail-core/src")]
        .iter()
        .flat_map(|dir| check(dir, &["azmail"], EN, DE))
        .filter(|problem| !NOT_KEYS.iter().any(|id| problem.starts_with(&format!("{id}: "))))
        .collect();
    assert!(problems.is_empty(), "{problems:#?}");
}

#[test]
fn the_engine_gets_azmails_words_and_appkits_in_english_and_german() {
    let sources = sources();
    let tags: Vec<&str> = sources.iter().map(|(tag, _)| tag.as_str()).collect();
    assert_eq!(tags, vec!["en", "de"]);
    for (tag, source) in &sources {
        for key in ["kit-general-language", "azmail-tab-home"] {
            assert!(source.contains(&format!("{key} = ")), "{tag} lacks {key}");
        }
    }
}

#[test]
fn switching_the_language_changes_a_label_of_azmail() {
    let _words = crate::l10n::in_english();
    assert_eq!(t("azmail-tab-home"), "Home");
    let _language = set_locale("de-DE");
    assert_eq!(t("azmail-tab-home"), "Start");
    let _language = set_locale("en-US");
}

/// The status bar names a sent mail in the window's language.
#[test]
fn a_sent_mail_is_named_in_the_windows_language() {
    let _words = crate::l10n::in_english();
    assert_eq!(crate::ui_compose::sent_notice("Garden"), "Sent: Garden");
    let _language = set_locale("de-DE");
    assert_eq!(crate::ui_compose::sent_notice("Garden"), "Gesendet: Garden");
    let _language = set_locale("en-US");
}

/// Row 1 of the Home band names the place of the open message in the window's language.
#[test]
fn the_place_of_the_open_message_is_named_in_the_windows_language() {
    let _words = crate::l10n::in_english();
    assert_eq!(crate::ui_home::where_text(None, "Inbox", Some((3, 16))), "Inbox - 3 of 16");
    let _language = set_locale("de-DE");
    assert_eq!(crate::ui_home::where_text(None, "Posteingang", Some((3, 16))), "Posteingang - 3 von 16");
    let _language = set_locale("en-US");
}

/// What AzMail refuses itself (a folder command, a command that panicked) is said in the window's language, with the
/// name the person typed.
#[test]
fn the_refusals_of_azmail_are_said_in_the_windows_language() {
    use crate::sync::SyncError;
    let _words = crate::l10n::in_english();
    let refused = crate::imap_actions::server_folder_name("a.b", ".").unwrap_err();
    assert_eq!(
        crate::sync_error_text(&refused),
        "folder names cannot contain `.` (use `.` only between subfolders): \"a.b\""
    );
    let empty = crate::imap_actions::server_folder_name(" / ", "/").unwrap_err();
    assert_eq!(crate::sync_error_text(&empty), "the folder needs a name: \" / \"");
    let canceled = crate::imap_actions::guarded_action(|| -> Result<u64, SyncError> { panic!("a bug in a test") }).unwrap_err();
    assert_eq!(
        crate::sync_error_text(&canceled),
        "AzMail canceled this command unexpectedly. Run Send/Receive to refresh folder status."
    );
    let _language = set_locale("de-DE");
    assert_eq!(
        crate::sync_error_text(&refused),
        "Ordnernamen dürfen `.` nicht enthalten (`.` nur zwischen Unterordnern verwenden): \"a.b\""
    );
    let _language = set_locale("en-US");
}
