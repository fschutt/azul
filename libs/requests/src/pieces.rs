//! A file that is longer than one object: the sender cuts it into pieces, a device joins them again.
//!
//! Example: a film of 10 MB becomes three drops. The first has the name of the film, the others name the
//! first one and their number, and the last one has a hash over all contents. A server that leaves a
//! piece out, changes their order or puts in one of another film is noticed.

use azlin_regbase::DropId;
use azlin_seams::{Hash48, Hash48Writer};

use crate::sealed::{End, Head, What};

const CONTENTS_V1: &str = "azlin-azd2-contents-v1";

/// Whether more pieces come.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Rest {
    /// Another one follows.
    More,
    /// This is the last one.
    Last,
}

/// The hash over all contents: the id of the first piece, then the contents of each piece.
struct Contents(Hash48Writer);

impl Contents {
    fn of(first: &DropId) -> Contents {
        let mut hash = Hash48Writer::new(CONTENTS_V1);
        hash.part(first.as_bytes());
        Contents(hash)
    }

    fn piece(&mut self, contents: &[u8]) {
        self.0.part(contents);
    }

    fn end(self) -> Hash48 {
        self.0.finish()
    }
}

/// A sender that cuts a file: one head for each piece, in their order.
///
/// ```text
/// let mut sending = Sending::new(first, What::File { name });
/// let (head, sending) = sending.piece(&contents, Rest::More);
/// ```
pub struct Sending {
    first: DropId,
    what: Option<What>,
    number: u32,
    contents: Contents,
}

impl Sending {
    /// Begins a file. `first` is the id of the drop with its first piece.
    #[must_use]
    pub fn new(first: DropId, what: What) -> Sending {
        Sending {
            first,
            what: Some(what),
            number: 0,
            contents: Contents::of(&first),
        }
    }

    /// The head of the next piece, and the sender for the ones after it. There is none after the last one.
    #[must_use]
    pub fn piece(mut self, contents: &[u8], rest: Rest) -> (Head, Option<Sending>) {
        self.contents.piece(contents);
        self.number = self.number.saturating_add(1);
        let (first, number, what) = (self.first, self.number, self.what.take());
        let (end, next) = match rest {
            Rest::More => (None, Some(self)),
            Rest::Last => {
                let hash = self.contents.end();
                (Some(End { hash }), None)
            }
        };
        let head = match what {
            Some(what) => Head::First { what, end },
            None => Head::Next { first, number, end },
        };
        (head, next)
    }
}

/// Why pieces do not make a file. The device takes nothing of it and shows it to a manager.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Broken {
    /// The first piece says that it is a later one.
    NotTheFirst,
    /// The piece is of another file.
    OfAnotherFile,
    /// A piece is missing, or comes twice.
    NotTheNext {
        /// The number that was expected.
        expected: u32,
    },
    /// All pieces are there, and their contents are not what was sent.
    OtherContents,
}

/// What comes after a piece.
pub enum Joined {
    /// Another piece.
    More(Joining),
    /// The file is whole. Now it goes into the folder, and not before.
    Whole,
}

/// A device that joins the pieces of a file. It writes the contents of each piece behind the ones before,
/// into a file that nobody sees yet.
pub struct Joining {
    first: DropId,
    next: u32,
    contents: Contents,
}

impl Joining {
    /// Begins with the first piece, and says what the file is.
    ///
    /// # Errors
    ///
    /// [`Broken`].
    pub fn first(drop: DropId, head: Head, contents: &[u8]) -> Result<(What, Joined), Broken> {
        match head {
            Head::First { what, end } => {
                let joining = Joining {
                    first: drop,
                    next: 2,
                    contents: Contents::of(&drop),
                };
                Ok((what, joining.with(contents, end)?))
            }
            Head::Next { .. } => Err(Broken::NotTheFirst),
        }
    }

    /// The next piece.
    ///
    /// # Errors
    ///
    /// [`Broken`].
    pub fn piece(mut self, head: &Head, contents: &[u8]) -> Result<Joined, Broken> {
        let expected = self.next;
        match head {
            Head::First { .. } => Err(Broken::OfAnotherFile),
            Head::Next { first, .. } if *first != self.first => Err(Broken::OfAnotherFile),
            Head::Next { number, .. } if *number != expected => {
                Err(Broken::NotTheNext { expected })
            }
            Head::Next { end, .. } => {
                self.next = self.next.saturating_add(1);
                self.with(contents, *end)
            }
        }
    }

    fn with(mut self, contents: &[u8], end: Option<End>) -> Result<Joined, Broken> {
        self.contents.piece(contents);
        match end {
            None => Ok(Joined::More(self)),
            Some(end) if end.hash == self.contents.end() => Ok(Joined::Whole),
            Some(_) => Err(Broken::OtherContents),
        }
    }
}

#[cfg(test)]
#[path = "pieces_test.rs"]
mod tests;
