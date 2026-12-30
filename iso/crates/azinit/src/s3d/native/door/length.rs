//! Holds a body to the length that its header says.
//!
//! The door measures what comes from the client, and the store measures it once more when the door is another program: a door that a stranger
//! has taken over must not be able to give the first half of an object out as the whole.

use azlin_wire::bad::Bad;
use azlin_wire::body::BodyLength;
use azlin_wire::frame::FRAME_PREFIX_BYTES;

/// How much of a body came, beside what its header says.
#[derive(Debug)]
pub(crate) struct Measure {
    length: BodyLength,
    came: u64,
    row: Row,
}

/// Where a row of documents stands (`azlin_wire::frame`). The row goes on for as long as both sides want, so each document is measured by
/// itself.
#[derive(Debug, Default)]
struct Row {
    /// The length in front of the next document, as far as it came.
    prefix: [u8; FRAME_PREFIX_BYTES],
    prefix_came: usize,
    /// So much of the document is still to come.
    left: u64,
}

impl Measure {
    pub(crate) fn new(length: BodyLength) -> Measure {
        Measure {
            length,
            came: 0,
            row: Row::default(),
        }
    }

    /// `piece` came.
    ///
    /// # Errors
    /// It is more than the header says. The rest needs no look any more.
    pub(crate) fn piece(&mut self, piece: &[u8]) -> Result<(), Bad> {
        self.came = self.came.saturating_add(piece.len() as u64);
        match self.length {
            BodyLength::None | BodyLength::Exactly(_) | BodyLength::UpTo(_) => {
                if self.came > self.length.most() {
                    self.length.fits(self.came)
                } else {
                    Ok(())
                }
            }
            BodyLength::Frames { each } => self.row.piece(piece, each),
        }
    }

    /// The client ended the body.
    ///
    /// # Errors
    /// There is less than the header says, or a document of the row is not whole.
    pub(crate) fn end(&self) -> Result<(), Bad> {
        match self.length {
            BodyLength::None | BodyLength::Exactly(_) | BodyLength::UpTo(_) => {
                self.length.fits(self.came)
            }
            BodyLength::Frames { .. } if self.row.is_between() => Ok(()),
            BodyLength::Frames { .. } => Err(Bad::CutOff),
        }
    }

    /// Whether the client owes nothing now: every document of the row that it began is whole. An example. A device names the folders that it
    /// wants to hear of, and then says no word for a day.
    pub(crate) fn owes_nothing(&self) -> bool {
        match self.length {
            BodyLength::None | BodyLength::Exactly(_) | BodyLength::UpTo(_) => false,
            BodyLength::Frames { .. } => self.row.is_between(),
        }
    }
}

impl Row {
    fn is_between(&self) -> bool {
        self.left == 0 && self.prefix_came == 0
    }

    fn piece(&mut self, piece: &[u8], each: u64) -> Result<(), Bad> {
        let mut rest = piece;
        while let Some((first, others)) = rest.split_first() {
            if self.left > 0 {
                let takes = usize::try_from(self.left).unwrap_or(usize::MAX);
                let takes = takes.min(rest.len());
                self.left = self.left.saturating_sub(takes as u64);
                rest = rest.get(takes..).unwrap_or_default();
                continue;
            }
            if let Some(byte) = self.prefix.get_mut(self.prefix_came) {
                *byte = *first;
            }
            self.prefix_came += 1;
            rest = others;
            if self.prefix_came == self.prefix.len() {
                self.prefix_came = 0;
                let bytes = u64::from(u32::from_be_bytes(self.prefix));
                if bytes > each {
                    return Err(Bad::TooLong { bytes, most: each });
                }
                self.left = bytes;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
#[path = "length_test.rs"]
mod tests;
