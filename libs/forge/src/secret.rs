//! A secret text (a token) that never shows itself: `Debug` prints `***`, there is no `Display`,
//! and the only way to the text is [`Secret::expose`], which the transports call to build a header.

use std::fmt;

/// A token. Cloned only where a call needs its own copy.
#[derive(Clone, PartialEq, Eq)]
pub struct Secret(String);

impl Secret {
    /// A secret holding `text`.
    #[must_use]
    pub fn new(text: impl Into<String>) -> Self {
        Secret(text.into())
    }

    /// The text. Call it only to build a request.
    #[must_use]
    pub fn expose(&self) -> &str {
        &self.0
    }

    /// Whether there is nothing in it.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Secret(***)")
    }
}

/// `text` with every occurrence of each of `secrets` replaced by `***`. A child's stderr and a
/// host's error message pass through it before they reach a log.
#[must_use]
pub fn scrub(text: &str, secrets: &[&Secret]) -> String {
    let mut out = text.to_string();
    for secret in secrets {
        let needle = secret.expose();
        if !needle.is_empty() {
            out = out.replace(needle, "***");
        }
    }
    out
}
