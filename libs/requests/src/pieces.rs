//! A file that is longer than one object: the sender cuts it into pieces, a device joins them again.
//!
//! Example: a film of 10 MiB becomes three drops, two of 4 MiB and one of 2. The first has the name of the
//! film in its sealed head. The others name the first one and their number, and show the random bytes that
//! stand in it ([`FileSecret`]).
//!
//! The pieces come in any order, and the place of each one in the film is known from its number. A piece
//! that does not fit is left out, and the film is still made of the others: whoever puts a piece of his own
//! beside them breaks nothing. A film whose pieces are not all there is shown as "not complete" and never
//! as a file.

use std::collections::BTreeSet;

use azlin_regbase::DropId;
use azul_crypto::Rng;

use crate::sealed::{FileSecret, Head, Rest, SealError, What, PIECES_MOST, PIECE_MOST};

/// A sender of a file with several pieces. Each piece but the last one has exactly [`PIECE_MOST`] bytes.
///
/// A file with one piece needs none: its head is `Head::First { what, more: None }`.
#[derive(Debug)]
pub struct Sending {
    first: DropId,
    secret: FileSecret,
    /// The number of the next piece.
    next: u32,
}

impl Sending {
    /// Begins a file: the head of its first piece, which goes into the drop `first`.
    ///
    /// # Errors
    ///
    /// [`SealError::NotSealed`]: there are no random bytes.
    pub fn begin(
        first: DropId,
        what: What,
        rng: &mut dyn Rng,
    ) -> Result<(Head, Sending), SealError> {
        let secret = FileSecret::draw(rng)?;
        let head = Head::First {
            what,
            more: Some(secret.clone()),
        };
        let sending = Sending {
            first,
            secret,
            next: 2,
        };
        Ok((head, sending))
    }

    /// The head of the next piece, and the sender for the ones after it. After the last one there is none.
    ///
    /// # Errors
    ///
    /// [`SealError::TooLong`]: the file has more than [`PIECES_MOST`] pieces.
    pub fn piece(self, rest: Rest) -> Result<(Head, Option<Sending>), SealError> {
        if self.next > PIECES_MOST {
            return Err(SealError::TooLong);
        }
        let head = Head::Next {
            first: self.first,
            secret: self.secret.clone(),
            number: self.next,
            rest,
        };
        let after = match rest {
            Rest::Last => None,
            Rest::More => Some(Sending {
                next: self.next.saturating_add(1),
                ..self
            }),
        };
        Ok((head, after))
    }
}

/// Why a piece is left out. The file is made of the others.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DoesNotFit {
    /// It is a later piece, and a file begins with its first one.
    NotTheFirst,
    /// It is not of this file, or somebody who is not its sender says that it is.
    OfAnotherFile,
    /// The piece with this number is there already.
    Twice,
    /// The file ends before it.
    AfterTheLast,
    /// It is not the last one and has another length than [`PIECE_MOST`].
    Length,
}

/// How far a file is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FileState {
    /// All pieces are there. Now the file goes into its folder, and all its drops are deleted with one order.
    Whole,
    /// Some are missing. A person sees "not complete", with the numbers.
    NotComplete {
        /// How many are there.
        there: u32,
        /// How many there should be. `None`: the last one is not there, and it alone knows.
        of: Option<u32>,
    },
}

/// A device that joins the pieces of a file. It writes them into a file that nobody sees until it is whole.
#[derive(Debug)]
pub struct Joining {
    first: DropId,
    secret: Option<FileSecret>,
    there: BTreeSet<u32>,
    last: Option<u32>,
}

impl Joining {
    /// Begins with the first piece, which was in the drop `first`.
    ///
    /// # Errors
    ///
    /// [`DoesNotFit`].
    pub fn begin(first: DropId, head: &Head, contents: &[u8]) -> Result<Joining, DoesNotFit> {
        let (secret, rest) = match head {
            Head::Next { .. } => return Err(DoesNotFit::NotTheFirst),
            Head::First { more: None, .. } => (None, Rest::Last),
            Head::First { more, .. } => (more.clone(), Rest::More),
        };
        length_of(contents, rest)?;
        Ok(Joining {
            first,
            secret,
            there: BTreeSet::from([1]),
            last: match rest {
                Rest::Last => Some(1),
                Rest::More => None,
            },
        })
    }

    /// Takes another piece, and says at which byte of the file it goes.
    ///
    /// # Errors
    ///
    /// [`DoesNotFit`]. Nothing of the file changes.
    pub fn piece(&mut self, head: &Head, contents: &[u8]) -> Result<u64, DoesNotFit> {
        let (number, rest) = match head {
            Head::Next {
                first,
                secret,
                number,
                rest,
            } if *first == self.first && self.secret.as_ref() == Some(secret) => (*number, *rest),
            Head::Next { .. } | Head::First { .. } => return Err(DoesNotFit::OfAnotherFile),
        };
        length_of(contents, rest)?;
        if self.there.contains(&number) {
            return Err(DoesNotFit::Twice);
        }
        let ends_before = self.last.is_some_and(|last| number > last);
        let cuts_off = match rest {
            Rest::Last => self.there.last().is_some_and(|there| *there > number),
            Rest::More => false,
        };
        if ends_before || cuts_off {
            return Err(DoesNotFit::AfterTheLast);
        }
        self.there.insert(number);
        if rest == Rest::Last {
            self.last = Some(number);
        }
        let before = u64::from(number.saturating_sub(1));
        Ok(before.saturating_mul(PIECE_MOST as u64))
    }

    /// Whether all pieces are there.
    #[must_use]
    pub fn state(&self) -> FileState {
        // at most `PIECES_MOST` numbers
        let there = u32::try_from(self.there.len()).unwrap_or(PIECES_MOST);
        if self.last == Some(there) {
            FileState::Whole
        } else {
            FileState::NotComplete {
                there,
                of: self.last,
            }
        }
    }
}

fn length_of(contents: &[u8], rest: Rest) -> Result<(), DoesNotFit> {
    let fits = match rest {
        Rest::Last => contents.len() <= PIECE_MOST,
        Rest::More => contents.len() == PIECE_MOST,
    };
    if fits {
        Ok(())
    } else {
        Err(DoesNotFit::Length)
    }
}

#[cfg(test)]
#[path = "pieces_test.rs"]
mod tests;
