//! The names of files and containers in what this program prints.
//!
//! A person copies a printed command into a terminal, often as root. The name of a file can come from somebody else: a user of
//! the server calls a database `$(sh payload).db`, and the copied line starts `payload` as root. So a name stands in a printed
//! command only when a shell reads nothing in it. Every other name goes into a job file, which has one argument per line and
//! is read by no shell. For a terminal such a name is written with [`azul_storage::names::escaped`].

use azul_storage::names::is_unseen;

/// Whether a shell takes `word` as it is: letters, digits and `/ . _ - + = , : @`.
#[must_use]
pub fn is_plain(word: &str) -> bool {
    !word.is_empty() && word.chars().all(|c| c.is_alphanumeric() || matches!(c, '/' | '.' | '_' | '-' | '+' | '=' | ',' | ':' | '@'))
}

/// How a file with this name gets its backup.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Way {
    /// Its name can stand in a line that is copied into a terminal.
    Line,
    /// Its name can be one line of a job file.
    JobFile,
    /// Neither: the name has a line break or another control character, or is not text.
    Rename,
}

/// The way for the argument `word`, which is the name of a file as text.
#[must_use]
pub fn way_of(word: &str) -> Way {
    if is_plain(word) {
        Way::Line
    } else if word.trim().is_empty() || word.starts_with('#') || word.contains(is_unseen) || word.contains(char::REPLACEMENT_CHARACTER) {
        Way::Rename
    } else {
        Way::JobFile
    }
}

#[cfg(test)]
#[path = "pasted_test.rs"]
mod pasted_test;
