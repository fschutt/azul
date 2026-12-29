//! AzCalendar's words in azul's localization: every key its source (and azlin-calendar-core's)
//! names is in resources/en.ftl and resources/de.ftl and both parse; the engine gets them with
//! appkit's; a language switch changes a label; `--language` names the language of a run. No window.

use std::path::Path;

use azul_appkit::{
    args::LanguagePref,
    l10n::{set_locale, t},
    l10n_check::check,
};

use crate::{
    args::Args,
    l10n::{sources, DE, EN},
};

/// A string that looks like a key and is no word: the event window's id (the debug server and
/// the scripts address the window by it).
const NOT_KEYS: [&str; 1] = [crate::EDITOR_WINDOW_ID];

#[test]
fn every_key_of_azcalendars_source_is_in_english_and_german_and_both_parse() {
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
    let problems: Vec<String> = [manifest.join("src"), manifest.join("../../libs/calendar-core/src")]
        .iter()
        .flat_map(|dir| check(dir, &["azcalendar"], EN, DE))
        .filter(|problem| !NOT_KEYS.iter().any(|id| problem.starts_with(&format!("{id}: "))))
        .collect();
    assert!(problems.is_empty(), "{problems:#?}");
}

#[test]
fn the_engine_gets_azcalendars_words_and_appkits_in_english_and_german() {
    let sources = sources();
    let tags: Vec<&str> = sources.iter().map(|(tag, _)| tag.as_str()).collect();
    assert_eq!(tags, vec!["en", "de"]);
    for (tag, source) in &sources {
        for key in ["kit-general-language", "azcalendar-tab-home"] {
            assert!(source.contains(&format!("{key} = ")), "{tag} lacks {key}");
        }
    }
}

/// `--language` picks the run's language; what is chosen in Options is the kit's, for every Azlin app.
#[test]
fn the_language_is_a_switch() {
    let args = Args::parse(["--language", "de"]).unwrap();
    assert_eq!(args.language, Some(LanguagePref::German));
    assert!(Args::parse(["--language", "klingon"]).is_err());
    assert_eq!(args.for_kit(None).language, Some(LanguagePref::German));
}

/// What an import could not keep as it was (azlin-calendar-core's notes), and a file that is no
/// calendar, in the window's language.
#[test]
fn an_imports_notes_are_said_in_the_windows_language() {
    use crate::{chrome::import_note, ics::ImportNote, limits::Limit};

    let _words = crate::l10n::in_english();
    let party = || String::from("Party");
    assert_eq!(
        import_note(&ImportNote::PastMidnight(party())),
        "\"Party\" runs past midnight: here it ends at 23:59 on its first day."
    );
    assert_eq!(
        import_note(&ImportNote::NotEvents(2)),
        "2 non-event items (such as tasks or journal entries) were skipped."
    );
    assert_eq!(
        import_note(&ImportNote::ZoneWithoutRules(String::from("Mars/Olympus"))),
        "Time zone “Mars/Olympus” has no rules in the file; times are kept as written."
    );
    let over = |limit| import_note(&ImportNote::OverLimit { title: party(), limit });
    assert_eq!(over(Limit::Days), "“Party” was skipped: the event lasts too long.");
    assert_eq!(over(Limit::Repeat), "\"Party\": the event repeats too often; only its first date is imported.");
    assert_eq!(over(Limit::Guests), "“Party” was shortened: too many attendees.");
    // a title of eight megabytes does not fill the window
    assert!(import_note(&ImportNote::NoStart("\u{fc}".repeat(5_000))).chars().count() < 200);
    let _language = set_locale("de-DE");
    assert_eq!(
        import_note(&ImportNote::OverLimit { title: party(), limit: Limit::Days }),
        "„Party“ wurde übersprungen: Der Termin dauert zu lange."
    );
    assert_eq!(
        import_note(&ImportNote::Cancelled(party())),
        "„Party“ ist abgesagt und wird ausgelassen."
    );
    assert_eq!(
        import_note(&ImportNote::NotEvents(1)),
        "1 Eintrag, der kein Termin ist (Aufgabe oder Journaleintrag), wurde übersprungen."
    );
    assert_eq!(
        t("azcalendar-import-not-icalendar"),
        "Das ist keine iCalendar-Datei (kein BEGIN:VCALENDAR)."
    );
    let _language = set_locale("en-US");
}
