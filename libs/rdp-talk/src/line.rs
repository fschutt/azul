//! The lines that go over the two pipes.

use std::io::{self, BufRead, Read as _};

use base64::{engine::general_purpose::STANDARD, Engine as _};
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use zeroize::Zeroizing;

use crate::{
    job::{Account, Job},
    limits::Limits,
    outcome::{End, Event},
};

/// The longest line that the program reads.
pub const MOST_ASK: usize = 128 * 1024;
/// The longest line that the app reads. The largest part of it is the last picture of the server: 1920 x 1200 points have 12 MiB as base64.
pub const MOST_ANSWER: usize = 24 * 1024 * 1024;
/// So many bytes of the server go into one line at most.
pub const MOST_BYTES: usize = 32 * 1024;

/// Whether the program can do more than read its input and write its output.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[must_use]
pub enum Lock {
    /// It cannot: the system refuses it every file, every connection and every other program.
    Held,
    /// For this system there is no lock yet. The program behaves the same; a server that takes it over could do what the person can do.
    NotBuilt,
}

/// The first line of the program, before anybody asked it something.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Ready {
    pub lock: Lock,
}

/// Bytes of the connection. In a line they are base64.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct Bytes(pub Vec<u8>);

impl TryFrom<String> for Bytes {
    type Error = base64::DecodeError;

    fn try_from(text: String) -> Result<Bytes, base64::DecodeError> {
        STANDARD.decode(text).map(Bytes)
    }
}

impl From<Bytes> for String {
    fn from(bytes: Bytes) -> String {
        STANDARD.encode(bytes.0)
    }
}

/// What the app says. The first one is a `Look` or a `Run`, and no other is.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum Ask {
    /// Fetch the certificate of the server. No user and no password go over this connection.
    Look { host: String, limits: Limits },
    /// Sign in and do the job. `certificate` is the SHA-256 of the one that the person said yes to ([`crate::Certificate::hash`]).
    Run { host: String, certificate: [u8; 32], account: Account, job: Job, limits: Limits },
    /// The server sent these bytes, `at` milliseconds after the start of the connection.
    Bytes { at: u64, bytes: Bytes },
    /// It sent nothing, and so late it is.
    Time { at: u64 },
    /// The server closed the connection.
    Closed,
    /// The person does not want to go on.
    Cancel,
}

/// What the program answers.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Answer {
    /// Bytes for the server. They go out before the connection is closed, also with the last answer.
    pub send: Bytes,
    pub events: Vec<Event>,
    pub then: Then,
}

/// How it goes on.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum Then {
    /// It waits for the server, and for the time: `until` milliseconds after the start of the connection it wants to hear something, also when nothing came.
    Waits { until: u64 },
    /// The connection is over, and the program ends.
    Over(End),
}

/// Why there is no line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[must_use]
pub enum Bad {
    /// The other end is gone.
    Ended,
    /// The line is longer than it may be.
    TooLong,
    /// The line says nothing that this end knows.
    Unknown,
    /// The pipe cannot be read.
    Pipe(io::ErrorKind),
}

/// One line for the pipe. `room` is set aside at once: a buffer that grows would leave pieces of a password behind in the memory.
fn line(value: &impl Serialize, room: usize) -> io::Result<Zeroizing<Vec<u8>>> {
    let mut line = Zeroizing::new(Vec::with_capacity(room));
    serde_json::to_writer(&mut *line, value)?;
    line.push(b'\n');
    Ok(line)
}

impl Ask {
    /// # Errors
    ///
    /// None is known: all the parts can be written.
    pub fn line(&self) -> io::Result<Zeroizing<Vec<u8>>> {
        line(self, MOST_ASK)
    }
}

impl Answer {
    /// # Errors
    ///
    /// None is known: all the parts can be written.
    pub fn line(&self) -> io::Result<Zeroizing<Vec<u8>>> {
        line(self, 1024)
    }
}

impl Ready {
    /// # Errors
    ///
    /// None is known: all the parts can be written.
    pub fn line(&self) -> io::Result<Zeroizing<Vec<u8>>> {
        line(self, 64)
    }
}

/// Reads one line of at most `most` bytes, without its end.
///
/// # Errors
///
/// [`Bad`].
pub fn read<T: DeserializeOwned>(input: &mut impl BufRead, most: usize) -> Result<T, Bad> {
    let mut line = Zeroizing::new(Vec::with_capacity(most.min(MOST_ASK) + 1));
    let limit = u64::try_from(most).unwrap_or(u64::MAX).saturating_add(1);
    input.by_ref().take(limit).read_until(b'\n', &mut line).map_err(|error| Bad::Pipe(error.kind()))?;
    match line.pop() {
        Some(b'\n') => serde_json::from_slice(&line).map_err(|_| Bad::Unknown),
        Some(_) if line.len() >= most => Err(Bad::TooLong),
        Some(_) | None => Err(Bad::Ended),
    }
}

#[cfg(test)]
#[path = "line_test.rs"]
mod tests;
