//! AzCtl's words through azul's localization (doc/guide/en/architecture/localization.md;
//! azul-appkit's `l10n` has the calls): `resources/en.ftl` and `resources/de.ftl` - every key
//! the source names is in both (`tests/l10n_tests.rs`) - given to the engine at the start
//! ([`register`]). The window's language is the engine's (the system's) or the Language setting.
//!
//! What azctl's documents say (node names, hints, log lines, amounts) is data and stays as it
//! is; numbers and money are written as the language writes them (appkit's helpers).

use azul::prelude::AppConfig;
use azul_appkit::l10n;

pub use azul_appkit::l10n::{FluentWordsGuard, label, labels, locale, span, t, t_args, t_label, tr, Arg};

/// AzCtl's words in English.
pub const EN: &str = include_str!("../resources/en.ftl");
/// AzCtl's words in German.
pub const DE: &str = include_str!("../resources/de.ftl");

fn resources() -> [(&'static str, &'static str); 2] {
    [("en", EN), ("de", DE)]
}

/// Every resource the engine gets, per language: appkit's, then AzCtl's.
#[must_use]
pub fn sources() -> Vec<(String, String)> {
    l10n::sources(&resources())
}

/// Gives the engine AzCtl's resources (where the app config is built), and says the words of the start
/// until the guard drops. A callback and a layout pass have their window's words from the engine.
#[must_use = "the words of the start are said until this guard drops"]
pub fn register(config: &mut AppConfig) -> FluentWordsGuard {
    l10n::register(config, &resources())
}

/// `n` as the language writes a count (grouped by threes).
#[must_use]
pub fn count(n: u64) -> String {
    l10n::grouped(n)
}

/// `text` with the language's decimal mark (`1.5 TB` is `1,5 TB` in German).
#[must_use]
pub fn decimal(text: &str) -> String {
    l10n::decimal(text)
}

/// `cents` of `currency` as the language writes money (`EUR 4.99`, `4,99 EUR`), a minus before
/// a debit.
#[must_use]
pub fn money(cents: i64, currency: &str) -> String {
    let amount = l10n::money(cents.unsigned_abs(), currency);
    if cents < 0 {
        format!("-{amount}")
    } else {
        amount
    }
}

/// The words of AzCtl in English on this thread, until the guard drops (a test of words the window says).
#[cfg(test)]
#[must_use = "the words are said until this guard drops"]
pub(crate) fn in_english() -> FluentWordsGuard {
    l10n::keep(&sources())
}

#[cfg(test)]
#[path = "tests/l10n_tests.rs"]
mod tests;
