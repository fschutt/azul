//! AzContacts' words through azul's localization (doc/guide/en/architecture/localization.md;
//! azlin-appkit's `l10n` has the calls): `resources/en.ftl` and `resources/de.ftl` - every key
//! the source names is in both (`l10n_tests.rs`) - given to the engine at the start
//! ([`register`]) after appkit's. The engine's locale picks the language: the system's, or
//! Settings > General > Language (`--language`).

use azul::prelude::AppConfig;
use azul_appkit::l10n;

/// AzContacts' words in English.
pub(crate) const EN: &str = include_str!("../resources/en.ftl");
/// AzContacts' words in German.
pub(crate) const DE: &str = include_str!("../resources/de.ftl");

/// AzContacts' resources per language: its words, then those of the accounts page and of the import window.
fn resources() -> [(&'static str, String); 2] {
    [("en", EN, azul_importer::words::EN), ("de", DE, azul_importer::words::DE)]
        .map(|(tag, own, import)| (tag, format!("{}\n{import}", azlin_dav_ui::with_words(tag, own))))
}

/// Every resource the engine gets, per language: appkit's, then AzContacts' (what the tests read).
#[cfg(test)]
#[must_use]
pub(crate) fn sources() -> Vec<(String, String)> {
    let own = resources();
    l10n::sources(&own.each_ref().map(|(tag, words)| (*tag, words.as_str())))
}

/// Gives the engine AzContacts' resources (where the app config is built).
/// The guard returned says the words of the start; `start()` holds it.
#[must_use]
pub(crate) fn register(config: &mut AppConfig) -> l10n::FluentWordsGuard {
    let own = resources();
    l10n::register(config, &own.each_ref().map(|(tag, words)| (*tag, words.as_str())))
}

/// The words of AzContacts in English on this thread until the guard drops (a test of words the window says).
#[cfg(test)]
#[must_use]
pub(crate) fn in_english() -> l10n::FluentWordsGuard {
    l10n::keep(&sources())
}
