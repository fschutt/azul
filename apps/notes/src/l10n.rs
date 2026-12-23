//! AzNotes's words through azul's localization (doc/guide/en/architecture/localization.md;
//! azlin-appkit's `l10n` has the calls): `resources/en.ftl` and `resources/de.ftl` - every key
//! the source names is in both (`l10n_tests.rs`) - given to the engine at the start
//! ([`register`]) after appkit's. The engine's locale picks the language: the system's, or
//! Settings > General > Language (`--language`).

use azul::prelude::AppConfig;
use azul_appkit::l10n;

/// AzNotes's words in English.
pub(crate) const EN: &str = include_str!("../resources/en.ftl");
/// AzNotes's words in German.
pub(crate) const DE: &str = include_str!("../resources/de.ftl");

/// AzNotes's resources per language.
const RESOURCES: [(&str, &str); 6] = [
    ("en", EN),
    ("de", DE),
    ("en", azul_importer::words::EN),
    ("de", azul_importer::words::DE),
    ("en", azlin_together_ui::share::EN),
    ("de", azlin_together_ui::share::DE),
];

/// Every resource the engine gets, per language: appkit's, then AzNotes's (the tests read them).
#[cfg(test)]
#[must_use]
pub(crate) fn sources() -> Vec<(String, String)> {
    l10n::sources(&RESOURCES)
}

/// Gives the engine AzNotes's resources (where the app config is built).
/// The guard returned says the words of the start; `start()` holds it.
#[must_use]
pub(crate) fn register(config: &mut AppConfig) -> l10n::FluentWordsGuard {
    l10n::register(config, &RESOURCES)
}

/// The words of AzNotes in English on this thread until the guard drops (a test of words the window says).
#[cfg(test)]
#[must_use]
pub(crate) fn in_english() -> l10n::FluentWordsGuard {
    l10n::keep(&sources())
}
