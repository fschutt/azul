//! A problem, or a line to show, as a localization key and its arguments.
//!
//! The core says nothing in a language: it returns [`Words`], and the app turns them into
//! text with `t_args(&words.key, &args)`. The keys are in `azul-workspace/resources/*.ftl`
//! (`words_tests.rs` checks that every key this crate names is there, in both languages).
//!
//! The arguments are what the user may read: a host name, a number, a record. Never a secret:
//! a caller that has one in hand leaves it out, and [`Words::redacted`] blanks the ones it is
//! told about.

use std::fmt;

use serde::{Deserialize, Serialize};

/// A localization key with its named arguments.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Words {
    /// The key, e.g. `azworkspace-dns-unreachable`.
    pub key: String,
    /// The arguments in the order they were given: `(name, value)`.
    pub args: Vec<(String, String)>,
}

impl Words {
    /// The words of `key`, without arguments.
    #[must_use]
    pub fn new(key: &str) -> Words {
        Words { key: key.to_string(), args: Vec::new() }
    }

    /// With the argument `name` set to `value`.
    #[must_use]
    pub fn arg(mut self, name: &str, value: impl fmt::Display) -> Words {
        self.args.push((name.to_string(), value.to_string()));
        self
    }

    /// The value of the argument `name`.
    #[must_use]
    pub fn get(&self, name: &str) -> Option<&str> {
        self.args.iter().find(|(n, _)| n == name).map(|(_, v)| v.as_str())
    }

    /// These words with every occurrence of each of `secrets` in an argument blanked.
    #[must_use]
    pub fn redacted(mut self, secrets: &[&str]) -> Words {
        for (_, value) in &mut self.args {
            *value = redact(value, secrets);
        }
        self
    }
}

impl fmt::Display for Words {
    /// The key and the arguments, for a log: `azworkspace-dns-unreachable (server=1.1.1.1)`.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.key)?;
        if !self.args.is_empty() {
            let shown: Vec<String> = self.args.iter().map(|(n, v)| format!("{n}={v}")).collect();
            write!(f, " ({})", shown.join(", "))?;
        }
        Ok(())
    }
}

impl std::error::Error for Words {}

/// `text` with every occurrence of each of `secrets` replaced by `***`. A secret shorter than
/// four characters is not looked for: it would blank half of any text.
#[must_use]
pub fn redact(text: &str, secrets: &[&str]) -> String {
    let mut out = text.to_string();
    for secret in secrets {
        if secret.chars().count() >= 4 {
            out = out.replace(secret, "***");
        }
    }
    out
}

/// The longest run of hexadecimal digits that is left in a text shown to the user: a run of
/// [`SECRET_HEX_DIGITS`] or more is the shape of a secret the server made (48 digits) and is
/// replaced by `***`, whoever printed it.
pub const SECRET_HEX_DIGITS: usize = 32;

/// `text` with every run of [`SECRET_HEX_DIGITS`] or more hexadecimal digits replaced by `***`. The
/// app does not know the secrets the server makes, so it blanks their shape in what a server said.
#[must_use]
pub fn redact_hex_runs(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut run = String::new();
    let flush = |run: &mut String, out: &mut String| {
        if run.len() >= SECRET_HEX_DIGITS {
            out.push_str("***");
        } else {
            out.push_str(run);
        }
        run.clear();
    };
    for c in text.chars() {
        if c.is_ascii_hexdigit() {
            run.push(c);
        } else {
            flush(&mut run, &mut out);
            out.push(c);
        }
    }
    flush(&mut run, &mut out);
    out
}

/// The result of every fallible call of this crate.
pub type Outcome<T> = Result<T, Words>;
