//! The key of the debug server.
//!
//! The server reads and writes files, and drives the window, for whoever holds its key. A script gives the key it will send:
//! `AZ_DEBUG_KEY=<32 digits 0-9 a-f>`, 16 random bytes that it makes for this one run. The environment of a program is read by its own
//! account only, its arguments by every account of the computer: so the key goes into the environment and never into an argument.
//! Without the variable the server makes a key of its own.

use std::fmt;

use azul_css::env::EnvSource;

use super::platform::os_var;

/// The name of the variable, for the messages that tell a person what to change.
pub const DEBUG_KEY_VAR: &str = "AZ_DEBUG_KEY";

/// 16 random bytes, written as 32 hex digits: the key of a run, or the word of one link.
#[derive(Clone)]
pub struct Secret(String);

impl Secret {
    /// The secret of these bytes (the caller asks the system for random ones).
    #[must_use]
    pub fn from_random(bytes: [u8; 16]) -> Self {
        Self(bytes.iter().map(|byte| format!("{byte:02x}")).collect())
    }

    /// The secret that somebody else made and wrote as 32 hex digits (0-9 a-f); `None` for any other text.
    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        let is_digit = |byte: u8| matches!(byte, b'0'..=b'9' | b'a'..=b'f');
        (text.len() == 32 && text.bytes().all(is_digit)).then(|| Self(text.to_string()))
    }

    /// The hex digits, for the one place that has to write them: the cookie, or an address.
    #[must_use]
    pub fn digits(&self) -> &str {
        &self.0
    }

    /// Whether `given` is this secret, in a time that does not depend on where they differ.
    #[must_use]
    pub fn is(&self, given: &str) -> bool {
        given.len() == self.0.len()
            && given.bytes().zip(self.0.bytes()).fold(0u8, |difference, (a, b)| difference | (a ^ b)) == 0
    }
}

impl PartialEq for Secret {
    fn eq(&self, other: &Self) -> bool {
        self.is(&other.0)
    }
}

impl Eq for Secret {}

impl fmt::Debug for Secret {
    /// Never the digits: a log is read by others.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Secret(..)")
    }
}

/// What the environment says about the key of the debug server.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum DebugKey {
    /// Nothing: the server makes one.
    #[default]
    NotGiven,
    /// The key that the starter of this run will send.
    Given(Secret),
    /// The variable is set and is no key (an empty one too): the server does not start, because the starter believes in a key that is none.
    Unusable,
}

impl DebugKey {
    /// What `AZ_DEBUG_KEY` says in `env`.
    #[must_use]
    pub fn from_lookup(env: &dyn EnvSource) -> Self {
        let Some(text) = os_var(env, DEBUG_KEY_VAR) else {
            return Self::NotGiven;
        };
        text.to_str().and_then(Secret::parse).map_or(Self::Unusable, Self::Given)
    }
}

#[cfg(test)]
#[path = "debug_key_test.rs"]
mod tests;
