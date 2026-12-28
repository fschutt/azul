//! An answer that can say "not known".
//!
//! The class of fault this ends: something could not be read, and the program goes on as if it were empty, zero or fine. So what was read is
//! one of the three variants of [`Read`]. There is no `Default`, no `unwrap_or` and no way to a `bool`, and none may be added: whoever reads
//! an answer says in a `match` what each of the three means there.
//!
//! [`text_of`] and [`bytes_of`] read a file that way. [`script`] is the form of the questions a script asks on another machine.

use std::{fmt, fs::File, io, path::Path};

pub mod script;

/// What was read.
#[must_use]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Read<T> {
    Known(T),
    /// It was looked for, and it does not exist.
    NotThere,
    /// Nobody can say: it may be there.
    NotKnown(Why),
}

/// Why something is not known.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Why {
    /// The system does not let this program read it.
    Refused,
    /// It is longer than what is read of it.
    TooLong { most: u64 },
    /// It was read, and it is not what it should be: no text, no number.
    Unreadable,
    /// Reading failed in another way.
    Failed(io::ErrorKind),
    /// The question was asked, and the program that answers it ended with this code.
    Ended { code: i32 },
    /// The answer does not have the end of this question: it was never asked, or the line was cut.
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
    /// The same answer about something made of the value.
    pub fn map<U>(self, change: impl FnOnce(T) -> U) -> Read<U> {
        self.and_then(|value| Read::Known(change(value)))
    }

    /// The same answer, and a value is looked at once more.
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

    /// For what starts empty: nothing there is `empty`, and not known stays a failure.
    ///
    /// # Errors
    ///
    /// Why it is not known.
    pub fn or_empty(self, empty: T) -> Result<T, Why> {
        match self {
            Read::Known(value) => Ok(value),
            Read::NotThere => Ok(empty),
            Read::NotKnown(why) => Err(why),
        }
    }
}

/// The bytes of a file of at most `most` bytes. Only "no such file" is [`Read::NotThere`].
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

/// The text of a file, as [`bytes_of`]. A file that is no UTF-8 is [`Why::Unreadable`].
pub fn text_of(path: &Path, most: u64) -> Read<String> {
    bytes_of(path, most).and_then(|bytes| match String::from_utf8(bytes) {
        Ok(text) => Read::Known(text),
        Err(_) => Read::NotKnown(Why::Unreadable),
    })
}

#[cfg(test)]
#[path = "lib_test.rs"]
mod lib_test;
