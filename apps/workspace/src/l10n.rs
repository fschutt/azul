//! AzWorkspace's words through azul's localization (azlin-appkit's `l10n` has the calls):
//! `resources/en.ftl` and `resources/de.ftl` - every key the source names is in both
//! (`l10n_tests.rs`) - given to the engine at the start ([`register`]) after appkit's. The
//! engine's locale picks the language: the system's, or `--language`.

use azul::prelude::AppConfig;
use azul_appkit::l10n;
#[cfg(test)]
use azul::fluent::FluentLocalizerHandle;

/// AzWorkspace's words in English.
pub(crate) const EN: &str = include_str!("../resources/en.ftl");
/// AzWorkspace's words in German.
pub(crate) const DE: &str = include_str!("../resources/de.ftl");

/// AzWorkspace's resources per language.
const RESOURCES: [(&str, &str); 2] = [("en", EN), ("de", DE)];

/// Every resource the engine gets, per language: appkit's, then AzWorkspace's (what the tests read).
#[cfg(test)]
#[must_use]
pub(crate) fn sources() -> Vec<(String, String)> {
    l10n::sources(&RESOURCES)
}

/// Gives the engine AzWorkspace's resources (where the app config is built).
/// The guard returned says the words of the start; `start()` holds it.
#[must_use]
pub(crate) fn register(config: &mut AppConfig) -> l10n::FluentWordsGuard {
    l10n::register(config, &RESOURCES)
}

/// The words of AzWorkspace in English on this thread until the guard drops (a test of words the window says).
#[cfg(test)]
#[must_use]
pub(crate) fn in_english() -> l10n::FluentWordsGuard {
    l10n::keep(&sources())
}

/// A test that makes a window says its words in English from then on, as every callback and every layout pass of the window does: the
/// thread of a test ends with it, so nothing takes the words back.
#[cfg(test)]
pub(crate) fn in_english_as_a_callback() {
    if FluentLocalizerHandle::of_running_callback().into_option().is_none() {
        std::mem::forget(in_english());
    }
}
