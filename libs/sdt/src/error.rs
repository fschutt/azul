//! The one error of the crate: a stable code, the number of the rule of section 2.14 when a
//! container is refused, and one sentence. The words for a person in two languages belong to the app;
//! the code is what they are keyed by. No sentence holds a key or a secret.

use std::fmt;

/// What kind of refusal this is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// Section 2.14: the container is refused as a whole.
    Rejected,
    /// The format of version 1 allows it; this cut neither reads nor writes it (CUT.md).
    NotInCut,
    /// An input is over its cap. The setting that raises it is in the sentence.
    TooLarge,
    /// A name the builder refuses unless the owner names it (section 2.6, rule 3).
    SecretName,
    /// A key opens nothing in this container, or a key file is not one.
    Key,
    /// The bytes could not be read.
    Io,
    /// The caller gave something that cannot be built (an empty path, a bad setting).
    Input,
}

/// A refusal.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SdtError {
    pub kind: Kind,
    /// Stable, for the words of an app: `sdt-reject-magic`.
    pub code: &'static str,
    /// The number of the rule of section 2.14, 0 when the refusal is no rule of it.
    pub rule: u8,
    /// One sentence.
    pub detail: String,
}

/// The result of this crate.
pub type Result<T> = std::result::Result<T, SdtError>;

impl SdtError {
    /// A container refused by rule `rule` of section 2.14.
    pub fn reject(rule: u8, code: &'static str, detail: impl Into<String>) -> SdtError {
        SdtError { kind: Kind::Rejected, code, rule, detail: detail.into() }
    }

    /// Something version 1 knows and this cut does not do.
    pub fn not_in_cut(code: &'static str, detail: impl Into<String>) -> SdtError {
        SdtError { kind: Kind::NotInCut, code, rule: 0, detail: detail.into() }
    }

    /// An input over its cap. `setting` is the name of the limit that raises it.
    pub fn too_large(setting: &'static str, what: &str, len: u64, max: u64) -> SdtError {
        SdtError {
            kind: Kind::TooLarge,
            code: "sdt-too-large",
            rule: 0,
            detail: format!("{what} is {len}, the limit is {max}: raise it with the setting {setting}"),
        }
    }

    /// A `.sdt` file in the zip form that is refused (section 2.2 of the design): the whole file, or one entry of it. `detail` names the entry.
    pub fn zip(code: &'static str, detail: impl Into<String>) -> SdtError {
        SdtError { kind: Kind::Rejected, code, rule: 0, detail: detail.into() }
    }

    /// A zip file that somebody else made and that is not taken ([`crate::unzip`]). `detail` names the entry.
    pub fn unzip(detail: impl Into<String>) -> SdtError {
        SdtError { kind: Kind::Input, code: "unzip", rule: 0, detail: detail.into() }
    }

    /// An input over one of the caps of the zip form. `head` says what is over and how far (`files/big.bin unpacks to more than 128 MiB`);
    /// `setting` is the limit that raises it and `raise` the value to give it (`200m`), `None` when the cap is at its hard limit. `hint`
    /// is a second way out, in words (`store the file as it is`), or empty.
    pub fn cap(setting: &'static str, head: impl Into<String>, raise: Option<String>, hint: &str) -> SdtError {
        let head = head.into();
        let detail = match (raise, hint.is_empty()) {
            (Some(value), true) => format!("{head}, the limit of {setting}: raise it with --limit {setting}={value}"),
            (Some(value), false) => format!("{head}, the limit of {setting}: raise it with --limit {setting}={value}, or {hint}"),
            (None, true) => format!("{head}, the limit of {setting}, which is the most the format allows"),
            (None, false) => format!("{head}, the limit of {setting}, which is the most the format allows: {hint}"),
        };
        SdtError { kind: Kind::TooLarge, code: "sdt-too-large", rule: 0, detail }
    }

    /// A key problem.
    pub fn key(code: &'static str, detail: impl Into<String>) -> SdtError {
        SdtError { kind: Kind::Key, code, rule: 0, detail: detail.into() }
    }

    /// A path the builder refuses until the owner names it (section 2.6, rule 3).
    pub fn secret_name(path: &str, pattern: &str) -> SdtError {
        SdtError {
            kind: Kind::SecretName,
            code: "sdt-secret-name",
            rule: 0,
            detail: format!("the path {path} looks like a secret (it matches {pattern}); it goes into the page only when the owner names that path"),
        }
    }

    /// An input the caller must change.
    pub fn input(code: &'static str, detail: impl Into<String>) -> SdtError {
        SdtError { kind: Kind::Input, code, rule: 0, detail: detail.into() }
    }

    /// The bytes could not be read.
    pub fn io(detail: impl Into<String>) -> SdtError {
        SdtError { kind: Kind::Io, code: "sdt-io", rule: 0, detail: detail.into() }
    }
}

impl fmt::Display for SdtError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.rule == 0 {
            write!(f, "{}: {}", self.code, self.detail)
        } else {
            write!(f, "{} (rule {} of section 2.14): {}", self.code, self.rule, self.detail)
        }
    }
}

impl std::error::Error for SdtError {}

#[cfg(test)]
#[path = "error_test.rs"]
mod tests;
