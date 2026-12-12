//! AzChat's words through azul's localization (azlin-appkit's `l10n` has the calls): `resources/en.ftl` and `resources/de.ftl`,
//! where every key the source names is in both (`l10n_tests.rs`), and the room notices azlin-room-core says, given to the engine at
//! the start ([`register`]) after appkit's. The engine's locale picks the language: the system's, or Settings > General >
//! Language (`--language`).

use azul::prelude::AppConfig;
use azul_appkit::l10n;

/// AzChat's words in English, then the room's notices.
pub(crate) const EN: &str = concat!(include_str!("../resources/en.ftl"), "\n", include_str!("../../../libs/room-core/resources/en.ftl"));
/// AzChat's words in German, then the room's notices.
pub(crate) const DE: &str = concat!(include_str!("../resources/de.ftl"), "\n", include_str!("../../../libs/room-core/resources/de.ftl"));

/// AzChat's resources per language.
static RESOURCES: [(&str, &str); 2] = [("en", EN), ("de", DE)];

/// Every resource the engine gets, per language: appkit's, then AzChat's (what the tests read).
#[cfg(test)]
#[must_use]
pub(crate) fn sources() -> Vec<(String, String)> {
    l10n::sources(&RESOURCES)
}

/// Gives the engine AzChat's resources (where the app config is built). The guard returned says the words of the start;
/// `start()` holds it.
#[must_use]
pub(crate) fn register(config: &mut AppConfig) -> l10n::FluentWordsGuard {
    l10n::register(config, &RESOURCES)
}

/// The words of AzChat in English on this thread until the guard drops (a test of words the window says).
#[cfg(test)]
#[must_use]
pub(crate) fn in_english() -> l10n::FluentWordsGuard {
    l10n::keep(&sources())
}
