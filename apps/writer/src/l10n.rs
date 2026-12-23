//! AzWriter's words through azul's localization (doc/guide/en/architecture/localization.md;
//! azlin-appkit's `l10n` has the calls): `resources/en.ftl` and `resources/de.ftl` - every key
//! the source names is in both (`l10n_tests.rs`) - given to the engine at the start
//! ([`register`]) after appkit's. The engine's locale picks the language: the system's, or
//! Settings > General > Language (`--language`).

use azul::prelude::AppConfig;
use azul_appkit::l10n;

/// AzWriter's words in English.
pub(crate) const EN: &str = include_str!("../resources/en.ftl");
/// AzWriter's words in German.
pub(crate) const DE: &str = include_str!("../resources/de.ftl");

/// AzWriter's resources per language, and the Share sheet's.
const RESOURCES: [(&str, &str); 4] =
    [("en", EN), ("de", DE), ("en", azlin_together_ui::share::EN), ("de", azlin_together_ui::share::DE)];

/// Every resource the engine gets, per language: appkit's, then AzWriter's.
#[cfg(test)]
#[must_use]
pub(crate) fn sources() -> Vec<(String, String)> {
    l10n::sources(&RESOURCES)
}

/// Gives the engine AzWriter's resources (where the app config is built).
/// The guard returned says the words of the start; `start()` holds it.
#[must_use]
pub(crate) fn register(config: &mut AppConfig) -> l10n::FluentWordsGuard {
    l10n::register(config, &RESOURCES)
}

/// The words of AzWriter in English on this thread until the guard drops (a test of words the window says).
#[cfg(test)]
#[must_use]
pub(crate) fn in_english() -> l10n::FluentWordsGuard {
    l10n::keep(&sources())
}
