//! [`Read<T>`]: the result of reading something that may be missing or unreadable.
//!
//! Example: a program counts its running jobs in a file. If the file does not exist, the count is 0 ([`Read::NotThere`]). If the disk returns
//! an error, the count is unknown ([`Read::NotKnown`]), and the program should refuse to start more jobs. An `Option` or `unwrap_or_default`
//! would turn both cases into 0.
//!
//! `Read` has no `Default`, no `unwrap_or` and no conversion to `bool`. Please keep it that way: each caller handles the three cases in a
//! `match`.
//!
//! [`text_of`] and [`bytes_of`] read files into this type. The module [`script`] does the same for shell scripts that run on another machine.

use std::{fmt, fs::File, io, path::Path};

pub mod script;

/// The result of a read.
#[must_use]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Read<T> {
    Known(T),
    /// It does not exist, for example "no such file".
    NotThere,
    /// Reading failed, so it may or may not exist.
    NotKnown(Why),
}

/// The reason why a read failed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Why {
    /// Permission denied.
    Refused,
    /// It is larger than the limit of `most` bytes.
    TooLong { most: u64 },
    /// It was read, but has the wrong form: a file that is not UTF-8, or `abc` where a number is expected.
    Unreadable,
    /// Another I/O error.
    Failed(io::ErrorKind),
    /// The program that was asked failed with this exit code.
    Ended { code: i32 },
    /// The output has no result for this question, for example because the connection broke first.
    NoAnswer,
}

impl fmt::Display for Why {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Why::Refused => f.write_str("it may not be read"),
            Why::TooLong { most } => write!(f, "it is longer than {most} bytes"),
            Why::Unreadable => f.write_str("it cannot be understood"),
            Why::Failed(kind) => write!(f, "{kind}"),
            Why::Ended { code } => write!(f, "the program ended with {code}"),
            Why::NoAnswer => f.write_str("no answer"),
        }
    }
}

impl<T> Read<T> {
    /// Converts a known value and keeps the other two cases.
    pub fn map<U>(self, change: impl FnOnce(T) -> U) -> Read<U> {
        self.and_then(|value| Read::Known(change(value)))
    }

    /// Converts a known value with a function that can itself return any of the three cases.
    pub fn and_then<U>(self, next: impl FnOnce(T) -> Read<U>) -> Read<U> {
        match self {
            Read::Known(value) => next(value),
            Read::NotThere => Read::NotThere,
            Read::NotKnown(why) => Read::NotKnown(why),
        }
    }

    pub fn as_ref(&self) -> Read<&T> {
        match self {
            Read::Known(value) => Read::Known(value),
            Read::NotThere => Read::NotThere,
            Read::NotKnown(why) => Read::NotKnown(*why),
        }
    }

    /// For files that are created on first use: `NotThere` becomes `Ok(empty)`, and `NotKnown` becomes an error.
    ///
    /// # Errors
    ///
    /// The reason why the read failed.
    pub fn or_empty(self, empty: T) -> Result<T, Why> {
        match self {
            Read::Known(value) => Ok(value),
            Read::NotThere => Ok(empty),
            Read::NotKnown(why) => Err(why),
        }
    }
}

/// Reads a file of at most `most` bytes. "No such file" gives [`Read::NotThere`]; every other error gives [`Read::NotKnown`].
pub fn bytes_of(path: &Path, most: u64) -> Read<Vec<u8>> {
    let read = File::open(path).and_then(|file| {
        let mut bytes = Vec::new();
        io::Read::read_to_end(&mut io::Read::take(file, most.saturating_add(1)), &mut bytes)?;
        Ok(bytes)
    });
    match read {
        Ok(bytes) if bytes.len() as u64 > most => Read::NotKnown(Why::TooLong { most }),
        Ok(bytes) => Read::Known(bytes),
        Err(error) => match error.kind() {
            io::ErrorKind::NotFound => Read::NotThere,
            io::ErrorKind::PermissionDenied => Read::NotKnown(Why::Refused),
            kind => Read::NotKnown(Why::Failed(kind)),
        },
    }
}

/// Like [`bytes_of`], for text. A file that is not UTF-8 gives [`Why::Unreadable`].
pub fn text_of(path: &Path, most: u64) -> Read<String> {
    bytes_of(path, most).and_then(|bytes| match String::from_utf8(bytes) {
        Ok(text) => Read::Known(text),
        Err(_) => Read::NotKnown(Why::Unreadable),
    })
}

#[cfg(test)]
#[path = "lib_test.rs"]
mod lib_test;
