//! Every l10n key this crate speaks. It has no words of its own: an app puts them in English and German.
//!
//! The arguments of a sentence are named in the app's files: a cut ([`crate::limits::Note`]) gives `asked` and `used`, a reason
//! ([`crate::sorter::Why::args`]) gives `name`, `word`, `p` and `needed`, a size ([`crate::page::size_text`]) gives a number and the key
//! of a unit, and the download question has `name` and `size`.

/// The keys that are not on the page itself: the cuts, the reasons of the sorter, the errors of the runtime and of a checksum, and the
/// words of a written summary.
static KEYS: &[&str] = &[
    "ai-limit-mail",
    "ai-limit-questions",
    "ai-limit-question-long",
    "ai-limit-text-tokens",
    "ai-limit-rules",
    "ai-limit-rule-text",
    "ai-limit-cache",
    "ai-limit-transcript",
    "ai-limit-utterance",
    "ai-limit-speaker",
    "ai-limit-voices",
    "ai-limit-chunks",
    "ai-limit-input-chars",
    "ai-remote-title",
    "ai-remote-intro",
    "ai-remote-provider",
    "ai-remote-custom",
    "ai-remote-url",
    "ai-remote-model",
    "ai-remote-key",
    "ai-remote-key-note",
    "ai-remote-key-saved",
    "ai-remote-key-none",
    "ai-remote-key-not-needed",
    "ai-remote-need-key-first",
    "ai-remote-use-mail",
    "ai-remote-use-meet",
    "ai-remote-consent-mail",
    "ai-remote-consent-meet",
    "ai-remote-sent-to",
    "ai-remote-test-ok",
    "ai-remote-error-no-key",
    "ai-remote-error-bad-url",
    "ai-remote-error-insecure",
    "ai-remote-error-network",
    "ai-remote-error-rejected",
    "ai-remote-error-limit",
    "ai-remote-error-status",
    "ai-remote-error-format",
    "ai-remote-error-keyring",
    "ai-button-save-key",
    "ai-button-remove-key",
    "ai-button-test",
    "ai-job-testing",
    "ai-job-saving-key",
    "ai-job-removing-key",
    "ai-summary-footer-remote",
    "ai-job-downloading",
    "ai-job-checking",
    "ai-note-checked",
    "ai-note-one-download",
    "ai-error-no-model",
    "ai-error-too-large",
    "ai-error-backend",
    "ai-error-runtime-missing",
    "ai-digest-malformed",
    "ai-digest-unknown-algorithm",
    "ai-why-list-header",
    "ai-why-calendar-part",
    "ai-why-subject-word",
    "ai-why-body-word",
    "ai-why-no-cue",
    "ai-why-automated",
    "ai-why-model",
    "ai-why-no-model",
    "ai-summary-heading-summary",
    "ai-summary-heading-decisions",
    "ai-summary-heading-actions",
    "ai-summary-heading-open",
    "ai-summary-heading-links",
    "ai-summary-heading-unverified",
    "ai-summary-footer-model",
    "ai-summary-footer-extractive",
    "ai-summary-nothing",
];

/// All of them: the page's, the model names and the rest.
#[must_use]
pub fn keys() -> Vec<&'static str> {
    let mut all = crate::page::keys();
    all.extend(KEYS.iter().copied());
    all
}

#[cfg(test)]
#[path = "words_test.rs"]
mod words_test;

#[cfg(test)]
#[path = "words_pages_test.rs"]
mod words_pages_test;
