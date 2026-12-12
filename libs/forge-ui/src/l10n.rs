//! The forge views' words through azul's localization (azlin-appkit's `l10n` has the calls):
//! `resources/en.ftl` and `resources/de.ftl`. Every key the source names is in both
//! (`l10n_test.rs`). The app that embeds the views gives the engine these resources with its
//! own, through [`register`] or by adding [`RESOURCES`] to its list.

use azul::prelude::AppConfig;
use azul_appkit::l10n;

/// The forge views' words in English.
pub const EN: &str = include_str!("../resources/en.ftl");
/// The forge views' words in German.
pub const DE: &str = include_str!("../resources/de.ftl");

/// The resources per language, for an app that joins several crates' words
/// ([`azul_appkit::l10n::register`] takes a list of these).
pub static RESOURCES: [(&str, &str); 2] = [("en", EN), ("de", DE)];

/// Every resource the engine gets, per language: appkit's, then the forge views' (what the tests read).
#[cfg(test)]
#[must_use]
pub(crate) fn sources() -> Vec<(String, String)> {
    l10n::sources(&RESOURCES)
}

/// Gives the engine the forge views' resources on their own (an app that has more words calls
/// `azul_appkit::l10n::register` with its own list and [`RESOURCES`] instead).
#[must_use]
pub fn register(config: &mut AppConfig) -> l10n::FluentWordsGuard {
    l10n::register(config, &RESOURCES)
}

/// The words of the forge views in English on this thread until the guard drops (a test of words a view says).
#[cfg(test)]
#[must_use]
pub(crate) fn in_english() -> l10n::FluentWordsGuard {
    l10n::keep(&sources())
}
