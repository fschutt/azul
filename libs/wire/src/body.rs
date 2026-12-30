//! How long the body behind a header may be.

use crate::{bad::Bad, head::Header};

/// The length of a body, as the header in front of it says. A reader asks for it before it reads the body, and stops at the first byte too many.
#[must_use]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BodyLength {
    /// There is no body.
    None,
    Exactly(u64),
    /// There is a body, and it has at most so many bytes.
    UpTo(u64),
    /// The body is a row of documents, see [`crate::frame`], and each of them has at most so many bytes. The row itself has no end that a header
    /// could promise: the one of `watch` goes on for days.
    Frames {
        each: u64,
    },
}

impl BodyLength {
    /// The most bytes to read at one time. A reader that gets one byte more refuses the body. Of a row of documents it is the longest document, so
    /// somebody who reads the row as one body stops early and does not read for days.
    #[must_use]
    pub const fn most(self) -> u64 {
        match self {
            BodyLength::None => 0,
            BodyLength::Exactly(length)
            | BodyLength::UpTo(length)
            | BodyLength::Frames { each: length } => length,
        }
    }

    /// Whether a body of `length` bytes, read to its end, is the one that the header promised. A row of documents is never read as one body.
    ///
    /// # Errors
    ///
    /// [`Bad::TooLong`], [`Bad::CutOff`], or [`Bad::Body`] for a body where there is none or none where there is one.
    pub const fn fits(self, length: u64) -> Result<(), Bad> {
        match self {
            BodyLength::None if length > 0 => Err(Bad::Body),
            BodyLength::Exactly(most) | BodyLength::UpTo(most) if length > most => {
                Err(Bad::TooLong {
                    bytes: length,
                    most,
                })
            }
            BodyLength::Exactly(whole) if length < whole => Err(Bad::CutOff),
            BodyLength::Frames { .. } => Err(Bad::Body),
            BodyLength::UpTo(_) if length == 0 => Err(Bad::Body),
            BodyLength::None | BodyLength::Exactly(_) | BodyLength::UpTo(_) => Ok(()),
        }
    }
}

/// A body that is written like a header, and whose fields can contradict each other. A question or an answer has this for its header itself
/// ([`crate::question::Ask::check`]).
pub trait Body: Header {
    /// What one field says about another.
    ///
    /// # Errors
    ///
    /// Two fields that contradict each other, or a list that is not in order.
    fn check(&self) -> Result<(), Bad>;

    /// The way to read such a body. [`Header::decode`] alone does not compare its fields.
    ///
    /// # Errors
    ///
    /// Bytes that are not this body, or [`Body::check`].
    fn read(bytes: &[u8]) -> Result<Self, Bad> {
        let body = Self::decode(bytes)?;
        body.check()?;
        Ok(body)
    }

    /// The bytes of a body whose fields fit together.
    ///
    /// # Errors
    ///
    /// [`Body::check`], or [`Header::encode`].
    fn write(&self) -> Result<Vec<u8>, crate::bad::NotWritten> {
        self.check()?;
        self.encode()
    }
}

/// A length that the other side says, when it is not more than `most`.
pub(crate) fn within(length: u32, most: u64) -> Result<usize, Bad> {
    let too_long = Bad::TooLong {
        bytes: u64::from(length),
        most,
    };
    if u64::from(length) > most {
        return Err(too_long);
    }
    usize::try_from(length).map_err(|_| too_long)
}
