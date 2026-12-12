//! AzMeet's words through azul's localization (doc/guide/en/architecture/localization.md;
//! azlin-appkit's `l10n` has the calls): `resources/en.ftl` and `resources/de.ftl` - every key
//! the source names is in both (`l10n_tests.rs`) - given to the engine at the start
//! ([`register`]) after appkit's. The engine's locale picks the language: the system's, or
//! Settings > General > Language (`--language`).

use azul::prelude::AppConfig;
use azul_appkit::{args::LanguagePref, l10n};

/// AzMeet's words in English: its own resource, then the shared rooms' (`azlin-room-core`, the
/// notices a room says; AzChat adds the same resource to its own).
pub(crate) const EN: &str =
    concat!(include_str!("../resources/en.ftl"), "\n", include_str!("../../../libs/room-core/resources/en.ftl"));
/// AzMeet's words in German.
pub(crate) const DE: &str =
    concat!(include_str!("../resources/de.ftl"), "\n", include_str!("../../../libs/room-core/resources/de.ftl"));

/// AzMeet's resources per language.
const RESOURCES: [(&str, &str); 2] = [("en", EN), ("de", DE)];

/// Every resource the engine gets, per language: appkit's, then AzMeet's.
#[must_use]
pub(crate) fn sources() -> Vec<(String, String)> {
    l10n::sources(&RESOURCES)
}

/// Gives the engine AzMeet's resources (where the app config is built).
/// The guard returned says the words of the start; `start()` holds it.
#[must_use]
pub(crate) fn register(config: &mut AppConfig) -> l10n::FluentWordsGuard {
    l10n::register(config, &RESOURCES)
}

/// Says AzMeet's words on this thread in `language` (the system's for `System`) until the guard
/// drops: before the window and its kit exist - the meeting server's first check is said at the
/// start ([`register`] gives them to the engine with the window's config later).
#[must_use]
pub(crate) fn speak(language: LanguagePref) -> l10n::FluentWordsGuard {
    speak_in(language, &system_language())
}

/// [`speak`] with the system's language `system` (a BCP 47 tag, empty when it is not known).
#[must_use]
pub(crate) fn speak_in(language: LanguagePref, system: &str) -> l10n::FluentWordsGuard {
    let tag = if language == LanguagePref::System { system } else { language.tag() };
    l10n::keep_in(&sources(), tag)
}

/// The language of the system, as the app's config says it: the desktop's, and on a phone the one
/// the shell hands over before the library loads (the activity does not exist yet where the
/// library's constructor runs).
fn system_language() -> String {
    AppConfig::create().system_style.language.id.as_str().to_string()
}

/// AzMeet's word for a thing it names in English (a category of its settings, which is the
/// category's id too): `azmeet-<what>-<name>` in the language of the layout pass.
#[must_use]
pub(crate) fn word(what: &str, name: &str) -> String {
    l10n::named(crate::ABOUT.name, what, name)
}

/// The words of AzMeet in English on this thread until the guard drops (a test of words the window says).
#[cfg(test)]
#[must_use]
pub(crate) fn in_english() -> l10n::FluentWordsGuard {
    l10n::keep(&sources())
}
