//! What a request has received so far.

use azlin_seams::ByteCount;
use azlin_spaces::FileRequest;

/// The files and the bytes of a request.
///
/// What a stranger sends counts for good ([`Counts::ForGood`]): whoever takes his file out makes no place
/// for another one. Otherwise a stranger with the address could fill the space again each time that a
/// device has emptied it. What the one sender of a request signs counts as long as it lies there
/// ([`Counts::WhileItLies`]), so a mailbox that is emptied takes mail for years.
///
/// Caller: the row of a request in the registry, [`crate::receive()`], [`crate::adopt()`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Counted {
    /// The files. A file of 300 pieces is one.
    pub files: u32,
    /// The bytes of all pieces, sealed.
    pub bytes: ByteCount,
}

/// Which limit is reached.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Full {
    /// The number of files.
    Files,
    /// The bytes of all files together.
    Bytes,
}

/// How long a piece counts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Counts {
    /// It came from the one sender that the request names. When a device has taken it out, there is place
    /// for the next one.
    WhileItLies,
    /// It came from somebody with the address.
    ForGood,
}

/// A later piece counts with at least 1 MiB. Otherwise somebody sends millions of tiny ones, which are no
/// files and hardly any bytes, and each has a row.
pub const LATER_LEAST: ByteCount = ByteCount::mib(1);

/// Which piece of its file a drop is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Piece {
    /// The first one, or the only one.
    First,
    /// A later one.
    Later,
}

impl Piece {
    /// The files and the bytes for which a piece of this length counts.
    fn weighs(self, length: ByteCount) -> (u32, ByteCount) {
        match self {
            Piece::First => (1, length),
            Piece::Later => (0, length.max(LATER_LEAST)),
        }
    }
}

impl Counted {
    /// The numbers with one more piece.
    ///
    /// # Errors
    ///
    /// The request would hold more than it may. A manager can lower a limit under what is there: then
    /// it takes no more, and what is there stays.
    pub fn with(
        self,
        piece: Piece,
        length: ByteCount,
        request: &FileRequest,
    ) -> Result<Counted, Full> {
        let (file, bytes) = piece.weighs(length);
        let files = self.files.checked_add(file).ok_or(Full::Files)?;
        if files > request.most_files.get() {
            return Err(Full::Files);
        }
        let bytes = self.bytes.checked_add(bytes).ok_or(Full::Bytes)?;
        if bytes > request.most_bytes {
            return Err(Full::Bytes);
        }
        Ok(Counted { files, bytes })
    }

    /// The numbers when a piece was taken out of the request.
    #[must_use]
    pub fn without(self, piece: Piece, length: ByteCount, counts: Counts) -> Counted {
        match counts {
            Counts::ForGood => self,
            Counts::WhileItLies => {
                let (file, bytes) = piece.weighs(length);
                Counted {
                    files: self.files.saturating_sub(file),
                    bytes: self.bytes.saturating_sub(bytes),
                }
            }
        }
    }
}
