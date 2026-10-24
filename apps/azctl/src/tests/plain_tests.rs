//! The state words of azctl's documents as a person reads them, in English and German; a word
//! without a message stays as it is. No window.

use super::*;

/// A family of words: the function that says them, and every word azctl documents for it.
type Family = (fn(&str) -> String, &'static [&'static str]);

/// Every documented word of each family, with the function that says it.
fn families() -> Vec<Family> {
    let mut v: Vec<Family> = Vec::new();
    v.push((check_level, &["green", "amber", "red"]));
    v.push((map_disk_state, &["new", "burn-in", "in", "draining", "out"]));
    v.push((
        lifecycle,
        &[
            "untested", "burn-in", "burn-in-failed", "ready", "serving", "suspect",
            "drain-advised", "draining", "drained", "out", "safe-to-remove", "unknown",
        ],
    ));
    v.push((disk_health, &["ok", "suspect", "drain", "out-now"]));
    v.push((smart_state, &["ok", "unhealthy", "failed"]));
    v.push((disk_condition, &["in", "failed", "missing", "compacting"]));
    v.push((capacity_level, &["ok", "warn", "order", "stop_placing"]));
    v.push((severity, &["critical", "warning", "info"]));
    v.push((trust_mode, &["anchored", "pinned", "tofu", "legacy"]));
    v.push((image_state, &["uploaded", "verified", "active", "retired"]));
    v.push((burnin_phase, &["prepare", "short-test", "write", "read", "long-test", "compare", "done"]));
    v.push((burnin_result, &["passed", "failed", "aborted"]));
    v
}

#[test]
fn no_documented_state_word_reaches_the_window_as_azctl_writes_it() {
    for locale in ["en-US", "de-DE"] {
        crate::l10n::in_english();
        azul_appkit::l10n::set_locale(locale);
        for (say, words) in families() {
            for w in words {
                let shown = say(w);
                assert_ne!(shown, *w, "{locale}: {w} is shown as azctl writes it");
                assert!(!shown.contains('_') && !shown.starts_with("azctl-"), "{locale}: {w}: {shown}");
            }
        }
    }
    azul_appkit::l10n::set_locale("en-US");
}

#[test]
fn the_state_words_say_what_the_state_means() {
    crate::l10n::in_english();
    assert_eq!(check_level("amber"), "Watch");
    assert_eq!(map_disk_state("in"), "In use");
    assert_eq!(lifecycle("safe-to-remove"), "Can be pulled");
    assert_eq!(capacity_level("stop_placing"), "Full: no new customers");
    assert_eq!(trust_mode("tofu"), "Trusted on first contact");
    azul_appkit::l10n::set_locale("de-DE");
    assert_eq!(check_level("red"), "Handeln");
    assert_eq!(lifecycle("drain-advised"), "Sollte geleert werden");
    azul_appkit::l10n::set_locale("en-US");
}

#[test]
fn a_word_azctl_adds_later_stays_as_it_is() {
    crate::l10n::in_english();
    assert_eq!(lifecycle("resilvering"), "resilvering");
    assert_eq!(check_level(""), "");
}
