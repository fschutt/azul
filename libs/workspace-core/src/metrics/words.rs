//! The words of what the metrics refuse or cut: the keys are `azworkspace-monitor-<code>`.

use azlin_metrics::Refusal;

use crate::words::Words;

/// The words of a refusal, with the cap that was hit when there is one.
#[must_use]
pub fn refusal_words(refusal: &Refusal) -> Words {
    let words = Words::new(&format!("azworkspace-monitor-{}", refusal.code()));
    match refusal.max() {
        Some(max) => words.arg("max", max),
        None => words,
    }
}

/// Every code a refusal has, for the check that each has words in both languages.
pub static CODES: [&str; 15] = [
    "name-invalid",
    "label-key-invalid",
    "label-too-long",
    "too-many-labels",
    "too-many-series",
    "not-finite",
    "too-many-lines",
    "too-many-points",
    "file-too-big",
    "file-broken",
    "file-tail",
    "file-newer",
    "line-skipped",
    "in-future",
    "io",
];
