//! AzCalendar's words through azul's localization (doc/guide/en/architecture/localization.md;
//! azlin-appkit's `l10n` has the calls): `resources/en.ftl` and `resources/de.ftl` - every key
//! the source names is in both (`l10n_tests.rs`) - given to the engine at the start
//! ([`register`]) after appkit's. The engine's locale picks the language: the system's, or
//! Options > Appearance > Language (`--language`).

use azul::prelude::AppConfig;
use azul_appkit::l10n;

/// AzCalendar's words in English.
pub(crate) const EN: &str = include_str!("../resources/en.ftl");
/// AzCalendar's words in German.
pub(crate) const DE: &str = include_str!("../resources/de.ftl");

/// AzCalendar's resources per language.
const RESOURCES: [(&str, &str); 2] = [("en", EN), ("de", DE)];

/// Every resource the engine gets, per language: appkit's, then AzCalendar's (what a test reads).
#[cfg(test)]
#[must_use]
pub(crate) fn sources() -> Vec<(String, String)> {
    l10n::sources(&RESOURCES)
}

/// The message `key` with its arguments, to be said in the language of the layout pass that shows it (a notice stays in the state until
/// then, so a language that changes meanwhile changes it too).
#[must_use]
pub(crate) fn say(key: &str, args: &[(&str, l10n::Arg)]) -> l10n::Text {
    let mut phrase = l10n::Phrase::new(key);
    for (name, value) in args {
        phrase = phrase.arg(name, value.clone());
    }
    l10n::Text::from(phrase)
}

/// Gives the engine AzCalendar's resources (where the app config is built).
/// The guard returned says the words of the start; `start()` holds it.
#[must_use]
pub(crate) fn register(config: &mut AppConfig) -> l10n::FluentWordsGuard {
    l10n::register(config, &RESOURCES)
}

/// The words of AzCalendar in English on this thread until the guard drops (a test of words the window says).
#[cfg(test)]
#[must_use]
pub(crate) fn in_english() -> l10n::FluentWordsGuard {
    l10n::keep(&sources())
}
