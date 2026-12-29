//! How long the body behind a header may be.

use crate::bad::Bad;

/// The length of a body, as the header in front of it says. A reader asks for it before it reads the body, and stops at the first byte too many.
#[must_use]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BodyLength {
    /// There is no body.
    None,
    Exactly(u64),
    /// There is a body, and it has at most so many bytes.
    UpTo(u64),
}

impl BodyLength {
    /// The most bytes to read. A reader that gets one byte more refuses the body.
    #[must_use]
    pub const fn most(self) -> u64 {
        match self {
            BodyLength::None => 0,
            BodyLength::Exactly(length) | BodyLength::UpTo(length) => length,
        }
    }

    /// Whether a body of `length` bytes, read to its end, is the one that the header promised.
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
            BodyLength::UpTo(_) if length == 0 => Err(Bad::Body),
            BodyLength::None | BodyLength::Exactly(_) | BodyLength::UpTo(_) => Ok(()),
        }
    }
}
