//! The records of a link: one byte that says what it is, four bytes of length, and the bytes. The same over TCP, over TLS and in a stream of QUIC.

use std::{fmt, io};

/// The most bytes of one record.
pub const MOST_RECORD: usize = 160 * 1024;
/// The bytes of a body that go into one record.
pub const PIECE: usize = 64 * 1024;
/// The bytes before a record.
pub(crate) const HEAD: usize = 5;

/// What a record is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// The start of a question.
    Ask,
    /// The start of an answer.
    Reply,
    /// A piece of what belongs to it.
    Data,
    /// Its end.
    End,
}

/// The record of the two proofs. Nobody can send it once the link is there.
pub(crate) const PROOF: u8 = 0;

impl Kind {
    pub(crate) const fn byte(self) -> u8 {
        match self {
            Kind::Ask => 1,
            Kind::Reply => 2,
            Kind::Data => 3,
            Kind::End => 4,
        }
    }

    pub(crate) const fn of(byte: u8) -> Option<Kind> {
        match byte {
            1 => Some(Kind::Ask),
            2 => Some(Kind::Reply),
            3 => Some(Kind::Data),
            4 => Some(Kind::End),
            _ => None,
        }
    }
}

/// What stands before a record of `length` bytes.
pub(crate) fn head(kind: u8, length: usize) -> io::Result<[u8; HEAD]> {
    let length = u32::try_from(length).ok().filter(|_| length <= MOST_RECORD).ok_or_else(|| bad("a record is too long"))?;
    let mut head = [kind, 0, 0, 0, 0];
    head[1..].copy_from_slice(&length.to_be_bytes());
    Ok(head)
}

/// What a record is, and its length, which is at most `most`.
pub(crate) fn read_head(head: [u8; HEAD], most: usize) -> io::Result<(u8, usize)> {
    let [kind, length @ ..] = head;
    usize::try_from(u32::from_be_bytes(length)).ok().filter(|length| *length <= most).map(|length| (kind, length)).ok_or_else(|| bad("a record is too long"))
}

/// A whole answer: its first record, the body, and its last record.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Answer {
    pub first: Vec<u8>,
    pub body: Vec<u8>,
    pub end: Vec<u8>,
}

/// Puts an answer together from its records; the body has at most `most` bytes.
pub(crate) struct Gathered {
    answer: Answer,
    has_begun: bool,
    most: usize,
}

impl Gathered {
    pub(crate) fn new(most: usize) -> Gathered {
        Gathered { answer: Answer::default(), has_begun: false, most }
    }

    /// Takes the next record. The answer, when it was the last one.
    pub(crate) fn take(&mut self, kind: Kind, bytes: Vec<u8>) -> io::Result<Option<Answer>> {
        match (kind, self.has_begun) {
            (Kind::Reply, false) => (self.answer.first, self.has_begun) = (bytes, true),
            (Kind::Data, true) if self.answer.body.len() + bytes.len() <= self.most => self.answer.body.extend_from_slice(&bytes),
            (Kind::Data, true) => return Err(bad("the answer is too long")),
            (Kind::End, true) => {
                self.answer.end = bytes;
                return Ok(Some(std::mem::take(&mut self.answer)));
            }
            _ => return Err(bad("the answer is not written as one")),
        }
        Ok(None)
    }
}

pub(crate) fn bad(why: impl fmt::Display) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, why.to_string())
}

pub(crate) fn denied(why: &str) -> io::Error {
    io::Error::new(io::ErrorKind::PermissionDenied, why)
}

pub(crate) fn late() -> io::Error {
    io::Error::new(io::ErrorKind::TimedOut, "the other server did not answer in time")
}
