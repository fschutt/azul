//! What can go wrong, with the key of the sentence the app says.

use std::fmt;

/// Why a dictionary or a list could not be used.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum SpellError {
    /// A file is larger than this crate reads: what, and the cap in bytes.
    TooLarge { what: &'static str, max: usize },
    /// More of something than a dictionary may have: what, and the cap.
    TooMany { what: &'static str, max: usize },
    /// The bytes are not text in the encoding the file names.
    NotText { what: &'static str, line: usize },
    /// The `.aff` file names an encoding other than UTF-8 and ISO 8859-1.
    Encoding(String),
    /// A line of the `.aff` file cannot be read.
    Line { line: usize, why: &'static str },
    /// The `.aff` file needs something this crate does not do, and the answers would be wrong without it.
    Unsupported(&'static str),
    /// The dictionary has no word.
    Empty,
    /// The compiled file is damaged or no compiled file.
    Damaged(&'static str),
    /// The compiled file was made by another version of this crate: compile again.
    OtherVersion(u16),
    /// The dictionary is not on this computer.
    NotInstalled,
    /// A downloaded file is not the one of the catalog: its name.
    Mismatch(String),
    /// The catalog's own entry cannot be used (a mistake of the build).
    Catalog(String),
    /// The person stopped it.
    Cancelled,
    /// The download failed.
    Fetch(String),
    /// Another program holds the file for too long.
    Busy,
    /// The word cannot be added: empty, too long, or with spaces.
    Word,
    /// The disk said no.
    Disk(String),
}

impl SpellError {
    /// Every key [`SpellError::key`] gives.
    pub const KEYS: [&'static str; 9] = [
        "spell-error-dictionary",
        "spell-error-damaged",
        "spell-error-not-installed",
        "spell-error-mismatch",
        "spell-error-cancelled",
        "spell-error-fetch",
        "spell-error-busy",
        "spell-error-word",
        "spell-error-disk",
    ];

    /// The l10n key of the sentence the app says.
    #[must_use]
    pub fn key(&self) -> &'static str {
        match self {
            SpellError::TooLarge { .. }
            | SpellError::TooMany { .. }
            | SpellError::NotText { .. }
            | SpellError::Encoding(_)
            | SpellError::Line { .. }
            | SpellError::Unsupported(_)
            | SpellError::Empty
            | SpellError::Catalog(_) => "spell-error-dictionary",
            SpellError::Damaged(_) | SpellError::OtherVersion(_) => "spell-error-damaged",
            SpellError::NotInstalled => "spell-error-not-installed",
            SpellError::Mismatch(_) => "spell-error-mismatch",
            SpellError::Cancelled => "spell-error-cancelled",
            SpellError::Fetch(_) => "spell-error-fetch",
            SpellError::Busy => "spell-error-busy",
            SpellError::Word => "spell-error-word",
            SpellError::Disk(_) => "spell-error-disk",
        }
    }

    pub(crate) fn disk(e: &std::io::Error) -> SpellError {
        SpellError::Disk(e.to_string())
    }
}

impl fmt::Display for SpellError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SpellError::TooLarge { what, max } => write!(f, "{what} is larger than {max} bytes"),
            SpellError::TooMany { what, max } => write!(f, "more than {max} {what}"),
            SpellError::NotText { what, line } => write!(f, "{what}, line {line}: not text in the encoding it names"),
            SpellError::Encoding(name) => write!(f, "the encoding {name} is not read, only UTF-8 and ISO8859-1"),
            SpellError::Line { line, why } => write!(f, "affix file, line {line}: {why}"),
            SpellError::Unsupported(what) => write!(f, "the affix file needs {what}"),
            SpellError::Empty => write!(f, "the dictionary has no words"),
            SpellError::Damaged(why) => write!(f, "the compiled dictionary is damaged: {why}"),
            SpellError::OtherVersion(v) => write!(f, "the compiled dictionary has version {v}"),
            SpellError::NotInstalled => write!(f, "the dictionary is not installed"),
            SpellError::Mismatch(name) => write!(f, "{name} is not the file of the catalog"),
            SpellError::Catalog(why) => write!(f, "the catalog entry cannot be used: {why}"),
            SpellError::Cancelled => write!(f, "stopped"),
            SpellError::Fetch(why) => write!(f, "download failed: {why}"),
            SpellError::Busy => write!(f, "another program holds the file"),
            SpellError::Word => write!(f, "this word cannot be added"),
            SpellError::Disk(why) => write!(f, "disk: {why}"),
        }
    }
}

impl std::error::Error for SpellError {}
