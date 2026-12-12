//! The sentence for each way a call can fail. `azlin-forge` returns typed errors with stable codes
//! ([`ForgeError::code`]); the words belong here. A sentence says what happened and what to do,
//! in two short sentences at most. It never holds a token, a URL or a server's own text.

use azul_appkit::l10n::t;
use azul_forge::error::ForgeError;

/// A code of [`ForgeError::code`] and the key of its sentence.
pub static SENTENCES: [(&str, &str); 20] = [
    ("transport", "azforge-error-transport"),
    ("unauthorized", "azforge-error-unauthorized"),
    ("sso-required", "azforge-error-sso-required"),
    ("rate-limited", "azforge-error-rate-limited"),
    ("forbidden", "azforge-error-forbidden"),
    ("not-found", "azforge-error-not-found"),
    ("status", "azforge-error-status"),
    ("parse", "azforge-error-parse"),
    ("limit", "azforge-error-limit"),
    ("door-unavailable", "azforge-error-door-unavailable"),
    ("door-not-installed", "azforge-error-door-not-installed"),
    ("door-too-old", "azforge-error-door-too-old"),
    ("door-not-signed-in", "azforge-error-door-not-signed-in"),
    ("door-wrong-account", "azforge-error-door-wrong-account"),
    ("door-login-rejected", "azforge-error-door-login-rejected"),
    ("door-wanted-input", "azforge-error-door-wanted-input"),
    ("door-failed", "azforge-error-door-failed"),
    ("keyring", "azforge-error-keyring"),
    ("store", "azforge-error-store"),
    ("cancelled", "azforge-error-cancelled"),
];

/// The key of the sentence for `code`; the generic one for a code this table does not know.
#[must_use]
pub fn key_of(code: &str) -> &'static str {
    SENTENCES
        .iter()
        .find(|(c, _)| *c == code)
        .map_or("azforge-error-status", |(_, key)| key)
}

/// The sentence for `error`, in the language of the window.
#[must_use]
pub fn error_text(error: &ForgeError) -> String {
    t(key_of(error.code()))
}

#[cfg(test)]
#[path = "errors_test.rs"]
mod errors_test;
